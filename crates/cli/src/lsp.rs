use crate::ws::{compute_ws_accept, read_ws_frame, write_ws_frame, WsMessage};
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use mcu_project::{generate_compile_commands, inspect_cmake, inspect_uvprojx};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;

pub const MAX_LSP_MESSAGE_BYTES: usize = 8 * 1024 * 1024; // 8 MB safety cap

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Discovers a usable `clangd` binary on the host machine.
pub fn find_clangd_executable() -> Option<PathBuf> {
    if let Some(env_path) = std::env::var_os("MCU_STUDIO_CLANGD") {
        if !env_path.is_empty() {
            let p = PathBuf::from(env_path);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["clangd.exe", "clangd"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    let fixed_candidates = [
        r"C:\Program Files\LLVM\bin\clangd.exe",
        r"C:\Program Files (x86)\LLVM\bin\clangd.exe",
        r"C:\msys64\ucrt64\bin\clangd.exe",
        r"C:\msys64\mingw64\bin\clangd.exe",
    ];
    for c in fixed_candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }

    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let scoop = PathBuf::from(profile).join("scoop").join("shims").join("clangd.exe");
        if scoop.is_file() {
            return Some(scoop);
        }
    }

    // VS Code clangd extension storage: %APPDATA%\Code\User\globalStorage\llvm-vs-code-extensions.vscode-clangd\install\*\clangd_*\bin\clangd.exe
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let base = PathBuf::from(appdata)
            .join("Code")
            .join("User")
            .join("globalStorage")
            .join("llvm-vs-code-extensions.vscode-clangd");
        if let Some(found) = find_clangd_under(&base, 4) {
            return Some(found);
        }
    }

    // WinGet LLVM packages: %LOCALAPPDATA%\Microsoft\WinGet\Packages\*LLVM*\...\clangd.exe
    if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA") {
        let pkgs = PathBuf::from(local_appdata)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Ok(entries) = std::fs::read_dir(pkgs) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("llvm") || name.contains("clangd") {
                    if let Some(found) = find_clangd_under(&entry.path(), 3) {
                        return Some(found);
                    }
                }
            }
        }
    }

    None
}

fn find_clangd_under(dir: &Path, depth: usize) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let direct = dir.join("clangd.exe");
    if direct.is_file() {
        return Some(direct);
    }
    let bin_direct = dir.join("bin").join("clangd.exe");
    if bin_direct.is_file() {
        return Some(bin_direct);
    }
    if depth == 0 {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_clangd_under(&p, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn fnv1a_64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Ensures a `compile_commands.json` exists for clangd without dirtying the user's repo.
/// If the project already has one in `base_dir`, that directory is reused directly.
pub fn prepare_compile_commands_dir(project_path: &Path, target: Option<&str>) -> McuResult<PathBuf> {
    let is_uvprojx = project_path
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".uvprojx");
    let model = if is_uvprojx {
        inspect_uvprojx(project_path, target)?
    } else {
        inspect_cmake(project_path, target)?
    };

    let base_dir = PathBuf::from(&model.base_dir);
    if base_dir.join("compile_commands.json").is_file() {
        return Ok(base_dir);
    }

    let content = generate_compile_commands(&model, target)?;
    let canon = project_path
        .canonicalize()
        .unwrap_or_else(|_| project_path.to_path_buf());
    let key = format!("{}::{}", canon.to_string_lossy().to_ascii_lowercase(), target.unwrap_or(""));
    let cache_dir = std::env::temp_dir()
        .join("rust-mcu-studio-lsp")
        .join(fnv1a_64_hex(&key));
    std::fs::create_dir_all(&cache_dir).map_err(|e| {
        McuError::new(
            ErrorCode::Internal,
            FailureStage::ProjectInspect,
            format!("Failed to create LSP cache dir: {e}"),
            false,
            "Check temp directory permissions.",
        )
    })?;
    std::fs::write(cache_dir.join("compile_commands.json"), content.as_bytes()).map_err(|e| {
        McuError::new(
            ErrorCode::Internal,
            FailureStage::ProjectInspect,
            format!("Failed to write cached compile_commands.json: {e}"),
            false,
            "Check temp directory permissions.",
        )
    })?;
    Ok(cache_dir)
}

/// Reads a single LSP JSON-RPC message framed with `Content-Length`.
pub async fn read_lsp_message<R: AsyncBufRead + Unpin>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut content_length: Option<usize> = None;
    let mut saw_any_header = false;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            if !saw_any_header {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "EOF while reading LSP headers",
            ));
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        saw_any_header = true;
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                let len = value.trim().parse::<usize>().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "Invalid LSP Content-Length header")
                })?;
                if len > MAX_LSP_MESSAGE_BYTES {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "LSP message exceeds 8 MB limit",
                    ));
                }
                content_length = Some(len);
            }
        }
    }

    let len = content_length.ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "Missing LSP Content-Length header")
    })?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await?;
    Ok(Some(body))
}

/// Writes a single LSP JSON-RPC message framed with `Content-Length`.
pub async fn write_lsp_message<W: AsyncWrite + Unpin>(writer: &mut W, body: &[u8]) -> io::Result<()> {
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body).await?;
    writer.flush().await
}

/// Bidirectional pump between WebSocket frames and LSP `Content-Length` stdio streams.
pub async fn bridge_ws_and_lsp<WSR, WSW, LR, LW>(
    mut ws_reader: WSR,
    mut ws_writer: WSW,
    lsp_stdout: LR,
    mut lsp_stdin: LW,
) -> io::Result<()>
where
    WSR: AsyncRead + Unpin,
    WSW: AsyncWrite + Unpin,
    LR: AsyncRead + Unpin,
    LW: AsyncWrite + Unpin,
{
    let mut lsp_reader = BufReader::new(lsp_stdout);
    loop {
        tokio::select! {
            ws_msg = read_ws_frame(&mut ws_reader) => {
                match ws_msg {
                    Ok(Some(WsMessage::Text(text))) => {
                        if write_lsp_message(&mut lsp_stdin, text.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Ok(Some(WsMessage::Binary(bytes))) => {
                        if write_lsp_message(&mut lsp_stdin, &bytes).await.is_err() {
                            break;
                        }
                    }
                    Ok(Some(WsMessage::Ping(payload))) => {
                        if write_ws_frame(&mut ws_writer, 0x0A, &payload).await.is_err() {
                            break;
                        }
                    }
                    Ok(Some(WsMessage::Pong(_))) => {}
                    Ok(Some(WsMessage::Close)) | Ok(None) | Err(_) => break,
                }
            }
            lsp_msg = read_lsp_message(&mut lsp_reader) => {
                match lsp_msg {
                    Ok(Some(body)) => {
                        if write_ws_frame(&mut ws_writer, 0x01, &body).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }
    Ok(())
}

/// Upgrades an HTTP connection to WebSocket and spawns a scoped `clangd` subprocess.
pub async fn run_clangd_ws_session(
    mut stream: TcpStream,
    ws_key: &str,
    clangd_exe: &Path,
    compile_commands_dir: &Path,
) -> io::Result<()> {
    let accept = compute_ws_accept(ws_key);
    let resp_head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(resp_head.as_bytes()).await?;
    stream.flush().await?;

    let mut cmd = Command::new(clangd_exe);
    cmd.arg(format!("--compile-commands-dir={}", compile_commands_dir.display()))
        .arg("--background-index")
        .arg("--clang-tidy=false")
        .arg("--completion-style=detailed")
        .arg("--header-insertion=never")
        .arg("--query-driver=**/*arm-none-eabi-gcc*,**/*arm-none-eabi-g++*,**/*armclang*")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn()?;
    let lsp_stdin = child.stdin.take().ok_or_else(|| io::Error::other("Missing clangd stdin"))?;
    let lsp_stdout = child.stdout.take().ok_or_else(|| io::Error::other("Missing clangd stdout"))?;

    let (ws_reader, ws_writer) = tokio::io::split(stream);
    let res = bridge_ws_and_lsp(ws_reader, ws_writer, lsp_stdout, lsp_stdin).await;
    let _ = child.kill().await;
    let _ = child.wait().await;
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn write_masked_client_text<W: AsyncWrite + Unpin>(writer: &mut W, text: &str) {
        let payload = text.as_bytes();
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let mut hdr = vec![0x81u8];
        if payload.len() <= 125 {
            hdr.push(0x80 | (payload.len() as u8));
        } else {
            hdr.push(0x80 | 126);
            hdr.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        }
        hdr.extend_from_slice(&mask);
        let mut masked = payload.to_vec();
        for (i, b) in masked.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
        writer.write_all(&hdr).await.unwrap();
        writer.write_all(&masked).await.unwrap();
        writer.flush().await.unwrap();
    }

    #[tokio::test]
    async fn lsp_frame_roundtrip_ascii_and_utf8() {
        let sample = r#"{"jsonrpc":"2.0","id":1,"result":{"msg":"中文注释 ok"}}"#;
        let mut wire = Vec::new();
        write_lsp_message(&mut wire, sample.as_bytes()).await.unwrap();

        // Also test reading with an extra Content-Type header
        let extra = format!(
            "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: {}\r\n\r\n{sample}",
            sample.len()
        );

        let mut r1 = BufReader::new(wire.as_slice());
        let got1 = read_lsp_message(&mut r1).await.unwrap().unwrap();
        assert_eq!(String::from_utf8(got1).unwrap(), sample);
        assert!(read_lsp_message(&mut r1).await.unwrap().is_none());

        let mut r2 = BufReader::new(extra.as_bytes());
        let got2 = read_lsp_message(&mut r2).await.unwrap().unwrap();
        assert_eq!(String::from_utf8(got2).unwrap(), sample);
    }

    #[tokio::test]
    async fn lsp_frame_rejects_oversized_length() {
        let bad = b"Content-Length: 99999999\r\n\r\n{}";
        let mut r = BufReader::new(bad.as_slice());
        let err = read_lsp_message(&mut r).await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn ws_lsp_bridge_roundtrip_over_duplex() {
        let (mut client_ws, server_ws) = tokio::io::duplex(4096);
        let (bridge_lsp_out, mut mock_lsp_out) = tokio::io::duplex(4096);
        let (mut mock_lsp_in, bridge_lsp_in) = tokio::io::duplex(4096);

        let (ws_r, ws_w) = tokio::io::split(server_ws);
        let bridge_task = tokio::spawn(bridge_ws_and_lsp(ws_r, ws_w, bridge_lsp_out, bridge_lsp_in));

        let init_req = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        write_masked_client_text(&mut client_ws, init_req).await;

        let mut lsp_in_reader = BufReader::new(&mut mock_lsp_in);
        let received = read_lsp_message(&mut lsp_in_reader).await.unwrap().unwrap();
        assert_eq!(String::from_utf8(received).unwrap(), init_req);

        let init_resp = r#"{"jsonrpc":"2.0","id":1,"result":{"capabilities":{}}}"#;
        write_lsp_message(&mut mock_lsp_out, init_resp.as_bytes()).await.unwrap();

        let mut hdr = [0u8; 2];
        client_ws.read_exact(&mut hdr).await.unwrap();
        assert_eq!(hdr[0], 0x81);
        assert_eq!(hdr[1] & 0x80, 0); // server frame must be unmasked
        let len = (hdr[1] & 0x7F) as usize;
        let mut buf = vec![0u8; len];
        client_ws.read_exact(&mut buf).await.unwrap();
        assert_eq!(String::from_utf8(buf).unwrap(), init_resp);

        // Close WS side to stop bridge cleanly
        client_ws.write_all(&[0x88, 0x80, 0, 0, 0, 0]).await.unwrap();
        client_ws.flush().await.unwrap();
        bridge_task.await.unwrap().unwrap();
    }
}
