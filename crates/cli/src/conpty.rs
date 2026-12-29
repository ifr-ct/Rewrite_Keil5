#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::io::{self, Read};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    type Handle = *mut c_void;
    type Hpcon = *mut c_void;
    type Bool = i32;
    type Hresult = i32;

    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
    const INFINITE: u32 = 0xFFFF_FFFF;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Coord {
        x: i16,
        y: i16,
    }

    #[repr(C)]
    struct SecurityAttributes {
        n_length: u32,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: Bool,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: Handle,
        h_std_output: Handle,
        h_std_error: Handle,
    }

    #[repr(C)]
    struct StartupInfoExW {
        startup_info: StartupInfoW,
        lp_attribute_list: *mut c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: Handle,
        h_thread: Handle,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreatePipe(
            h_read_pipe: *mut Handle,
            h_write_pipe: *mut Handle,
            lp_pipe_attributes: *const SecurityAttributes,
            n_size: u32,
        ) -> Bool;
        fn CreatePseudoConsole(
            size: Coord,
            h_input: Handle,
            h_output: Handle,
            dw_flags: u32,
            ph_pc: *mut Hpcon,
        ) -> Hresult;
        fn ResizePseudoConsole(hpc: Hpcon, size: Coord) -> Hresult;
        fn ClosePseudoConsole(hpc: Hpcon);
        fn InitializeProcThreadAttributeList(
            lp_attribute_list: *mut c_void,
            dw_attribute_count: u32,
            dw_flags: u32,
            lp_size: *mut usize,
        ) -> Bool;
        fn UpdateProcThreadAttribute(
            lp_attribute_list: *mut c_void,
            dw_flags: u32,
            attribute: usize,
            lp_value: *const c_void,
            cb_size: usize,
            lp_previous_value: *mut c_void,
            lp_return_size: *mut usize,
        ) -> Bool;
        fn DeleteProcThreadAttributeList(lp_attribute_list: *mut c_void);
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *const SecurityAttributes,
            lp_thread_attributes: *const SecurityAttributes,
            b_inherit_handles: Bool,
            dw_creation_flags: u32,
            lp_environment: *const c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *const StartupInfoExW,
            lp_process_information: *mut ProcessInformation,
        ) -> Bool;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> Bool;
        fn WriteFile(
            h_file: Handle,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> Bool;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: Handle, lp_exit_code: *mut u32) -> Bool;
        fn CloseHandle(h_object: Handle) -> Bool;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn path_to_wide_null(p: &Path) -> Vec<u16> {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn safe_close(h: Handle) {
        if !h.is_null() && h != INVALID_HANDLE_VALUE {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
    }

    pub struct ConPtyReader {
        handle: Handle,
    }

    unsafe impl Send for ConPtyReader {}

    impl Read for ConPtyReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.handle.is_null() || self.handle == INVALID_HANDLE_VALUE {
                return Ok(0);
            }
            let mut read_bytes: u32 = 0;
            let to_read = buf.len().min(u32::MAX as usize) as u32;
            let ok = unsafe {
                ReadFile(
                    self.handle,
                    buf.as_mut_ptr(),
                    to_read,
                    &mut read_bytes,
                    null_mut(),
                )
            };
            if ok == 0 {
                let err = io::Error::last_os_error();
                // ERROR_BROKEN_PIPE (109) / ERROR_INVALID_HANDLE (6) = PTY closed normally
                if matches!(err.raw_os_error(), Some(109) | Some(6)) {
                    return Ok(0);
                }
                return Err(err);
            }
            Ok(read_bytes as usize)
        }
    }

    impl Drop for ConPtyReader {
        fn drop(&mut self) {
            safe_close(self.handle);
            self.handle = null_mut();
        }
    }

    pub struct ConPty {
        hpc: Mutex<Hpcon>,
        in_write: Mutex<Handle>,
        out_read: Mutex<Option<ConPtyReader>>,
        h_process: Handle,
        h_thread: Handle,
        pid: u32,
        closed: AtomicBool,
    }

    unsafe impl Send for ConPty {}
    unsafe impl Sync for ConPty {}

    impl ConPty {
        pub fn spawn(shell: &str, cwd: &Path, cols: u16, rows: u16) -> io::Result<Self> {
            let mut pty_in_read: Handle = null_mut();
            let mut pty_in_write: Handle = null_mut();
            let mut pty_out_read: Handle = null_mut();
            let mut pty_out_write: Handle = null_mut();

            unsafe {
                if CreatePipe(&mut pty_in_read, &mut pty_in_write, null(), 0) == 0 {
                    return Err(io::Error::last_os_error());
                }
                if CreatePipe(&mut pty_out_read, &mut pty_out_write, null(), 0) == 0 {
                    safe_close(pty_in_read);
                    safe_close(pty_in_write);
                    return Err(io::Error::last_os_error());
                }

                let size = Coord {
                    x: cols.clamp(2, 500) as i16,
                    y: rows.clamp(2, 200) as i16,
                };
                let mut hpc: Hpcon = null_mut();
                let hr = CreatePseudoConsole(size, pty_in_read, pty_out_write, 0, &mut hpc);
                if hr != 0 || hpc.is_null() {
                    safe_close(pty_in_read);
                    safe_close(pty_in_write);
                    safe_close(pty_out_read);
                    safe_close(pty_out_write);
                    return Err(io::Error::other(
                        format!("CreatePseudoConsole failed: HRESULT 0x{hr:08x}"),
                    ));
                }

                let mut attr_size: usize = 0;
                let _ = InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
                let mut attr_buf = vec![0u64; attr_size.div_ceil(8).max(1)];
                let attr_ptr = attr_buf.as_mut_ptr() as *mut c_void;
                if InitializeProcThreadAttributeList(attr_ptr, 1, 0, &mut attr_size) == 0 {
                    let e = io::Error::last_os_error();
                    ClosePseudoConsole(hpc);
                    safe_close(pty_in_read);
                    safe_close(pty_in_write);
                    safe_close(pty_out_read);
                    safe_close(pty_out_write);
                    return Err(e);
                }

                // Critical Win32 ConPTY rule: pass `hpc` directly as lpValue (NOT &hpc).
                if UpdateProcThreadAttribute(
                    attr_ptr,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
                    hpc as *const c_void,
                    std::mem::size_of::<Hpcon>(),
                    null_mut(),
                    null_mut(),
                ) == 0
                {
                    let e = io::Error::last_os_error();
                    DeleteProcThreadAttributeList(attr_ptr);
                    ClosePseudoConsole(hpc);
                    safe_close(pty_in_read);
                    safe_close(pty_in_write);
                    safe_close(pty_out_read);
                    safe_close(pty_out_write);
                    return Err(e);
                }

                let mut si: StartupInfoExW = std::mem::zeroed();
                si.startup_info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
                // STARTF_USESTDHANDLES with null std handles forces binding to HPCON even from console parents.
                si.startup_info.dw_flags = 0x0000_0100;
                si.lp_attribute_list = attr_ptr;

                let cmd_str = if shell.eq_ignore_ascii_case("cmd") {
                    "cmd.exe /K chcp 65001 >nul"
                } else {
                    "powershell.exe -NoLogo"
                };
                let mut cmd_wide = to_wide_null(cmd_str);
                let cwd_clean = cwd
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_string();
                let cwd_wide = path_to_wide_null(Path::new(&cwd_clean));
                let mut pi: ProcessInformation = std::mem::zeroed();

                let created = CreateProcessW(
                    null(),
                    cmd_wide.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT,
                    null(),
                    cwd_wide.as_ptr(),
                    &si,
                    &mut pi,
                );

                DeleteProcThreadAttributeList(attr_ptr);
                // Close parent-side child pipe ends immediately after CreateProcessW.
                safe_close(pty_in_read);
                safe_close(pty_out_write);

                if created == 0 {
                    let e = io::Error::last_os_error();
                    ClosePseudoConsole(hpc);
                    safe_close(pty_in_write);
                    safe_close(pty_out_read);
                    return Err(e);
                }

                Ok(Self {
                    hpc: Mutex::new(hpc),
                    in_write: Mutex::new(pty_in_write),
                    out_read: Mutex::new(Some(ConPtyReader { handle: pty_out_read })),
                    h_process: pi.h_process,
                    h_thread: pi.h_thread,
                    pid: pi.dw_process_id,
                    closed: AtomicBool::new(false),
                })
            }
        }

        pub fn pid(&self) -> u32 {
            self.pid
        }

        pub fn take_reader(&self) -> Option<ConPtyReader> {
            self.out_read.lock().ok().and_then(|mut g| g.take())
        }

        pub fn write_bytes(&self, data: &[u8]) -> io::Result<()> {
            if self.closed.load(Ordering::SeqCst) || data.is_empty() {
                return Ok(());
            }
            let guard = self.in_write.lock().map_err(|_| {
                io::Error::other("ConPTY stdin lock poisoned")
            })?;
            let handle = *guard;
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "ConPTY stdin closed"));
            }
            let mut offset = 0usize;
            while offset < data.len() {
                let mut written: u32 = 0;
                let chunk = (data.len() - offset).min(u32::MAX as usize) as u32;
                let ok = unsafe {
                    WriteFile(
                        handle,
                        data[offset..].as_ptr(),
                        chunk,
                        &mut written,
                        null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if written == 0 {
                    return Err(io::Error::new(io::ErrorKind::WriteZero, "ConPTY short write"));
                }
                offset += written as usize;
            }
            Ok(())
        }

        pub fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
            if self.closed.load(Ordering::SeqCst) {
                return Ok(());
            }
            let guard = self.hpc.lock().map_err(|_| {
                io::Error::other("ConPTY resize lock poisoned")
            })?;
            let hpc = *guard;
            if hpc.is_null() {
                return Ok(());
            }
            let size = Coord {
                x: cols.clamp(2, 500) as i16,
                y: rows.clamp(2, 200) as i16,
            };
            let hr = unsafe { ResizePseudoConsole(hpc, size) };
            if hr != 0 {
                return Err(io::Error::other(
                    format!("ResizePseudoConsole failed: HRESULT 0x{hr:08x}"),
                ));
            }
            Ok(())
        }

        pub fn wait_exit(&self) -> Option<i32> {
            unsafe {
                let _ = WaitForSingleObject(self.h_process, INFINITE);
                let mut code: u32 = 0;
                if GetExitCodeProcess(self.h_process, &mut code) != 0 {
                    Some(code as i32)
                } else {
                    None
                }
            }
        }

        pub fn close(&self) {
            if self.closed.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Ok(mut w) = self.in_write.lock() {
                safe_close(*w);
                *w = null_mut();
            }
            if let Ok(mut h) = self.hpc.lock() {
                if !(*h).is_null() {
                    unsafe {
                        ClosePseudoConsole(*h);
                    }
                    *h = null_mut();
                }
            }
            if self.pid != 0 {
                let mut cmd = std::process::Command::new("taskkill");
                mcu_engine::hide_console_window(&mut cmd);
                let _ = cmd
                    .args(["/PID", &self.pid.to_string(), "/T", "/F"])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
            safe_close(self.h_thread);
            safe_close(self.h_process);
        }
    }

    impl Drop for ConPty {
        fn drop(&mut self) {
            self.close();
        }
    }
}

#[cfg(windows)]
pub use win::ConPty;

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn conpty_spawns_cmd_and_echoes_with_tty() {
        let pty = Arc::new(ConPty::spawn("cmd", Path::new("."), 80, 24).expect("spawn ConPTY cmd"));
        let mut reader = pty.take_reader().expect("reader");
        let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
        let buf_bg = Arc::clone(&buf);
        let rt = std::thread::spawn(move || {
            let mut tmp = [0u8; 4096];
            loop {
                match reader.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => buf_bg.lock().unwrap().extend_from_slice(&tmp[..n]),
                }
            }
        });

        pty.resize(100, 30).expect("resize ConPTY");
        std::thread::sleep(Duration::from_millis(200));
        pty.write_bytes(b"echo CONPTY_READY_777\r\n").expect("write");

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        while Instant::now() < deadline {
            let s = String::from_utf8_lossy(&buf.lock().unwrap()).into_owned();
            if s.contains("CONPTY_READY_777") {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        pty.close();
        let _ = rt.join();
        let captured = String::from_utf8_lossy(&buf.lock().unwrap()).into_owned();
        assert!(ok, "expected CONPTY_READY_777 in ConPTY output; got {} bytes: {:?}", captured.len(), captured);
    }
}
