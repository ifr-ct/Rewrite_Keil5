pub mod backend;
pub mod error;
pub mod model;
pub mod state;

pub use backend::*;
pub use error::*;
pub use model::*;
pub use state::*;

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Prevents Windows GUI-subsystem binaries (`windows_subsystem = "windows"`)
/// from flashing a console window when spawning console child processes.
pub fn hide_console_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_console_window_returns_command_ref() {
        let mut cmd = std::process::Command::new("git");
        hide_console_window(&mut cmd).arg("--version");
    }
}
