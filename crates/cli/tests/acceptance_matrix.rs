use mcu_engine::{
    ErrorCode, EvidenceLevel, SampleQuality, ScalarType, SessionState, TuneMode, TuneRequest,
    TuneStatus, WhitelistConfig, WhitelistRule,
};
use mcu_live::{replay_csv, CsvRecorder, StudioService, SvdDatabase};
use mcu_probe::{SimFault, SimProbeBackend};
use mcu_symbols::test_elf::{build_demo_elf, DemoCompiler, DEMO_RING_BUF_ADDR};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn default_whitelist() -> WhitelistConfig {
    WhitelistConfig {
        allow_cacheable_ram_write: false,
        rules: vec![WhitelistRule {
            symbol: "kp_shadow".into(),
            scalar_type: ScalarType::F32,
            unit: "gain".into(),
            min: 0.0,
            max: 2.0,
            max_step: 0.2,
            allowed_modes: vec!["bench".into(), "sim".into()],
            allow_direct_ram: true,
            require_coop: false,
        }],
    }
}

#[tokio::test]
async fn matrix_01_continuity_and_unexpected_halt_never_resumes() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x42; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-M1", [0x42; 16], false);
    let svc = StudioService::new(None);
    let snap = svc
        .open_live_session_from_bytes(Box::new(sim), &elf, "demo.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();
    assert_eq!(snap.halt_call_count, 0);

    ctrl.step_cycles(5);
    let (b, _) = svc.poll_once(None, &["tick".into()]).await.unwrap();
    assert_eq!(b.quality, SampleQuality::Valid);

    // Unexpected halt must be reported and never auto-resumed
    ctrl.set_fault(SimFault::UnexpectedHalt);
    let (b2, _) = svc.poll_once(None, &["tick".into()]).await.unwrap();
    assert_eq!(b2.quality, SampleQuality::CoreHalted);
    let st = svc.session_status(None).await.unwrap();
    assert!(st.halt_reason.is_some());
    assert_eq!(st.halt_call_count, 0);
}

#[tokio::test]
async fn matrix_02_sampling_coalescing_scattered_and_csv_replay() {
    let elf = build_demo_elf(DemoCompiler::ArmClang, [0x55; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-M2", [0x55; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(Box::new(sim), &elf, "demo.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();

    // 8 contiguous 32-bit variables MUST coalesce into 1 bus read
    let contig_vars: Vec<String> = [
        "tick", "feedback", "output", "kp_shadow", "kp_used", "ki_shadow", "setpoint", "err_code",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();

    let dir = tempfile::tempdir().unwrap();
    let csv_path = dir.path().join("run.csv");
    let mut rec = CsvRecorder::create(&csv_path, &contig_vars).unwrap();

    for _ in 0..40 {
        ctrl.step_cycles(50);
        let (batch, bus_reads) = svc.poll_once(None, &contig_vars).await.unwrap();
        assert_eq!(bus_reads, 1, "8 contiguous u32/f32 vars must coalesce to 1 read");
        assert_eq!(batch.quality, SampleQuality::Valid);
        rec.write_batch(&batch).unwrap();
    }
    rec.flush().unwrap();

    let summary = replay_csv(&csv_path).unwrap();
    assert_eq!(summary.total_batches, 40);
    assert_eq!(summary.valid_batches, 40);
    assert!((summary.valid_ratio - 1.0).abs() < 1e-6);
    assert!(summary.p95_interval_ms <= 75.0);

    // Scattered variables MUST NOT merge across gaps
    let (_, scattered_reads) = svc
        .poll_once(None, &["scatter_a".into(), "scatter_b".into()])
        .await
        .unwrap();
    assert_eq!(scattered_reads, 2);

    // Firmware ring buffer snapshot
    let ring = svc.read_ring_buffer(None, DEMO_RING_BUF_ADDR, 8).await.unwrap();
    assert!(ring.consistent);
    assert_eq!(ring.entries.len(), 8);
}

#[tokio::test]
async fn matrix_03_write_correctness_100_tunes_cache_and_coop() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x77; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-M3", [0x77; 16], true);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(Box::new(sim), &elf, "demo.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();

    let mut cur = 0.20_f32;
    let mut latencies_ms = Vec::new();
    for i in 0..100 {
        let next = if i % 2 == 0 { cur + 0.05 } else { cur - 0.05 };
        let t0 = Instant::now();
        let receipt = svc
            .execute_tune(
                TuneRequest {
                    request_id: format!("tune-100-{i}"),
                    session_id: None,
                    variable: "kp_shadow".into(),
                    expect_raw_bits: Some(cur.to_bits()),
                    expect_value: None,
                    new_value: next as f64,
                    mode: TuneMode::DirectRam,
                    operator: "test".into(),
                    grant_id: None,
                    operating_mode: Some("bench".into()),
                },
                false,
            )
            .await
            .unwrap();
        assert_eq!(receipt.status, TuneStatus::Applied);
        assert_eq!(receipt.evidence, EvidenceLevel::ReadbackMatched);
        assert_eq!(receipt.readback_raw_bits, Some(next.to_bits()));

        // Wait for firmware control loop to adopt kp_used
        let deadline = Instant::now() + Duration::from_millis(200);
        while (ctrl.read_kp_used() - next).abs() > 1e-6 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!((ctrl.read_kp_used() - next).abs() < 1e-6, "kp_used did not adopt {next}");
        latencies_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        cur = next;
    }
    latencies_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = latencies_ms[(latencies_ms.len() * 95 / 100).min(latencies_ms.len() - 1)];
    assert!(p95 <= 200.0, "P95 adoption latency {p95} ms exceeded 200 ms");

    // Duplicate request_id MUST be idempotent (0 extra bus writes)
    let writes_before = ctrl.raw_write_count();
    let dup = svc
        .execute_tune(
            TuneRequest {
                request_id: "tune-100-0".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: Some(0.20_f32.to_bits()),
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "test".into(),
                grant_id: None,
                operating_mode: None,
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(dup.status, TuneStatus::Applied);
    assert_eq!(ctrl.raw_write_count(), writes_before);

    // Cache-not-coherent experiment: ReadbackMatched while kp_used stays stale
    ctrl.set_fault(SimFault::CacheNotCoherent);
    let stale_before = ctrl.read_kp_used();
    let target_val = stale_before + 0.05;
    let r_cache = svc
        .execute_tune(
            TuneRequest {
                request_id: "tune-cache-bad".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: Some(stale_before.to_bits()),
                expect_value: None,
                new_value: target_val as f64,
                mode: TuneMode::DirectRam,
                operator: "test".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(r_cache.evidence, EvidenceLevel::ReadbackMatched);
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!((ctrl.read_kp_used() - stale_before).abs() < 1e-6);
    ctrl.clear_fault();

    // P1 Cooperative tuning commit -> FirmwareAdopted
    let r_coop = svc
        .execute_tune(
            TuneRequest {
                request_id: "tune-coop-1".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: Some(target_val.to_bits()),
                expect_value: None,
                new_value: 0.30,
                mode: TuneMode::FirmwareCooperative,
                operator: "test".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(r_coop.status, TuneStatus::Applied);
    assert_eq!(r_coop.evidence, EvidenceLevel::FirmwareAdopted);
    assert!(r_coop.coop_ack_seq.is_some());
    assert!(r_coop.effective_tick.is_some());
    ctrl.stop_ticker();
}

#[tokio::test]
async fn matrix_04_all_rejection_paths_zero_bus_writes() {
    // 1. Wrong ELF / FW_MISMATCH
    let elf_wrong = build_demo_elf(DemoCompiler::Gcc, [0x99; 16], true);
    let (sim_wrong, ctrl_wrong) = SimProbeBackend::new("SIM-M4A", [0x11; 16], false);
    let svc = StudioService::new(None);
    let err = svc
        .open_live_session_from_bytes(Box::new(sim_wrong), &elf_wrong, "wrong.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::FwMismatch);
    assert_eq!(ctrl_wrong.raw_write_count(), 0);

    // 2. Valid session, test every invalid write -> raw_write_count MUST remain 0
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x11; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-M4B", [0x11; 16], false);
    svc.open_live_session_from_bytes(Box::new(sim), &elf, "ok.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();

    let bad_reqs = vec![
        ("ambig", "dup_static", 1.0, false, None),
        ("out-of-range", "kp_shadow", 9.9, false, None),
        ("step-exceed", "kp_shadow", 0.9, false, None),
        ("nan", "kp_shadow", f64::NAN, false, None),
        ("inf", "kp_shadow", f64::INFINITY, false, None),
        ("const", "const_gain", 0.5, false, None),
        ("flash", "flash_param", 0.5, false, None),
        ("cacheable", "scatter_a", 1.0, false, None),
        ("no-grant", "kp_shadow", 0.25, true, None),
    ];

    for (rid, var, val, req_grant, gid) in bad_reqs {
        let res = svc
            .execute_tune(
                TuneRequest {
                    request_id: rid.into(),
                    session_id: None,
                    variable: var.into(),
                    expect_raw_bits: None,
                    expect_value: None,
                    new_value: val,
                    mode: TuneMode::DirectRam,
                    operator: "test".into(),
                    grant_id: gid,
                    operating_mode: None,
                },
                req_grant,
            )
            .await;
        assert!(res.is_err(), "expected rejection for case '{rid}'");
        assert_eq!(ctrl.raw_write_count(), 0, "bus write leaked on rejected case '{rid}'");
    }

    // Expired grant (TTL = 0 ms) -> GRANT_EXPIRED, 0 bus writes
    let exp_grant = svc
        .propose_tune(
            &TuneRequest {
                request_id: "exp-prop".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            0,
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    let err_exp = svc.approve_grant(&exp_grant.grant_id, "local_user").await.unwrap_err();
    assert_eq!(err_exp.code, ErrorCode::GrantExpired);
    assert_eq!(ctrl.raw_write_count(), 0);

    // Stale session grant (approved on old session, replayed on reopened session) -> SESSION_STALE, 0 bus writes
    let stale_grant = svc
        .propose_tune(
            &TuneRequest {
                request_id: "stale-prop".into(),
                session_id: Some("sess-old".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            60_000,
        )
        .await;
    assert!(stale_grant.is_err()); // sess-old does not exist yet
    let g_ok = svc
        .propose_tune(
            &TuneRequest {
                request_id: "stale-prop-2".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            60_000,
        )
        .await
        .unwrap();
    svc.approve_grant(&g_ok.grant_id, "local_user").await.unwrap();
    // Reopen session under a new session_id -> old grant must be rejected as SESSION_STALE
    let (sim2, ctrl2) = SimProbeBackend::new("SIM-M4C", [0x11; 16], false);
    svc.open_live_session_from_bytes(Box::new(sim2), &elf, "ok.elf".into(), "STM32H723VGTx", default_whitelist(), Some("sess-new".into()))
        .await
        .unwrap();
    let err_stale = svc
        .execute_tune(
            TuneRequest {
                request_id: "stale-apply".into(),
                session_id: Some("sess-new".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: Some(g_ok.grant_id),
                operating_mode: Some("bench".into()),
            },
            true,
        )
        .await
        .unwrap_err();
    assert_eq!(err_stale.code, ErrorCode::SessionStale);
    assert_eq!(ctrl.raw_write_count(), 0);
    assert_eq!(ctrl2.raw_write_count(), 0);

    // SVD guard checks
    let svd_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/svd/stm32h723_subset.svd");
    let db = SvdDatabase::load_file(&svd_path).unwrap();
    let rtc = db.describe("DEMO_UART", "ISR_RTC").unwrap();
    assert_eq!(db.check_read(rtc, true).unwrap_err().code, ErrorCode::RegisterSideEffect);
    let w1c = db.describe("DEMO_UART", "ICR_W1C").unwrap();
    assert_eq!(db.check_write(w1c, 0x1).unwrap_err().code, ErrorCode::RegisterSideEffect);
    let ctrl_reg = db.describe("DEMO_UART", "CTRL").unwrap();
    assert_eq!(db.check_write(ctrl_reg, 0x8000_0000).unwrap_err().code, ErrorCode::RegisterSideEffect);
    assert!(db.check_write(ctrl_reg, 0x03).is_ok());
}

#[tokio::test]
async fn matrix_05_disconnect_and_write_response_lost_no_replay() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x33; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-M5", [0x33; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(Box::new(sim), &elf, "demo.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();

    // Disconnect during read -> immediate Disconnected quality (<1s)
    ctrl.set_fault(SimFault::Disconnect);
    let t0 = Instant::now();
    let (b, _) = svc.poll_once(None, &["tick".into()]).await.unwrap();
    assert_eq!(b.quality, SampleQuality::Disconnected);
    assert!(t0.elapsed() < Duration::from_secs(1));
    ctrl.clear_fault();

    // Write response lost -> ResultUnknown, duplicate request_id does NOT replay write
    ctrl.set_fault(SimFault::WriteResponseLost);
    let r = svc
        .execute_tune(
            TuneRequest {
                request_id: "lost-write-1".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: Some(0.20_f32.to_bits()),
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "test".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(r.status, TuneStatus::ResultUnknown);
    assert_eq!(r.error.as_ref().unwrap().code, ErrorCode::WriteUnknown);
    let writes_after_lost = ctrl.raw_write_count();

    let replay = svc
        .execute_tune(
            TuneRequest {
                request_id: "lost-write-1".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: Some(0.20_f32.to_bits()),
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "test".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap();
    assert_eq!(replay.status, TuneStatus::ResultUnknown);
    assert_eq!(ctrl.raw_write_count(), writes_after_lost);
}

#[test]
fn matrix_06_07_e2e_daemon_cli_and_mcp_stdio() {
    let exe = env!("CARGO_BIN_EXE_mcu");
    let dir = tempfile::tempdir().unwrap();
    let elf_path = dir.path().join("demo.elf");
    std::fs::write(&elf_path, build_demo_elf(DemoCompiler::Gcc, [0xAA; 16], true)).unwrap();
    let wl_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/whitelist.toml");
    let keil_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/keil_demo/MDK-ARM/demo.uvprojx");
    let cmake_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cmake_demo");

    // Verify project inspect on both examples
    let keil_out = Command::new(exe)
        .args(["project", "inspect", keil_path.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(keil_out.status.success());
    let cmake_out = Command::new(exe)
        .args(["project", "inspect", cmake_dir.to_str().unwrap(), "--target", "Debug", "--json"])
        .output()
        .unwrap();
    assert!(cmake_out.status.success());

    // Start isolated Windows Named Pipe daemon (rooted at repo root so examples/ is inside workspace)
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pipe = format!(r"\\.\pipe\rust-mcu-studio-test-{}", std::process::id());
    let mut daemon = Command::new(exe)
        .args(["--pipe", &pipe, "daemon"])
        .current_dir(&repo_root)
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(250));

    // Open live session via CLI
    let open = Command::new(exe)
        .args([
            "--pipe", &pipe, "live", "open",
            "--elf", elf_path.to_str().unwrap(),
            "--probe", "sim-e2e",
            "--whitelist", wl_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(open.status.success(), "live open failed: {}", String::from_utf8_lossy(&open.stderr));

    // Spawn MCP stdio server & verify strict JSON-RPC protocol + grant workflow
    let mut mcp = Command::new(exe)
        .args(["--pipe", &pipe, "mcp", "--stdio"])
        .current_dir(&repo_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut mcp_in = mcp.stdin.take().unwrap();
    let mut mcp_out = BufReader::new(mcp.stdout.take().unwrap());

    let mut rpc = |req: Value| -> Value {
        writeln!(mcp_in, "{req}").unwrap();
        mcp_in.flush().unwrap();
        let mut line = String::new();
        mcp_out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect("MCP stdout MUST be strictly valid JSON-RPC")
    };

    let init = rpc(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");

    let list = rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let tool_names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(tool_names.contains(&"tune_propose"));
    assert!(!tool_names.contains(&"auth_approve"), "Agent must NOT have approve tool");

    // Unapproved apply MUST fail
    let unapproved = rpc(json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"tune.apply","arguments":{"request_id":"mcp-1","variable":"kp_shadow","new_value":0.25,"grant_id":"grant-missing"}}
    }));
    assert_eq!(unapproved["result"]["isError"], true);

    // Propose -> local CLI approve -> apply once -> replay MUST fail
    let prop = rpc(json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"tune.propose","arguments":{"request_id":"mcp-2","variable":"kp_shadow","new_value":0.25,"operating_mode":"bench"}}
    }));
    assert_eq!(prop["result"]["isError"], false);
    let gid = prop["result"]["structuredContent"]["grant_id"].as_str().unwrap().to_string();

    let approve = Command::new(exe)
        .args(["--pipe", &pipe, "auth", "approve", &gid])
        .output()
        .unwrap();
    assert!(approve.status.success());

    let applied = rpc(json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"tune.apply","arguments":{"request_id":"mcp-2","variable":"kp_shadow","new_value":0.25,"operating_mode":"bench","grant_id":gid}}
    }));
    assert_eq!(applied["result"]["isError"], false);
    assert_eq!(applied["result"]["structuredContent"]["status"], "applied");

    // Replay same grant with a new request_id MUST be rejected (GRANT_ALREADY_USED)
    let replay = rpc(json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"tune.apply","arguments":{"request_id":"mcp-3","variable":"kp_shadow","new_value":0.20,"operating_mode":"bench","grant_id":gid}}
    }));
    assert_eq!(replay["result"]["isError"], true);
    assert_eq!(replay["result"]["structuredContent"]["code"], "GRANT_ALREADY_USED");

    // CLI watch -> CSV, tune (0.25 -> 0.30), and replay
    let csv_path = dir.path().join("e2e_watch.csv");
    let watch = Command::new(exe)
        .args([
            "--pipe", &pipe, "watch",
            "tick", "kp_shadow", "kp_used", "output",
            "--hz", "20", "--count", "5",
            "--csv", csv_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(watch.status.success(), "watch failed: {}", String::from_utf8_lossy(&watch.stderr));

    let tune_cli = Command::new(exe)
        .args([
            "--pipe", &pipe, "tune", "kp_shadow",
            "--expect", "0.25", "--value", "0.30",
            "--operating-mode", "bench",
        ])
        .output()
        .unwrap();
    assert!(tune_cli.status.success(), "cli tune failed: {}", String::from_utf8_lossy(&tune_cli.stderr));

    let replay_cli = Command::new(exe)
        .args(["replay", csv_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(replay_cli.status.success(), "replay failed: {}", String::from_utf8_lossy(&replay_cli.stderr));
    let replay_json: Value = serde_json::from_slice(&replay_cli.stdout).unwrap();
    assert_eq!(replay_json["total_batches"], 5);
    assert_eq!(replay_json["valid_batches"], 5);

    // MCP read-only tools: project.inspect, session.status, watch.summary
    let proj_mcp = rpc(json!({
        "jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"project.inspect","arguments":{"path":keil_path.to_str().unwrap(),"target":"Debug"}}
    }));
    assert_eq!(proj_mcp["result"]["isError"], false);

    let status_mcp = rpc(json!({
        "jsonrpc":"2.0","id":8,"method":"tools/call",
        "params":{"name":"session.status","arguments":{}}
    }));
    assert_eq!(status_mcp["result"]["isError"], false);

    let sum_mcp = rpc(json!({
        "jsonrpc":"2.0","id":9,"method":"tools/call",
        "params":{"name":"watch.summary","arguments":{}}
    }));
    assert_eq!(sum_mcp["result"]["isError"], false);
    assert!(sum_mcp["result"]["structuredContent"]["total_batches"].as_u64().unwrap() >= 5);

    // P1: MCP watch.stats analytics tool
    let stats_mcp = rpc(json!({
        "jsonrpc":"2.0","id":10,"method":"tools/call",
        "params":{"name":"watch.stats","arguments":{"from_seq":1,"to_seq":100}}
    }));
    assert_eq!(stats_mcp["result"]["isError"], false);
    assert!(stats_mcp["result"]["structuredContent"]["variables"]["kp_shadow"]["mean"].is_number());

    // P1: MCP project.inspect rejects outside path
    let outside_mcp = rpc(json!({
        "jsonrpc":"2.0","id":11,"method":"tools/call",
        "params":{"name":"project.inspect","arguments":{"path":"C:\\Windows\\System32\\drivers\\etc\\hosts"}}
    }));
    assert_eq!(outside_mcp["result"]["isError"], true);
    assert_eq!(outside_mcp["result"]["structuredContent"]["code"], "UNAUTHORIZED");

    // P1: MCP build.run without grant MUST fail (client trusted=true ignored)
    let build_unauth = rpc(json!({
        "jsonrpc":"2.0","id":12,"method":"tools/call",
        "params":{"name":"build.run","arguments":{"project":keil_path.to_str().unwrap(),"profile":"Debug","trusted":true}}
    }));
    assert_eq!(build_unauth["result"]["isError"], true);
    assert_eq!(build_unauth["result"]["structuredContent"]["code"], "UNAUTHORIZED");

    drop(mcp_in);
    let _ = mcp.wait();
    let _ = daemon.kill();
    let _ = daemon.wait();
}

#[tokio::test]
async fn matrix_08_p0_grant_binding_flash_revocation_and_register_grant() {
    fn strip_embedded_id(mut bytes: Vec<u8>) -> Vec<u8> {
        for needle in [b".live_id".as_slice(), b"MCU_BUILD_ID".as_slice()] {
            let mut i = 0;
            while i + needle.len() <= bytes.len() {
                if &bytes[i..i + needle.len()] == needle {
                    bytes[i] = b'X';
                    i += needle.len();
                } else {
                    i += 1;
                }
            }
        }
        bytes
    }

    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path();
    let elf_a = strip_embedded_id(build_demo_elf(DemoCompiler::Gcc, [0x11; 16], false));
    let elf_b = strip_embedded_id(build_demo_elf(DemoCompiler::Gcc, [0x22; 16], false));
    let elf_a_path = ws.join("a.elf");
    let elf_b_path = ws.join("b.elf");
    std::fs::write(&elf_a_path, &elf_a).unwrap();
    std::fs::write(&elf_b_path, &elf_b).unwrap();

    // P0 #1: Tune grant tampered value/mode rejected with 0 bus writes
    let elf_id = build_demo_elf(DemoCompiler::Gcc, [0x44; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-P0", [0x44; 16], false);
    let svc = StudioService::with_workspace_root(None, ws.to_path_buf());
    svc.open_live_session_from_bytes(Box::new(sim), &elf_id, "id.elf".into(), "STM32H723VGTx", default_whitelist(), None)
        .await
        .unwrap();

    let grant = svc
        .propose_tune(
            &TuneRequest {
                request_id: "p0-prop".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            60_000,
        )
        .await
        .unwrap();
    svc.approve_grant(&grant.grant_id, "local_user").await.unwrap();

    // Tampered new_value -> rejected, 0 bus writes
    let err_val = svc
        .execute_tune(
            TuneRequest {
                request_id: "p0-tamper-val".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.28,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: Some(grant.grant_id.clone()),
                operating_mode: Some("bench".into()),
            },
            true,
        )
        .await
        .unwrap_err();
    assert_eq!(err_val.code, ErrorCode::Unauthorized);
    assert_eq!(ctrl.raw_write_count(), 0);

    // P1: Missing expected value on local write -> rejected, 0 bus writes
    let err_no_exp = svc
        .execute_tune(
            TuneRequest {
                request_id: "p1-no-exp".into(),
                session_id: None,
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "local_cli".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(err_no_exp.code, ErrorCode::InvalidInput);
    assert_eq!(ctrl.raw_write_count(), 0);

    // P0 #3: Register write grant binding (fake grant rejected, tampered mask rejected, valid grant works once)
    let svd_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/svd/stm32h723_subset.svd");
    let svd_local = ws.join("subset.svd");
    std::fs::copy(&svd_src, &svd_local).unwrap();
    let fake_reg = svc.svd_write(None, &svd_local, "DEMO_UART", "CTRL", 0x03, 0x01, Some("fake-grant"), true).await;
    assert_eq!(fake_reg.unwrap_err().code, ErrorCode::Unauthorized);
    assert_eq!(ctrl.raw_write_count(), 0);

    let rg = svc.propose_register_write(None, &svd_local, "DEMO_UART", "CTRL", 0x03, 0x01, "mcp_agent", 60_000).await.unwrap();
    svc.approve_grant(&rg.grant_id, "local_user").await.unwrap();
    let tamper_reg = svc.svd_write(None, &svd_local, "DEMO_UART", "CTRL", 0x03, 0x02, Some(&rg.grant_id), true).await;
    assert_eq!(tamper_reg.unwrap_err().code, ErrorCode::Unauthorized);
    assert_eq!(ctrl.raw_write_count(), 0);
    svc.svd_write(None, &svd_local, "DEMO_UART", "CTRL", 0x03, 0x01, Some(&rg.grant_id), true).await.unwrap();
    assert_eq!(ctrl.raw_write_count(), 1);
    let replay_reg = svc.svd_write(None, &svd_local, "DEMO_UART", "CTRL", 0x03, 0x01, Some(&rg.grant_id), true).await;
    assert_eq!(replay_reg.unwrap_err().code, ErrorCode::GrantAlreadyUsed);

    // P0 #2: Flash A (verified) -> Flash B (unverified) MUST revoke old A binding and exit Flashing state
    let (sim_fa, _) = SimProbeBackend::new("SIM-FLASH", [0x00; 16], false);
    svc.apply_flash(Box::new(sim_fa), &elf_a_path, "STM32H723VGTx", true).await.unwrap();
    let (sim_la, _) = SimProbeBackend::new("SIM-FLASH", [0x00; 16], false);
    let snap_a = svc.open_live_session_from_bytes(Box::new(sim_la), &elf_a, "a.elf".into(), "STM32H723VGTx", default_whitelist(), Some("sess-flash".into())).await.unwrap();
    assert_eq!(snap_a.state, mcu_engine::SessionState::LiveTuneAuthorized);

    // Unverified flash B MUST revoke binding & move session out of Flashing
    let (sim_fb, _) = SimProbeBackend::new("SIM-FLASH", [0x00; 16], false);
    let res_b = svc.apply_flash(Box::new(sim_fb), &elf_b_path, "STM32H723VGTx", false).await.unwrap();
    assert!(!res_b.verified);
    let st_after = svc.session_status(Some("sess-flash")).await.unwrap();
    assert_ne!(st_after.state, mcu_engine::SessionState::Flashing);
    assert_ne!(st_after.state, mcu_engine::SessionState::LiveTuneAuthorized);

    // Reopening old A after unverified flash B MUST NOT receive tune authorization
    let (sim_la2, _) = SimProbeBackend::new("SIM-FLASH", [0x00; 16], false);
    let snap_a2 = svc.open_live_session_from_bytes(Box::new(sim_la2), &elf_a, "a.elf".into(), "STM32H723VGTx", default_whitelist(), Some("sess-a2".into())).await.unwrap();
    assert_eq!(snap_a2.state, mcu_engine::SessionState::LiveReadOnly);
}

#[tokio::test]
async fn p0_same_name_session_reconnect_revokes_grants_and_bumps_generation() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x44; 16], true);
    let (sim1, ctrl1) = SimProbeBackend::new("SIM-P0", [0x44; 16], false);
    let svc = StudioService::new(None);
    let s1 = svc
        .open_live_session_from_bytes(
            Box::new(sim1),
            &elf,
            "p0.elf".into(),
            "STM32H723VGTx",
            default_whitelist(),
            Some("main".into()),
        )
        .await
        .unwrap();
    assert_eq!(s1.generation, 1);

    let grant = svc
        .propose_tune(
            &TuneRequest {
                request_id: "p0-prop".into(),
                session_id: Some("main".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            60_000,
        )
        .await
        .unwrap();
    svc.approve_grant(&grant.grant_id, "local_user").await.unwrap();

    // Close and reconnect with the EXACT same session_id="main"
    svc.close_session(Some("main")).await.unwrap();
    let (sim2, ctrl2) = SimProbeBackend::new("SIM-P0", [0x44; 16], false);
    let s2 = svc
        .open_live_session_from_bytes(
            Box::new(sim2),
            &elf,
            "p0.elf".into(),
            "STM32H723VGTx",
            default_whitelist(),
            Some("main".into()),
        )
        .await
        .unwrap();
    assert!(s2.generation > s1.generation, "reconnecting same session_id must advance generation");

    let err = svc
        .execute_tune(
            TuneRequest {
                request_id: "p0-apply".into(),
                session_id: Some("main".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: None,
                new_value: 0.25,
                mode: TuneMode::DirectRam,
                operator: "mcp_agent".into(),
                grant_id: Some(grant.grant_id),
                operating_mode: Some("bench".into()),
            },
            true,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unauthorized);
    assert_eq!(ctrl1.raw_write_count(), 0);
    assert_eq!(ctrl2.raw_write_count(), 0);
}

#[tokio::test]
async fn p1_mcp_build_grant_rejects_config_drift() {
    let svc = StudioService::new(None);
    let g = svc
        .propose_build("p.uvprojx", "Debug", "build", "UV4.exe", "workdir", "sha-orig", "mcp_agent", 60_000)
        .await
        .unwrap();
    svc.approve_grant(&g.grant_id, "local_user").await.unwrap();

    // Tampered scripts_sha256 must be rejected without consuming grant
    let e_scripts = svc
        .consume_build_grant(&g.grant_id, "p.uvprojx", "Debug", "build", "UV4.exe", "workdir", "sha-tampered")
        .await
        .unwrap_err();
    assert_eq!(e_scripts.code, ErrorCode::Unauthorized);

    // Tampered tool_path must be rejected
    let e_tool = svc
        .consume_build_grant(&g.grant_id, "p.uvprojx", "Debug", "build", "evil.exe", "workdir", "sha-orig")
        .await
        .unwrap_err();
    assert_eq!(e_tool.code, ErrorCode::Unauthorized);

    // Exact match succeeds once
    let (tool, wd) = svc
        .consume_build_grant(&g.grant_id, "p.uvprojx", "Debug", "build", "UV4.exe", "workdir", "sha-orig")
        .await
        .unwrap();
    assert_eq!(tool, "UV4.exe");
    assert_eq!(wd, "workdir");
}

#[tokio::test]
async fn halted_debug_lifecycle_and_live_zero_halt_separation() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x55; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-DBG", [0x55; 16], false);
    let svc = StudioService::new(None);
    let snap = svc
        .open_live_session_from_bytes(
            Box::new(sim),
            &elf,
            "dbg.elf".into(),
            "STM32H723VGTx",
            default_whitelist(),
            Some("dbg".into()),
        )
        .await
        .unwrap();
    // Live Watch path MUST stay zero-halt
    assert_eq!(snap.halt_call_count, 0);
    assert_eq!(ctrl.halt_call_count(), 0);

    // Explicitly switch to Halted Debug operations
    let bp_snap = svc.debug_set_breakpoint(Some("dbg"), 0x0800_0208).await.unwrap();
    assert_eq!(bp_snap.breakpoints, vec![0x0800_0208]);

    let halted = svc.debug_halt(Some("dbg")).await.unwrap();
    assert!(halted.halted);
    assert_eq!(halted.pc, Some(0x0800_0200));
    assert!(halted.registers.is_some());
    assert!(!halted.call_stack.is_empty());
    assert_eq!(halted.halt_call_count, 1);

    let stepped = svc.debug_step(Some("dbg")).await.unwrap();
    assert_eq!(stepped.pc, Some(0x0800_0204));

    // Continue hits breakpoint at 0x0800_0208
    let resumed = svc.debug_continue(Some("dbg")).await.unwrap();
    assert!(resumed.halted);
    assert_eq!(resumed.pc, Some(0x0800_0208));

    let cleared = svc.debug_clear_breakpoint(Some("dbg"), 0x0800_0208).await.unwrap();
    assert!(cleared.breakpoints.is_empty());

    let running = svc.debug_continue(Some("dbg")).await.unwrap();
    assert!(!running.halted);
}

#[tokio::test]
async fn traditional_halted_debug_full_loop() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x66; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-FULL-DBG", [0x66; 16], false);
    let svc = StudioService::new(None);
    let snap = svc
        .open_live_session_from_bytes(
            Box::new(sim),
            &elf,
            "full_dbg.elf".into(),
            "STM32H723VGTx",
            default_whitelist(),
            Some("full_dbg".into()),
        )
        .await
        .unwrap();

    // Live Watch invariant: zero halt calls before explicit halt
    assert_eq!(snap.halt_call_count, 0);
    assert_eq!(ctrl.halt_call_count(), 0);

    // Source-level breakpoint (control.c:22 -> 0x0800_0208)
    let bp = svc
        .debug_set_source_breakpoint(Some("full_dbg"), "control.c", 22)
        .await
        .unwrap();
    assert_eq!(bp.breakpoints, vec![0x0800_0208]);
    assert_eq!(bp.breakpoint_details.len(), 1);
    assert_eq!(bp.breakpoint_details[0].line, Some(22));
    assert_eq!(bp.breakpoint_details[0].file.as_deref(), Some("control.c"));

    // Halt at 0x0800_0200 (control_step, control.c:20)
    let h = svc.debug_halt(Some("full_dbg")).await.unwrap();
    assert!(h.halted);
    assert_eq!(h.pc, Some(0x0800_0200));
    assert_eq!(h.call_stack.len(), 3, "expected control_step -> main -> Reset_Handler");
    assert_eq!(h.call_stack[0].symbol.as_deref(), Some("control_step"));
    assert_eq!(h.call_stack[0].file.as_deref(), Some("control.c"));
    assert_eq!(h.call_stack[0].line, Some(20));
    assert_eq!(
        h.call_stack[0].locals.iter().find(|l| l.name == "iter_cnt").unwrap().value,
        "42"
    );
    assert_eq!(
        h.call_stack[0].locals.iter().find(|l| l.name == "err_val").unwrap().value,
        "12.5000"
    );
    assert_eq!(h.call_stack[1].symbol.as_deref(), Some("main"));
    assert_eq!(h.call_stack[2].symbol.as_deref(), Some("Reset_Handler"));

    // Step Over from 0x0800_0200 -> 0x0800_0204 (BL helper_clamp)
    let s1 = svc.debug_step_over(Some("full_dbg")).await.unwrap();
    assert_eq!(s1.pc, Some(0x0800_0204));
    assert_eq!(s1.call_stack[0].line, Some(21));

    // Step In into BL helper_clamp -> lands inside helper_clamp with 4-frame call stack
    let si = svc.debug_step_in(Some("full_dbg"), true).await.unwrap();
    assert_eq!(si.pc, Some(0x0800_0240));
    assert_eq!(si.call_stack[0].symbol.as_deref(), Some("helper_clamp"));
    assert_eq!(si.call_stack[0].line, Some(10));

    // Step inside helper_clamp body (past prologue so CFI frame is active)
    let si2 = svc.debug_step_in(Some("full_dbg"), true).await.unwrap();
    assert_eq!(si2.call_stack[0].symbol.as_deref(), Some("helper_clamp"));
    assert_eq!(si2.call_stack.len(), 4);

    // Step Out back to control_step @ 0x0800_0208 (control.c:22)
    let so = svc.debug_step_out(Some("full_dbg")).await.unwrap();
    assert!(so.halted);
    assert_eq!(so.pc, Some(0x0800_0208));
    assert_eq!(so.call_stack[0].symbol.as_deref(), Some("control_step"));
    assert_eq!(so.call_stack[0].line, Some(22));
    // User BP at 0x0800_0208 MUST remain intact after Step Out
    assert_eq!(so.breakpoints, vec![0x0800_0208]);

    // Disassembly window check
    let dis = svc
        .debug_disassemble(Some("full_dbg"), Some(0x0800_0200), 16)
        .await
        .unwrap();
    assert_eq!(dis.instructions[0].mnemonic, "nop.w");
    assert_eq!(dis.instructions[1].mnemonic, "bl");
    assert!(dis.instructions[1].is_call);
    assert!(dis.instructions[1].operands.contains("helper_clamp"));

    // Memory window check (.live and stack)
    let mem_live = svc
        .debug_read_memory(Some("full_dbg"), 0x3000_0000, 64)
        .await
        .unwrap();
    assert_eq!(mem_live.bytes.len(), 64);
    assert_eq!(mem_live.region_name.as_deref(), Some(".live"));

    let mem_stk = svc
        .debug_read_memory(Some("full_dbg"), 0x2001_FFF0, 32)
        .await
        .unwrap();
    assert_eq!(mem_stk.bytes.len(), 32);
    let iter_cnt = u32::from_le_bytes(mem_stk.bytes[4..8].try_into().unwrap());
    assert_eq!(iter_cnt, 42);

    // Test Step Over directly over BL helper_clamp on a fresh session (no user BP at 0x0800_0208)
    let (sim2, _ctrl2) = SimProbeBackend::new("SIM-STEP-OVER", [0x66; 16], false);
    svc.open_live_session_from_bytes(
        Box::new(sim2),
        &elf,
        "full_dbg2.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("step_over_sess".into()),
    )
    .await
    .unwrap();
    let _ = svc.debug_halt(Some("step_over_sess")).await.unwrap();
    let _ = svc.debug_step(Some("step_over_sess")).await.unwrap(); // -> 0x0800_0204 (BL helper_clamp)
    let after_over = svc.debug_step_over(Some("step_over_sess")).await.unwrap();
    assert!(after_over.halted);
    assert_eq!(after_over.pc, Some(0x0800_0208));
    assert_eq!(after_over.call_stack[0].symbol.as_deref(), Some("control_step"));
    // Temporary BP MUST be cleaned up
    assert!(after_over.breakpoints.is_empty());

    // Reset & Halt lands at Reset_Handler (0x0800_0100)
    let rst_h = svc.debug_reset(Some("step_over_sess"), true).await.unwrap();
    assert!(rst_h.halted);
    assert_eq!(rst_h.pc, Some(0x0800_0100));
    assert_eq!(rst_h.call_stack[0].symbol.as_deref(), Some("Reset_Handler"));

    // Reset & Run resumes execution
    let rst_r = svc.debug_reset(Some("step_over_sess"), false).await.unwrap();
    assert!(!rst_r.halted);

    // Keil-style Watch inline write: writable RAM var succeeds, const & Flash blocked
    let wr = svc
        .debug_write_variable(Some("step_over_sess"), "scatter_a", 1234.0)
        .await
        .unwrap();
    assert_eq!(wr["readback_value"], 1234.0);

    let err_const = svc
        .debug_write_variable(Some("step_over_sess"), "const_gain", 1.0)
        .await
        .unwrap_err();
    assert_eq!(err_const.code, ErrorCode::Unauthorized);

    let err_flash = svc
        .debug_write_variable(Some("step_over_sess"), "flash_param", 1.0)
        .await
        .unwrap_err();
    assert_eq!(err_flash.code, ErrorCode::Unauthorized);
}

#[tokio::test]
async fn mcp_flash_propose_apply_grant_binding_and_trace_read() {
    let dir = tempfile::tempdir().unwrap();
    let elf_bytes = build_demo_elf(DemoCompiler::Gcc, [0x77; 16], true);
    let elf_path = dir.path().join("fw.elf");
    std::fs::write(&elf_path, &elf_bytes).unwrap();
    let flm_path = dir.path().join("STM32H7x_test.FLM");
    std::fs::write(
        &flm_path,
        mcu_probe::build_test_flm_bytes("STM32H7x_test", 0x0800_0000, 0x0010_0000, 0x0002_0000),
    )
    .unwrap();
    let dbgconf_path = dir.path().join("STM32H723.dbgconf");
    std::fs::write(
        &dbgconf_path,
        "DbgMCU_CR = 0x00000007;\nDbgMCU_APB3_Fz1 = 0x00000040;\n",
    )
    .unwrap();

    let svc = StudioService::with_workspace_root(None, dir.path().to_path_buf());
    let opts = mcu_engine::FlashOptions {
        verify: true,
        reset_and_run: true,
        erase_mode: mcu_engine::FlashEraseMode::EraseSectors,
        flm_path: Some(flm_path.to_string_lossy().into_owned()),
        dbgconf_path: Some(dbgconf_path.to_string_lossy().into_owned()),
        dbgconf_stop_on_error: true,
        ..Default::default()
    };

    // Propose flash grant bound to ELF/FLM/dbgconf digests
    let (sim_p, _) = SimProbeBackend::new("SIM-MCP-FL", [0x00; 16], false);
    let (grant, plan) = svc
        .propose_flash(Box::new(sim_p), &elf_path, "STM32H723VGTx", &opts, "mcp_agent", 60_000)
        .await
        .unwrap();
    assert_eq!(plan.flm_algorithm.as_deref(), Some("STM32H7x_test"));

    // Unapproved grant must be rejected
    let err_unapproved = svc
        .consume_flash_grant(&grant.grant_id, "SIM-MCP-FL", &elf_path, "STM32H723VGTx", &opts)
        .await
        .unwrap_err();
    assert_eq!(err_unapproved.code, ErrorCode::Unauthorized);

    // Approve locally
    svc.approve_grant(&grant.grant_id, "local_user").await.unwrap();

    // Tampered chip or tampered FLM must fail
    let err_chip = svc
        .consume_flash_grant(&grant.grant_id, "SIM-MCP-FL", &elf_path, "STM32F407VGTx", &opts)
        .await
        .unwrap_err();
    assert_eq!(err_chip.code, ErrorCode::Unauthorized);

    // Tampered ELF on disk must fail
    let mut tampered = elf_bytes.clone();
    tampered.push(0x90);
    std::fs::write(&elf_path, &tampered).unwrap();
    let err_sha = svc
        .consume_flash_grant(&grant.grant_id, "SIM-MCP-FL", &elf_path, "STM32H723VGTx", &opts)
        .await
        .unwrap_err();
    assert_eq!(err_sha.code, ErrorCode::Unauthorized);

    // Restore original ELF -> exact match succeeds once
    std::fs::write(&elf_path, &elf_bytes).unwrap();
    let sha = svc
        .consume_flash_grant(&grant.grant_id, "SIM-MCP-FL", &elf_path, "STM32H723VGTx", &opts)
        .await
        .unwrap();
    assert_eq!(sha, plan.elf_sha256);

    // Replay same grant MUST fail
    let err_replay = svc
        .consume_flash_grant(&grant.grant_id, "SIM-MCP-FL", &elf_path, "STM32H723VGTx", &opts)
        .await
        .unwrap_err();
    assert_eq!(err_replay.code, ErrorCode::GrantAlreadyUsed);

    // Apply flash with FLM + dbgconf
    let (sim_a, _) = SimProbeBackend::new("SIM-MCP-FL", [0x00; 16], false);
    let res = svc
        .apply_flash_with_options(Box::new(sim_a), &elf_path, "STM32H723VGTx", &opts)
        .await
        .unwrap();
    assert!(res.verified);
    assert_eq!(res.flm_algorithm.as_deref(), Some("STM32H7x_test"));
    assert_eq!(res.dbgconf_report.unwrap().applied_writes, 2);

    // Trace lifecycle & ITM decoding
    let (sim_t, _) = SimProbeBackend::new("SIM-TRACE", [0x77; 16], false);
    svc.open_live_session_from_bytes(
        Box::new(sim_t),
        &elf_bytes,
        "fw.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("tr".into()),
    )
    .await
    .unwrap();
    let t_cfg = mcu_engine::TraceConfig {
        core_clock_hz: 480_000_000,
        swo_baud_hz: 2_000_000,
        mode: "uart".into(),
        itm_enable_mask: 0xFFFF_FFFF,
        pc_sampling_enable: true,
        timestamps_enable: true,
        ..Default::default()
    };
    let st = svc.trace_start(Some("tr"), t_cfg).await.unwrap();
    assert!(st.active);
    let poll = svc.trace_poll(Some("tr"), 0, None, 200).await.unwrap();
    assert!(poll.itm_text.contains("tick="));
    assert!(poll.events.iter().any(|e| e.kind == "dwt_pc"));
    let st2 = svc.trace_stop(Some("tr")).await.unwrap();
    assert!(!st2.active);
}

#[tokio::test]
async fn cpu_reset_revokes_old_grants_and_tune_auth() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x42; 16], true);
    let (sim, _ctrl) = SimProbeBackend::new("SIM-RST-AUTH", [0x42; 16], false);
    let svc = StudioService::new(None);
    let open = svc
        .open_live_session_from_bytes(
            Box::new(sim),
            &elf,
            "rst_auth.elf".into(),
            "STM32H723VGTx",
            default_whitelist(),
            Some("rst_sess".into()),
        )
        .await
        .unwrap();
    assert_eq!(open.state, SessionState::LiveTuneAuthorized);
    let gen0 = open.generation;

    // Create & approve a tune grant before reset
    let grant = svc
        .propose_tune(
            &TuneRequest {
                request_id: "req-rst-1".into(),
                session_id: Some("rst_sess".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: Some(0.20),
                new_value: 0.22,
                mode: TuneMode::DirectRam,
                operator: "agent".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            60_000,
        )
        .await
        .unwrap();
    svc.approve_grant(&grant.grant_id, "local_user").await.unwrap();

    // Reset & Run must bump generation, downgrade tune auth, and revoke approved grant
    let snap = svc.debug_reset(Some("rst_sess"), false).await.unwrap();
    assert!(!snap.halted);
    let st_after = svc.session_status(Some("rst_sess")).await.unwrap();
    assert_eq!(st_after.generation, gen0 + 1);
    assert_eq!(st_after.state, SessionState::LiveReadOnly);
    let grants = svc.list_grants().await;
    assert_eq!(
        grants.iter().find(|g| g.grant_id == grant.grant_id).unwrap().status,
        mcu_engine::GrantStatus::Revoked
    );

    // Direct tune after reset MUST be rejected
    let err = svc
        .execute_tune(
            TuneRequest {
                request_id: "req-rst-after".into(),
                session_id: Some("rst_sess".into()),
                variable: "kp_shadow".into(),
                expect_raw_bits: None,
                expect_value: Some(0.20),
                new_value: 0.22,
                mode: TuneMode::DirectRam,
                operator: "local_user".into(),
                grant_id: None,
                operating_mode: Some("bench".into()),
            },
            false,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unauthorized);

    // Reset & Halt must also bump generation again
    let gen1 = st_after.generation;
    let snap2 = svc.debug_reset(Some("rst_sess"), true).await.unwrap();
    assert!(snap2.halted);
    let st_after2 = svc.session_status(Some("rst_sess")).await.unwrap();
    assert_eq!(st_after2.generation, gen1 + 1);
    assert_eq!(st_after2.state, SessionState::HaltedDebug);
}

#[tokio::test]
async fn probe_read_failure_not_misclassified_as_running() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x51; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-PROBE-ERR", [0x51; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(
        Box::new(sim),
        &elf,
        "probe_err.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("err_sess".into()),
    )
    .await
    .unwrap();

    for fault in [SimFault::Disconnect, SimFault::Timeout] {
        ctrl.set_fault(fault);
        let expected = if fault == SimFault::Disconnect {
            ErrorCode::ProbeDisconnected
        } else {
            ErrorCode::StaleSample
        };
        assert_eq!(svc.debug_state(Some("err_sess")).await.unwrap_err().code, expected);
        assert_eq!(svc.debug_continue(Some("err_sess")).await.unwrap_err().code, expected);
        assert_eq!(svc.debug_step_over(Some("err_sess")).await.unwrap_err().code, expected);
        assert_eq!(svc.debug_step_out(Some("err_sess")).await.unwrap_err().code, expected);
        assert_eq!(svc.debug_set_breakpoint(Some("err_sess"), 0x0800_0200).await.unwrap_err().code, expected);
        assert_eq!(svc.debug_disassemble(Some("err_sess"), Some(0x0800_0200), 4).await.unwrap_err().code, expected);
    }
    ctrl.clear_fault();
    assert!(!svc.debug_state(Some("err_sess")).await.unwrap().halted);
}

#[tokio::test]
async fn stepping_off_active_user_breakpoint_preserves_bp() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x68; 16], true);
    let (sim, _ctrl) = SimProbeBackend::new("SIM-STEP-BP", [0x68; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(
        Box::new(sim),
        &elf,
        "step_bp.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("step_bp_sess".into()),
    )
    .await
    .unwrap();

    // Set user breakpoints at 0x0800_0200 (nop.w, line 20) and 0x0800_0204 (BL helper_clamp, line 21)
    let _ = svc.debug_set_breakpoint(Some("step_bp_sess"), 0x0800_0200).await.unwrap();
    let _ = svc.debug_set_breakpoint(Some("step_bp_sess"), 0x0800_0204).await.unwrap();

    // Halt at 0x0800_0200 (user breakpoint)
    let h = svc.debug_halt(Some("step_bp_sess")).await.unwrap();
    assert!(h.halted);
    assert_eq!(h.pc, Some(0x0800_0200));

    // Step Over from user BP at 0x0800_0200 -> lands at 0x0800_0204 and preserves both BPs
    let s1 = svc.debug_step_over(Some("step_bp_sess")).await.unwrap();
    assert!(s1.halted);
    assert_eq!(s1.pc, Some(0x0800_0204));
    assert!(s1.breakpoints.contains(&0x0800_0200));
    assert!(s1.breakpoints.contains(&0x0800_0204));

    // Step Into from user BP at 0x0800_0204 -> enters helper_clamp (0x0800_0240) and preserves both BPs
    let s2 = svc.debug_step_in(Some("step_bp_sess"), true).await.unwrap();
    assert!(s2.halted);
    assert_eq!(s2.pc, Some(0x0800_0240));
    assert_eq!(s2.call_stack[0].symbol.as_deref(), Some("helper_clamp"));
    assert!(s2.breakpoints.contains(&0x0800_0200));
    assert!(s2.breakpoints.contains(&0x0800_0204));

    // Set BP at current PC (0x0800_0240) and Step Instruction off it; BP must remain
    let _ = svc.debug_set_breakpoint(Some("step_bp_sess"), 0x0800_0240).await.unwrap();
    let s3 = svc.debug_step(Some("step_bp_sess")).await.unwrap();
    assert!(s3.halted);
    assert_ne!(s3.pc, Some(0x0800_0240));
    assert!(s3.breakpoints.contains(&0x0800_0200));
    assert!(s3.breakpoints.contains(&0x0800_0204));
    assert!(s3.breakpoints.contains(&0x0800_0240));
}

#[tokio::test]
async fn run_to_line_halts_at_cursor_and_cleans_temp_bp() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x69; 16], true);
    let (sim, _ctrl) = SimProbeBackend::new("SIM-RTC", [0x69; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(
        Box::new(sim),
        &elf,
        "rtc.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("rtc_sess".into()),
    )
    .await
    .unwrap();

    let h = svc.debug_halt(Some("rtc_sess")).await.unwrap();
    assert_eq!(h.pc, Some(0x0800_0200));

    // Run to control.c:22 (0x0800_0208) -> halts there and temporary BP is removed.
    let landed = svc
        .debug_run_to_line(Some("rtc_sess"), "control.c", 22)
        .await
        .unwrap();
    assert!(landed.halted);
    assert_eq!(landed.pc, Some(0x0800_0208));
    assert_eq!(landed.call_stack[0].line, Some(22));
    assert!(landed.breakpoints.is_empty(), "temporary run-to-cursor BP must be cleared");
}

#[tokio::test]
async fn debug_reset_post_state_read_failure_not_misclassified_as_running() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x70; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-RST-ERR", [0x70; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(
        Box::new(sim),
        &elf,
        "rst_err.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("rst_err_sess".into()),
    )
    .await
    .unwrap();

    for (fault, expected_code) in [
        (SimFault::Disconnect, ErrorCode::ProbeDisconnected),
        (SimFault::Timeout, ErrorCode::StaleSample),
    ] {
        ctrl.set_fault(fault);
        let err = svc.debug_reset(Some("rst_err_sess"), false).await.unwrap_err();
        assert_eq!(err.code, expected_code);
        assert!(
            err.message.contains("post-reset core state read failed"),
            "unexpected error message: {}",
            err.message
        );
    }

    ctrl.clear_fault();
    let ok = svc.debug_reset(Some("rst_err_sess"), false).await.unwrap();
    assert!(!ok.halted);
    assert!(ok.warnings.is_empty());
}

#[tokio::test]
async fn debug_reset_surfaces_hw_breakpoint_restore_failure_warning() {
    let elf = build_demo_elf(DemoCompiler::Gcc, [0x71; 16], true);
    let (sim, ctrl) = SimProbeBackend::new("SIM-BP-RST", [0x71; 16], false);
    let svc = StudioService::new(None);
    svc.open_live_session_from_bytes(
        Box::new(sim),
        &elf,
        "bp_rst.elf".into(),
        "STM32H723VGTx",
        default_whitelist(),
        Some("bp_rst_sess".into()),
    )
    .await
    .unwrap();

    let bp_addr = 0x0800_0204u64;
    let set_snap = svc.debug_set_breakpoint(Some("bp_rst_sess"), bp_addr).await.unwrap();
    assert!(set_snap.warnings.is_empty());
    assert!(set_snap.breakpoint_details.iter().any(|b| b.address == bp_addr && b.enabled));

    ctrl.set_fault(SimFault::HwBreakpointFailed);

    let rst_halt = svc.debug_reset(Some("bp_rst_sess"), true).await.unwrap();
    assert!(rst_halt.halted);
    assert!(!rst_halt.warnings.is_empty(), "expected warning on failed BP restore after reset+halt");
    assert!(
        rst_halt.warnings.iter().any(|w| w.contains(&format!("0x{bp_addr:08x}"))),
        "expected breakpoint address in warnings: {:?}",
        rst_halt.warnings
    );
    assert!(
        rst_halt.breakpoint_details.iter().any(|b| b.address == bp_addr && !b.enabled),
        "expected failed breakpoint to be marked enabled=false"
    );

    let rst_run = svc.debug_reset(Some("bp_rst_sess"), false).await.unwrap();
    assert!(!rst_run.halted);
    assert!(!rst_run.warnings.is_empty(), "expected warning on failed BP restore after reset+run");
    assert!(
        rst_run.breakpoint_details.iter().any(|b| b.address == bp_addr && !b.enabled),
        "expected failed breakpoint to remain enabled=false"
    );

    ctrl.clear_fault();
    let recovered = svc.debug_reset(Some("bp_rst_sess"), true).await.unwrap();
    assert!(recovered.warnings.is_empty(), "unexpected warnings after fault cleared: {:?}", recovered.warnings);
    assert!(
        recovered.breakpoint_details.iter().any(|b| b.address == bp_addr && b.enabled),
        "expected breakpoint to be marked enabled=true after recovery"
    );
}

#[tokio::test]
async fn stage2_mcp_scope_capture_measure_overshoot_and_tune_gate() {
    struct KillOnDrop(Option<std::process::Child>);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    let exe = env!("CARGO_BIN_EXE_mcu");
    let ws_dir = tempfile::tempdir().unwrap();
    let pipe = format!(r"\\.\pipe\rust-mcu-studio-scope-test-{}", std::process::id());

    let daemon = Command::new(exe)
        .args(["--pipe", &pipe, "daemon"])
        .current_dir(ws_dir.path())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let _daemon_guard = KillOnDrop(Some(daemon));
    tokio::time::sleep(Duration::from_millis(250)).await;

    // Configure channels + fingerprint + live UDP link via local-only daemon IPC
    let channels = vec![
        mcu_telemetry::TelemetryChannel {
            id: "target_rpm".into(),
            name: "target_rpm".into(),
            qualified_name: "motor.target_rpm".into(),
            source_file: None,
            address: Some(0x2000_0000),
            scalar_type: Some(mcu_engine::ScalarType::F32),
            axon_type_id: Some(mcu_telemetry::AxonTypeId::F32),
            type_name: Some("f32".into()),
            unit: "rpm".into(),
            color: "#4f9cff".into(),
            enabled: true,
            status: mcu_telemetry::ChannelBindStatus::Bound,
            note: None,
        },
        mcu_telemetry::TelemetryChannel {
            id: "actual_rpm".into(),
            name: "actual_rpm".into(),
            qualified_name: "motor.actual_rpm".into(),
            source_file: None,
            address: Some(0x2000_0004),
            scalar_type: Some(mcu_engine::ScalarType::F32),
            axon_type_id: Some(mcu_telemetry::AxonTypeId::F32),
            type_name: Some("f32".into()),
            unit: "rpm".into(),
            color: "#4ec9b0".into(),
            enabled: true,
            status: mcu_telemetry::ChannelBindStatus::Bound,
            note: None,
        },
    ];
    let r_fp = mcu_daemon::send_request(
        &pipe,
        &mcu_daemon::IpcRequest::ScopeSetFingerprint {
            fingerprint: Some(0x14BA_1032),
        },
    )
    .await
    .unwrap();
    assert!(r_fp.ok);

    let r_ch = mcu_daemon::send_request(
        &pipe,
        &mcu_daemon::IpcRequest::ScopeSetChannels { channels },
    )
    .await
    .unwrap();
    assert!(r_ch.ok);

    let r_conn = mcu_daemon::send_request(
        &pipe,
        &mcu_daemon::IpcRequest::ScopeConnect {
            source: "udp".into(),
            port: None,
            baud: 921_600,
            mode: "passive".into(),
            channel_count: 2,
            demo_hz: 100,
            udp_bind: Some("127.0.0.1:0".into()),
            udp_remote: None,
        },
    )
    .await
    .unwrap();
    assert!(r_conn.ok, "scope connect failed: {:?}", r_conn.error);
    let host_addr: std::net::SocketAddr = r_conn.data.unwrap()["udp_bind"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Spawn MCP stdio server rooted at ws_dir
    let mut mcp = Command::new(exe)
        .args(["--pipe", &pipe, "mcp", "--stdio"])
        .current_dir(ws_dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut mcp_in = mcp.stdin.take().unwrap();
    let mut mcp_out = BufReader::new(mcp.stdout.take().unwrap());
    let _mcp_guard = KillOnDrop(Some(mcp));

    let mut rpc = |req: Value| -> Value {
        writeln!(mcp_in, "{req}").unwrap();
        mcp_in.flush().unwrap();
        let mut line = String::new();
        mcp_out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect("valid JSON-RPC response")
    };

    let list = rpc(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"scope_status"));
    assert!(names.contains(&"scope_capture"));
    assert!(names.contains(&"scope_measure"));
    assert!(!names.contains(&"auth_approve"));
    assert!(!names.contains(&"scope_connect"));
    assert!(!names.contains(&"scope_set_channels"));

    let st = rpc(json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"scope.status","arguments":{}}
    }));
    assert_eq!(st["result"]["isError"], false);
    assert_eq!(st["result"]["structuredContent"]["status"]["connected"], true);
    assert_eq!(
        st["result"]["structuredContent"]["status"]["axon_fingerprint"],
        0x14BA_1032u64
    );

    // Stream virtual UDP motor step response on an OS thread so synchronous mcp_out.read_line cannot starve it.
    let fw_sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let streamer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        for i in 0..45u64 {
            let target = if i < 6 { 0.0f32 } else { 1000.0f32 };
            let actual = match i {
                0..=5 => 0.0,
                6 => 180.0,
                7 => 520.0,
                8 => 860.0,
                9 => 1040.0,
                10 => 1120.0,
                11 => 1080.0,
                12 => 1030.0,
                13 => 1010.0,
                _ => 1000.0,
            };
            let pkt = mcu_telemetry::encode_justfloat_frame(&[target, actual]);
            let _ = fw_sock.send_to(&pkt, host_addr);
            std::thread::sleep(Duration::from_millis(8));
        }
    });

    let cap = rpc(json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"scope.capture","arguments":{"duration_ms":650,"sample_preview_limit":10}}
    }));
    assert_eq!(cap["result"]["isError"], false, "cap err: {}", cap);
    let rec_id = cap["result"]["structuredContent"]["record_id"]
        .as_str()
        .unwrap()
        .to_string();
    let csv_path = cap["result"]["structuredContent"]["path"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = streamer.join();

    // Parity with Desktop load_telemetry_csv
    let desktop_replay = mcu_telemetry::load_telemetry_csv(Path::new(&csv_path)).unwrap();
    let desktop_actual_max = desktop_replay.stats[1].max;
    assert!((desktop_actual_max - 1120.0).abs() < 1e-3);

    // MCP scope.measure step overshoot
    let meas = rpc(json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"scope.measure","arguments":{"record_id":rec_id,"reference_channel":"target_rpm"}}
    }));
    assert_eq!(meas["result"]["isError"], false, "meas err: {}", meas);
    let sc = &meas["result"]["structuredContent"];
    let actual_ch = sc["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "actual_rpm")
        .unwrap();
    assert_eq!(actual_ch["unit"], "rpm");
    assert!((actual_ch["max"].as_f64().unwrap() - desktop_actual_max).abs() < 1e-3);
    assert_eq!(actual_ch["step_response"]["status"], "valid");
    let overshoot = actual_ch["step_response"]["overshoot_pct"].as_f64().unwrap();
    assert!((overshoot - 12.0).abs() < 1e-3, "expected 12.0% overshoot, got {overshoot}");

    // Missing reference reports limitation
    let no_ref = rpc(json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"scope.measure","arguments":{"record_id":rec_id}}
    }));
    assert_eq!(no_ref["result"]["isError"], false);
    assert!(no_ref["result"]["structuredContent"]["limitations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|l| l["code"] == "missing_step_reference"));

    // Traversal rejections (#0014 + scope.measure record_id/csv_path)
    let bad_rid = rpc(json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"scope.measure","arguments":{"record_id":"../escape"}}
    }));
    assert_eq!(bad_rid["result"]["isError"], true);
    assert_eq!(bad_rid["result"]["structuredContent"]["code"], "UNAUTHORIZED");

    let bad_csv = rpc(json!({
        "jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"scope.measure","arguments":{"csv_path":"C:\\Windows\\win.ini"}}
    }));
    assert_eq!(bad_csv["result"]["isError"], true);
    assert_eq!(bad_csv["result"]["structuredContent"]["code"], "UNAUTHORIZED");

    let bad_bid = rpc(json!({
        "jsonrpc":"2.0","id":8,"method":"tools/call",
        "params":{"name":"build.diagnostics","arguments":{"workspace":ws_dir.path().to_str().unwrap(),"build_id":"../escape"}}
    }));
    assert_eq!(bad_bid["result"]["isError"], true);
    assert_eq!(bad_bid["result"]["structuredContent"]["code"], "UNAUTHORIZED");

    // Unapproved tune.apply MUST still be rejected
    let unauth_tune = rpc(json!({
        "jsonrpc":"2.0","id":9,"method":"tools/call",
        "params":{"name":"tune.apply","arguments":{"request_id":"s2-tune","variable":"kp","new_value":0.5,"grant_id":"bad"}}
    }));
    assert_eq!(unauth_tune["result"]["isError"], true);

    drop(mcp_in);
    drop(_mcp_guard);
    let _ = mcu_daemon::send_request(&pipe, &mcu_daemon::IpcRequest::ScopeDisconnect).await;
    drop(_daemon_guard);
}

#[tokio::test]
async fn stage2_mcp_swd_memory_read_and_watch_poll() {
    struct KillOnDrop(Option<std::process::Child>);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    let exe = env!("CARGO_BIN_EXE_mcu");
    let ws_dir = tempfile::tempdir().unwrap();
    let elf_path = ws_dir.path().join("demo.elf");
    std::fs::write(&elf_path, build_demo_elf(DemoCompiler::Gcc, [0x55; 16], true)).unwrap();
    let pipe = format!(r"\\.\pipe\rust-mcu-studio-swd-mcp-test-{}", std::process::id());

    let daemon = Command::new(exe)
        .args(["--pipe", &pipe, "daemon"])
        .current_dir(ws_dir.path())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let _daemon_guard = KillOnDrop(Some(daemon));
    tokio::time::sleep(Duration::from_millis(250)).await;

    let open = Command::new(exe)
        .args([
            "--pipe", &pipe, "live", "open",
            "--elf", elf_path.to_str().unwrap(),
            "--probe", "sim-swd-mcp",
        ])
        .output()
        .unwrap();
    assert!(open.status.success(), "live open failed: {}", String::from_utf8_lossy(&open.stderr));

    let mut mcp = Command::new(exe)
        .args(["--pipe", &pipe, "mcp", "--stdio"])
        .current_dir(ws_dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut mcp_in = mcp.stdin.take().unwrap();
    let mut mcp_out = BufReader::new(mcp.stdout.take().unwrap());
    let _mcp_guard = KillOnDrop(Some(mcp));

    let mut rpc = |req: Value| -> Value {
        writeln!(mcp_in, "{req}").unwrap();
        mcp_in.flush().unwrap();
        let mut line = String::new();
        mcp_out.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect("valid JSON-RPC response")
    };

    let list = rpc(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"memory_read"));
    assert!(names.contains(&"watch_poll"));

    // Single-shot watch.poll
    let wp_one = rpc(json!({
        "jsonrpc":"2.0","id":2,"method":"tools/call",
        "params":{"name":"watch.poll","arguments":{"vars":["tick","kp_shadow"]}}
    }));
    assert_eq!(wp_one["result"]["isError"], false, "watch.poll err: {}", wp_one);
    let entries = wp_one["result"]["structuredContent"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let tick_addr = entries[0]["address_hex"].as_str().unwrap().to_string();

    // Safe RAM memory.read
    let mr_ram = rpc(json!({
        "jsonrpc":"2.0","id":3,"method":"tools/call",
        "params":{"name":"memory.read","arguments":{"address":tick_addr,"length":4,"decode_as":"u32"}}
    }));
    assert_eq!(mr_ram["result"]["isError"], false, "memory.read RAM err: {}", mr_ram);
    assert_eq!(mr_ram["result"]["structuredContent"]["decoded"].as_array().unwrap().len(), 1);

    // Safe Flash memory.read
    let mr_flash = rpc(json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"memory.read","arguments":{"address":"0x08000000","length":8,"decode_as":"u32"}}
    }));
    assert_eq!(mr_flash["result"]["isError"], false, "memory.read Flash err: {}", mr_flash);

    // Forbidden Peripheral MMIO & System PPB
    let mr_mmio = rpc(json!({
        "jsonrpc":"2.0","id":5,"method":"tools/call",
        "params":{"name":"memory.read","arguments":{"address":"0x40004804","length":4}}
    }));
    assert_eq!(mr_mmio["result"]["isError"], true);
    assert_eq!(mr_mmio["result"]["structuredContent"]["code"], "FORBIDDEN_MEMORY_REGION");

    let mr_ppb = rpc(json!({
        "jsonrpc":"2.0","id":6,"method":"tools/call",
        "params":{"name":"memory.read","arguments":{"address":"0xE000E010","length":4}}
    }));
    assert_eq!(mr_ppb["result"]["isError"], true);
    assert_eq!(mr_ppb["result"]["structuredContent"]["code"], "FORBIDDEN_MEMORY_REGION");

    // Multi-sample burst watch.poll with CSV compatible with scope.measure
    let wp_burst = rpc(json!({
        "jsonrpc":"2.0","id":7,"method":"tools/call",
        "params":{"name":"watch.poll","arguments":{"vars":["tick","kp_shadow"],"count":5,"hz":50,"save_csv":true}}
    }));
    assert_eq!(wp_burst["result"]["isError"], false, "burst err: {}", wp_burst);
    let bsc = &wp_burst["result"]["structuredContent"];
    assert_eq!(bsc["samples_collected"], 5);
    let rec_id = bsc["record_id"].as_str().unwrap().to_string();

    let meas = rpc(json!({
        "jsonrpc":"2.0","id":8,"method":"tools/call",
        "params":{"name":"scope.measure","arguments":{"record_id":rec_id}}
    }));
    assert_eq!(meas["result"]["isError"], false, "scope.measure on SWD CSV err: {}", meas);
    assert_eq!(meas["result"]["structuredContent"]["source"], "swd_watch");

    drop(mcp_in);
    drop(_mcp_guard);
    let _ = mcu_daemon::send_request(&pipe, &mcu_daemon::IpcRequest::LiveClose { session_id: None }).await;
    drop(_daemon_guard);
}
