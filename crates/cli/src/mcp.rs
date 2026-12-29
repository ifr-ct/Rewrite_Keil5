use mcu_daemon::{send_request, IpcRequest};
use mcu_engine::{ErrorCode, FailureStage, FlashEraseMode, FlashOptions, McuError, SampleBatch, TuneMode};
use mcu_live::StudioService;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

const PROTOCOL_VERSION: &str = "2025-11-25";

pub async fn run_mcp_stdio(pipe_name: &str) -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("mcp stdin read error: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(out, "{err_resp}").map_err(|w| w.to_string())?;
                out.flush().map_err(|w| w.to_string())?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "rust-mcu-studio",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let result = handle_tool_call(pipe_name, &workspace_root, name, args).await;
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(out, "{response}").map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn tool_definitions() -> Value {
    // Note: Intentionally NO auth.approve tool — Agent can NEVER approve its own grants.
    json!([
        {
            "name": "project.inspect",
            "description": "Read-only inspection of a Keil .uvprojx or CMake project inside the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "target": { "type": "string" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "build.diagnostics",
            "description": "Read structured diagnostics for a recorded build ID or latest build inside the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string" },
                    "build_id": { "type": "string" },
                    "project": { "type": "string" },
                    "profile": { "type": "string" }
                },
                "required": ["workspace"]
            }
        },
        {
            "name": "build.diff",
            "description": "Compare Flash/RAM and Code/RO/RW/ZI size deltas between two recorded builds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspace": { "type": "string" },
                    "base_build_id": { "type": "string" },
                    "head_build_id": { "type": "string" }
                },
                "required": ["workspace", "base_build_id", "head_build_id"]
            }
        },
        {
            "name": "symbols.top",
            "description": "List top-N largest ELF/AXF sections or symbols inside the workspace (read-only).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "elf_path": { "type": "string" },
                    "limit": { "type": "integer" },
                    "region": { "type": "string", "enum": ["all", "ram", "flash"] }
                },
                "required": ["elf_path"]
            }
        },
        {
            "name": "session.status",
            "description": "Read status of the active live debug session.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } }
            }
        },
        {
            "name": "watch.summary",
            "description": "Read aggregated summary of recent live watch samples.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } }
            }
        },
        {
            "name": "watch.stats",
            "description": "Compute min/max/mean/stddev statistics over a live watch sequence range.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "from_seq": { "type": "integer" },
                    "to_seq": { "type": "integer" }
                }
            }
        },
        {
            "name": "tune.propose",
            "description": "Propose a parameter change. Creates a pending one-time grant requiring local user approval via `mcu auth approve`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "request_id": { "type": "string" },
                    "session_id": { "type": "string" },
                    "variable": { "type": "string" },
                    "expect_raw_bits": { "type": "integer" },
                    "expect_value": { "type": "number" },
                    "new_value": { "type": "number" },
                    "mode": { "type": "string", "enum": ["direct_ram", "firmware_cooperative"] },
                    "operating_mode": { "type": "string" }
                },
                "required": ["request_id", "variable", "new_value"]
            }
        },
        {
            "name": "tune.apply",
            "description": "Execute a proposed parameter change using a locally approved one-time grant_id bound to exact parameters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "request_id": { "type": "string" },
                    "session_id": { "type": "string" },
                    "variable": { "type": "string" },
                    "expect_raw_bits": { "type": "integer" },
                    "expect_value": { "type": "number" },
                    "new_value": { "type": "number" },
                    "mode": { "type": "string", "enum": ["direct_ram", "firmware_cooperative"] },
                    "operating_mode": { "type": "string" },
                    "grant_id": { "type": "string" }
                },
                "required": ["request_id", "variable", "new_value", "grant_id"]
            }
        },
        {
            "name": "register.describe",
            "description": "Describe a peripheral register and its side-effect metadata from CMSIS-SVD.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "svd_path": { "type": "string" },
                    "peripheral": { "type": "string" },
                    "register": { "type": "string" }
                },
                "required": ["svd_path", "peripheral", "register"]
            }
        },
        {
            "name": "build.propose",
            "description": "Propose a build of a Keil target or CMake preset inside the workspace. Requires local user approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "target": { "type": "string" },
                    "profile": { "type": "string" }
                },
                "required": ["project"]
            }
        },
        {
            "name": "build.run",
            "description": "Execute a previously approved build grant inside the workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "profile": { "type": "string" },
                    "target": { "type": "string" },
                    "grant_id": { "type": "string" }
                },
                "required": ["project", "grant_id"]
            }
        },
        {
            "name": "flash.plan",
            "description": "Show erase/write ranges for flashing an artifact without modifying the target.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact": { "type": "string" },
                    "probe": { "type": "string" },
                    "chip": { "type": "string" },
                    "verify": { "type": "boolean" },
                    "reset_and_run": { "type": "boolean" },
                    "erase_mode": { "type": "string", "enum": ["erase_sectors", "erase_full_chip", "do_not_erase"] },
                    "flm_path": { "type": "string" },
                    "dbgconf_path": { "type": "string" }
                },
                "required": ["artifact", "probe"]
            }
        },
        {
            "name": "flash.propose",
            "description": "Propose a firmware flash bound to exact ELF/FLM/dbgconf SHA-256 digests, probe, chip, and erase mode. Requires local user approval before flash.apply.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact": { "type": "string" },
                    "probe": { "type": "string" },
                    "chip": { "type": "string" },
                    "verify": { "type": "boolean" },
                    "reset_and_run": { "type": "boolean" },
                    "erase_mode": { "type": "string", "enum": ["erase_sectors", "erase_full_chip", "do_not_erase"] },
                    "flm_path": { "type": "string" },
                    "dbgconf_path": { "type": "string" },
                    "dbgconf_stop_on_error": { "type": "boolean" }
                },
                "required": ["artifact", "probe"]
            }
        },
        {
            "name": "flash.apply",
            "description": "Execute a proposed firmware flash using a locally approved one-time grant_id bound to exact ELF/FLM/dbgconf SHA-256 and target parameters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact": { "type": "string" },
                    "probe": { "type": "string" },
                    "chip": { "type": "string" },
                    "verify": { "type": "boolean" },
                    "reset_and_run": { "type": "boolean" },
                    "erase_mode": { "type": "string", "enum": ["erase_sectors", "erase_full_chip", "do_not_erase"] },
                    "flm_path": { "type": "string" },
                    "dbgconf_path": { "type": "string" },
                    "dbgconf_stop_on_error": { "type": "boolean" },
                    "grant_id": { "type": "string" }
                },
                "required": ["artifact", "probe", "grant_id"]
            }
        },
        {
            "name": "trace.read",
            "description": "Read captured SWO/ITM console text and decoded trace packets from an active Live Debug session.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "after_seq": { "type": "integer" },
                    "port": { "type": "integer" },
                    "limit": { "type": "integer" }
                }
            }
        },
        {
            "name": "register.read",
            "description": "Read a safe peripheral register (blocks read-to-clear/FIFO pop side-effect registers).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "svd_path": { "type": "string" },
                    "peripheral": { "type": "string" },
                    "register": { "type": "string" }
                },
                "required": ["svd_path", "peripheral", "register"]
            }
        },
        {
            "name": "register.propose_write",
            "description": "Propose a masked SVD-guarded register write requiring local user approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "svd_path": { "type": "string" },
                    "peripheral": { "type": "string" },
                    "register": { "type": "string" },
                    "mask": { "type": "integer" },
                    "value": { "type": "integer" }
                },
                "required": ["svd_path", "peripheral", "register", "mask", "value"]
            }
        },
        {
            "name": "register.write",
            "description": "Write a safe peripheral register using a locally approved one-time grant_id bound to SVD, mask, and value.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "svd_path": { "type": "string" },
                    "peripheral": { "type": "string" },
                    "register": { "type": "string" },
                    "mask": { "type": "integer" },
                    "value": { "type": "integer" },
                    "grant_id": { "type": "string" }
                },
                "required": ["svd_path", "peripheral", "register", "mask", "value", "grant_id"]
            }
        }
    ])
}

fn tool_ok(val: Value) -> Value {
    json!({
        "isError": false,
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }],
        "structuredContent": val
    })
}

fn tool_err(err: &McuError) -> Value {
    let val = serde_json::to_value(err).unwrap_or_else(|_| json!({ "message": err.to_string() }));
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }],
        "structuredContent": val
    })
}

fn parse_mode(s: Option<&str>) -> TuneMode {
    match s {
        Some("firmware_cooperative") | Some("coop") => TuneMode::FirmwareCooperative,
        _ => TuneMode::DirectRam,
    }
}

fn check_ws(workspace_root: &Path, raw: &str) -> Result<PathBuf, Value> {
    StudioService::check_path_in_workspace(workspace_root, Path::new(raw)).map_err(|e| tool_err(&e))
}

fn check_ws_or_pack_file(workspace_root: &Path, raw: &str, allowed_ext: &str) -> Result<PathBuf, Value> {
    let resolved = mcu_probe::resolve_pack_macro_path(raw).map_err(|e| tool_err(&e))?;
    if let Ok(p) = StudioService::check_path_in_workspace(workspace_root, &resolved) {
        return Ok(p);
    }
    let canon = resolved.canonicalize().map_err(|e| tool_err(&McuError::io(FailureStage::FlashPlan, e)))?;
    let ext_ok = canon
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(allowed_ext));
    if !ext_ok {
        return Err(tool_err(&McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::FlashPlan,
            format!("External file must have .{allowed_ext} extension."),
            false,
            "Provide a file inside the workspace or a known Keil/Arm Pack directory.",
        )));
    }
    let mut roots = vec![
        PathBuf::from(r"D:\Program File\Keil v5\ARM"),
        PathBuf::from(r"C:\Keil_v5\ARM"),
        PathBuf::from(r"D:\Documents\Keil_Pack"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Arm").join("Packs"));
    }
    let in_pack = roots
        .into_iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|root| canon.starts_with(&root));
    if in_pack {
        Ok(canon)
    } else {
        Err(tool_err(&McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::FlashPlan,
            format!("Path '{}' is outside workspace and known Pack roots.", raw),
            false,
            "Move the file into the workspace or select a standard Keil/Arm Pack file.",
        )))
    }
}

fn parse_erase_mode(s: Option<&str>) -> FlashEraseMode {
    match s {
        Some("erase_full_chip") | Some("full") => FlashEraseMode::EraseFullChip,
        Some("do_not_erase") | Some("none") => FlashEraseMode::DoNotErase,
        _ => FlashEraseMode::EraseSectors,
    }
}

fn parse_flash_options_from_args(workspace_root: &Path, args: &Value) -> Result<FlashOptions, Value> {
    let flm_path = match args.get("flm_path").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(check_ws_or_pack_file(workspace_root, raw, "flm")?.to_string_lossy().into_owned()),
        None => None,
    };
    let dbgconf_path = match args.get("dbgconf_path").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()) {
        Some(raw) => Some(check_ws_or_pack_file(workspace_root, raw, "dbgconf")?.to_string_lossy().into_owned()),
        None => None,
    };
    Ok(FlashOptions {
        verify: args.get("verify").and_then(|v| v.as_bool()).unwrap_or(true),
        preverify: args.get("preverify").and_then(|v| v.as_bool()).unwrap_or(false),
        reset_and_run: args.get("reset_and_run").and_then(|v| v.as_bool()).unwrap_or(true),
        erase_mode: parse_erase_mode(args.get("erase_mode").and_then(|v| v.as_str())),
        flm_path,
        ram_start: None,
        ram_size: None,
        dbgconf_path,
        dbgconf_stop_on_error: args.get("dbgconf_stop_on_error").and_then(|v| v.as_bool()).unwrap_or(false),
        protocol: None,
        speed_khz: None,
    })
}

async fn handle_tool_call(pipe_name: &str, workspace_root: &Path, name: &str, args: Value) -> Value {
    let req = match name {
        "project.inspect" => {
            let raw = args.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let checked = match check_ws(workspace_root, raw) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let target = args.get("target").and_then(|v| v.as_str()).map(|s| s.to_string());
            IpcRequest::ProjectInspect {
                path: checked.to_string_lossy().into_owned(),
                target,
                enforce_workspace: true,
            }
        }
        "build.diagnostics" => {
            let raw_ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or(".");
            let ws_path = match check_ws(workspace_root, raw_ws) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let store = mcu_project::BuildStore::open(&ws_path);
            let res = if let Some(bid) = args.get("build_id").and_then(|v| v.as_str()) {
                store.get(bid)
            } else {
                let proj = args.get("project").and_then(|v| v.as_str()).unwrap_or("");
                let prof = args.get("profile").and_then(|v| v.as_str()).unwrap_or("Debug");
                store.latest(proj, prof)
            };
            return match res {
                Ok(rec) => tool_ok(json!({
                    "project": rec.project_path,
                    "target": rec.target.as_deref().unwrap_or(&rec.profile),
                    "build_id": rec.build_id,
                    "succeeded": rec.succeeded,
                    "exit_summary": rec.exit_summary,
                    "diagnostics": rec.diagnostics
                })),
                Err(e) => tool_err(&e),
            };
        }
        "build.diff" => {
            let raw_ws = args.get("workspace").and_then(|v| v.as_str()).unwrap_or(".");
            let ws_path = match check_ws(workspace_root, raw_ws) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let base_id = args.get("base_build_id").and_then(|v| v.as_str()).unwrap_or("");
            let head_id = args.get("head_build_id").and_then(|v| v.as_str()).unwrap_or("");
            let store = mcu_project::BuildStore::open(&ws_path);
            let base = match store.get(base_id) { Ok(r) => r, Err(e) => return tool_err(&e) };
            let head = match store.get(head_id) { Ok(r) => r, Err(e) => return tool_err(&e) };
            let base_segs = base.artifact.as_ref().map(|a| a.segments.as_slice()).unwrap_or(&[]);
            let head_segs = head.artifact.as_ref().map(|a| a.segments.as_slice()).unwrap_or(&[]);
            let bm = mcu_project::compute_memory_usage(None, base_segs, Some(&base.raw_log));
            let hm = mcu_project::compute_memory_usage(None, head_segs, Some(&head.raw_log));
            return tool_ok(json!({
                "project": head.project_path,
                "target": head.target.as_deref().unwrap_or(&head.profile),
                "base_build_id": base.build_id,
                "head_build_id": head.build_id,
                "flash_base_bytes": bm.flash_used_bytes,
                "flash_head_bytes": hm.flash_used_bytes,
                "flash_delta_bytes": hm.flash_used_bytes as i64 - bm.flash_used_bytes as i64,
                "ram_base_bytes": bm.ram_used_bytes,
                "ram_head_bytes": hm.ram_used_bytes,
                "ram_delta_bytes": hm.ram_used_bytes as i64 - bm.ram_used_bytes as i64,
                "code_delta_bytes": hm.code_bytes.zip(bm.code_bytes).map(|(h, b)| h as i64 - b as i64),
                "ro_delta_bytes": hm.ro_data_bytes.zip(bm.ro_data_bytes).map(|(h, b)| h as i64 - b as i64),
                "rw_delta_bytes": hm.rw_data_bytes.zip(bm.rw_data_bytes).map(|(h, b)| h as i64 - b as i64),
                "zi_delta_bytes": hm.zi_data_bytes.zip(bm.zi_data_bytes).map(|(h, b)| h as i64 - b as i64),
            }));
        }
        "symbols.top" => {
            let raw_elf = args.get("elf_path").and_then(|v| v.as_str()).unwrap_or("");
            let elf_path = match check_ws(workspace_root, raw_elf) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 200) as usize;
            let region = args.get("region").and_then(|v| v.as_str()).unwrap_or("all");
            let idx = match mcu_symbols::SymbolIndex::from_file(&elf_path, "mcp-symbols-top", false) {
                Ok(i) => i,
                Err(e) => return tool_err(&e),
            };
            let mut items: Vec<Value> = idx
                .variables
                .iter()
                .filter(|v| match region {
                    "ram" => matches!(v.region_kind, mcu_engine::MemoryRegionKind::LiveSharedRam | mcu_engine::MemoryRegionKind::GeneralRam),
                    "flash" => v.region_kind == mcu_engine::MemoryRegionKind::FlashRo,
                    _ => true,
                })
                .filter_map(|v| {
                    let size = v.width.unwrap_or(0);
                    if size == 0 {
                        return None;
                    }
                    Some(json!({
                        "name": v.name,
                        "qualified_name": v.qualified_name,
                        "address": v.address,
                        "size_bytes": size,
                        "region": format!("{:?}", v.region_kind),
                    }))
                })
                .collect();
            items.sort_by(|a, b| {
                let sa = a["size_bytes"].as_u64().unwrap_or(0);
                let sb = b["size_bytes"].as_u64().unwrap_or(0);
                sb.cmp(&sa)
            });
            items.truncate(limit);
            return tool_ok(json!({
                "elf_path": elf_path.to_string_lossy(),
                "build_id": idx.artifact.build_id,
                "region": region,
                "top_symbols": items,
            }));
        }
        "session.status" => IpcRequest::LiveStatus {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "watch.summary" => IpcRequest::WatchSummary {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "watch.stats" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string());
            let from_seq = args.get("from_seq").and_then(|v| v.as_u64()).unwrap_or(0);
            let to_seq = args.get("to_seq").and_then(|v| v.as_u64()).unwrap_or(u64::MAX);
            let resp = send_request(pipe_name, &IpcRequest::HistoryDump { session_id: sid.clone(), limit: 1024 }).await;
            return match resp {
                Ok(r) if r.ok => {
                    let batches: Vec<SampleBatch> = r.data.and_then(|d| serde_json::from_value(d).ok()).unwrap_or_default();
                    let mut buckets: BTreeMap<String, Vec<f64>> = BTreeMap::new();
                    let mut batch_count = 0usize;
                    for b in batches.iter().filter(|b| b.seq >= from_seq && b.seq <= to_seq) {
                        batch_count += 1;
                        for e in &b.entries {
                            if let Some(val) = e.value.map(|v| v.as_f64()) {
                                buckets.entry(e.variable.clone()).or_default().push(val);
                            }
                        }
                    }
                    let mut stats = serde_json::Map::new();
                    for (var, vals) in buckets {
                        let n = vals.len() as f64;
                        let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
                        let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let mean = vals.iter().sum::<f64>() / n;
                        let variance = vals.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
                        stats.insert(var, json!({
                            "count": vals.len(),
                            "min": min,
                            "max": max,
                            "mean": mean,
                            "stddev": variance.sqrt(),
                        }));
                    }
                    tool_ok(json!({
                        "session_id": sid,
                        "from_seq": from_seq,
                        "to_seq": to_seq,
                        "batches": batch_count,
                        "variables": stats,
                    }))
                }
                Ok(r) => tool_err(&r.error.unwrap_or_else(|| McuError::new(ErrorCode::Internal, FailureStage::Mcp, "History dump failed", false, "Check daemon."))),
                Err(e) => tool_err(&e),
            };
        }
        "tune.propose" => IpcRequest::TunePropose {
            request_id: args.get("request_id").and_then(|v| v.as_str()).unwrap_or("mcp-req").to_string(),
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
            variable: args.get("variable").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            expect_raw_bits: args.get("expect_raw_bits").and_then(|v| v.as_u64()).map(|u| u as u32),
            expect_value: args.get("expect_value").and_then(|v| v.as_f64()),
            new_value: args.get("new_value").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
            mode: parse_mode(args.get("mode").and_then(|v| v.as_str())),
            operator: "mcp_agent".into(),
            ttl_ms: Some(60_000),
            operating_mode: args.get("operating_mode").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "tune.apply" => IpcRequest::TuneApply {
            request_id: args.get("request_id").and_then(|v| v.as_str()).unwrap_or("mcp-req").to_string(),
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
            variable: args.get("variable").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            expect_raw_bits: args.get("expect_raw_bits").and_then(|v| v.as_u64()).map(|u| u as u32),
            expect_value: args.get("expect_value").and_then(|v| v.as_f64()),
            new_value: args.get("new_value").and_then(|v| v.as_f64()).unwrap_or(f64::NAN),
            mode: parse_mode(args.get("mode").and_then(|v| v.as_str())),
            operator: "mcp_agent".into(),
            grant_id: args.get("grant_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
            require_grant: true,
            operating_mode: args.get("operating_mode").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "register.describe" => {
            let raw_svd = args.get("svd_path").and_then(|v| v.as_str()).unwrap_or("");
            let svd_checked = match check_ws(workspace_root, raw_svd) {
                Ok(p) => p,
                Err(v) => return v,
            };
            IpcRequest::RegisterDescribe {
                svd_path: svd_checked.to_string_lossy().into_owned(),
                peripheral: args.get("peripheral").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                register: args.get("register").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            }
        }
        "build.propose" => {
            let raw_proj = args.get("project").and_then(|v| v.as_str()).unwrap_or("");
            let proj_checked = match check_ws(workspace_root, raw_proj) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let target_or_preset = args
                .get("target")
                .or_else(|| args.get("profile"))
                .and_then(|v| v.as_str())
                .unwrap_or("Debug")
                .to_string();
            IpcRequest::BuildPropose {
                project_path: proj_checked.to_string_lossy().into_owned(),
                target_or_preset,
                operator: "mcp_agent".into(),
                ttl_ms: Some(120_000),
            }
        }
        "build.run" => {
            let raw_proj = args.get("project").and_then(|v| v.as_str()).unwrap_or("");
            let proj_checked = match check_ws(workspace_root, raw_proj) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let grant_id = args.get("grant_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if grant_id.is_empty() {
                return tool_err(&McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::Build,
                    "build.run requires a locally approved one-time grant_id from build.propose.",
                    false,
                    "Call build.propose, have the user run `mcu auth approve <grant_id>`, then retry.",
                ));
            }
            let target_or_preset = args
                .get("target")
                .or_else(|| args.get("profile"))
                .and_then(|v| v.as_str())
                .unwrap_or("Debug")
                .to_string();
            IpcRequest::BuildRun {
                project_path: proj_checked.to_string_lossy().into_owned(),
                target_or_preset,
                grant_id,
            }
        }
        "flash.plan" => {
            let raw_art = args.get("artifact").and_then(|v| v.as_str()).unwrap_or("");
            let art_checked = match check_ws(workspace_root, raw_art) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let options = match parse_flash_options_from_args(workspace_root, &args) {
                Ok(o) => o,
                Err(v) => return v,
            };
            let probe = args.get("probe").and_then(|v| v.as_str()).unwrap_or("sim").to_string();
            let chip = args.get("chip").and_then(|v| v.as_str()).unwrap_or("STM32H723VGTx").to_string();
            IpcRequest::FlashPlan {
                elf_path: art_checked.to_string_lossy().into_owned(),
                probe_serial: probe,
                chip,
                options,
            }
        }
        "flash.propose" => {
            let raw_art = args.get("artifact").and_then(|v| v.as_str()).unwrap_or("");
            let art_checked = match check_ws(workspace_root, raw_art) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let options = match parse_flash_options_from_args(workspace_root, &args) {
                Ok(o) => o,
                Err(v) => return v,
            };
            let probe = args.get("probe").and_then(|v| v.as_str()).unwrap_or("sim").to_string();
            let chip = args.get("chip").and_then(|v| v.as_str()).unwrap_or("STM32H723VGTx").to_string();
            IpcRequest::FlashPropose {
                elf_path: art_checked.to_string_lossy().into_owned(),
                probe_serial: probe,
                chip,
                options,
                operator: "mcp_agent".into(),
                ttl_ms: Some(120_000),
            }
        }
        "flash.apply" => {
            let grant_id = args.get("grant_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if grant_id.is_empty() {
                return tool_err(&McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::FlashApply,
                    "flash.apply requires a locally approved one-time grant_id from flash.propose.",
                    false,
                    "Call flash.propose, approve the grant locally via IDE or `mcu auth approve <grant_id>`, then retry.",
                ));
            }
            let raw_art = args.get("artifact").and_then(|v| v.as_str()).unwrap_or("");
            let art_checked = match check_ws(workspace_root, raw_art) {
                Ok(p) => p,
                Err(v) => return v,
            };
            let options = match parse_flash_options_from_args(workspace_root, &args) {
                Ok(o) => o,
                Err(v) => return v,
            };
            let probe = args.get("probe").and_then(|v| v.as_str()).unwrap_or("sim").to_string();
            let chip = args.get("chip").and_then(|v| v.as_str()).unwrap_or("STM32H723VGTx").to_string();
            IpcRequest::FlashApply {
                elf_path: art_checked.to_string_lossy().into_owned(),
                probe_serial: probe,
                chip,
                options,
                operator: "mcp_agent".into(),
                grant_id: Some(grant_id),
                require_grant: true,
                confirm: false,
            }
        }
        "trace.read" => IpcRequest::TracePoll {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
            after_seq: args.get("after_seq").and_then(|v| v.as_u64()).unwrap_or(0),
            port_filter: args.get("port").and_then(|v| v.as_u64()).map(|p| p as u8),
            limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize,
        },
        "register.read" => {
            let raw_svd = args.get("svd_path").and_then(|v| v.as_str()).unwrap_or("");
            let svd_checked = match check_ws(workspace_root, raw_svd) {
                Ok(p) => p,
                Err(v) => return v,
            };
            IpcRequest::RegisterRead {
                session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
                svd_path: svd_checked.to_string_lossy().into_owned(),
                peripheral: args.get("peripheral").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                register: args.get("register").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                is_polling: false,
            }
        }
        "register.propose_write" => {
            let raw_svd = args.get("svd_path").and_then(|v| v.as_str()).unwrap_or("");
            let svd_checked = match check_ws(workspace_root, raw_svd) {
                Ok(p) => p,
                Err(v) => return v,
            };
            IpcRequest::RegisterProposeWrite {
                session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
                svd_path: svd_checked.to_string_lossy().into_owned(),
                peripheral: args.get("peripheral").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                register: args.get("register").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                mask: args.get("mask").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                value: args.get("value").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                operator: "mcp_agent".into(),
                ttl_ms: Some(60_000),
            }
        }
        "register.write" => {
            let grant_id = args.get("grant_id").and_then(|v| v.as_str()).unwrap_or("");
            if grant_id.is_empty() {
                return tool_err(&McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::RegisterGuard,
                    "register.write requires a locally approved one-time grant_id.",
                    false,
                    "Call register.propose_write and approve locally first.",
                ));
            }
            let raw_svd = args.get("svd_path").and_then(|v| v.as_str()).unwrap_or("");
            let svd_checked = match check_ws(workspace_root, raw_svd) {
                Ok(p) => p,
                Err(v) => return v,
            };
            IpcRequest::RegisterWrite {
                session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
                svd_path: svd_checked.to_string_lossy().into_owned(),
                peripheral: args.get("peripheral").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                register: args.get("register").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                mask: args.get("mask").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                value: args.get("value").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                grant_id: Some(grant_id.to_string()),
                require_grant: true,
            }
        }
        other => {
            return tool_err(&McuError::new(
                ErrorCode::NotFound,
                FailureStage::Mcp,
                format!("Unknown or disallowed MCP tool: {other}"),
                false,
                "Call tools/list for permitted tools.",
            ));
        }
    };

    match send_request(pipe_name, &req).await {
        Ok(resp) if resp.ok => tool_ok(resp.data.unwrap_or(Value::Null)),
        Ok(resp) => tool_err(&resp.error.unwrap_or_else(|| {
            McuError::new(ErrorCode::Internal, FailureStage::Mcp, "Unknown daemon error", false, "Check daemon logs.")
        })),
        Err(e) => tool_err(&e),
    }
}
