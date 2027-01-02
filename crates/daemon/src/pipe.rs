use crate::protocol::{IpcRequest, IpcResponse};
use mcu_engine::{
    ErrorCode, FailureStage, FlashOptions, McuError, McuResult, ProbeBackend, TuneRequest,
    WhitelistConfig,
};
use mcu_live::StudioService;
use mcu_probe::SimProbeBackend;
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

#[cfg(windows)]
mod win_sec {
    use std::ffi::c_void;
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    pub struct CurrentUserSecurityAttrs {
        sd: PSECURITY_DESCRIPTOR,
        pub attrs: SECURITY_ATTRIBUTES,
    }

    unsafe impl Send for CurrentUserSecurityAttrs {}

    impl CurrentUserSecurityAttrs {
        pub fn new_current_user_only() -> Option<Self> {
            unsafe {
                let mut token: HANDLE = ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return None;
                }
                let mut needed: u32 = 0;
                let _ = GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
                if needed == 0 {
                    CloseHandle(token);
                    return None;
                }
                let mut buf = vec![0u8; needed as usize];
                if GetTokenInformation(
                    token,
                    TokenUser,
                    buf.as_mut_ptr() as *mut c_void,
                    needed,
                    &mut needed,
                ) == 0
                {
                    CloseHandle(token);
                    return None;
                }
                CloseHandle(token);

                let user = &*(buf.as_ptr() as *const TOKEN_USER);
                let mut sid_str_ptr: *mut u16 = ptr::null_mut();
                if ConvertSidToStringSidW(user.User.Sid, &mut sid_str_ptr) == 0 {
                    return None;
                }
                let mut len = 0usize;
                while *sid_str_ptr.add(len) != 0 {
                    len += 1;
                }
                let sid_str = String::from_utf16_lossy(std::slice::from_raw_parts(sid_str_ptr, len));
                LocalFree(sid_str_ptr as *mut c_void);

                // Protected DACL granting Generic All exclusively to the current user SID
                let sddl = format!("D:P(A;;GA;;;{sid_str})");
                let mut sddl_w: Vec<u16> = sddl.encode_utf16().collect();
                sddl_w.push(0);

                let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_w.as_ptr(),
                    SDDL_REVISION_1,
                    &mut sd,
                    ptr::null_mut(),
                ) == 0
                {
                    return None;
                }

                let attrs = SECURITY_ATTRIBUTES {
                    nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                    lpSecurityDescriptor: sd,
                    bInheritHandle: 0,
                };
                Some(Self { sd, attrs })
            }
        }
    }

    impl Drop for CurrentUserSecurityAttrs {
        fn drop(&mut self) {
            if !self.sd.is_null() {
                unsafe {
                    LocalFree(self.sd);
                }
            }
        }
    }
}

#[cfg(windows)]
pub async fn run_pipe_server(
    pipe_name: &str,
    service: Arc<StudioService>,
    shutdown: Arc<Notify>,
) -> std::io::Result<()> {
    let ws = service.workspace_root().to_path_buf();
    let telemetry = Arc::new(mcu_telemetry::TelemetryManager::with_dirs(
        ws.join(".mcu-studio/recordings"),
        ws.join(".mcu-studio/blackbox"),
    ));
    run_pipe_server_with_telemetry(pipe_name, service, telemetry, shutdown).await
}

#[cfg(windows)]
pub async fn run_pipe_server_with_telemetry(
    pipe_name: &str,
    service: Arc<StudioService>,
    telemetry: Arc<mcu_telemetry::TelemetryManager>,
    shutdown: Arc<Notify>,
) -> std::io::Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let mut first = true;
    loop {
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first);
        first = false;

        let server = if let Some(mut sec) = win_sec::CurrentUserSecurityAttrs::new_current_user_only() {
            unsafe {
                opts.create_with_security_attributes_raw(
                    pipe_name,
                    &mut sec.attrs as *mut _ as *mut std::ffi::c_void,
                )?
            }
        } else {
            opts.create(pipe_name)?
        };

        tokio::select! {
            _ = shutdown.notified() => {
                break;
            }
            res = server.connect() => {
                res?;
                let svc = Arc::clone(&service);
                let tel = Arc::clone(&telemetry);
                let sd = Arc::clone(&shutdown);
                tokio::spawn(async move {
                    let (reader, mut writer) = tokio::io::split(server);
                    let mut lines = BufReader::new(reader).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let resp = match serde_json::from_str::<IpcRequest>(&line) {
                            Ok(IpcRequest::Shutdown) => {
                                sd.notify_one();
                                IpcResponse::ok(serde_json::json!({ "shutting_down": true }))
                            }
                            Ok(req) => dispatch_request_with_telemetry(&svc, &tel, req).await,
                            Err(e) => IpcResponse::err(McuError::new(
                                ErrorCode::InvalidInput,
                                FailureStage::Ipc,
                                format!("Invalid IPC JSON: {e}"),
                                false,
                                "Send valid IpcRequest NDJSON.",
                            )),
                        };
                        if let Ok(encoded) = serde_json::to_string(&resp) {
                            let _ = writer.write_all(encoded.as_bytes()).await;
                            let _ = writer.write_all(b"\n").await;
                            let _ = writer.flush().await;
                        }
                    }
                });
            }
        }
    }
    Ok(())
}

fn make_flash_backend(probe_serial: String, options: &FlashOptions) -> McuResult<Box<dyn ProbeBackend>> {
    if probe_serial.starts_with("sim") || probe_serial.starts_with("SIM") {
        let (sim, _ctrl) = SimProbeBackend::new(probe_serial, [0x00; 16], false);
        Ok(Box::new(sim))
    } else {
        mcu_probe::new_hardware_backend_with_options(
            probe_serial,
            options.protocol.clone(),
            options.speed_khz,
        )
    }
}

pub fn effective_workspace<'a>(service: &'a StudioService, client_workspace: Option<&'a str>) -> &'a Path {
    client_workspace
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new)
        .unwrap_or_else(|| service.workspace_root())
}

async fn dispatch_request(service: &StudioService, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::Ping => IpcResponse::ok(serde_json::json!({ "pong": true })),
        IpcRequest::LiveOpen {
            elf_path,
            probe_serial,
            chip,
            whitelist_path,
            session_id,
            halt_on_connect,
            reset_on_connect,
        } => {
            let whitelist = if let Some(wp) = whitelist_path {
                match WhitelistConfig::load_toml(Path::new(&wp)) {
                    Ok(w) => w,
                    Err(e) => return IpcResponse::err(e),
                }
            } else {
                WhitelistConfig::default()
            };

            let backend: Box<dyn ProbeBackend> = if probe_serial.starts_with("sim") || probe_serial.starts_with("SIM") {
                // Match embedded build ID if ELF contains one
                let build_id = std::fs::read(&elf_path)
                    .ok()
                    .and_then(|b| mcu_symbols::SymbolIndex::from_bytes(&b, elf_path.clone(), "tmp", false).ok())
                    .and_then(|idx| idx.artifact.identity)
                    .map(|id| {
                        let mut arr = [0u8; 16];
                        let n = id.expected_bytes.len().min(16);
                        arr[..n].copy_from_slice(&id.expected_bytes[..n]);
                        arr
                    })
                    .unwrap_or([0x11; 16]);
                let (sim, _ctrl) = SimProbeBackend::new(probe_serial, build_id, true);
                Box::new(sim)
            } else {
                match mcu_probe::new_hardware_backend(probe_serial) {
                    Ok(b) => b,
                    Err(e) => return IpcResponse::err(e),
                }
            };

            match service
                .open_session_with_mode(
                    backend,
                    Path::new(&elf_path),
                    &chip,
                    whitelist,
                    session_id,
                    halt_on_connect,
                    reset_on_connect,
                )
                .await
            {
                Ok(snap) => IpcResponse::ok(snap),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::LiveStatus { session_id } => match service.session_status(session_id.as_deref()).await {
            Ok(s) => IpcResponse::ok(s),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::LiveList => IpcResponse::ok(service.list_sessions().await),
        IpcRequest::LiveClose { session_id } => match service.close_session(session_id.as_deref()).await {
            Ok(()) => IpcResponse::ok(serde_json::json!({ "closed": true })),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::PollOnce { session_id, vars } => match service.poll_once(session_id.as_deref(), &vars).await {
            Ok((batch, bus_reads)) => IpcResponse::ok(serde_json::json!({
                "batch": batch,
                "bus_reads": bus_reads
            })),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::WatchSummary { session_id } => match service.watch_summary(session_id.as_deref()).await {
            Ok(sum) => IpcResponse::ok(sum),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::TunePropose {
            request_id,
            session_id,
            variable,
            expect_raw_bits,
            expect_value,
            new_value,
            mode,
            operator,
            ttl_ms,
            operating_mode,
        } => {
            let tr = TuneRequest {
                request_id,
                session_id,
                variable,
                expect_raw_bits,
                expect_value,
                new_value,
                mode,
                operator,
                grant_id: None,
                operating_mode,
            };
            match service.propose_tune(&tr, ttl_ms.unwrap_or(60_000)).await {
                Ok(g) => IpcResponse::ok(g),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TuneApply {
            request_id,
            session_id,
            variable,
            expect_raw_bits,
            expect_value,
            new_value,
            mode,
            operator,
            grant_id,
            require_grant,
            operating_mode,
        } => {
            let tr = TuneRequest {
                request_id,
                session_id,
                variable,
                expect_raw_bits,
                expect_value,
                new_value,
                mode,
                operator,
                grant_id,
                operating_mode,
            };
            match service.execute_tune(tr, require_grant).await {
                Ok(r) => IpcResponse::ok(r),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::AuthList => IpcResponse::ok(service.list_grants().await),
        IpcRequest::AuthApprove { grant_id, approver } => match service.approve_grant(&grant_id, &approver).await {
            Ok(g) => IpcResponse::ok(g),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::AuthDeny { grant_id, approver } => match service.deny_grant(&grant_id, &approver).await {
            Ok(g) => IpcResponse::ok(g),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::ProjectInspect { path, target, enforce_workspace, client_workspace } => {
            let ws = effective_workspace(service, client_workspace.as_deref());
            let raw_path = Path::new(&path);
            let checked = if enforce_workspace {
                match StudioService::check_path_in_workspace(ws, raw_path) {
                    Ok(p) => p,
                    Err(e) => return IpcResponse::err(e),
                }
            } else {
                raw_path.to_path_buf()
            };
            let res = mcu_project::inspect_project(&checked, target.as_deref());
            match res {
                Ok(m) => IpcResponse::ok(m),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::BuildPropose { project_path, target_or_preset, operator, ttl_ms, client_workspace } => {
            let ws = effective_workspace(service, client_workspace.as_deref());
            let checked = match StudioService::check_path_in_workspace(ws, Path::new(&project_path)) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err(e),
            };
            let is_keil = checked.to_string_lossy().to_ascii_lowercase().ends_with(".uvprojx");
            let is_csolution = mcu_project::is_csolution_path(&checked);
            let disc = if is_keil {
                mcu_project::prepare_uvprojx_build(&checked, Some(&target_or_preset), None).map(|(_, d)| d)
            } else if is_csolution {
                mcu_project::prepare_csolution_build(&checked, Some(&target_or_preset), None).map(|(_, d)| d)
            } else {
                mcu_project::prepare_cmake_build(&checked, &target_or_preset, None).map(|(_, d, _)| d)
            };
            let disc = match disc {
                Ok(d) => d,
                Err(e) => return IpcResponse::err(e),
            };
            let scripts_sha256 = mcu_project::disclosure_scripts_sha256(&disc.scripts);
            match service
                .propose_build(
                    &checked.to_string_lossy(),
                    &target_or_preset,
                    "build",
                    &disc.tool_path,
                    &disc.working_dir,
                    &scripts_sha256,
                    &operator,
                    ttl_ms.unwrap_or(120_000),
                )
                .await
            {
                Ok(g) => IpcResponse::ok(g),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::BuildRun { project_path, target_or_preset, grant_id, client_workspace } => {
            let ws_ref = effective_workspace(service, client_workspace.as_deref());
            let checked = match StudioService::check_path_in_workspace(ws_ref, Path::new(&project_path)) {
                Ok(p) => p,
                Err(e) => return IpcResponse::err(e),
            };
            let checked_str = checked.to_string_lossy().into_owned();
            let is_keil = checked_str.to_ascii_lowercase().ends_with(".uvprojx");
            let is_csolution = mcu_project::is_csolution_path(&checked);
            let disc = if is_keil {
                mcu_project::prepare_uvprojx_build(&checked, Some(&target_or_preset), None).map(|(_, d)| d)
            } else if is_csolution {
                mcu_project::prepare_csolution_build(&checked, Some(&target_or_preset), None).map(|(_, d)| d)
            } else {
                mcu_project::prepare_cmake_build(&checked, &target_or_preset, None).map(|(_, d, _)| d)
            };
            let disc = match disc {
                Ok(d) => d,
                Err(e) => return IpcResponse::err(e),
            };
            let scripts_sha256 = mcu_project::disclosure_scripts_sha256(&disc.scripts);
            let (approved_tool, _approved_wd) = match service
                .consume_build_grant(
                    &grant_id,
                    &checked_str,
                    &target_or_preset,
                    "build",
                    &disc.tool_path,
                    &disc.working_dir,
                    &scripts_sha256,
                )
                .await
            {
                Ok(v) => v,
                Err(e) => return IpcResponse::err(e),
            };
            let ws = ws_ref.to_path_buf();
            let res = tokio::task::spawn_blocking(move || {
                let tool_path = std::path::PathBuf::from(&approved_tool);
                if is_keil {
                    mcu_project::build_uvprojx(&ws, &checked, Some(&target_or_preset), Some(&tool_path), true)
                } else if is_csolution {
                    mcu_project::build_csolution(&ws, &checked, Some(&target_or_preset), Some(&tool_path), mcu_project::BuildMode::Build, true)
                } else {
                    mcu_project::build_cmake(&ws, &checked, &target_or_preset, Some(&tool_path), mcu_project::BuildMode::Build, true)
                }
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::Build, e.to_string(), false, "Retry build.")));
            match res {
                Ok(rec) => IpcResponse::ok(rec),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::RegisterDescribe { svd_path, peripheral, register } => {
            match service.svd_describe(Path::new(&svd_path), &peripheral, &register).await {
                Ok(r) => IpcResponse::ok(r),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::RegisterRead { session_id, svd_path, peripheral, register, is_polling } => {
            match service.svd_read(session_id.as_deref(), Path::new(&svd_path), &peripheral, &register, is_polling).await {
                Ok(v) => IpcResponse::ok(serde_json::json!({ "value": v, "hex": format!("0x{v:08x}") })),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::RegisterProposeWrite { session_id, svd_path, peripheral, register, mask, value, operator, ttl_ms } => {
            match service
                .propose_register_write(
                    session_id.as_deref(),
                    Path::new(&svd_path),
                    &peripheral,
                    &register,
                    mask,
                    value,
                    &operator,
                    ttl_ms.unwrap_or(60_000),
                )
                .await
            {
                Ok(g) => IpcResponse::ok(g),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::RegisterWrite { session_id, svd_path, peripheral, register, mask, value, grant_id, require_grant } => {
            match service
                .svd_write(
                    session_id.as_deref(),
                    Path::new(&svd_path),
                    &peripheral,
                    &register,
                    mask,
                    value,
                    grant_id.as_deref(),
                    require_grant,
                )
                .await
            {
                Ok(()) => IpcResponse::ok(serde_json::json!({ "written": true })),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::WhitelistInfo { session_id } => match service.session_whitelist(session_id.as_deref()).await {
            Ok(w) => IpcResponse::ok(w),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::HistoryDump { session_id, limit } => match service.session_history(session_id.as_deref(), limit).await {
            Ok(h) => IpcResponse::ok(h),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugState { session_id } => match service.debug_state(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugHalt { session_id } => match service.debug_halt(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugReset { session_id, halt } => match service.debug_reset(session_id.as_deref(), halt).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugContinue { session_id } => match service.debug_continue(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugStep { session_id } => match service.debug_step(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugStepIn { session_id, source_level } => match service.debug_step_in(session_id.as_deref(), source_level).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugStepOver { session_id } => match service.debug_step_over(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugStepOut { session_id } => match service.debug_step_out(session_id.as_deref()).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugRunToLine { session_id, file, line } => match service.debug_run_to_line(session_id.as_deref(), &file, line).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugBreakpointSet { session_id, address } => match service.debug_set_breakpoint(session_id.as_deref(), address).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugBreakpointClear { session_id, address } => match service.debug_clear_breakpoint(session_id.as_deref(), address).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugSourceBreakpointSet { session_id, file, line } => match service.debug_set_source_breakpoint(session_id.as_deref(), &file, line).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugSourceBreakpointClear { session_id, file, line } => match service.debug_clear_source_breakpoint(session_id.as_deref(), &file, line).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugBreakpointUpsert { session_id, spec } => match service.debug_upsert_breakpoint(session_id.as_deref(), spec).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugBreakpointToggle { session_id, id, enabled } => match service.debug_toggle_breakpoint(session_id.as_deref(), id, enabled).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugBreakpointRemove { session_id, id, address, clear_all } => match service.debug_remove_breakpoint(session_id.as_deref(), id, address, clear_all).await {
            Ok(snap) => IpcResponse::ok(snap),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugDisassemble { session_id, address, count } => match service.debug_disassemble(session_id.as_deref(), address, count).await {
            Ok(res) => IpcResponse::ok(res),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugReadMemory { session_id, address, length } => match service.debug_read_memory(session_id.as_deref(), address, length).await {
            Ok(res) => IpcResponse::ok(res),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::MemoryReadSafe { session_id, address, length } => match service.read_memory_safe(session_id.as_deref(), address, length).await {
            Ok(res) => IpcResponse::ok(res),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::DebugWriteVariable { session_id, variable, new_value } => match service.debug_write_variable(session_id.as_deref(), &variable, new_value).await {
            Ok(res) => IpcResponse::ok(res),
            Err(e) => IpcResponse::err(e),
        },
        IpcRequest::FlashPlan { elf_path, probe_serial, chip, options } => {
            let backend = match make_flash_backend(probe_serial, &options) {
                Ok(b) => b,
                Err(e) => return IpcResponse::err(e),
            };
            match service.plan_flash_with_options(backend, Path::new(&elf_path), &chip, &options).await {
                Ok(plan) => IpcResponse::ok(plan),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::FlashPropose { elf_path, probe_serial, chip, options, operator, ttl_ms } => {
            let backend = match make_flash_backend(probe_serial, &options) {
                Ok(b) => b,
                Err(e) => return IpcResponse::err(e),
            };
            match service
                .propose_flash(backend, Path::new(&elf_path), &chip, &options, &operator, ttl_ms.unwrap_or(120_000))
                .await
            {
                Ok((grant, plan)) => IpcResponse::ok(serde_json::json!({ "grant": grant, "plan": plan })),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::FlashApply { elf_path, probe_serial, chip, options, operator: _, grant_id, require_grant, confirm } => {
            if require_grant {
                let Some(ref gid) = grant_id.as_deref().filter(|s| !s.is_empty()) else {
                    return IpcResponse::err(McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::FlashApply,
                        "flash.apply requires a locally approved one-time grant_id.",
                        false,
                        "Call flash.propose and approve the grant locally first.",
                    ));
                };
                if let Err(e) = service
                    .consume_flash_grant(gid, &probe_serial, Path::new(&elf_path), &chip, &options)
                    .await
                {
                    return IpcResponse::err(e);
                }
            } else if !confirm {
                return IpcResponse::err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::FlashApply,
                    "Flash apply requires explicit confirmation (confirm=true).",
                    false,
                    "Confirm the download before flashing.",
                ));
            }
            let backend = match make_flash_backend(probe_serial, &options) {
                Ok(b) => b,
                Err(e) => return IpcResponse::err(e),
            };
            match service.apply_flash_with_options(backend, Path::new(&elf_path), &chip, &options).await {
                Ok(res) => IpcResponse::ok(res),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TraceStart { session_id, config } => {
            match service.trace_start(session_id.as_deref(), config).await {
                Ok(st) => IpcResponse::ok(st),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TraceStop { session_id } => {
            match service.trace_stop(session_id.as_deref()).await {
                Ok(st) => IpcResponse::ok(st),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TracePoll { session_id, after_seq, port_filter, limit } => {
            match service.trace_poll(session_id.as_deref(), after_seq, port_filter, limit).await {
                Ok(res) => IpcResponse::ok(res),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::TraceClear { session_id } => {
            match service.trace_clear(session_id.as_deref()).await {
                Ok(()) => IpcResponse::ok(serde_json::json!({ "cleared": true })),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::DbgConfRun { session_id, path, chip, stop_on_error, dry_run } => {
            match service.run_dbgconf(session_id.as_deref(), Path::new(&path), &chip, stop_on_error, dry_run).await {
                Ok(report) => IpcResponse::ok(report),
                Err(e) => IpcResponse::err(e),
            }
        }
        IpcRequest::FlashUv4 { project_path, target, probe_serial, confirm } => {
            if !confirm {
                return IpcResponse::err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::FlashApply,
                    "Keil UV4 flash requires explicit confirmation (confirm=true).",
                    false,
                    "Confirm the download before flashing.",
                ));
            }
            service.prepare_external_flash(probe_serial.as_deref()).await;
            mcu_probe::update_flash_progress(true, "uv4", 0, 0, 0, "Keil UV4 -f downloading...", 0);
            let ws = service.workspace_root().to_path_buf();
            let proj = Path::new(&project_path).to_path_buf();
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::flash_uv4(&ws, &proj, target.as_deref(), None)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::FlashApply, e.to_string(), false, "Retry flash.")));
            match res {
                Ok((ok, exit_code, desc, raw_log, duration_ms)) => {
                    if ok {
                        mcu_probe::update_flash_progress(false, "done", 0, 0, 100, "UV4 Complete", duration_ms);
                        IpcResponse::ok(mcu_engine::FlashResult {
                            verified: true,
                            reset_issued: true,
                            bytes_written: 0,
                            duration_ms,
                            flm_algorithm: None,
                            dbgconf_report: None,
                            timings: None,
                            backend: Some("uv4".into()),
                            log: Some(raw_log),
                        })
                    } else {
                        mcu_probe::update_flash_progress(false, "error", 0, 0, 0, desc.clone(), duration_ms);
                        IpcResponse::err(
                            McuError::new(
                                ErrorCode::IoError,
                                FailureStage::FlashApply,
                                format!("UV4 flash failed (exit={exit_code:?}): {desc}"),
                                false,
                                "Check probe connection and Keil Flash Download settings.",
                            )
                            .with_details(serde_json::json!({ "exit_code": exit_code, "log": raw_log })),
                        )
                    }
                }
                Err(e) => {
                    mcu_probe::update_flash_progress(false, "error", 0, 0, 0, e.message.clone(), 0);
                    IpcResponse::err(e)
                }
            }
        }
        IpcRequest::FlashErase { probe_serial, chip, confirm } => {
            if !confirm {
                return IpcResponse::err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::FlashApply,
                    "Flash erase requires explicit confirmation.",
                    false,
                    "Pass confirm=true after user confirmation.",
                ));
            }
            let backend: Box<dyn ProbeBackend> = if probe_serial.starts_with("sim") || probe_serial.starts_with("SIM") {
                let (sim, _ctrl) = SimProbeBackend::new(probe_serial, [0x00; 16], false);
                Box::new(sim)
            } else {
                match mcu_probe::new_hardware_backend(probe_serial) {
                    Ok(b) => b,
                    Err(e) => return IpcResponse::err(e),
                }
            };
            mcu_probe::update_flash_progress(true, "erase", 0, 0, 0, format!("Erasing {chip}..."), 0);
            match service.erase_flash(backend, &chip).await {
                Ok(res) => {
                    mcu_probe::update_flash_progress(false, "done", 0, 0, 100, "Erase Complete", res.duration_ms);
                    IpcResponse::ok(res)
                }
                Err(e) => {
                    mcu_probe::update_flash_progress(false, "error", 0, 0, 0, e.message.clone(), 0);
                    IpcResponse::err(e)
                }
            }
        }
        IpcRequest::FlashProgress => IpcResponse::ok(mcu_probe::get_flash_progress()),
        IpcRequest::ScopeStatus { .. }
        | IpcRequest::ScopeCapture { .. }
        | IpcRequest::ScopeMeasure { .. }
        | IpcRequest::ScopeSetChannels { .. }
        | IpcRequest::ScopeSetFingerprint { .. }
        | IpcRequest::ScopeConnect { .. }
        | IpcRequest::ScopeDisconnect => IpcResponse::err(McuError::new(
            ErrorCode::Internal,
            FailureStage::Ipc,
            "Telemetry manager not attached to this IPC dispatcher.",
            false,
            "Use run_pipe_server_with_telemetry.",
        )),
        IpcRequest::Shutdown => IpcResponse::ok(serde_json::json!({ "shutting_down": true })),
    }
}

async fn dispatch_request_with_telemetry(
    service: &StudioService,
    telemetry: &mcu_telemetry::TelemetryManager,
    req: IpcRequest,
) -> IpcResponse {
    match req {
        IpcRequest::ScopeStatus { recent_limit } => {
            let status = telemetry.status().await;
            let channels = telemetry.get_channels().await;
            let recent_recordings = telemetry.list_recordings(recent_limit);
            IpcResponse::ok(serde_json::json!({
                "status": status,
                "channels": channels,
                "recent_recordings": recent_recordings,
            }))
        }
        IpcRequest::ScopeCapture {
            channels,
            duration_ms,
            sample_preview_limit,
        } => match telemetry
            .capture_window(channels, duration_ms, sample_preview_limit)
            .await
        {
            Ok(report) => IpcResponse::ok(report),
            Err(msg) => {
                let code = if msg.contains("No active telemetry session") {
                    ErrorCode::ProbeDisconnected
                } else if msg.contains("not found") {
                    ErrorCode::NotFound
                } else {
                    ErrorCode::InvalidInput
                };
                IpcResponse::err(McuError::new(
                    code,
                    FailureStage::Mcp,
                    msg,
                    false,
                    "Ensure the oscilloscope is connected and requested channel names exist.",
                ))
            }
        },
        IpcRequest::ScopeMeasure {
            record_id,
            csv_path,
            channels,
            t_start_ms,
            t_end_ms,
            reference_channel,
            baseline_value,
            target_value,
            sample_limit,
            client_workspace,
        } => {
            let ws = effective_workspace(service, client_workspace.as_deref());
            let path = if let Some(raw_csv) = csv_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                match StudioService::check_path_in_workspace(ws, Path::new(raw_csv)) {
                    Ok(p) => p,
                    Err(e) => return IpcResponse::err(e),
                }
            } else if let Some(rid) = record_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !mcu_telemetry::is_valid_record_id(rid) {
                    return IpcResponse::err(McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::Mcp,
                        format!("Invalid record_id '{rid}'."),
                        false,
                        "Provide a valid record_id containing only letters, digits, '_' or '-'.",
                    ));
                }
                match telemetry.resolve_recording_path(rid) {
                    Ok(p) => p,
                    Err(msg) => {
                        let fallback = ws
                            .join(".mcu-studio")
                            .join("recordings")
                            .join(format!("{rid}.csv"));
                        if fallback.is_file() {
                            fallback
                        } else {
                            return IpcResponse::err(McuError::new(
                                ErrorCode::NotFound,
                                FailureStage::Mcp,
                                msg,
                                false,
                                "Call scope_status to list available recordings.",
                            ));
                        }
                    }
                }
            } else {
                return IpcResponse::err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::Mcp,
                    "Either record_id or csv_path is required.",
                    false,
                    "Pass record_id from scope.capture/scope.status or a workspace csv_path.",
                ));
            };

            let replay = match mcu_telemetry::load_telemetry_csv(&path) {
                Ok(r) => r,
                Err(msg) => {
                    return IpcResponse::err(McuError::new(
                        ErrorCode::NotFound,
                        FailureStage::Mcp,
                        msg,
                        false,
                        "Check that the CSV recording exists and is readable.",
                    ));
                }
            };
            match mcu_telemetry::measure_replay(
                &replay,
                &mcu_telemetry::MeasureRequest {
                    channels,
                    t_start_ms,
                    t_end_ms,
                    reference_channel,
                    baseline_value,
                    target_value,
                    sample_limit,
                },
            ) {
                Ok(report) => IpcResponse::ok(report),
                Err(msg) => IpcResponse::err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::Mcp,
                    msg,
                    false,
                    "Check interval bounds and channel names against the recording.",
                )),
            }
        }
        IpcRequest::ScopeSetChannels { channels } => {
            let saved = telemetry.set_channels(channels).await;
            IpcResponse::ok(serde_json::json!({
                "channels": saved,
                "generation": telemetry.generation(),
            }))
        }
        IpcRequest::ScopeSetFingerprint { fingerprint } => {
            telemetry.set_fingerprint(fingerprint).await;
            IpcResponse::ok(serde_json::json!({
                "axon_fingerprint": fingerprint,
            }))
        }
        IpcRequest::ScopeConnect {
            source,
            port,
            baud,
            mode,
            channel_count,
            demo_hz,
            udp_bind,
            udp_remote,
        } => match telemetry
            .connect(
                source,
                port,
                baud,
                mode,
                channel_count,
                demo_hz,
                udp_bind,
                udp_remote,
            )
            .await
        {
            Ok(st) => IpcResponse::ok(st),
            Err(msg) => IpcResponse::err(McuError::new(
                ErrorCode::IoError,
                FailureStage::Ipc,
                msg,
                false,
                "Check telemetry source configuration.",
            )),
        },
        IpcRequest::ScopeDisconnect => {
            telemetry.disconnect().await;
            IpcResponse::ok(telemetry.status().await)
        }
        other => dispatch_request(service, other).await,
    }
}
