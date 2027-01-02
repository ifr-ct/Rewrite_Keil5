use mcu_cli::{mcp, ui};

use clap::{Parser, Subcommand};
use mcu_daemon::{default_pipe_name, run_pipe_server_with_telemetry, send_request, IpcRequest};
use mcu_engine::{SampleBatch, TuneMode};
use mcu_live::{replay_csv, CsvRecorder, StudioService};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

#[derive(Parser)]
#[command(name = "mcu", version, about = "Rust MCU Studio CLI, Daemon & MCP Server")]
struct Cli {
    /// Override local Windows named pipe name
    #[arg(long, global = true)]
    pipe: Option<String>,

    #[command(subcommand)]
    cmd: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Check host environment, toolchains, and attached USB debug probes (read-only)
    Doctor,
    /// Project inspection and Keil-to-CMake migration
    Project {
        #[command(subcommand)]
        sub: ProjectCmd,
    },
    /// Build a Keil or CMake project target (requires --trust)
    Build {
        #[arg(long)]
        project: PathBuf,
        #[arg(long, default_value = "Debug")]
        profile: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        tool: Option<PathBuf>,
        #[arg(long, default_value = "build")]
        mode: String,
        #[arg(long)]
        trust: bool,
        #[arg(long)]
        json: bool,
    },
    /// Flash firmware artifact (plan-only by default unless --yes)
    Flash {
        #[arg(long)]
        artifact: String,
        #[arg(long)]
        probe: String,
        #[arg(long, default_value = "STM32H723VGTx")]
        chip: String,
        #[arg(long, default_value_t = true)]
        verify: bool,
        #[arg(long)]
        preverify: bool,
        #[arg(long)]
        speed_khz: Option<u32>,
        #[arg(long)]
        flm: Option<PathBuf>,
        #[arg(long)]
        dbgconf: Option<PathBuf>,
        #[arg(long)]
        dbgconf_stop_on_error: bool,
        #[arg(long, default_value = "erase_sectors")]
        erase_mode: String,
        #[arg(long)]
        no_reset: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Manage live non-intrusive debug sessions
    Live {
        #[command(subcommand)]
        sub: LiveCmd,
    },
    /// Watch live variables and optionally record CSV
    Watch {
        #[arg(required = true)]
        vars: Vec<String>,
        #[arg(long, default_value_t = 20.0)]
        hz: f64,
        #[arg(long)]
        csv: Option<PathBuf>,
        #[arg(long, default_value_t = 10)]
        count: usize,
        #[arg(long)]
        session: Option<String>,
    },
    /// Replay a recorded CSV file and print summary statistics
    Replay { csv: PathBuf },
    /// Tune a whitelisted parameter on the active live session
    Tune {
        var: String,
        #[arg(long)]
        expect: Option<f64>,
        #[arg(long)]
        expect_bits: Option<String>,
        #[arg(long)]
        value: f64,
        #[arg(long)]
        request_id: Option<String>,
        #[arg(long, default_value = "direct")]
        mode: String,
        #[arg(long)]
        operating_mode: Option<String>,
        #[arg(long)]
        session: Option<String>,
    },
    /// List DWARF/ELF variables parsed from an ELF or AXF file
    Symbols {
        elf: PathBuf,
        #[arg(long, default_value = "")]
        filter: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Manage local one-time authorization grants
    Auth {
        #[command(subcommand)]
        sub: AuthCmd,
    },
    /// Inspect or safely access SVD peripheral registers
    Register {
        #[command(subcommand)]
        sub: RegisterCmd,
    },
    /// Run the local single-user Windows Named Pipe daemon
    Daemon,
    /// Run the MCP 2025-11-25 stdio server
    Mcp {
        #[arg(long)]
        stdio: bool,
    },
    /// Launch the modernized local Keil IDE web interface
    Ui {
        #[arg(long, default_value_t = 7878)]
        port: u16,
        #[arg(long)]
        no_open: bool,
    },
}

#[derive(Subcommand)]
enum ProjectCmd {
    Inspect {
        path: PathBuf,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Migrate {
        uvprojx: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        target: Option<String>,
    },
}

#[derive(Subcommand)]
enum LiveCmd {
    Open {
        #[arg(long)]
        elf: PathBuf,
        #[arg(long)]
        probe: String,
        #[arg(long, default_value = "STM32H723VGTx")]
        chip: String,
        #[arg(long)]
        whitelist: Option<PathBuf>,
        #[arg(long)]
        session: Option<String>,
    },
    Status {
        #[arg(long)]
        session: Option<String>,
    },
    Close {
        #[arg(long)]
        session: Option<String>,
    },
}

#[derive(Subcommand)]
enum AuthCmd {
    List,
    Approve {
        grant_id: String,
        #[arg(long, default_value = "local_user")]
        approver: String,
    },
    Deny {
        grant_id: String,
        #[arg(long, default_value = "local_user")]
        approver: String,
    },
}

#[derive(Subcommand)]
enum RegisterCmd {
    Describe {
        #[arg(long)]
        svd: PathBuf,
        #[arg(long)]
        peripheral: String,
        #[arg(long)]
        register: String,
    },
    Read {
        #[arg(long)]
        svd: PathBuf,
        #[arg(long)]
        peripheral: String,
        #[arg(long)]
        register: String,
        #[arg(long)]
        session: Option<String>,
    },
}

fn check_tool(name: &str) -> String {
    if name == "cmake" {
        return mcu_project::find_cmake_executable(None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MISSING".into());
    }
    if name == "ninja" {
        return mcu_project::find_ninja_executable(None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MISSING".into());
    }
    if name == "UV4" {
        return mcu_project::find_uv4_executable(None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MISSING".into());
    }
    if name == "STM32CubeMX" {
        return mcu_project::find_cubemx_executable(None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MISSING".into());
    }
    if matches!(name, "csolution" | "cbuild" | "cbridge" | "cpackget") {
        return mcu_project::find_cmsis_tool(name, None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "MISSING".into());
    }
    let key = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&key) {
        let exe = dir.join(format!("{name}.exe"));
        if exe.exists() {
            return exe.to_string_lossy().into_owned();
        }
        let plain = dir.join(name);
        if plain.exists() {
            return plain.to_string_lossy().into_owned();
        }
    }
    "MISSING".into()
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let pipe = cli.pipe.unwrap_or_else(default_pipe_name);

    let exit = match cli.cmd {
        Commands::Doctor => {
            println!("Rust MCU Studio Doctor v{}", env!("CARGO_PKG_VERSION"));
            println!("Pipe (current-user DACL): {pipe}");
            for tool in [
                "rustc",
                "cargo",
                "cmake",
                "ninja",
                "arm-none-eabi-gcc",
                "openocd",
                "probe-rs",
                "UV4",
                "STM32CubeMX",
                "csolution",
                "cbuild",
                "cbridge",
            ] {
                println!("  tool {tool:<18}: {}", check_tool(tool));
            }
            let probes = mcu_probe::list_all_probes();
            println!("Hardware probes (read-only enumeration): {}", probes.len());
            for (i, p) in probes.iter().enumerate() {
                println!("  [{i}] {} — {:04x}:{:04x} ({}) [{}]", p.identifier, p.vendor_id, p.product_id, p.serial, p.probe_type);
            }
            0
        }
        Commands::Project { sub } => match sub {
            ProjectCmd::Inspect { path, target, json } => {
                let res = mcu_project::inspect_project(&path, target.as_deref());
                match res {
                    Ok(model) => {
                        if json {
                            println!("{}", serde_json::to_string_pretty(&model).unwrap());
                        } else {
                            println!("Project: {} ({:?})", model.project_path, model.kind);
                            for t in &model.targets {
                                println!("  Target: {} | device={:?} | files={} | defines={} | scripts={}",
                                    t.name, t.device, t.files.len(), t.defines.len(), t.scripts.len());
                            }
                            for n in &model.compatibility_notes {
                                println!("  note: {n}");
                            }
                        }
                        0
                    }
                    Err(e) => { eprintln!("{e}"); 1 }
                }
            }
            ProjectCmd::Migrate { uvprojx, out, target } => {
                match mcu_project::migrate_uvprojx_to_cmake(&uvprojx, target.as_deref(), &out) {
                    Ok(rep) => {
                        println!("{}", serde_json::to_string_pretty(&rep).unwrap());
                        if rep.succeeded { 0 } else { 2 }
                    }
                    Err(e) => { eprintln!("{e}"); 1 }
                }
            }
        },
        Commands::Build { project, profile, target, tool, mode, trust, json } => {
            let ws = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let is_keil = project.to_string_lossy().to_ascii_lowercase().ends_with(".uvprojx");
            let is_csolution = mcu_project::is_csolution_path(&project);
            let build_mode = mcu_project::BuildMode::parse(Some(&mode));
            let res = if is_keil {
                let effective_target = target.as_deref().or(Some(profile.as_str()));
                mcu_project::build_uvprojx_with_mode(&ws, &project, effective_target, tool.as_deref(), build_mode, trust)
            } else if is_csolution {
                let ctx = target.as_deref().or(Some(profile.as_str()));
                mcu_project::build_csolution(&ws, &project, ctx, tool.as_deref(), build_mode, trust)
            } else {
                let preset = target.as_deref().unwrap_or(&profile);
                mcu_project::build_cmake(&ws, &project, preset, tool.as_deref(), build_mode, trust)
            };
            match res {
                Ok(rec) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&rec).unwrap());
                    } else {
                        println!(
                            "Build {} | succeeded={} | exit={:?} ({}) | diagnostics={}",
                            rec.build_id, rec.succeeded, rec.exit_code, rec.exit_summary, rec.diagnostics.len()
                        );
                        if let Some(ref art) = rec.artifact {
                            println!("  artifact: {}", art.elf_path);
                        }
                        for d in &rec.diagnostics {
                            println!("  [{:?}] {}:{:?} {}", d.severity, d.file.as_deref().unwrap_or("?"), d.line, d.message);
                        }
                    }
                    if rec.succeeded { 0 } else { 1 }
                }
                Err(e) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&e).unwrap());
                    } else {
                        eprintln!("{}", serde_json::to_string_pretty(&e).unwrap());
                    }
                    if e.code == mcu_engine::ErrorCode::Unauthorized { 2 } else { 1 }
                }
            }
        }
        Commands::Flash {
            artifact,
            probe,
            chip,
            verify,
            preverify,
            speed_khz,
            flm,
            dbgconf,
            dbgconf_stop_on_error,
            erase_mode,
            no_reset,
            yes,
        } => {
            let elf_path = PathBuf::from(&artifact);
            if !elf_path.exists() {
                eprintln!("Artifact file not found: {artifact}");
                1
            } else {
                let em = match erase_mode.as_str() {
                    "erase_full_chip" | "full" => mcu_engine::FlashEraseMode::EraseFullChip,
                    "do_not_erase" | "none" => mcu_engine::FlashEraseMode::DoNotErase,
                    _ => mcu_engine::FlashEraseMode::EraseSectors,
                };
                let opts = mcu_engine::FlashOptions {
                    verify,
                    preverify,
                    reset_and_run: !no_reset,
                    erase_mode: em,
                    flm_path: flm.map(|p| p.to_string_lossy().into_owned()),
                    ram_start: None,
                    ram_size: None,
                    dbgconf_path: dbgconf.map(|p| p.to_string_lossy().into_owned()),
                    dbgconf_stop_on_error,
                    protocol: None,
                    speed_khz,
                };
                if !yes {
                    let req = IpcRequest::FlashPlan {
                        elf_path: artifact.clone(),
                        probe_serial: probe.clone(),
                        chip: chip.clone(),
                        options: opts.clone(),
                    };
                    if let Ok(resp) = send_request(&pipe, &req).await {
                        let code = print_ipc(Ok(resp));
                        if code == 0 {
                            println!("Plan only. Pass --yes to confirm flashing.");
                        }
                        code
                    } else {
                        let backend: Result<Box<dyn mcu_engine::ProbeBackend>, _> =
                            if probe.starts_with("sim") || probe.starts_with("SIM") {
                                let (sim, _ctrl) = mcu_probe::SimProbeBackend::new(probe, [0x00; 16], false);
                                Ok(Box::new(sim))
                            } else {
                                mcu_probe::new_hardware_backend(probe)
                            };
                        match backend {
                            Ok(b) => {
                                let svc = StudioService::new(None);
                                match svc.plan_flash_with_options(b, &elf_path, &chip, &opts).await {
                                    Ok(plan) => {
                                        println!("{}", serde_json::to_string_pretty(&plan).unwrap());
                                        println!("Plan only. Pass --yes to confirm flashing.");
                                        0
                                    }
                                    Err(e) => { eprintln!("{e}"); 1 }
                                }
                            }
                            Err(e) => { eprintln!("{e}"); 1 }
                        }
                    }
                } else {
                    let req = IpcRequest::FlashApply {
                        elf_path: artifact.clone(),
                        probe_serial: probe.clone(),
                        chip: chip.clone(),
                        options: opts.clone(),
                        operator: "local_cli".into(),
                        grant_id: None,
                        require_grant: false,
                        confirm: true,
                    };
                    if let Ok(resp) = send_request(&pipe, &req).await {
                        print_ipc(Ok(resp))
                    } else {
                        let backend: Result<Box<dyn mcu_engine::ProbeBackend>, _> =
                            if probe.starts_with("sim") || probe.starts_with("SIM") {
                                let (sim, _ctrl) = mcu_probe::SimProbeBackend::new(probe, [0x00; 16], false);
                                Ok(Box::new(sim))
                            } else {
                                mcu_probe::new_hardware_backend(probe)
                            };
                        match backend {
                            Ok(b) => {
                                let svc = StudioService::new(None);
                                match svc.apply_flash_with_options(b, &elf_path, &chip, &opts).await {
                                    Ok(res) => {
                                        println!("{}", serde_json::to_string_pretty(&res).unwrap());
                                        0
                                    }
                                    Err(e) => { eprintln!("{e}"); 1 }
                                }
                            }
                            Err(e) => { eprintln!("{e}"); 1 }
                        }
                    }
                }
            }
        }
        Commands::Live { sub } => match sub {
            LiveCmd::Open { elf, probe, chip, whitelist, session } => {
                let req = IpcRequest::LiveOpen {
                    elf_path: elf.to_string_lossy().into_owned(),
                    probe_serial: probe,
                    chip,
                    whitelist_path: whitelist.map(|w| w.to_string_lossy().into_owned()),
                    session_id: session,
                    halt_on_connect: false,
                    reset_on_connect: false,
                };
                print_ipc(send_request(&pipe, &req).await)
            }
            LiveCmd::Status { session } => print_ipc(send_request(&pipe, &IpcRequest::LiveStatus { session_id: session }).await),
            LiveCmd::Close { session } => print_ipc(send_request(&pipe, &IpcRequest::LiveClose { session_id: session }).await),
        },
        Commands::Watch { vars, hz, csv, count, session } => {
            let interval = Duration::from_secs_f64((1.0 / hz.max(0.1)).max(0.005));
            let mut recorder = match csv {
                Some(ref p) => match CsvRecorder::create(p, &vars) {
                    Ok(r) => Some(r),
                    Err(e) => { eprintln!("{e}"); std::process::exit(1); }
                },
                None => None,
            };
            let mut code = 0;
            for _ in 0..count {
                let t0 = Instant::now();
                let resp = send_request(&pipe, &IpcRequest::PollOnce {
                    session_id: session.clone(),
                    vars: vars.clone(),
                }).await;
                match resp {
                    Ok(r) if r.ok => {
                        if let Some(batch_val) = r.data.as_ref().and_then(|d| d.get("batch")) {
                            if let Ok(batch) = serde_json::from_value::<SampleBatch>(batch_val.clone()) {
                                println!("seq={} q={:?} tick={:?} vals={:?}",
                                    batch.seq, batch.quality, batch.board_tick,
                                    batch.entries.iter().map(|e| (&e.variable, e.value.map(|v| v.as_f64()))).collect::<Vec<_>>());
                                if let Some(ref mut rec) = recorder {
                                    let _ = rec.write_batch(&batch);
                                }
                            }
                        }
                    }
                    Ok(r) => { eprintln!("{}", r.error.map(|e| e.to_string()).unwrap_or_default()); code = 1; break; }
                    Err(e) => { eprintln!("{e}"); code = 1; break; }
                }
                let spent = t0.elapsed();
                if spent < interval {
                    tokio::time::sleep(interval - spent).await;
                }
            }
            if let Some(ref mut rec) = recorder {
                let _ = rec.flush();
            }
            code
        }
        Commands::Replay { csv } => match replay_csv(&csv) {
            Ok(sum) => { println!("{}", serde_json::to_string_pretty(&sum).unwrap()); 0 }
            Err(e) => { eprintln!("{e}"); 1 }
        },
        Commands::Tune { var, expect, expect_bits, value, request_id, mode, operating_mode, session } => {
            let bits = expect_bits.and_then(|s| {
                let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(&s);
                u32::from_str_radix(h, 16).ok()
            });
            let req = IpcRequest::TuneApply {
                request_id: request_id.unwrap_or_else(|| format!("cli-{}", mcu_engine::now_unix_ms())),
                session_id: session,
                variable: var,
                expect_raw_bits: bits,
                expect_value: expect,
                new_value: value,
                mode: if mode == "coop" { TuneMode::FirmwareCooperative } else { TuneMode::DirectRam },
                operator: "local_cli".into(),
                grant_id: None,
                require_grant: false,
                operating_mode,
            };
            print_ipc(send_request(&pipe, &req).await)
        }
        Commands::Symbols { elf, filter, limit } => {
            match mcu_symbols::SymbolIndex::from_file(&elf, "inspect", false) {
                Ok(idx) => {
                    let needle = filter.to_ascii_lowercase();
                    let mut matches: Vec<_> = idx
                        .variables
                        .iter()
                        .filter(|v| {
                            needle.is_empty()
                                || v.name.to_ascii_lowercase().contains(&needle)
                                || v.qualified_name.to_ascii_lowercase().contains(&needle)
                        })
                        .collect();
                    // Show addressed globals first, then sort by address/name
                    matches.sort_by_key(|v| (v.address.is_none(), v.address.unwrap_or(u64::MAX), &v.name));
                    let id_str = idx
                        .artifact
                        .identity
                        .as_ref()
                        .map(|i| format!("{}@0x{:08x} ({}B)", i.symbol, i.address, i.expected_bytes.len()))
                        .unwrap_or_else(|| "none".into());
                    println!(
                        "ELF: {} | compiler={:?} | debug={:?} | identity={} | matched={}/{}",
                        elf.display(),
                        idx.artifact.compiler,
                        idx.artifact.debug_info,
                        id_str,
                        matches.len(),
                        idx.variables.len()
                    );
                    for v in matches.into_iter().take(limit) {
                        let addr = v
                            .address
                            .map(|a| format!("0x{a:08x}"))
                            .unwrap_or_else(|| "none".into());
                        let ty = v
                            .scalar_type
                            .map(|t| format!("{t:?}"))
                            .unwrap_or_else(|| "?".into());
                        let reason = v.reason.as_deref().unwrap_or("");
                        println!(
                            "  {:<28} {:<10} {:<4} {:<14} {:?} {}",
                            v.name, addr, ty, format!("{:?}", v.region_kind), v.writability, reason
                        );
                    }
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Commands::Auth { sub } => match sub {
            AuthCmd::List => print_ipc(send_request(&pipe, &IpcRequest::AuthList).await),
            AuthCmd::Approve { grant_id, approver } => {
                print_ipc(send_request(&pipe, &IpcRequest::AuthApprove { grant_id, approver }).await)
            }
            AuthCmd::Deny { grant_id, approver } => {
                print_ipc(send_request(&pipe, &IpcRequest::AuthDeny { grant_id, approver }).await)
            }
        },
        Commands::Register { sub } => match sub {
            RegisterCmd::Describe { svd, peripheral, register } => {
                print_ipc(send_request(&pipe, &IpcRequest::RegisterDescribe {
                    svd_path: svd.to_string_lossy().into_owned(),
                    peripheral,
                    register,
                }).await)
            }
            RegisterCmd::Read { svd, peripheral, register, session } => {
                print_ipc(send_request(&pipe, &IpcRequest::RegisterRead {
                    session_id: session,
                    svd_path: svd.to_string_lossy().into_owned(),
                    peripheral,
                    register,
                    is_polling: false,
                }).await)
            }
        },
        Commands::Daemon => {
            let ws = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let telemetry = Arc::new(mcu_telemetry::TelemetryManager::with_dirs(
                ws.join(".mcu-studio/recordings"),
                ws.join(".mcu-studio/blackbox"),
            ));
            let service = Arc::new(StudioService::with_workspace_root(
                Some(ws.join(".mcu-studio/audit.jsonl")),
                ws,
            ));
            let shutdown = Arc::new(Notify::new());
            eprintln!("Rust MCU Studio daemon listening on {pipe}");
            #[cfg(windows)]
            {
                if let Err(e) = run_pipe_server_with_telemetry(&pipe, service, telemetry, shutdown).await {
                    eprintln!("Daemon error: {e}");
                    std::process::exit(1);
                }
            }
            0
        }
        Commands::Mcp { stdio } => {
            if !stdio {
                eprintln!("Only --stdio transport is supported in v0.1.");
                1
            } else if let Err(e) = mcp::run_mcp_stdio(&pipe).await {
                eprintln!("MCP server error: {e}");
                1
            } else {
                0
            }
        }
        Commands::Ui { port, no_open } => {
            if let Err(e) = ui::run_ui_server(pipe.clone(), port, !no_open).await {
                eprintln!("UI server error: {e}");
                1
            } else {
                0
            }
        }
    };

    std::process::exit(exit);
}

fn print_ipc(res: mcu_engine::McuResult<mcu_daemon::IpcResponse>) -> i32 {
    match res {
        Ok(r) if r.ok => {
            println!("{}", serde_json::to_string_pretty(&r.data.unwrap_or(serde_json::Value::Null)).unwrap());
            0
        }
        Ok(r) => {
            if let Some(err) = r.error {
                eprintln!("{}", serde_json::to_string_pretty(&err).unwrap());
            }
            1
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
