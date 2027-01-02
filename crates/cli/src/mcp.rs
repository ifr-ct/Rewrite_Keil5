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
            "notifications/initialized" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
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
            "name": "project_inspect",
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
            "name": "build_diagnostics",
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
            "name": "build_diff",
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
            "name": "symbols_top",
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
            "name": "session_status",
            "description": "Read status of the active live debug session.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } }
            }
        },
        {
            "name": "watch_summary",
            "description": "Read aggregated summary of recent live watch samples.",
            "inputSchema": {
                "type": "object",
                "properties": { "session_id": { "type": "string" } }
            }
        },
        {
            "name": "watch_stats",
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
            "name": "memory_read",
            "description": "Non-intrusive, side-effect-safe SWD memory read from RAM or Flash on the active live debug session. Rejects Peripheral MMIO and System PPB ranges (use register.read with SVD for peripherals).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "address": {
                        "type": "string",
                        "description": "32-bit target address as hex string (e.g. '0x20000000') or decimal string."
                    },
                    "length": { "type": "integer", "minimum": 1, "maximum": 4096 },
                    "decode_as": {
                        "type": "string",
                        "enum": ["raw", "u8", "i8", "u16", "i16", "u32", "i32", "f32", "f64", "ascii"]
                    }
                },
                "required": ["address"]
            }
        },
        {
            "name": "watch_poll",
            "description": "Active on-demand non-intrusive SWD sampling of DWARF variables, struct members, or '<addr|sym>:<type>' expressions on the active live debug session. Supports single-shot reads and bounded multi-sample bursts with optional CSV recording compatible with scope.measure.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "session_id": { "type": "string" },
                    "vars": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "maxItems": 64
                    },
                    "count": { "type": "integer", "minimum": 1, "maximum": 500 },
                    "hz": { "type": "number", "minimum": 1.0, "maximum": 200.0 },
                    "duration_ms": { "type": "integer", "minimum": 50, "maximum": 15000 },
                    "save_csv": { "type": "boolean" },
                    "sample_preview_limit": { "type": "integer", "minimum": 0, "maximum": 200 }
                },
                "required": ["vars"]
            }
        },
        {
            "name": "scope_status",
            "description": "Inspect the active oscilloscope telemetry session, firmware fingerprint, bound channels (with units), and recent CSV recordings (read-only).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "recent_limit": { "type": "integer", "minimum": 1, "maximum": 100 }
                }
            }
        },
        {
            "name": "scope_capture",
            "description": "Record a bounded waveform window from the already-connected oscilloscope session to CSV and return a summary. Never flashes, writes parameters, or reconfigures the device.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "channels": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "duration_ms": { "type": "integer", "minimum": 50, "maximum": 60000 },
                    "sample_preview_limit": { "type": "integer", "minimum": 0, "maximum": 200 }
                }
            }
        },
        {
            "name": "scope_measure",
            "description": "Compute local waveform statistics and step-response metrics (peak, overshoot %, rise/settling time, units, sampling gaps, and limitations) on an existing recording by record_id or workspace csv_path.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "record_id": { "type": "string" },
                    "csv_path": { "type": "string" },
                    "channels": {
                        "type": "array",
                        "items": { "type": "string" }
                    },
                    "t_start_ms": { "type": "number" },
                    "t_end_ms": { "type": "number" },
                    "reference_channel": { "type": "string" },
                    "baseline_value": { "type": "number" },
                    "target_value": { "type": "number" },
                    "sample_limit": { "type": "integer", "minimum": 0, "maximum": 200 }
                }
            }
        },
        {
            "name": "tune_propose",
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
            "name": "tune_apply",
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
            "name": "register_describe",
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
            "name": "build_propose",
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
            "name": "build_run",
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
            "name": "flash_plan",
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
            "name": "flash_propose",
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
            "name": "flash_apply",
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
            "name": "trace_read",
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
            "name": "register_read",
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
            "name": "register_propose_write",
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
            "name": "register_write",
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

fn parse_address_arg(val: Option<&Value>) -> Option<u64> {
    match val {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => {
            let t = s.trim();
            if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16).ok()
            } else if !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
                t.parse::<u64>().ok()
            } else {
                None
            }
        }
        _ => None,
    }
}

fn decode_memory_bytes(bytes: &[u8], decode_as: &str) -> Option<Value> {
    match decode_as {
        "u8" => Some(json!(bytes.iter().copied().collect::<Vec<u8>>())),
        "i8" => Some(json!(bytes.iter().map(|&b| b as i8).collect::<Vec<i8>>())),
        "u16" => Some(json!(bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<u16>>())),
        "i16" => Some(json!(bytes
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<i16>>())),
        "u32" => Some(json!(bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect::<Vec<u32>>())),
        "i32" => Some(json!(bytes
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect::<Vec<i32>>())),
        "f32" => Some(json!(bytes
            .chunks_exact(4)
            .map(|c| {
                let f = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                if f.is_finite() { json!(f) } else { json!(format!("{f}")) }
            })
            .collect::<Vec<Value>>())),
        "f64" => Some(json!(bytes
            .chunks_exact(8)
            .map(|c| {
                let f = f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
                if f.is_finite() { json!(f) } else { json!(format!("{f}")) }
            })
            .collect::<Vec<Value>>())),
        "ascii" => {
            let s: String = bytes
                .iter()
                .map(|&b| if (0x20..=0x7E).contains(&b) { b as char } else { '.' })
                .collect();
            Some(json!(s))
        }
        _ => None,
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

async fn handle_tool_call(pipe_name: &str, workspace_root: &Path, name: &str, args: Value) -> Value {
    let canonical_name = name.replace('.', "_");
    let req = match canonical_name.as_str() {
        "project_inspect" => {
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
                client_workspace: Some(workspace_root.to_string_lossy().into_owned()),
            }
        }
        "build_diagnostics" => {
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
        "build_diff" => {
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
        "symbols_top" => {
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
        "session_status" => IpcRequest::LiveStatus {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "watch_summary" => IpcRequest::WatchSummary {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
        },
        "memory_read" => {
            let Some(address) = parse_address_arg(args.get("address")) else {
                return tool_err(&McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::Mcp,
                    "Missing or invalid 'address' parameter.",
                    false,
                    "Pass a 32-bit hex string like '0x20000000' or unsigned integer.",
                ));
            };
            let length = args
                .get("length")
                .and_then(|v| v.as_u64())
                .unwrap_or(16)
                .clamp(1, 4096) as usize;
            let decode_as = args
                .get("decode_as")
                .and_then(|v| v.as_str())
                .unwrap_or("raw");
            let sid = args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string());
            let resp = send_request(
                pipe_name,
                &IpcRequest::MemoryReadSafe {
                    session_id: sid,
                    address,
                    length,
                },
            )
            .await;
            return match resp {
                Ok(r) if r.ok => {
                    let dump: mcu_engine::MemoryDumpResponse = match r.data.and_then(|d| serde_json::from_value(d).ok()) {
                        Some(d) => d,
                        None => return tool_err(&McuError::new(ErrorCode::Internal, FailureStage::Mcp, "Invalid MemoryDumpResponse from daemon.", false, "Retry.")),
                    };
                    let mut out = json!({
                        "address": dump.address,
                        "address_hex": format!("0x{:08X}", dump.address),
                        "length": dump.length,
                        "region_name": dump.region_name,
                        "region_kind": dump.region_kind,
                        "hex": bytes_to_hex(&dump.bytes),
                    });
                    if dump.bytes.len() <= 256 {
                        out["bytes"] = json!(dump.bytes);
                    }
                    if let Some(decoded) = decode_memory_bytes(&dump.bytes, decode_as) {
                        out["decode_as"] = json!(decode_as);
                        out["decoded"] = decoded;
                    }
                    tool_ok(out)
                }
                Ok(r) => tool_err(&r.error.unwrap_or_else(|| McuError::new(ErrorCode::Internal, FailureStage::Mcp, "memory.read failed", false, "Check live session."))),
                Err(e) => tool_err(&e),
            };
        }
        "watch_poll" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string());
            let vars: Vec<String> = args
                .get("vars")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            if vars.is_empty() || vars.len() > 64 {
                return tool_err(&McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::Mcp,
                    "Parameter 'vars' must contain between 1 and 64 variable names or expressions.",
                    false,
                    "Pass e.g. ['uwTick', 'huart3.gState'] or ['0x20000000:u32'].",
                ));
            }
            let count_opt = args.get("count").and_then(|v| v.as_u64());
            let duration_opt = args.get("duration_ms").and_then(|v| v.as_u64()).map(|d| d.clamp(50, 15_000));
            let save_csv = args.get("save_csv").and_then(|v| v.as_bool()).unwrap_or(false);
            let hz = args
                .get("hz")
                .and_then(|v| v.as_f64())
                .unwrap_or(20.0)
                .clamp(1.0, 200.0);
            let preview_limit = args
                .get("sample_preview_limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .min(200) as usize;

            let is_single_shot = count_opt.unwrap_or(1) <= 1 && duration_opt.is_none() && !save_csv;
            if is_single_shot {
                let resp = send_request(
                    pipe_name,
                    &IpcRequest::PollOnce {
                        session_id: sid,
                        vars,
                    },
                )
                .await;
                return match resp {
                    Ok(r) if r.ok => {
                        let data = r.data.unwrap_or(Value::Null);
                        let batch_val = data.get("batch").cloned().unwrap_or(data);
                        let batch: SampleBatch = match serde_json::from_value(batch_val) {
                            Ok(b) => b,
                            Err(e) => return tool_err(&McuError::new(ErrorCode::Internal, FailureStage::Mcp, format!("Invalid SampleBatch: {e}"), false, "Retry.")),
                        };
                        let entries: Vec<Value> = batch
                            .entries
                            .iter()
                            .map(|e| {
                                json!({
                                    "variable": e.variable,
                                    "address": e.address,
                                    "address_hex": format!("0x{:08X}", e.address),
                                    "raw_hex": bytes_to_hex(&e.raw_bytes),
                                    "value": e.value.map(|v| v.as_f64()),
                                })
                            })
                            .collect();
                        tool_ok(json!({
                            "seq": batch.seq,
                            "host_start_ns": batch.host_start_ns,
                            "host_end_ns": batch.host_end_ns,
                            "board_tick": batch.board_tick,
                            "quality": batch.quality,
                            "entries": entries,
                        }))
                    }
                    Ok(r) => tool_err(&r.error.unwrap_or_else(|| McuError::new(ErrorCode::Internal, FailureStage::Mcp, "watch.poll failed", false, "Check live session."))),
                    Err(e) => tool_err(&e),
                };
            }

            let target_count = if let Some(c) = count_opt {
                c.clamp(1, 500) as usize
            } else if let Some(d_ms) = duration_opt {
                ((d_ms as f64 / 1000.0) * hz).ceil().clamp(1.0, 500.0) as usize
            } else {
                1
            };
            let period = std::time::Duration::from_secs_f64(1.0 / hz);
            let t0 = std::time::Instant::now();
            let deadline = duration_opt.map(|d| t0 + std::time::Duration::from_millis(d));

            let mut csv_rec: Option<(String, std::path::PathBuf, mcu_telemetry::TelemetryCsvRecorder)> = None;
            if save_csv {
                let ts_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let rec_id = format!("swd_{ts_ms}");
                let rec_path = workspace_root
                    .join(".mcu-studio")
                    .join("recordings")
                    .join(format!("{rec_id}.csv"));
                let meta: Vec<mcu_telemetry::RecordedChannelMeta> = vars
                    .iter()
                    .map(|n| mcu_telemetry::RecordedChannelMeta {
                        name: n.clone(),
                        qualified_name: n.clone(),
                        unit: String::new(),
                        type_name: None,
                    })
                    .collect();
                match mcu_telemetry::TelemetryCsvRecorder::create_with_meta(
                    &rec_path,
                    Some(&rec_id),
                    "swd_watch",
                    None,
                    &meta,
                ) {
                    Ok(rec) => csv_rec = Some((rec_id, rec_path, rec)),
                    Err(msg) => return tool_err(&McuError::new(ErrorCode::IoError, FailureStage::Mcp, msg, false, "Check workspace permissions.")),
                }
            }

            let mut buckets: BTreeMap<String, Vec<f64>> = BTreeMap::new();
            let mut preview: Vec<Value> = Vec::new();
            let mut collected = 0usize;
            let mut first_t_ms: Option<f64> = None;
            let mut last_t_ms = 0.0f64;
            let mut last_quality: Option<mcu_engine::SampleQuality> = None;
            let mut next_tick = t0;

            while collected < target_count {
                if let Some(dl) = deadline {
                    if std::time::Instant::now() >= dl && collected > 0 {
                        break;
                    }
                }
                let resp = send_request(
                    pipe_name,
                    &IpcRequest::PollOnce {
                        session_id: sid.clone(),
                        vars: vars.clone(),
                    },
                )
                .await;
                let batch: SampleBatch = match resp {
                    Ok(r) if r.ok => {
                        let data = r.data.unwrap_or(Value::Null);
                        let bv = data.get("batch").cloned().unwrap_or(data);
                        match serde_json::from_value(bv) {
                            Ok(b) => b,
                            Err(e) => return tool_err(&McuError::new(ErrorCode::Internal, FailureStage::Mcp, format!("Invalid SampleBatch: {e}"), false, "Retry.")),
                        }
                    }
                    Ok(r) => return tool_err(&r.error.unwrap_or_else(|| McuError::new(ErrorCode::Internal, FailureStage::Mcp, "watch.poll failed", false, "Check live session."))),
                    Err(e) => return tool_err(&e),
                };
                let t_ms = t0.elapsed().as_secs_f64() * 1000.0;
                if first_t_ms.is_none() {
                    first_t_ms = Some(t_ms);
                }
                last_t_ms = t_ms;
                last_quality = Some(batch.quality);

                let mut row_vals: Vec<f32> = Vec::with_capacity(vars.len());
                let mut row_map = serde_json::Map::new();
                for e in &batch.entries {
                    let vf = e.value.map(|v| v.as_f64());
                    if let Some(v) = vf {
                        buckets.entry(e.variable.clone()).or_default().push(v);
                        row_map.insert(e.variable.clone(), json!(v));
                        row_vals.push(v as f32);
                    } else {
                        row_map.insert(e.variable.clone(), Value::Null);
                        row_vals.push(f32::NAN);
                    }
                }
                if let Some((_, _, ref mut rec)) = csv_rec {
                    let q_str = if batch.quality == mcu_engine::SampleQuality::Valid { "valid" } else { "degraded" };
                    let _ = rec.write_frame(batch.seq, t_ms, "swd_watch", q_str, &row_vals);
                }
                if preview.len() < preview_limit {
                    preview.push(json!({
                        "seq": batch.seq,
                        "t_ms": t_ms,
                        "values": row_map,
                    }));
                }
                collected += 1;

                next_tick += period;
                let now = std::time::Instant::now();
                if collected < target_count && next_tick > now {
                    let wait = if let Some(dl) = deadline {
                        if now >= dl {
                            break;
                        }
                        (next_tick - now).min(dl - now)
                    } else {
                        next_tick - now
                    };
                    tokio::time::sleep(wait).await;
                }
            }

            let mut stats = serde_json::Map::new();
            for (var, vals) in buckets {
                let n = vals.len() as f64;
                let min = vals.iter().copied().fold(f64::INFINITY, f64::min);
                let max = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let mean = vals.iter().sum::<f64>() / n;
                let variance = vals.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
                let latest = vals.last().copied().unwrap_or(0.0);
                stats.insert(
                    var,
                    json!({
                        "count": vals.len(),
                        "min": min,
                        "max": max,
                        "mean": mean,
                        "stddev": variance.sqrt(),
                        "latest": latest,
                    }),
                );
            }
            let span_ms = (last_t_ms - first_t_ms.unwrap_or(last_t_ms)).max(0.0);
            let effective_hz = if span_ms > 0.0 && collected > 1 {
                (collected - 1) as f64 * 1000.0 / span_ms
            } else {
                0.0
            };

            let mut out = json!({
                "session_id": sid,
                "vars": vars,
                "samples_collected": collected,
                "duration_ms": span_ms,
                "effective_hz": effective_hz,
                "last_quality": last_quality,
                "variables": stats,
                "samples_preview": preview,
            });
            if let Some((rec_id, rec_path, mut rec)) = csv_rec {
                let _ = rec.finish_with_counters(0, 0);
                out["record_id"] = json!(rec_id);
                out["csv_path"] = json!(rec_path.to_string_lossy().into_owned());
            }
            return tool_ok(out);
        }
        "scope_status" => IpcRequest::ScopeStatus {
            recent_limit: args
                .get("recent_limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .clamp(1, 100) as usize,
        },
        "scope_capture" => {
            let channels = args.get("channels").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            });
            let duration_ms = args
                .get("duration_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(2000)
                .clamp(50, 60_000);
            let sample_preview_limit = args
                .get("sample_preview_limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                .min(200) as usize;
            IpcRequest::ScopeCapture {
                channels,
                duration_ms,
                sample_preview_limit,
            }
        }
        "scope_measure" => {
            let record_id = args
                .get("record_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let csv_path = match args
                .get("csv_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw) => match check_ws(workspace_root, raw) {
                    Ok(p) => Some(p.to_string_lossy().into_owned()),
                    Err(v) => return v,
                },
                None => None,
            };
            if let Some(ref rid) = record_id {
                if csv_path.is_none() && !mcu_telemetry::is_valid_record_id(rid) {
                    return tool_err(&McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::Mcp,
                        format!("Invalid record_id '{rid}'."),
                        false,
                        "Provide a valid record_id containing only letters, digits, '_' or '-'.",
                    ));
                }
            }
            let channels = args.get("channels").and_then(|v| v.as_array()).map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            });
            IpcRequest::ScopeMeasure {
                record_id,
                csv_path,
                channels,
                t_start_ms: args.get("t_start_ms").and_then(|v| v.as_f64()),
                t_end_ms: args.get("t_end_ms").and_then(|v| v.as_f64()),
                reference_channel: args
                    .get("reference_channel")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string()),
                baseline_value: args.get("baseline_value").and_then(|v| v.as_f64()),
                target_value: args.get("target_value").and_then(|v| v.as_f64()),
                sample_limit: args
                    .get("sample_limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    .min(200) as usize,
                client_workspace: Some(workspace_root.to_string_lossy().into_owned()),
            }
        }
        "watch_stats" => {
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
        "tune_propose" => IpcRequest::TunePropose {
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
        "tune_apply" => IpcRequest::TuneApply {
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
        "register_describe" => {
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
        "build_propose" => {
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
                client_workspace: Some(workspace_root.to_string_lossy().into_owned()),
            }
        }
        "build_run" => {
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
                client_workspace: Some(workspace_root.to_string_lossy().into_owned()),
            }
        }
        "flash_plan" => {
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
        "flash_propose" => {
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
        "flash_apply" => {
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
        "trace_read" => IpcRequest::TracePoll {
            session_id: args.get("session_id").and_then(|v| v.as_str()).map(|s| s.to_string()),
            after_seq: args.get("after_seq").and_then(|v| v.as_u64()).unwrap_or(0),
            port_filter: args.get("port").and_then(|v| v.as_u64()).map(|p| p as u8),
            limit: args.get("limit").and_then(|v| v.as_u64()).unwrap_or(200) as usize,
        },
        "register_read" => {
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
        "register_propose_write" => {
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
        "register_write" => {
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
