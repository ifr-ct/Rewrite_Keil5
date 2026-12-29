use crate::protocol::{IpcRequest, IpcResponse};
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[cfg(windows)]
pub async fn send_request(pipe_name: &str, req: &IpcRequest) -> McuResult<IpcResponse> {
    use tokio::net::windows::named_pipe::ClientOptions;

    let mut last_err = None;
    let mut client_opt = None;
    for attempt in 0..8 {
        match ClientOptions::new().open(pipe_name) {
            Ok(c) => {
                client_opt = Some(c);
                break;
            }
            Err(e) if e.raw_os_error() == Some(231) && attempt < 7 => {
                last_err = Some(e);
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }
    let client = client_opt.ok_or_else(|| {
        let msg = last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "unknown pipe error".into());
        McuError::new(
            ErrorCode::ProbeDisconnected,
            FailureStage::Ipc,
            format!("Failed to connect to daemon pipe '{pipe_name}': {msg}"),
            true,
            "Start the daemon with `mcu daemon` first.",
        )
    })?;

    let (reader, mut writer) = tokio::io::split(client);
    let payload = serde_json::to_string(req).map_err(|e| McuError::io(FailureStage::Ipc, e))?;
    writer
        .write_all(payload.as_bytes())
        .await
        .map_err(|e| McuError::io(FailureStage::Ipc, e))?;
    writer
        .write_all(b"\n")
        .await
        .map_err(|e| McuError::io(FailureStage::Ipc, e))?;
    writer
        .flush()
        .await
        .map_err(|e| McuError::io(FailureStage::Ipc, e))?;

    let mut line = String::new();
    let mut lines = BufReader::new(reader);
    lines
        .read_line(&mut line)
        .await
        .map_err(|e| McuError::io(FailureStage::Ipc, e))?;

    serde_json::from_str::<IpcResponse>(&line).map_err(|e| {
        McuError::new(
            ErrorCode::Ipc_parse_fallback(),
            FailureStage::Ipc,
            format!("Malformed daemon response: {e}"),
            false,
            "Check daemon logs.",
        )
    })
}

#[allow(non_snake_case)]
trait ErrExt {
    fn Ipc_parse_fallback() -> ErrorCode {
        ErrorCode::Internal
    }
}
impl ErrExt for ErrorCode {}
