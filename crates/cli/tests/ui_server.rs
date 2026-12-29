use mcu_symbols::test_elf::{build_demo_elf, DemoCompiler};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn http_req_ext(
    port: u16,
    method: &str,
    path: &str,
    body: Option<&Value>,
    extra_headers: &[(&str, &str)],
) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let payload = body.map(|v| serde_json::to_string(v).unwrap()).unwrap_or_default();
    let mut extra = String::new();
    for (k, v) in extra_headers {
        extra.push_str(&format!("{k}: {v}\r\n"));
    }
    let req = if body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
    } else {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}Connection: close\r\n\r\n"
        )
    };
    stream.write_all(req.as_bytes()).unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).unwrap();
    let (head, body_part) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
    let status: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, body_part.to_string())
}

fn extract_studio_token(html: &str) -> String {
    let marker = r#"<meta name="mcu-studio-token" content=""#;
    let start = html.find(marker).expect("missing mcu-studio-token meta") + marker.len();
    let end = html[start..].find('"').unwrap();
    html[start..start + end].to_string()
}

#[test]
fn ui_server_serves_ide_and_runs_sim_live_tune_flow() {
    let exe = env!("CARGO_BIN_EXE_mcu");
    let port = free_port();
    let pipe = format!(r"\\.\pipe\rust-mcu-studio-ui-test-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let elf_path = dir.path().join("demo.elf");
    std::fs::write(&elf_path, build_demo_elf(DemoCompiler::Gcc, [0xCC; 16], true)).unwrap();

    let wl_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/whitelist.toml");
    let keil_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/keil_demo/MDK-ARM/demo.uvprojx");

    let mut child = Command::new(exe)
        .current_dir(dir.path())
        .args(["--pipe", &pipe, "ui", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let mut ready = false;
    for _ in 0..30 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(ready, "UI server failed to start on port {port}");

    // Static assets + extract per-session token
    let (st, html) = http_req_ext(port, "GET", "/", None, &[]);
    assert_eq!(st, 200);
    let token = extract_studio_token(&html);
    assert!(!token.is_empty());
    let auth_hdr = [("X-Studio-Token", token.as_str())];

    assert!(html.contains("Rust MCU Studio"));
    assert!(html.contains("color-scheme"));
    assert!(html.contains("debugSidebar"));
    assert!(html.contains("bottomDrawer"));
    assert!(html.contains("Watch 1"));
    assert!(html.contains("Watch 2"));
    assert!(html.contains("editorTabs"));
    assert!(!html.contains("btab-scope"));
    assert!(!html.contains("rtab-scope"));
    assert!(html.contains("targetOptionsDialog"));
    assert!(html.contains("liveImpactDialog"));
    assert!(html.contains("opt-tab-device"));
    assert!(html.contains("opt-tab-target"));
    assert!(html.contains("opt-tab-output"));
    assert!(html.contains("opt-tab-listing"));
    assert!(html.contains("opt-tab-user"));
    assert!(html.contains("opt-tab-ccpp"));
    assert!(html.contains("opt-tab-asm"));
    assert!(html.contains("opt-tab-linker"));
    assert!(html.contains("opt-tab-debug"));
    assert!(html.contains("opt-tab-utilities"));
    assert!(html.contains("paletteDialog"));
    assert!(html.contains("side-svd"));
    assert!(html.contains("memoryUsageBox"));
    assert!(html.contains("monacoContainer"));
    assert!(html.contains("/vendor/monaco/monaco.bundle.js"));
    assert!(html.contains("navBackBtn"));
    assert!(!html.contains("gotoDefBtn"));
    assert!(!html.contains("saveFileBtn"));
    assert!(html.contains(r#"data-cmd="edit.gotoDef""#));
    assert!(html.contains(r#"id="sidebarResize" role="separator""#));
    assert!(html.contains(r#"id="panelResize" role="separator""#));
    assert!(html.contains("findDialog"));
    assert!(html.contains("findDragHandle"));
    assert!(!html.contains("ftab-replace"), "duplicate Replace tab should be removed");
    assert!(!html.contains("ftab-find"), "duplicate Find tab should be removed");
    assert!(html.contains("btab-find"));
    assert!(html.contains("fifFindAllBtn"));
    assert!(html.contains("rebuildBtn"));
    assert!(html.contains("cleanBtn"));
    assert!(html.contains("cancelBuildBtn"));
    assert!(html.contains("rtab-callstack"));
    assert!(html.contains("Call Stack + Locals"));
    assert!(html.contains("keil-csl-table"));
    assert!(html.contains("cslContextMenu"));
    assert!(html.contains("dbgStepOverBtn"));
    assert!(html.contains("dbgResetBtn"));
    assert!(html.contains("dbgToolbarResetBtn"));
    let header = html.split_once("<header class=\"topbar\">").unwrap().1.split_once("</header>").unwrap().0;
    let controls = header.split_once("class=\"tool-row debug-tools\"").unwrap().1;
    for id in ["dbgContinueBtn", "dbgHaltBtn", "dbgStepOverBtn", "dbgStepInBtn", "dbgStepOutBtn", "dbgRunToCursorBtn", "dbgStepBtn", "dbgToolbarResetBtn", "dbgStopBtn"] {
        assert!(controls.contains(id), "{id} must be accessible outside the Call Stack tab");
    }
    for cls in [
        "codicon-debug-continue",
        "codicon-debug-pause",
        "codicon-debug-step-over",
        "codicon-debug-step-into",
        "codicon-debug-step-out",
        "codicon-debug-restart",
        "codicon-debug-stop",
    ] {
        assert!(controls.contains(cls), "missing debug codicon class {cls}");
    }
    assert!(!controls.contains("codicon-debug-step-back"), "step-back should not be rendered on Cortex-M");
    let css = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/app.css")).unwrap();
    assert!(css.contains(".dbg-ico"), "app.css must define .dbg-ico");
    for codepoint in [r#""\eb91""#, r#""\eacf""#, r#""\ead1""#, r#""\ead4""#, r#""\ead5""#, r#""\ead6""#, r#""\ead7""#, r#""\ead2""#, r#""\ebd0""#] {
        assert!(css.contains(codepoint), "app.css missing codicon codepoint {codepoint}");
    }
    assert!(html.contains("Live Watch 1"));
    assert!(html.contains("mbtn-git"));
    assert!(html.contains("debug.reset"));
    assert!(html.contains("dbgStepInBtn"));
    assert!(html.contains("dbgStepOutBtn"));
    assert!(html.contains("btab-disasm"));
    assert!(html.contains("btab-memory"));
    assert!(html.contains("disasmBody"));
    assert!(html.contains("memDumpBody"));
    assert!(html.contains("driverSetupDialog"));
    assert!(html.contains("openDriverSetupBtn"));
    assert!(html.contains("openFlashSetupBtn"));
    assert!(html.contains("tds-tab-debug"));
    assert!(html.contains("tds-tab-trace"));
    assert!(html.contains("tds-tab-flash"));
    assert!(html.contains("tds-tab-pack"));
    assert!(html.contains("tds_clock"));
    assert!(html.contains("tds_port"));
    assert!(html.contains("tds_detect_btn"));
    assert!(html.contains("ideMenubar"));
    for menu_id in ["mbtn-file", "mbtn-edit", "mbtn-view", "mbtn-project", "mbtn-flash", "mbtn-debug", "mbtn-peripherals", "mbtn-tools", "mbtn-window", "mbtn-help"] {
        assert!(html.contains(menu_id), "missing top menu {menu_id}");
    }
    assert!(!html.contains(">SVCS<"), "SVCS menu must be excluded");
    assert!(html.contains("btab-terminal"));
    assert!(html.contains("termPanesContainer"));
    assert!(html.contains("termListSidebar"));
    assert!(html.contains("termSplitBtn"));
    assert!(html.contains("termContextMenu"));
    assert_eq!(header.matches(r#"data-cmd="file.openProject""#).count(), 1);
    assert_eq!(header.matches(r#"data-cmd="file.save""#).count(), 1);
    assert!(!header.contains("debug.toggleBreakpoint"));
    assert!(html.contains(r#"data-cmd="debug.toggleBreakpoint""#));
    for id in ["projectPathInput", "presetSelect", "inspectBtn", "browseProjectBtn"] {
        assert!(!html.contains(id), "removed project control {id} reappeared");
    }
    assert!(html.contains("file.openProject"));
    assert!(html.contains("file.openFile"));
    assert!(html.contains("flashPlanBtn"));
    assert!(html.contains(r#"data-cmd="flash.erase""#));
    assert!(html.contains("flashEraseDialog"));
    assert!(html.contains(r#"id="lspStatus""#));
    assert!(html.contains("treeActionDialog"));
    assert!(html.contains("treeContextMenu"));
    assert!(html.contains("gitDiffDialog"));
    assert!(html.contains("gitChangesPane"));
    assert!(html.contains("gitTimelinePane"));
    assert!(html.contains("gitReposContainer"));
    assert!(html.contains("gitTimelineList"));
    assert!(html.contains("gitTimelineRepoSelect"));
    assert!(html.contains("packInstallDialog"));
    assert!(html.contains("migrateDialog"));
    assert!(html.contains(r#"data-cmd="project.migrateCmake""#));

    // CSRF / Origin / Token checks
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/file/save",
        Some(&json!({ "path": "x.c", "content": "y" })),
        &[],
    );
    assert_eq!(st, 403, "missing X-Studio-Token must be 403");

    let (st, _) = http_req_ext(
        port,
        "GET",
        "/api/doctor",
        None,
        &[("Origin", "https://evil.example")],
    );
    assert_eq!(st, 403, "cross-origin request must be 403");

    // Save API rejects outside paths with 403
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/file/save",
        Some(&json!({ "path": r"C:\Windows\System32\drivers\etc\hosts", "content": "nope" })),
        &auth_hdr,
    );
    assert_eq!(st, 403);

    // Options save rejects outside paths with 403
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/options/save",
        Some(&json!({ "path": r"C:\Windows\System32\demo.uvprojx", "options": {} })),
        &auth_hdr,
    );
    assert_eq!(st, 403);

    // Token enforcement on new write endpoints
    for ep in [
        "/api/project/tree/group/add",
        "/api/project/git/commit",
        "/api/packs/install",
        "/api/project/migrate",
    ] {
        let (st, _) = http_req_ext(port, "POST", ep, Some(&json!({})), &[]);
        assert_eq!(st, 403, "{ep} must require X-Studio-Token");
    }

    // Outside-root rejection on tree & migrate endpoints
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/group/add",
        Some(&json!({ "project_path": r"C:\Windows\System32\demo.uvprojx", "target": "Debug", "group_name": "Evil" })),
        &auth_hdr,
    );
    assert_eq!(st, 403);
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/migrate",
        Some(&json!({ "uvprojx_path": keil_path.to_str().unwrap(), "target": "Debug", "out_dir": r"C:\Windows\System32\evil_out" })),
        &auth_hdr,
    );
    assert_eq!(st, 403);

    let (st, css) = http_req_ext(port, "GET", "/app.css", None, &[]);
    assert_eq!(st, 200);
    assert!(css.contains("overscroll-behavior"));
    assert!(css.contains(".diag-banner[hidden]"));
    assert!(css.contains(".monaco-host"));
    assert!(css.contains(".monaco-bp-glyph"));

    let (st, js) = http_req_ext(port, "GET", "/app.js", None, &[]);
    assert_eq!(st, 200);
    assert!(js.contains("/api/live/poll"));
    assert!(js.contains("normalizePathKey"));
    assert!(js.contains("BrowserBack"));
    assert!(js.contains("/api/project/search"));
    assert!(js.contains("/api/project/build/cancel"));
    assert!(js.contains("tab.content !== savedContent"));
    assert!(js.contains("failedNames"));
    assert!(js.contains("syncTargetArtifactState"));
    assert!(js.contains(".find-panels-body"));
    assert!(js.contains("X-Studio-Token"));
    assert!(js.contains("CommandRegistry"));
    assert!(js.contains("mcuStudio"));
    assert!(js.contains("__mcuOnAddWatchChannel"));
    assert!(js.contains("setMonacoDebugContext"));
    assert!(js.contains("beginWatchInlineEdit"));
    assert!(js.contains("/api/debug/write_var"));

    // Doctor
    let (st, body) = http_req_ext(port, "GET", "/api/doctor", None, &[]);
    assert_eq!(st, 200);
    let doc: Value = serde_json::from_str(&body).unwrap();
    assert!(doc["tools"]["rustc"].is_string());
    assert!(doc["tools"]["clangd"].is_string());

    // LSP status & WebSocket security checks
    let (st, lbody) = http_req_ext(port, "GET", "/api/lang/lsp/status", None, &[]);
    assert_eq!(st, 200, "lsp status failed: {lbody}");
    let lval: Value = serde_json::from_str(&lbody).unwrap();
    assert_eq!(lval["ok"], true);
    let eng = lval["data"]["engine"].as_str().unwrap_or("");
    assert!(eng == "clangd" || eng == "cpp_index", "unexpected lsp engine: {eng}");
    let clangd_available = lval["data"]["available"].as_bool().unwrap_or(false);

    let (st, _) = http_req_ext(
        port,
        "GET",
        "/api/lang/lsp/ws?token=bad&project_path=x.uvprojx",
        None,
        &[("Upgrade", "websocket"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")],
    );
    assert_eq!(st, 403, "lsp ws must reject invalid token");

    let (st, _) = http_req_ext(
        port,
        "GET",
        &format!("/api/lang/lsp/ws?token={token}&project_path=C%3A%5CWindows%5CSystem32%5Cbad.uvprojx"),
        None,
        &[("Upgrade", "websocket"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")],
    );
    assert_eq!(st, 403, "lsp ws must reject outside-root project_path");

    // Project inspect
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/inspect",
        Some(&json!({ "path": keil_path.to_str().unwrap(), "target": "Debug" })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    let proj: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(proj["ok"], true);
    assert_eq!(proj["data"]["targets"][0]["name"], "Debug");

    if !clangd_available {
        let proj_enc = keil_path.to_str().unwrap().replace('\\', "%5C");
        let (st, _) = http_req_ext(
            port,
            "GET",
            &format!("/api/lang/lsp/ws?token={token}&project_path={proj_enc}"),
            None,
            &[("Upgrade", "websocket"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")],
        );
        assert_eq!(st, 503, "lsp ws must return 503 when clangd is absent");
    }

    // Path traversal MUST be rejected with 403
    let (st, _) = http_req_ext(port, "GET", "/api/project/file?path=C%3A%5CWindows%5CSystem32%5Cdrivers%5Cetc%5Chosts", None, &[]);
    assert_eq!(st, 403);

    // Allowed file read returns clean path without \\?\ prefix + mtime_ms
    let (st, body) = http_req_ext(
        port,
        "GET",
        &format!("/api/project/file?path={}", keil_path.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 200);
    let fval: Value = serde_json::from_str(&body).unwrap();
    let fpath = fval["data"]["path"].as_str().unwrap();
    assert!(!fpath.starts_with(r"\\?\"), "expected clean path without \\\\?\\ prefix, got {fpath}");
    assert!(fval["data"]["mtime_ms"].is_u64());

    // Options get/save round-trip on a temp copy of demo.uvprojx
    let demo_copy = dir.path().join("demo_copy.uvprojx");
    std::fs::copy(&keil_path, &demo_copy).unwrap();
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/inspect",
        Some(&json!({ "path": demo_copy.to_str().unwrap(), "target": "Debug" })),
        &auth_hdr,
    );
    assert_eq!(st, 200);

    // Missing file INSIDE allowed project root MUST return 404 (not 403!)
    let missing_inside = dir.path().join("does_not_exist.c");
    let (st, body) = http_req_ext(
        port,
        "GET",
        &format!("/api/project/file?path={}", missing_inside.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 404, "missing file inside root must be 404, got {st}: {body}");
    let mval: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(mval["error"]["code"], "NOT_FOUND");

    // External modification conflict detection (409 Conflict)
    let edit_file = dir.path().join("edit_me.c");
    std::fs::write(&edit_file, "int v = 1;\n").unwrap();
    let (st, body) = http_req_ext(
        port,
        "GET",
        &format!("/api/project/file?path={}", edit_file.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 200);
    let mtime = serde_json::from_str::<Value>(&body).unwrap()["data"]["mtime_ms"].as_u64().unwrap();
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/file/save",
        Some(&json!({ "path": edit_file.to_str().unwrap(), "content": "int v = 2;\n", "expected_mtime_ms": mtime.saturating_sub(5000) })),
        &auth_hdr,
    );
    assert_eq!(st, 409, "stale mtime save must return 409 Conflict");

    // compile_commands.json generation
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/lang/compile_commands",
        Some(&json!({ "project_path": demo_copy.to_str().unwrap(), "target": "Debug" })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "compile_commands failed: {body}");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/options/get",
        Some(&json!({ "path": demo_copy.to_str().unwrap(), "target": "Debug" })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "options get failed: {body}");
    let mut opts_val: Value = serde_json::from_str::<Value>(&body).unwrap()["data"].clone();
    assert_eq!(opts_val["device"]["device"], "STM32H723VGTx");
    opts_val["output"]["output_name"] = json!("demo_modified");
    opts_val["output"]["create_hex"] = json!(true);
    opts_val["c_cpp"]["optim"] = json!(3);
    opts_val["c_cpp"]["defines"] = json!("USE_HAL_DRIVER,TEST_FLAG=1");
    opts_val["linker"]["scatter_file"] = json!(r".\new.sct");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/options/save",
        Some(&json!({ "path": demo_copy.to_str().unwrap(), "options": opts_val })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "options save failed: {body}");
    let saved_raw = std::fs::read_to_string(&demo_copy).unwrap();
    assert!(saved_raw.contains("<GroupName>Application</GroupName>"));
    assert!(saved_raw.contains("STM32H7xx_DFP"));
    let saved_val: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(saved_val["data"]["options"]["output"]["output_name"], "demo_modified");
    assert_eq!(saved_val["data"]["options"]["output"]["create_hex"], true);
    assert_eq!(saved_val["data"]["options"]["c_cpp"]["optim"], 3);
    assert_eq!(saved_val["data"]["options"]["linker"]["scatter_file"], r".\new.sct");

    // Project Tree write-back round-trip on demo_copy.uvprojx
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/group/add",
        Some(&json!({ "project_path": demo_copy.to_str().unwrap(), "target": "Debug", "group_name": "Drivers" })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "group add failed: {body}");
    let drv_file = dir.path().join("drv_http.c");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/file/add",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "group_name": "Drivers",
            "file_path": drv_file.to_str().unwrap(),
            "create_on_disk": true
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "file add failed: {body}");
    assert!(drv_file.exists());
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/file/rename",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "group_name": "Drivers",
            "old_file_path": drv_file.to_str().unwrap(),
            "new_name": "drv_http_v2.c",
            "rename_on_disk": true
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "file rename failed: {body}");
    let drv_v2 = dir.path().join("drv_http_v2.c");
    assert!(drv_v2.exists() && !drv_file.exists());
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/file/toggle_exclude",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "group_name": "Drivers",
            "file_path": drv_v2.to_str().unwrap(),
            "excluded": true
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "toggle exclude failed: {body}");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/file/move",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "from_group": "Drivers",
            "to_group": "Application",
            "file_path": drv_v2.to_str().unwrap()
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "file move failed: {body}");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/group/rename",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "old_name": "Drivers",
            "new_name": "HAL"
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "group rename failed: {body}");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/file/remove",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "group_name": "Application",
            "file_path": drv_v2.to_str().unwrap(),
            "delete_from_disk": true
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "file remove failed: {body}");
    assert!(!drv_v2.exists());
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/tree/group/delete",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "group_name": "HAL"
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "group delete failed: {body}");

    // Git HTTP flow on temp repo inside dir
    let git_dir = dir.path().join("git_repo");
    std::fs::create_dir_all(&git_dir).unwrap();
    for args in [
        vec!["init"],
        vec!["config", "user.name", "UI Test"],
        vec!["config", "user.email", "ui@example.com"],
    ] {
        assert!(Command::new("git").args(args).current_dir(&git_dir).status().unwrap().success());
    }
    std::fs::write(git_dir.join("hello.c"), "int x = 1;\n").unwrap();
    let (st, body) = http_req_ext(
        port,
        "GET",
        &format!("/api/project/git?path={}", git_dir.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 200, "git status failed: {body}");
    let gst: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(gst["data"]["is_repo"], true);
    let init_branch = gst["data"]["branch"].as_str().unwrap().to_string();

    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/git/stage",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "files": ["hello.c"], "all": false })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    let (st, dbody) = http_req_ext(
        port,
        "POST",
        "/api/project/git/diff",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "file": "hello.c", "staged": true })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    assert!(dbody.contains("+int x = 1;"));
    let (st, cbody) = http_req_ext(
        port,
        "POST",
        "/api/project/git/commit",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "message": "init" })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    let cval: Value = serde_json::from_str(&cbody).unwrap();
    let c_hash = cval["data"]["hash"].as_str().unwrap().to_string();

    // Verify commit detail endpoint (/api/project/git/show)
    let (st, show_body) = http_req_ext(
        port,
        "POST",
        "/api/project/git/show",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "hash": c_hash })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "git show failed: {show_body}");
    assert!(show_body.contains("+int x = 1;"));

    // Verify nested sub-repo discovery & graph in GET /api/project/git
    let sub_mod = git_dir.join("sub_mod");
    std::fs::create_dir_all(&sub_mod).unwrap();
    for args in [
        vec!["init"],
        vec!["config", "user.name", "Sub Test"],
        vec!["config", "user.email", "sub@example.com"],
    ] {
        assert!(Command::new("git").args(args).current_dir(&sub_mod).status().unwrap().success());
    }
    std::fs::write(sub_mod.join("sub.c"), "int s = 9;\n").unwrap();
    let (st, g2_body) = http_req_ext(
        port,
        "GET",
        &format!("/api/project/git?path={}", git_dir.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 200);
    let g2: Value = serde_json::from_str(&g2_body).unwrap();
    assert!(!g2["data"]["graph"].as_array().unwrap().is_empty(), "expected timeline graph commits");
    assert_eq!(g2["data"]["submodules"].as_array().unwrap().len(), 1, "expected discovered nested sub_mod");
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/git/branch",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "branch": "feat/http", "create": true })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/project/git/branch",
        Some(&json!({ "path": git_dir.to_str().unwrap(), "branch": init_branch, "create": false })),
        &auth_hdr,
    );
    assert_eq!(st, 200);

    // Packs list & catalog search endpoints
    let (st, pbody) = http_req_ext(
        port,
        "GET",
        &format!("/api/packs/list?project_path={}&target=Debug", demo_copy.to_str().unwrap().replace('\\', "%5C")),
        None,
        &[],
    );
    assert_eq!(st, 200, "packs list failed: {pbody}");
    let pval: Value = serde_json::from_str(&pbody).unwrap();
    assert!(!pval["data"]["project_packs"].as_array().unwrap().is_empty());
    let (st, sbody) = http_req_ext(
        port,
        "POST",
        "/api/packs/search",
        Some(&json!({ "query": "STM32H7", "online": false })),
        &auth_hdr,
    );
    assert_eq!(st, 200);
    assert!(sbody.contains("STM32H7xx_DFP"));

    // Reject disallowed pack_root with 403
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/packs/install",
        Some(&json!({ "source": "url", "url": "https://example.com/a.pack", "pack_root": r"C:\Windows\System32\bad_pack" })),
        &auth_hdr,
    );
    assert_eq!(st, 403);

    // Keil -> CMake Export Wizard preview (read-only) + export
    let mig_out = dir.path().join("cmake_wizard_out");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/migrate/preview",
        Some(&json!({
            "uvprojx_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "out_dir": mig_out.to_str().unwrap(),
            "options": { "generator": "Ninja", "emit_arm_gcc_flags": true, "overwrite": true }
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "migrate preview failed: {body}");
    assert!(!mig_out.exists(), "preview must not create out_dir");
    assert!(body.contains("CMakeLists.txt") || body.contains("cmake_minimum_required"));

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/migrate",
        Some(&json!({
            "uvprojx_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "out_dir": mig_out.to_str().unwrap(),
            "options": { "generator": "Ninja", "emit_arm_gcc_flags": true, "overwrite": true }
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "migrate export failed: {body}");
    assert!(mig_out.join("CMakeLists.txt").exists());
    assert!(mig_out.join("CMakePresets.json").exists());
    assert!(mig_out.join("migration_report.json").exists());
    assert!(mig_out.join("migration_report.md").exists());

    // Async build start refuses untrusted execution with disclosure
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/build/start",
        Some(&json!({ "path": demo_copy.to_str().unwrap(), "target": "Debug", "trusted": false })),
        &auth_hdr,
    );
    assert_eq!(st, 400);
    let b_err: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(b_err["error"]["code"], "UNAUTHORIZED");

    // Memory usage endpoint
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/memory",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "target": "Debug",
            "elf_path": elf_path.to_str().unwrap(),
            "raw_log": "Program Size: Code=1024 RO-data=256 RW-data=64 ZI-data=512\n",
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "memory endpoint failed: {body}");
    let mem: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(mem["data"]["source"], "keil_program_size");
    assert_eq!(mem["data"]["flash_used_bytes"], 1344);
    assert_eq!(mem["data"]["ram_used_bytes"], 576);

    // SVD tree endpoint (using workspace subset SVD)
    let svd_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/svd/stm32h723_subset.svd");
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/svd/tree",
        Some(&json!({ "svd_path": svd_path.to_str().unwrap() })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "svd tree failed: {body}");
    let svd_val: Value = serde_json::from_str(&body).unwrap();
    assert!(!svd_val["data"]["peripherals"].as_array().unwrap().is_empty());

    // Keil-style Find in Files endpoint
    std::fs::write(dir.path().join("find_target.c"), "int FindMeToken = 42;\nint findmetoken2 = 1;\n").unwrap();
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/search",
        Some(&json!({
            "project_path": demo_copy.to_str().unwrap(),
            "query": "FindMeToken",
            "file_types": "*.c",
            "look_in": "project_folder",
            "include_subfolders": true,
            "match_case": true,
            "whole_word": true,
            "use_regex": false,
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "project search failed: {body}");
    let sres: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(sres["ok"], true);
    assert_eq!(sres["data"]["matching_lines"], 1);
    assert!(sres["data"]["header"].as_str().unwrap().contains(r#"Find all "FindMeToken""#));
    assert!(sres["data"]["footer"].as_str().unwrap().contains("Matching lines: 1"));

    // Live open (sim-ui) -> poll -> tune (0.20 -> 0.25 with operating_mode) -> csv -> close
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/live/open",
        Some(&json!({
            "elf_path": elf_path.to_str().unwrap(),
            "probe_serial": "sim-ui",
            "chip": "STM32H723VGTx",
            "whitelist_path": wl_path.to_str().unwrap(),
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "live open failed: {body}");
    let opened: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(opened["data"]["state"], "live_tune_authorized");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/live/poll",
        Some(&json!({ "vars": ["tick", "kp_shadow", "kp_used"] })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "poll failed: {body}");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/live/tune",
        Some(&json!({
            "variable": "kp_shadow",
            "expect_value": 0.20,
            "new_value": 0.25,
            "mode": "direct_ram",
            "operating_mode": "bench",
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "tune failed: {body}");
    let tuned: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(tuned["data"]["status"], "applied");
    assert_eq!(tuned["data"]["evidence"], "readback_matched");

    let (st, csv) = http_req_ext(port, "GET", "/api/live/csv?vars=tick,kp_shadow", None, &[]);
    assert_eq!(st, 200);
    assert!(csv.starts_with("seq,session_gen,"));
    assert!(csv.lines().count() >= 2, "CSV must contain header + at least one sample row: {csv}");

    // Build cancel endpoint checks (token required, unknown job returns 404)
    let (st, _) = http_req_ext(port, "POST", "/api/project/build/cancel", Some(&json!({})), &[]);
    assert_eq!(st, 403);
    let (st, _) = http_req_ext(port, "POST", "/api/project/build/cancel", Some(&json!({ "job_id": "nonexistent" })), &auth_hdr);
    assert_eq!(st, 404);

    // Traditional Halted Debug HTTP flow on sim-ui
    let (st, _) = http_req_ext(port, "POST", "/api/debug/step_over", Some(&json!({})), &[]);
    assert_eq!(st, 403, "step_over must require X-Studio-Token");
    let (st, _) = http_req_ext(port, "POST", "/api/debug/reset", Some(&json!({})), &[]);
    assert_eq!(st, 403, "reset must require X-Studio-Token");
    let (st, _) = http_req_ext(port, "POST", "/api/debug/step_in", Some(&json!({})), &[]);
    assert_eq!(st, 403, "step_in must require X-Studio-Token");
    let (st, _) = http_req_ext(port, "POST", "/api/debug/step_out", Some(&json!({})), &[]);
    assert_eq!(st, 403, "step_out must require X-Studio-Token");

    let (st, body) = http_req_ext(port, "GET", "/api/debug/state", None, &[]);
    assert_eq!(st, 200, "debug state failed: {body}");
    let dbg0: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dbg0["data"]["halt_call_count"], 0, "live session must stay zero-halt");

    let (st, body) = http_req_ext(port, "POST", "/api/debug/breakpoint", Some(&json!({ "action": "set", "address": 0x08000208u64 })), &auth_hdr);
    assert_eq!(st, 200, "set bp failed: {body}");
    let (st, body) = http_req_ext(port, "POST", "/api/debug/halt", Some(&json!({})), &auth_hdr);
    assert_eq!(st, 200, "halt failed: {body}");
    let dbg_h: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dbg_h["data"]["halted"], true);
    assert_eq!(dbg_h["data"]["call_stack"][0]["file"], "control.c");
    assert_eq!(dbg_h["data"]["call_stack"][0]["line"], 20);
    assert!(!dbg_h["data"]["call_stack"][0]["locals"].as_array().unwrap().is_empty());

    let (st, body) = http_req_ext(port, "POST", "/api/debug/step", Some(&json!({})), &auth_hdr);
    assert_eq!(st, 200, "step failed: {body}");
    let dbg_s: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dbg_s["data"]["pc"], 0x08000204u64);
    let (st, body) = http_req_ext(port, "POST", "/api/debug/continue", Some(&json!({})), &auth_hdr);
    assert_eq!(st, 200, "continue failed: {body}");
    let dbg_c: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dbg_c["data"]["pc"], 0x08000208u64);

    // Source breakpoint + disassembly + memory HTTP routes
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/debug/breakpoint",
        Some(&json!({ "action": "set", "file": "control.c", "line": 22 })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "source bp failed: {body}");
    let sbp: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(sbp["data"]["breakpoint_details"][0]["line"], 22);

    let (st, body) = http_req_ext(port, "GET", "/api/debug/disasm?address=0x08000200&count=12", None, &[]);
    assert_eq!(st, 200, "disasm failed: {body}");
    let dis: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dis["data"]["instructions"][0]["mnemonic"], "nop.w");

    let (st, body) = http_req_ext(port, "GET", "/api/debug/memory?address=0x2001fff0&length=32", None, &[]);
    assert_eq!(st, 200, "memory read failed: {body}");
    let md: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(md["data"]["length"], 32);

    // Reset & Halt -> Reset & Run HTTP route checks
    let (st, body) = http_req_ext(port, "POST", "/api/debug/reset", Some(&json!({ "halt": true })), &auth_hdr);
    assert_eq!(st, 200, "reset halt failed: {body}");
    let rst_h: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rst_h["data"]["halted"], true);
    assert_eq!(rst_h["data"]["pc"], 0x08000100u64);

    let (st, body) = http_req_ext(port, "POST", "/api/debug/reset", Some(&json!({ "halt": false })), &auth_hdr);
    assert_eq!(st, 200, "reset run failed: {body}");
    let rst_r: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(rst_r["data"]["halted"], false);

    // Watch inline variable write checks (token required, RAM allowed, const blocked)
    // Use err_code instead of scatter_a because the 1 kHz sim ticker overwrites scatter_a after reset+run.
    let (st, _) = http_req_ext(port, "POST", "/api/debug/write_var", Some(&json!({ "variable": "err_code", "new_value": 1234 })), &[]);
    assert_eq!(st, 403, "write_var must require X-Studio-Token");

    let (st, body) = http_req_ext(port, "POST", "/api/debug/write_var", Some(&json!({ "variable": "err_code", "new_value": 1234 })), &auth_hdr);
    assert_eq!(st, 200, "write_var failed: {body}");
    let wv: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(wv["data"]["readback_value"], 1234.0);

    let (st, _) = http_req_ext(port, "POST", "/api/debug/write_var", Some(&json!({ "variable": "const_gain", "new_value": 1.0 })), &auth_hdr);
    assert_eq!(st, 400, "write_var must reject const variable");

    let (st, _) = http_req_ext(port, "POST", "/api/live/close", Some(&json!({})), &auth_hdr);
    assert_eq!(st, 200);

    // Flash erase safety checks: token required, confirm=true required, sim probe succeeds
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/flash/erase",
        Some(&json!({ "probe_serial": "sim-erase", "chip": "STM32H723VGTx", "confirm": true })),
        &[],
    );
    assert_eq!(st, 403, "flash/erase must require X-Studio-Token");

    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/flash/erase",
        Some(&json!({ "probe_serial": "sim-erase", "chip": "STM32H723VGTx", "confirm": false })),
        &auth_hdr,
    );
    assert_eq!(st, 400, "flash/erase must require confirm=true");

    let (st, ebody) = http_req_ext(
        port,
        "POST",
        "/api/flash/erase",
        Some(&json!({ "probe_serial": "sim-erase", "chip": "STM32H723VGTx", "confirm": true })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "sim flash/erase failed: {ebody}");
    let eval: Value = serde_json::from_str(&ebody).unwrap();
    assert_eq!(eval["data"]["erased_all"], true);

    // Target Driver Setup API checks (read-only probe list/detect + FLM discovery)
    let (st, body) = http_req_ext(port, "GET", "/api/probes/list", None, &[]);
    assert_eq!(st, 200, "probes list failed: {body}");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/probes/detect",
        Some(&json!({ "serial": "sim-ide", "protocol": "SW", "speed_khz": 5000 })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "probe detect failed: {body}");
    let det: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(det["data"]["probe_found"], true);
    assert_eq!(det["data"]["devices"][0]["idcode"], "0x6BA02477");

    let (st, body) = http_req_ext(port, "GET", "/api/project/flm?device=STM32H7", None, &[]);
    assert_eq!(st, 200, "flm list failed: {body}");

    // Verify native Open File dialog route requires X-Studio-Token (do not pop UI dialog in test)
    let (st, _) = http_req_ext(port, "POST", "/api/dialog/open", Some(&json!({ "kind": "project" })), &[]);
    assert_eq!(st, 403, "dialog/open must require X-Studio-Token");

    // Verify bundled offline xterm.js & Monaco assets are served
    for asset in [
        "/vendor/xterm.js",
        "/vendor/xterm.css",
        "/vendor/xterm-addon-fit.js",
        "/vendor/monaco/monaco.bundle.js",
        "/vendor/monaco/monaco.bundle.css",
        "/vendor/monaco/editor.worker.js",
    ] {
        let (st, content) = http_req_ext(port, "GET", asset, None, &[]);
        assert_eq!(st, 200, "missing vendor asset {asset}");
        assert!(!content.is_empty(), "empty vendor asset {asset}");
        if asset == "/vendor/monaco/monaco.bundle.js" {
            assert!(content.contains("Add Watch Channel"), "missing Add Watch Channel submenu in monaco bundle");
        }
    }
    // Binary font asset (codicon.ttf)
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(format!("GET /vendor/monaco/codicon.ttf HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        assert!(raw.starts_with(b"HTTP/1.1 200"), "codicon.ttf must return 200");
        assert!(raw.len() > 1000, "codicon.ttf unexpectedly small");
    }

    // Verify WebSocket rejects missing/invalid token with 403
    let (st, _) = http_req_ext(
        port,
        "GET",
        "/api/term/ws?term_id=none&token=bad",
        None,
        &[("Upgrade", "websocket"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")],
    );
    assert_eq!(st, 403, "ws must reject invalid token");

    // Terminal API checks: token enforcement + ConPTY CMD & PowerShell lifecycle
    let (st, _) = http_req_ext(port, "POST", "/api/term/create", Some(&json!({ "shell": "cmd" })), &[]);
    assert_eq!(st, 403, "term/create must require X-Studio-Token");

    for (shell, marker) in [("cmd", "TERM_CMD_OK_123"), ("powershell", "TERM_PS_OK_456")] {
        let (st, body) = http_req_ext(
            port,
            "POST",
            "/api/term/create",
            Some(&json!({ "shell": shell, "cols": 100, "rows": 28 })),
            &auth_hdr,
        );
        assert_eq!(st, 200, "term create ({shell}) failed: {body}");
        let created: Value = serde_json::from_str(&body).unwrap();
        let tid = created["data"]["term_id"].as_str().unwrap().to_string();

        let (st, _) = http_req_ext(
            port,
            "POST",
            "/api/term/resize",
            Some(&json!({ "term_id": tid, "cols": 120, "rows": 32 })),
            &auth_hdr,
        );
        assert_eq!(st, 200, "term resize ({shell}) failed");

        let (st, _) = http_req_ext(
            port,
            "POST",
            "/api/term/write",
            Some(&json!({ "term_id": tid, "input": format!("echo {marker}\r\n") })),
            &auth_hdr,
        );
        assert_eq!(st, 200, "term write ({shell}) failed");

        let mut collected = String::new();
        let mut offset = 0usize;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(100));
            let (st, pbody) = http_req_ext(
                port,
                "GET",
                &format!("/api/term/poll?term_id={tid}&offset={offset}"),
                None,
                &[],
            );
            assert_eq!(st, 200);
            let pv: Value = serde_json::from_str(&pbody).unwrap();
            if let Some(chunk) = pv["data"]["data"].as_str() {
                collected.push_str(chunk);
            }
            offset = pv["data"]["next_offset"].as_u64().unwrap_or(offset as u64) as usize;
            if collected.contains(marker) {
                break;
            }
        }
        assert!(collected.contains(marker), "{shell} terminal output missing {marker}: {collected:?}");

        let (st, _) = http_req_ext(
            port,
            "POST",
            "/api/term/rename",
            Some(&json!({ "term_id": tid, "title": "MyShell" })),
            &auth_hdr,
        );
        assert_eq!(st, 200);

        let (st, lbody) = http_req_ext(port, "GET", "/api/term/list", None, &[]);
        assert_eq!(st, 200);
        assert!(lbody.contains("MyShell"));

        let (st, _) = http_req_ext(
            port,
            "POST",
            "/api/term/kill",
            Some(&json!({ "term_id": tid })),
            &auth_hdr,
        );
        assert_eq!(st, 200);
    }

    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn ui_server_flash_apply_flm_dbgconf_and_trace_endpoints() {
    let exe = env!("CARGO_BIN_EXE_mcu");
    let port = free_port();
    let pipe = format!(r"\\.\pipe\rust-mcu-studio-flash-trace-test-{}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    let elf_path = dir.path().join("fw.elf");
    std::fs::write(&elf_path, build_demo_elf(DemoCompiler::Gcc, [0xAA; 16], true)).unwrap();
    let flm_path = dir.path().join("STM32H7x_ui.FLM");
    std::fs::write(
        &flm_path,
        mcu_probe::build_test_flm_bytes("STM32H7x_ui", 0x0800_0000, 0x0010_0000, 0x0002_0000),
    )
    .unwrap();
    let dbgconf_path = dir.path().join("STM32H723_ui.dbgconf");
    std::fs::write(
        &dbgconf_path,
        "DbgMCU_CR = 0x00000007;\nDbgMCU_APB3_Fz1 = 0x00000040;\n",
    )
    .unwrap();

    let mut child = Command::new(exe)
        .current_dir(dir.path())
        .args(["--pipe", &pipe, "ui", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let mut ready = false;
    for _ in 0..30 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(ready, "UI server failed to start");

    let (st, html) = http_req_ext(port, "GET", "/", None, &[]);
    assert_eq!(st, 200);
    for id in [
        "flashDownloadBtn",
        "opt_fl_backend",
        "opt_fl_clock",
        "opt_fl_preverify",
        "opt_live_debug_mode",
        "opt_live_reset_on_connect",
        "debugModeMenuBtn",
        "debugModeLiveBtn",
        "debugModeHaltBtn",
        "btab-trace",
        "traceToggleBtn",
        "traceItmConsole",
        "tds_pk_preview_btn",
        "tds_pk_run_btn",
        "watchResize",
        "keil-watch-table",
        r#"value="cancel" class="btn" formnovalidate"#,
        r#"data-cmd="flash.download""#,
    ] {
        assert!(html.contains(id), "missing expected HTML element: {id}");
    }
    let token = extract_studio_token(&html);
    let auth_hdr = [("X-Studio-Token", token.as_str())];

    // Missing token -> 403
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/flash/apply",
        Some(&json!({ "elf_path": elf_path.to_str().unwrap(), "probe_serial": "sim-ui", "chip": "STM32H723VGTx", "confirm": true })),
        &[],
    );
    assert_eq!(st, 403);

    // confirm=false -> 400 UNAUTHORIZED
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/flash/apply",
        Some(&json!({ "elf_path": elf_path.to_str().unwrap(), "probe_serial": "sim-ui", "chip": "STM32H723VGTx", "confirm": false })),
        &auth_hdr,
    );
    assert_eq!(st, 400);
    let j: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(j["error"]["code"], "UNAUTHORIZED");

    // confirm=true with FLM + dbgconf -> 200 OK
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/flash/apply",
        Some(&json!({
            "elf_path": elf_path.to_str().unwrap(),
            "probe_serial": "sim-ui",
            "chip": "STM32H723VGTx",
            "flm_path": flm_path.to_str().unwrap(),
            "dbgconf_path": dbgconf_path.to_str().unwrap(),
            "dbgconf_stop_on_error": true,
            "verify": true,
            "reset_and_run": true,
            "erase_mode": "erase_sectors",
            "confirm": true
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "flash apply failed: {body}");
    let r: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(r["data"]["verified"], true);
    assert_eq!(r["data"]["flm_algorithm"], "STM32H7x_ui");
    assert_eq!(r["data"]["dbgconf_report"]["applied_writes"], 2);
    assert!(r["data"]["timings"].is_object());
    assert_eq!(r["data"]["backend"], "sim");

    // UV4 flash CSRF & confirm checks
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/flash/uv4",
        Some(&json!({ "project_path": "demo.uvprojx", "confirm": true })),
        &[],
    );
    assert_eq!(st, 403);
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/flash/uv4",
        Some(&json!({ "project_path": "demo.uvprojx", "confirm": false })),
        &auth_hdr,
    );
    assert_eq!(st, 400);
    let uv_err: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(uv_err["error"]["code"], "UNAUTHORIZED");

    // Open sim live session -> dbgconf dry_run & live -> trace start/poll/stop
    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/live/open",
        Some(&json!({
            "elf_path": elf_path.to_str().unwrap(),
            "probe_serial": "sim-ui",
            "chip": "STM32H723VGTx"
        })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "live open failed: {body}");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/debug/dbgconf/run",
        Some(&json!({ "path": dbgconf_path.to_str().unwrap(), "chip": "STM32H723VGTx", "dry_run": true })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "dbgconf dry_run failed: {body}");
    let dc_dry: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dc_dry["data"]["applied_writes"], 0);

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/debug/dbgconf/run",
        Some(&json!({ "path": dbgconf_path.to_str().unwrap(), "chip": "STM32H723VGTx", "dry_run": false, "stop_on_error": true })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "dbgconf live run failed: {body}");
    let dc_live: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(dc_live["data"]["applied_writes"], 2);

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/trace/start",
        Some(&json!({ "config": { "core_clock_hz": 480000000, "swo_baud_hz": 2000000, "mode": "uart", "pc_sampling_enable": true } })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "trace start failed: {body}");

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/trace/poll",
        Some(&json!({ "after_seq": 0, "limit": 200 })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "trace poll failed: {body}");
    let tr: Value = serde_json::from_str(&body).unwrap();
    assert!(tr["data"]["itm_text"].as_str().unwrap_or("").contains("tick="));

    let (st, _) = http_req_ext(port, "POST", "/api/trace/stop", Some(&json!({})), &auth_hdr);
    assert_eq!(st, 200);

    // Assert built app.js includes scoped auto-save and build artifact clearing helpers
    let (st, app_js) = http_req_ext(port, "GET", "/app.js", None, &[]);
    assert_eq!(st, 200);
    assert!(app_js.contains("isTabInBuildProject"), "missing isTabInBuildProject in app.js");
    assert!(app_js.contains("applyBuildRecordResult"), "missing applyBuildRecordResult in app.js");
    assert!(app_js.contains("createFileIcon"), "missing createFileIcon in app.js");

    // VS Code Seti built-in icon theme endpoints
    {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(b"GET /vendor/seti/seti.woff HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).unwrap();
        assert!(buf.starts_with(b"HTTP/1.1 200"));
        assert!(buf.len() > 20_000, "seti.woff unexpectedly small: {}", buf.len());
    }
    let (st, themes_body) = http_req_ext(port, "GET", "/api/ui/icon-themes", None, &[]);
    assert_eq!(st, 200);
    let tj: Value = serde_json::from_str(&themes_body).unwrap();
    assert!(tj["data"]["themes"].as_array().unwrap().iter().any(|t| t["id"] == "vs-seti"));

    let (st, seti_body) = http_req_ext(port, "GET", "/api/ui/icon-theme?id=vs-seti", None, &[]);
    assert_eq!(st, 200);
    let sj: Value = serde_json::from_str(&seti_body).unwrap();
    assert_eq!(sj["data"]["theme"]["fonts"][0]["src"][0]["path"], "/vendor/seti/seti.woff");
    assert!(sj["data"]["theme"]["iconDefinitions"]["_c"].is_object());

    // Custom VS Code icon theme import enforces token & asset traversal safety
    let custom_ext = dir.path().join("custom_ext");
    std::fs::create_dir_all(custom_ext.join("icons")).unwrap();
    std::fs::write(custom_ext.join("icons/c.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>").unwrap();
    let custom_theme_json = custom_ext.join("icons/custom-icon-theme.json");
    std::fs::write(
        &custom_theme_json,
        r#"{ "iconDefinitions": { "_c": { "iconPath": "./c.svg" } }, "fileExtensions": { "c": "_c" } }"#,
    )
    .unwrap();
    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/ui/icon-themes/import",
        Some(&json!({ "path": custom_theme_json.to_str().unwrap() })),
        &[],
    );
    assert_eq!(st, 403, "import without token must be rejected");
    let (st, imp_body) = http_req_ext(
        port,
        "POST",
        "/api/ui/icon-themes/import",
        Some(&json!({ "path": custom_theme_json.to_str().unwrap() })),
        &auth_hdr,
    );
    assert_eq!(st, 200, "import failed: {imp_body}");
    let imp_j: Value = serde_json::from_str(&imp_body).unwrap();
    let imp_id = imp_j["data"]["imported_ids"][0].as_str().unwrap().to_string();

    let (st, svg_body) = http_req_ext(
        port,
        "GET",
        &format!("/api/ui/icon-asset?id={imp_id}&rel=./c.svg"),
        None,
        &[],
    );
    assert_eq!(st, 200);
    assert!(svg_body.contains("<svg"));

    let (st, _) = http_req_ext(
        port,
        "GET",
        &format!("/api/ui/icon-asset?id={imp_id}&rel=../../fw.elf"),
        None,
        &[],
    );
    assert_eq!(st, 403, "traversal outside theme root must be denied");

    let (st, _) = http_req_ext(
        port,
        "POST",
        "/api/ui/icon-themes/remove",
        Some(&json!({ "id": imp_id })),
        &auth_hdr,
    );
    assert_eq!(st, 200);

    // /api/project/inspect must suppress stale artifact_candidates after a failed BuildStore record
    let proj_dir = dir.path().join("stale_proj");
    std::fs::create_dir_all(proj_dir.join("out/Dev")).unwrap();
    std::fs::write(
        proj_dir.join("CMakePresets.json"),
        r#"{ "version": 3, "configurePresets": [{ "name": "Dev", "binaryDir": "out/Dev" }] }"#,
    )
    .unwrap();
    let reply = proj_dir.join("out/Dev/.cmake/api/v1/reply");
    std::fs::create_dir_all(&reply).unwrap();
    std::fs::write(
        reply.join("index-1.json"),
        r#"{ "reply": { "codemodel-v2": { "jsonFile": "cm.json" } } }"#,
    )
    .unwrap();
    std::fs::write(
        reply.join("cm.json"),
        r#"{ "configurations": [{ "targets": [{ "jsonFile": "t.json" }] }] }"#,
    )
    .unwrap();
    std::fs::write(
        reply.join("t.json"),
        r#"{ "name": "app", "artifacts": [{ "path": "stale.elf" }], "compileGroups": [], "sources": [] }"#,
    )
    .unwrap();
    let stale_elf = proj_dir.join("out/Dev/stale.elf");
    std::fs::copy(&elf_path, &stale_elf).unwrap();
    std::thread::sleep(Duration::from_millis(20));

    let store = mcu_project::BuildStore::open(dir.path());
    mcu_project::record_external_build(
        &store,
        "b-stale-fail".into(),
        proj_dir.to_string_lossy().into_owned(),
        "Dev".into(),
        Some("Dev".into()),
        "cmake".into(),
        proj_dir.to_string_lossy().into_owned(),
        Some(1),
        false,
        "error: failed".into(),
        vec![stale_elf.to_string_lossy().into_owned()],
    )
    .unwrap();

    let (st, body) = http_req_ext(
        port,
        "POST",
        "/api/project/inspect",
        Some(&json!({ "path": proj_dir.to_str().unwrap() })),
        &auth_hdr,
    );
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(st, 200, "inspect failed: {body}");
    let insp: Value = serde_json::from_str(&body).unwrap();
    let cands = insp["data"]["targets"][0]["artifact_candidates"]
        .as_array()
        .unwrap();
    assert!(cands.is_empty(), "stale ELF must be suppressed after failed build: {cands:?}");
}
