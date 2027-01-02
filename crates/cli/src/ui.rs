use mcu_daemon::{run_pipe_server_with_telemetry, send_request, IpcRequest, IpcResponse};
use mcu_engine::{
    now_unix_ms, BuildRecord, ErrorCode, FailureStage, McuError, MemoryRegionKind, SampleBatch,
    TuneMode,
};
use mcu_live::svd::SvdDatabase;
use mcu_live::StudioService;
use mcu_project::{
    collect_folder_files, generate_compile_commands, parse_cpp_file_symbols, search_files,
    BuildMode, CppIndex, SearchOptions, TargetOptions,
};
use mcu_symbols::SymbolIndex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify};

const INDEX_HTML: &str = include_str!("../ui/index.html");
const APP_CSS: &str = include_str!("../ui/app.css");
const APP_JS: &str = include_str!("../ui/app.js");
const XTERM_JS: &str = include_str!("../ui/vendor/xterm.js");
const XTERM_CSS: &str = include_str!("../ui/vendor/xterm.css");
const XTERM_FIT_JS: &str = include_str!("../ui/vendor/xterm-addon-fit.js");
const MONACO_JS: &[u8] = include_bytes!("../ui/vendor/monaco/monaco.bundle.js");
const MONACO_CSS: &[u8] = include_bytes!("../ui/vendor/monaco/monaco.bundle.css");
const MONACO_WORKER_JS: &[u8] = include_bytes!("../ui/vendor/monaco/editor.worker.js");
const MONACO_CODICON_TTF: &[u8] = include_bytes!("../ui/vendor/monaco/codicon.ttf");
const SETI_WOFF: &[u8] = include_bytes!("../ui/vendor/seti/seti.woff");
const SETI_THEME_JSON: &[u8] = include_bytes!("../ui/vendor/seti/vs-seti-icon-theme.json");
const UPLOT_JS: &[u8] = include_bytes!("../ui/vendor/uplot/uPlot.iife.min.js");
const UPLOT_CSS: &[u8] = include_bytes!("../ui/vendor/uplot/uPlot.min.css");
const AXON_SCOPE_JS: &[u8] = include_bytes!("../ui/vendor/axon/scope.js");
const AXON_SCOPE_CSS: &[u8] = include_bytes!("../ui/vendor/axon/scope.css");

type SymbolCacheMap = HashMap<String, (Option<SystemTime>, Arc<SymbolIndex>)>;
type SvdCacheMap = HashMap<String, (Option<SystemTime>, Arc<SvdDatabase>)>;

enum PathAccess {
    Allowed(PathBuf),
    MissingInRoot(PathBuf),
    OutsideRoot,
}

fn gen_session_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mixed = nanos ^ (pid << 48) ^ 0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c834u128;
    format!("{mixed:032x}")
}

fn file_mtime_ms(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

async fn stat_project_paths(state: &UiState, paths: &[String]) -> Vec<serde_json::Value> {
    let mut entries = Vec::with_capacity(paths.len());
    for raw_path in paths {
        match state.check_read_access(Path::new(raw_path)).await {
            PathAccess::Allowed(safe_path) => {
                let exists = safe_path.is_file();
                let mtime_ms = if exists { file_mtime_ms(&safe_path) } else { None };
                entries.push(json!({
                    "path": raw_path,
                    "exists": exists,
                    "mtime_ms": mtime_ms,
                }));
            }
            PathAccess::MissingInRoot(_) => {
                entries.push(json!({
                    "path": raw_path,
                    "exists": false,
                    "mtime_ms": null,
                }));
            }
            PathAccess::OutsideRoot => {
                entries.push(json!({
                    "path": raw_path,
                    "exists": false,
                    "mtime_ms": null,
                    "denied": true,
                }));
            }
        }
    }
    entries
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    let clean = Path::new(stripped);
    let mut out = PathBuf::new();
    for c in clean.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    return None;
                }
                out.pop();
            }
            other => out.push(other),
        }
    }
    Some(out)
}

fn canonicalize_with_missing_tail(target: &Path) -> Option<(PathBuf, bool)> {
    let normalized = normalize_lexical(target)?;
    if normalized.exists() {
        return normalized.canonicalize().ok().map(|c| (c, true));
    }
    let mut missing = Vec::new();
    let mut cur = normalized.as_path();
    while !cur.exists() {
        let name = cur.file_name()?;
        missing.push(name.to_os_string());
        cur = cur.parent()?;
    }
    let mut base = cur.canonicalize().ok()?;
    for seg in missing.into_iter().rev() {
        base.push(seg);
    }
    Some((base, false))
}

const MAX_TERM_BUF_BYTES: usize = 512 * 1024;

struct TermOutputBuf {
    bytes: Vec<u8>,
    base_offset: usize,
    exited: bool,
    exit_code: Option<i32>,
}

impl TermOutputBuf {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(4096),
            base_offset: 0,
            exited: false,
            exit_code: None,
        }
    }

    fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > MAX_TERM_BUF_BYTES {
            let drop_n = self.bytes.len() - MAX_TERM_BUF_BYTES;
            self.bytes.drain(0..drop_n);
            self.base_offset = self.base_offset.saturating_add(drop_n);
        }
    }

    fn read_from(&self, offset: usize) -> (String, usize) {
        let end = self.base_offset.saturating_add(self.bytes.len());
        let start = offset.max(self.base_offset).min(end);
        let rel = start.saturating_sub(self.base_offset);
        let text = String::from_utf8_lossy(&self.bytes[rel..]).into_owned();
        (text, end)
    }

    fn clear(&mut self) -> usize {
        self.base_offset = self.base_offset.saturating_add(self.bytes.len());
        self.bytes.clear();
        self.base_offset
    }
}

struct UiTerminalSession {
    term_id: String,
    shell: String,
    title: std::sync::Mutex<String>,
    cwd: String,
    pid: u32,
    pty: Arc<crate::conpty::ConPty>,
    output: Arc<std::sync::Mutex<TermOutputBuf>>,
    broadcast_tx: tokio::sync::broadcast::Sender<Vec<u8>>,
}

impl Drop for UiTerminalSession {
    fn drop(&mut self) {
        self.pty.close();
    }
}

struct UiBuildJob {
    job_id: String,
    log_file: PathBuf,
    started_instant: Instant,
    running: bool,
    child_pid: Option<u32>,
    cancelled: bool,
    record: Option<BuildRecord>,
    error: Option<McuError>,
}

struct HttpRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub supported: bool,
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub notes: Option<String>,
}

pub trait AppUpdater: Send + Sync {
    fn check(&self) -> Pin<Box<dyn Future<Output = Result<UpdateCheckResult, String>> + Send + '_>>;
    fn install(&self) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>>;
}

pub struct UiState {
    pub pipe_name: String,
    pub workspace_root: PathBuf,
    pub session_token: String,
    active_project_root: Mutex<Option<PathBuf>>,
    pack_index_cache: Mutex<Option<(Instant, Vec<mcu_project::PackCatalogEntry>)>>,
    allowed_roots: Mutex<Vec<PathBuf>>,
    write_roots: Mutex<Vec<PathBuf>>,
    symbol_cache: Mutex<SymbolCacheMap>,
    svd_cache: Mutex<SvdCacheMap>,
    cpp_index_cache: Mutex<HashMap<String, Arc<CppIndex>>>,
    build_jobs: Mutex<HashMap<String, Arc<Mutex<UiBuildJob>>>>,
    terminals: Mutex<HashMap<String, Arc<UiTerminalSession>>>,
    icon_themes: Mutex<HashMap<String, crate::icon_themes::RegisteredIconTheme>>,
    telemetry: Arc<mcu_telemetry::TelemetryManager>,
    updater: Mutex<Option<Arc<dyn AppUpdater>>>,
}

impl UiState {
    pub fn new(pipe_name: String, workspace_root: PathBuf) -> Self {
        let ws = workspace_root.canonicalize().unwrap_or_else(|_| workspace_root.clone());
        let initial_themes: HashMap<String, crate::icon_themes::RegisteredIconTheme> =
            crate::icon_themes::discover_icon_themes(&ws)
                .into_iter()
                .map(|t| (t.id.clone(), t))
                .collect();
        let telemetry_rec_dir = workspace_root.join(".mcu-studio/recordings");
        let telemetry_bb_dir = workspace_root.join(".mcu-studio/blackbox");
        Self {
            pipe_name,
            workspace_root,
            session_token: gen_session_token(),
            active_project_root: Mutex::new(None),
            pack_index_cache: Mutex::new(None),
            allowed_roots: Mutex::new(vec![ws.clone()]),
            write_roots: Mutex::new(vec![ws]),
            symbol_cache: Mutex::new(HashMap::new()),
            svd_cache: Mutex::new(HashMap::new()),
            cpp_index_cache: Mutex::new(HashMap::new()),
            build_jobs: Mutex::new(HashMap::new()),
            terminals: Mutex::new(HashMap::new()),
            icon_themes: Mutex::new(initial_themes),
            telemetry: Arc::new(mcu_telemetry::TelemetryManager::with_dirs(
                telemetry_rec_dir,
                telemetry_bb_dir,
            )),
            updater: Mutex::new(None),
        }
    }

    async fn refresh_icon_themes(&self) -> Vec<crate::icon_themes::IconThemeSummary> {
        let ws = self.workspace_root.clone();
        let discovered = tokio::task::spawn_blocking(move || crate::icon_themes::discover_icon_themes(&ws))
            .await
            .unwrap_or_default();
        let summaries: Vec<_> = discovered.iter().map(crate::icon_themes::IconThemeSummary::from).collect();
        let mut map = self.icon_themes.lock().await;
        map.clear();
        for t in discovered {
            map.insert(t.id.clone(), t);
        }
        summaries
    }

    async fn resolve_git_dir(&self, req_path: Option<&str>, writable: bool) -> Result<PathBuf, (u16, Value)> {
        if let Some(raw) = req_path.map(str::trim).filter(|s| !s.is_empty()) {
            let p = Path::new(raw);
            let allowed = if writable {
                self.is_write_allowed(p).await
            } else {
                self.is_path_allowed(p).await
            };
            let Some(safe) = allowed else {
                return Err((403, json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Repository path is outside allowed roots." }
                })));
            };
            return Ok(if safe.is_file() {
                safe.parent().unwrap_or(&safe).to_path_buf()
            } else {
                safe
            });
        }
        if let Some(root) = self.active_project_root.lock().await.clone() {
            return Ok(root);
        }
        Ok(self.workspace_root.clone())
    }

    async fn get_or_build_cpp_index(
        &self,
        project_path: &str,
        target: Option<&str>,
        force_rebuild: bool,
    ) -> mcu_engine::McuResult<Arc<CppIndex>> {
        let key = format!("{}::{}", project_path, target.unwrap_or(""));
        if !force_rebuild {
            let cache = self.cpp_index_cache.lock().await;
            if let Some(idx) = cache.get(&key) {
                return Ok(Arc::clone(idx));
            }
        }
        let p = PathBuf::from(project_path);
        let tgt_owned = target.map(|s| s.to_string());
        let model = tokio::task::spawn_blocking(move || {
            mcu_project::inspect_project(&p, tgt_owned.as_deref())
        })
        .await
        .map_err(|e| McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "Retry indexing."))??;

        let base_dir = PathBuf::from(&model.base_dir);
        self.add_allowed_root(&base_dir).await;
        if let Some(parent) = base_dir.parent() {
            self.add_allowed_root(parent).await;
        }
        let Some(tgt) = model.targets.first() else {
            return Err(McuError::new(ErrorCode::NotFound, FailureStage::ProjectInspect, "No target found for C/C++ indexing.", false, "Check project target."));
        };
        let mut inc_dirs: Vec<String> = Vec::new();
        for inc in &tgt.include_paths {
            let ip = Path::new(inc);
            if ip.is_dir() {
                self.add_allowed_root(ip).await;
                inc_dirs.push(inc.clone());
            }
        }
        let src_files: Vec<String> = tgt.files.iter().map(|f| f.resolved_path.clone()).collect();
        let idx = tokio::task::spawn_blocking(move || CppIndex::build(&base_dir, &src_files, &inc_dirs))
            .await
            .map_err(|e| McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "Retry indexing."))?;
        let arc = Arc::new(idx);
        self.cpp_index_cache.lock().await.insert(key, Arc::clone(&arc));
        Ok(arc)
    }

    async fn load_svd_cached(&self, svd_path: &Path) -> mcu_engine::McuResult<Arc<SvdDatabase>> {
        let key = svd_path.to_string_lossy().into_owned();
        let mtime = std::fs::metadata(svd_path).and_then(|m| m.modified()).ok();
        {
            let cache = self.svd_cache.lock().await;
            if let Some((cached_mtime, db)) = cache.get(&key) {
                if *cached_mtime == mtime {
                    return Ok(Arc::clone(db));
                }
            }
        }
        let path_buf = svd_path.to_path_buf();
        let db = tokio::task::spawn_blocking(move || SvdDatabase::load_file(&path_buf))
            .await
            .map_err(|e| {
                McuError::new(
                    ErrorCode::Internal,
                    FailureStage::RegisterGuard,
                    e.to_string(),
                    false,
                    "Retry SVD loading.",
                )
            })??;
        let arc = Arc::new(db);
        self.svd_cache
            .lock()
            .await
            .insert(key, (mtime, Arc::clone(&arc)));
        Ok(arc)
    }

    async fn add_allowed_root(&self, dir: &Path) {
        let Ok(canon) = dir.canonicalize() else {
            return;
        };
        let mut roots = self.allowed_roots.lock().await;
        if !roots.iter().any(|r| r == &canon) {
            roots.push(canon);
        }
    }

    async fn add_write_root(&self, dir: &Path) {
        let Ok(canon) = dir.canonicalize() else {
            return;
        };
        let mut roots = self.write_roots.lock().await;
        if !roots.iter().any(|r| r == &canon) {
            roots.push(canon);
        }
    }

    async fn check_read_access(&self, target: &Path) -> PathAccess {
        let Some((canon, exists)) = canonicalize_with_missing_tail(target) else {
            return PathAccess::OutsideRoot;
        };
        let roots = self.allowed_roots.lock().await;
        if roots.iter().any(|r| canon.starts_with(r)) {
            if exists {
                PathAccess::Allowed(canon)
            } else {
                PathAccess::MissingInRoot(canon)
            }
        } else {
            PathAccess::OutsideRoot
        }
    }

    async fn check_write_access(&self, target: &Path) -> PathAccess {
        let Some((canon, exists)) = canonicalize_with_missing_tail(target) else {
            return PathAccess::OutsideRoot;
        };
        let roots = self.write_roots.lock().await;
        if roots.iter().any(|r| canon.starts_with(r)) {
            if exists {
                PathAccess::Allowed(canon)
            } else {
                PathAccess::MissingInRoot(canon)
            }
        } else {
            PathAccess::OutsideRoot
        }
    }

    async fn is_path_allowed(&self, target: &Path) -> Option<PathBuf> {
        match self.check_read_access(target).await {
            PathAccess::Allowed(p) => Some(p),
            _ => None,
        }
    }

    async fn is_write_allowed(&self, target: &Path) -> Option<PathBuf> {
        match self.check_write_access(target).await {
            PathAccess::Allowed(p) => Some(p),
            _ => None,
        }
    }

    async fn load_symbols_cached(&self, elf_path: &Path) -> mcu_engine::McuResult<Arc<SymbolIndex>> {
        let key = elf_path.to_string_lossy().into_owned();
        let mtime = std::fs::metadata(elf_path).and_then(|m| m.modified()).ok();
        {
            let cache = self.symbol_cache.lock().await;
            if let Some((cached_mtime, idx)) = cache.get(&key) {
                if *cached_mtime == mtime {
                    return Ok(Arc::clone(idx));
                }
            }
        }
        let path_buf = elf_path.to_path_buf();
        let idx = tokio::task::spawn_blocking(move || {
            SymbolIndex::from_file(&path_buf, "ui-inspect", false)
        })
        .await
        .map_err(|e| McuError::new(ErrorCode::Internal, FailureStage::SymbolResolve, e.to_string(), false, "Retry symbol loading."))??;
        let arc = Arc::new(idx);
        self.symbol_cache
            .lock()
            .await
            .insert(key, (mtime, Arc::clone(&arc)));
        Ok(arc)
    }
}

async fn prepare_ui_server(pipe_name: String, port: u16) -> Result<(TcpListener, Arc<UiState>, String), String> {
    let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let state = Arc::new(UiState::new(pipe_name.clone(), workspace_root));

    // Reuse existing daemon if running on the named pipe; otherwise host one in-process.
    let daemon_running = matches!(
        send_request(&pipe_name, &IpcRequest::Ping).await,
        Ok(resp) if resp.ok
    );
    if !daemon_running {
        let service = Arc::new(StudioService::with_workspace_root(
            Some(state.workspace_root.join(".mcu-studio/audit.jsonl")),
            state.workspace_root.clone(),
        ));
        let telemetry = Arc::clone(&state.telemetry);
        let shutdown = Arc::new(Notify::new());
        let pipe_clone = pipe_name.clone();
        tokio::spawn(async move {
            #[cfg(windows)]
            if let Err(e) = run_pipe_server_with_telemetry(&pipe_clone, service, telemetry, shutdown).await {
                eprintln!("embedded daemon error: {e}");
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        eprintln!("Started embedded Rust MCU Studio daemon on {pipe_name}");
    } else {
        eprintln!("Attached to existing daemon on {pipe_name}");
    }

    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("Failed to bind 127.0.0.1:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let url = format!("http://127.0.0.1:{}", addr.port());
    Ok((listener, state, url))
}

#[derive(Clone)]
pub struct EmbeddedUiHandle {
    pipe_name: String,
    state: Arc<UiState>,
}

impl EmbeddedUiHandle {
    pub async fn set_updater(&self, updater: Arc<dyn AppUpdater>) {
        *self.state.updater.lock().await = Some(updater);
    }

    pub async fn shutdown(&self) {
        self.state.telemetry.shutdown().await;
        let _ = send_request(
            &self.pipe_name,
            &IpcRequest::LiveClose { session_id: None },
        )
        .await;

        let jobs: Vec<Arc<Mutex<UiBuildJob>>> = {
            let map = self.state.build_jobs.lock().await;
            map.values().cloned().collect()
        };
        for job in jobs {
            let pid_opt = {
                let mut g = job.lock().await;
                if g.running {
                    g.cancelled = true;
                    g.child_pid
                } else {
                    None
                }
            };
            if let Some(pid) = pid_opt {
                #[cfg(windows)]
                {
                    let mut cmd = Command::new("taskkill");
                    mcu_engine::hide_console_window(&mut cmd);
                    let _ = cmd
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .output();
                }
                #[cfg(not(windows))]
                {
                    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
                }
            }
        }
    }
}

pub async fn start_embedded_ui_server(
    pipe_name: String,
    port: u16,
) -> Result<(String, EmbeddedUiHandle), String> {
    let (listener, state, url) = prepare_ui_server(pipe_name.clone(), port).await?;
    let handle = EmbeddedUiHandle {
        pipe_name,
        state: Arc::clone(&state),
    };
    println!("Rust MCU Studio IDE listening at {url}");
    tokio::spawn(async move {
        serve_listener(listener, state).await;
    });
    Ok((url, handle))
}

pub async fn run_ui_server(pipe_name: String, port: u16, open_browser: bool) -> Result<(), String> {
    let (listener, state, url) = prepare_ui_server(pipe_name, port).await?;
    println!("Rust MCU Studio IDE listening at {url}");

    if open_browser {
        #[cfg(windows)]
        {
            let mut cmd = std::process::Command::new("cmd");
            mcu_engine::hide_console_window(&mut cmd);
            let _ = cmd.args(["/C", "start", "", &url]).spawn();
        }
    }

    serve_listener(listener, state).await;
    Ok(())
}

pub async fn serve_listener(listener: TcpListener, state: Arc<UiState>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            break;
        };
        let _ = stream.set_nodelay(true);
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let _ = handle_connection(stream, st).await;
        });
    }
}

fn encode_axsc_packet(
    gen: u32,
    samples: &[mcu_telemetry::TelemetrySamplePoint],
    out: &mut Vec<u8>,
) -> bool {
    if samples.is_empty() {
        return false;
    }
    let cols = samples[0].values.len().min(255);
    if cols == 0 {
        return false;
    }
    let rows = samples.len().min(u16::MAX as usize);
    out.clear();
    out.extend_from_slice(&0x4353_5841u32.to_le_bytes()); // 'AXSC'
    out.extend_from_slice(&gen.to_le_bytes());
    out.extend_from_slice(&(rows as u16).to_le_bytes());
    out.push(cols as u8);
    out.push(0u8); // flags: live
    for s in &samples[..rows] {
        out.extend_from_slice(&s.t_ms.to_le_bytes());
        for c in 0..cols {
            let v = s.values.get(c).copied().unwrap_or(f32::NAN);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    true
}

async fn read_http_request(stream: &mut TcpStream) -> Option<HttpRequest> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end - 4]);
    let mut lines = header_str.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > 4 * 1024 * 1024 {
        return None;
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);
    Some(HttpRequest { method, target, headers, body })
}

fn is_valid_local_host(host: &str) -> bool {
    let h = host.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
    h == "127.0.0.1" || h == "localhost"
}

fn is_valid_local_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("http://") else {
        return false;
    };
    is_valid_local_host(rest)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

async fn write_http(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn write_json(stream: &mut TcpStream, status: u16, value: &Value) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        _ => "Internal Server Error",
    };
    let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    write_http(stream, status, reason, "application/json; charset=utf-8", &[], &bytes).await
}

fn write_ipc_resp_status(resp: &IpcResponse) -> u16 {
    if resp.ok {
        200
    } else {
        400
    }
}

fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                    if let Ok(b) = u8::from_str_radix(hex, 16) {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
                out.push(bytes[i]);
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn check_tool_path(name: &str) -> String {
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
    if name == "clangd" {
        return crate::lsp::find_clangd_executable()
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

async fn handle_connection(mut stream: TcpStream, state: Arc<UiState>) -> std::io::Result<()> {
    let Some(req) = read_http_request(&mut stream).await else {
        return Ok(());
    };
    let HttpRequest { method, target, headers, body } = req;

    // Host header check (prevents DNS rebinding against localhost server)
    if let Some(host) = headers.get("host") {
        if !is_valid_local_host(host) {
            return write_json(&mut stream, 403, &json!({
                "ok": false,
                "error": { "code": "UNAUTHORIZED", "message": "Invalid Host header." }
            })).await;
        }
    }
    // Origin header check (blocks cross-origin browser requests)
    if let Some(origin) = headers.get("origin") {
        if !is_valid_local_origin(origin) {
            return write_json(&mut stream, 403, &json!({
                "ok": false,
                "error": { "code": "UNAUTHORIZED", "message": "Cross-origin request denied." }
            })).await;
        }
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target.as_str(), ""),
    };

    // Static assets (inject per-server session token into HTML)
    if method == "GET" {
        match path {
            "/" | "/index.html" => {
                let meta_tag = format!("<meta name=\"mcu-studio-token\" content=\"{}\">", state.session_token);
                let html = INDEX_HTML.replace("<meta name=\"color-scheme\" content=\"dark light\">", &format!("<meta name=\"color-scheme\" content=\"dark light\">\n  {meta_tag}"));
                return write_http(&mut stream, 200, "OK", "text/html; charset=utf-8", &[], html.as_bytes()).await;
            }
            "/app.css" => {
                return write_http(&mut stream, 200, "OK", "text/css; charset=utf-8", &[], APP_CSS.as_bytes()).await;
            }
            "/app.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[], APP_JS.as_bytes()).await;
            }
            "/vendor/xterm.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[], XTERM_JS.as_bytes()).await;
            }
            "/vendor/xterm.css" => {
                return write_http(&mut stream, 200, "OK", "text/css; charset=utf-8", &[], XTERM_CSS.as_bytes()).await;
            }
            "/vendor/xterm-addon-fit.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[], XTERM_FIT_JS.as_bytes()).await;
            }
            "/vendor/monaco/monaco.bundle.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], MONACO_JS).await;
            }
            "/vendor/monaco/monaco.bundle.css" => {
                return write_http(&mut stream, 200, "OK", "text/css; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], MONACO_CSS).await;
            }
            "/vendor/monaco/editor.worker.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], MONACO_WORKER_JS).await;
            }
            "/vendor/monaco/codicon.ttf" => {
                return write_http(&mut stream, 200, "OK", "font/ttf", &[("Cache-Control", "public, max-age=86400")], MONACO_CODICON_TTF).await;
            }
            "/vendor/seti/seti.woff" => {
                return write_http(&mut stream, 200, "OK", "font/woff", &[("Cache-Control", "public, max-age=86400")], SETI_WOFF).await;
            }
            "/vendor/seti/vs-seti-icon-theme.json" => {
                return write_http(&mut stream, 200, "OK", "application/json; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], SETI_THEME_JSON).await;
            }
            "/vendor/uplot/uPlot.iife.min.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], UPLOT_JS).await;
            }
            "/vendor/uplot/uPlot.min.css" => {
                return write_http(&mut stream, 200, "OK", "text/css; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], UPLOT_CSS).await;
            }
            "/vendor/axon/scope.js" => {
                return write_http(&mut stream, 200, "OK", "application/javascript; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], AXON_SCOPE_JS).await;
            }
            "/vendor/axon/scope.css" => {
                return write_http(&mut stream, 200, "OK", "text/css; charset=utf-8", &[("Cache-Control", "public, max-age=86400")], AXON_SCOPE_CSS).await;
            }
            _ => {}
        }
    }

    // Require session token on all state-changing endpoints
    let requires_token = method == "POST" && matches!(
        path,
        "/api/project/file/save"
            | "/api/project/file/create"
            | "/api/project/tree/group/add"
            | "/api/project/tree/group/rename"
            | "/api/project/tree/group/delete"
            | "/api/project/tree/group/toggle_exclude"
            | "/api/project/tree/file/add"
            | "/api/project/tree/file/remove"
            | "/api/project/tree/file/rename"
            | "/api/project/tree/file/move"
            | "/api/project/tree/file/toggle_exclude"
            | "/api/project/file-options/save"
            | "/api/project/git/stage"
            | "/api/project/git/unstage"
            | "/api/project/git/discard"
            | "/api/project/git/commit"
            | "/api/project/git/branch"
            | "/api/packs/install"
            | "/api/packs/uninstall"
            | "/api/project/migrate"
            | "/api/project/options/save"
            | "/api/project/build"
            | "/api/project/build/start"
            | "/api/project/build/cancel"
            | "/api/project/cubemx/snapshot"
            | "/api/project/cubemx/open"
            | "/api/project/cubemx/generate"
            | "/api/project/cubemx/restore"
            | "/api/live/open"
            | "/api/live/close"
            | "/api/live/tune"
            | "/api/debug/halt"
            | "/api/debug/reset"
            | "/api/debug/write_var"
            | "/api/debug/continue"
            | "/api/debug/step"
            | "/api/debug/step_in"
            | "/api/debug/step_over"
            | "/api/debug/step_out"
            | "/api/debug/run_to_line"
            | "/api/debug/breakpoint"
            | "/api/auth/approve"
            | "/api/auth/deny"
            | "/api/svd/read"
            | "/api/lang/compile_commands"
            | "/api/flash/plan"
            | "/api/flash/apply"
            | "/api/flash/uv4"
            | "/api/flash/erase"
            | "/api/trace/start"
            | "/api/trace/stop"
            | "/api/trace/clear"
            | "/api/debug/dbgconf/run"
            | "/api/term/create"
            | "/api/term/write"
            | "/api/ui/icon-themes/import"
            | "/api/ui/icon-themes/remove"
            | "/api/term/resize"
            | "/api/term/rename"
            | "/api/term/clear"
            | "/api/term/kill"
            | "/api/dialog/open"
            | "/api/workspace/state"
            | "/api/app/update/install"
    );
    if requires_token {
        let supplied = headers.get("x-studio-token").map(String::as_str).unwrap_or("");
        if supplied != state.session_token {
            return write_json(&mut stream, 403, &json!({
                "ok": false,
                "error": { "code": "UNAUTHORIZED", "message": "Missing or invalid X-Studio-Token." }
            })).await;
        }
    }

    match (method.as_str(), path) {
        ("GET", "/api/doctor") => {
            let mut tools = serde_json::Map::new();
            for tool in [
                "rustc",
                "cargo",
                "cmake",
                "ninja",
                "arm-none-eabi-gcc",
                "clangd",
                "openocd",
                "probe-rs",
                "UV4",
                "STM32CubeMX",
                "csolution",
                "cbuild",
                "cbridge",
            ] {
                tools.insert(tool.into(), Value::String(check_tool_path(tool)));
            }
            let probes = mcu_probe::list_all_probes();
            let val = json!({
                "version": env!("CARGO_PKG_VERSION"),
                "pipe_name": state.pipe_name,
                "workspace_root": state.workspace_root.to_string_lossy(),
                "tools": tools,
                "probes": probes,
            });
            write_json(&mut stream, 200, &val).await
        }
        ("GET", "/api/app/update/check") => {
            let updater = state.updater.lock().await.clone();
            let Some(updater) = updater else {
                return write_json(
                    &mut stream,
                    200,
                    &json!({
                        "ok": true,
                        "data": UpdateCheckResult {
                            supported: false,
                            available: false,
                            current_version: env!("CARGO_PKG_VERSION").into(),
                            version: None,
                            notes: None,
                        }
                    }),
                )
                .await;
            };
            match updater.check().await {
                Ok(res) => write_json(&mut stream, 200, &json!({ "ok": true, "data": res })).await,
                Err(msg) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/app/update/install") => {
            let updater = state.updater.lock().await.clone();
            let Some(updater) = updater else {
                return write_json(
                    &mut stream,
                    400,
                    &json!({ "ok": false, "error": { "message": "当前运行模式不支持应用内自动更新。" } }),
                )
                .await;
            };
            match updater.install().await {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(msg) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("GET", "/api/workspace/state") => {
            let ws = load_workspace_state();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": ws })).await
        }
        ("POST", "/api/workspace/state") => {
            let Ok(ws) = serde_json::from_slice::<GlobalWorkspaceState>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match save_workspace_state(&ws) {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(msg) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("GET", "/api/probes/list") => {
            let probes = tokio::task::spawn_blocking(mcu_probe::list_all_probes)
                .await
                .unwrap_or_default();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "probes": probes } })).await
        }
        ("POST", "/api/probes/detect") => {
            #[derive(Deserialize)]
            struct Req {
                #[serde(default)]
                serial: String,
                #[serde(default = "default_sw")]
                protocol: String,
                #[serde(default = "default_clock")]
                speed_khz: u32,
            }
            fn default_sw() -> String { "SW".into() }
            fn default_clock() -> u32 { 5000 }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let report = tokio::task::spawn_blocking(move || {
                mcu_probe::inspect_probe_sw_devices(&req.serial, &req.protocol, req.speed_khz)
            })
            .await
            .map_err(|e| e.to_string());
            match report {
                Ok(r) => write_json(&mut stream, 200, &json!({ "ok": true, "data": r })).await,
                Err(msg) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("GET", "/api/project/flm") => {
            let dev = query_param(query, "device");
            let algos = tokio::task::spawn_blocking(move || {
                mcu_project::list_available_flm_algorithms(dev.as_deref())
            })
            .await
            .unwrap_or_default();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "algorithms": algos } })).await
        }
        ("GET", "/api/ui/icon-themes") => {
            let themes = state.refresh_icon_themes().await;
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "themes": themes } })).await
        }
        ("GET", "/api/ui/icon-theme") => {
            let id = query_param(query, "id").unwrap_or_else(|| "vs-seti".into());
            let theme = {
                let map = state.icon_themes.lock().await;
                map.get(&id).cloned()
            };
            let theme = match theme {
                Some(t) => Some(t),
                None => {
                    let _ = state.refresh_icon_themes().await;
                    state.icon_themes.lock().await.get(&id).cloned()
                }
            };
            let Some(theme) = theme else {
                return write_json(&mut stream, 404, &json!({
                    "ok": false,
                    "error": { "code": "NOT_FOUND", "message": format!("Icon theme '{id}' not found.") }
                })).await;
            };
            match crate::icon_themes::load_icon_theme_json(&theme, SETI_THEME_JSON) {
                Ok(val) => write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": {
                        "meta": crate::icon_themes::IconThemeSummary::from(&theme),
                        "theme": val,
                    }
                })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("GET", "/api/ui/icon-asset") => {
            let Some(id) = query_param(query, "id") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing id" } })).await;
            };
            let Some(rel) = query_param(query, "rel") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing rel" } })).await;
            };
            let theme = state.icon_themes.lock().await.get(&id).cloned();
            let Some(theme) = theme else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "message": "Icon theme not found" } })).await;
            };
            let Some((asset_path, mime)) = crate::icon_themes::resolve_icon_asset(&theme, &rel) else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Icon asset path denied." } })).await;
            };
            let Ok(bytes) = std::fs::read(&asset_path) else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "message": "Asset not found" } })).await;
            };
            let extra_headers: &[(&str, &str)] = if mime == "image/svg+xml" {
                &[
                    ("Cache-Control", "public, max-age=86400"),
                    ("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'"),
                ]
            } else {
                &[("Cache-Control", "public, max-age=86400")]
            };
            write_http(&mut stream, 200, "OK", mime, extra_headers, &bytes).await
        }
        ("POST", "/api/ui/icon-themes/import") => {
            #[derive(Deserialize)]
            struct Req { path: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let p = PathBuf::from(&req.path);
            let res = tokio::task::spawn_blocking(move || crate::icon_themes::import_custom_icon_theme(&p))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(imported) => {
                    let themes = state.refresh_icon_themes().await;
                    let imported_ids: Vec<String> = imported.into_iter().map(|t| t.id).collect();
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "imported_ids": imported_ids, "themes": themes }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/ui/icon-themes/remove") => {
            #[derive(Deserialize)]
            struct Req { id: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let id = req.id;
            let res = tokio::task::spawn_blocking(move || crate::icon_themes::remove_custom_icon_theme(&id))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(removed) => {
                    let themes = state.refresh_icon_themes().await;
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "removed": removed, "themes": themes }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/dialog/open") => {
            #[derive(Deserialize, Default)]
            struct Req {
                #[serde(default)]
                kind: String,
                initial_dir: Option<String>,
                base_dir: Option<String>,
            }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let kind = match req.kind.as_str() {
                "file" => "file",
                "folder" => "folder",
                "elf" => "elf",
                "ioc" => "ioc",
                "pack" => "pack",
                "icon_theme" => "icon_theme",
                _ => "project",
            }
            .to_string();
            let init_dir = req.initial_dir;
            let kind_bg = kind.clone();
            let picked = tokio::task::spawn_blocking(move || {
                if kind_bg == "folder" {
                    open_native_folder_dialog(init_dir.as_deref())
                } else {
                    open_native_file_dialog(&kind_bg, init_dir.as_deref())
                }
            })
            .await
            .unwrap_or(None);
            let Some(path) = picked else {
                return write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": { "cancelled": true, "path": null, "project_path": null }
                })).await;
            };
            if let Some(parent) = path.parent() {
                state.add_allowed_root(parent).await;
            }
            let clean_path = path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            let fname_lower = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let project_path = if fname_lower == "cmakepresets.json" || fname_lower == "cmakelists.txt" {
                path.parent()
                    .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
                    .unwrap_or_else(|| clean_path.clone())
            } else {
                clean_path.clone()
            };
            let rel_path = if kind == "folder" {
                req.base_dir
                    .as_deref()
                    .filter(|b| !b.trim().is_empty())
                    .map(|b| mcu_project::compute_keil_rel_path(Path::new(b), &path).replace('\\', "/"))
            } else {
                None
            };
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "cancelled": false,
                    "path": clean_path,
                    "project_path": project_path,
                    "rel_path": rel_path,
                }
            })).await
        }
        ("POST", "/api/project/inspect") => {
            #[derive(Deserialize)]
            struct Req { path: String, target: Option<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let p = Path::new(&req.path);
            let res = mcu_project::inspect_project(p, req.target.as_deref());
            match res {
                Ok(mut model) => {
                    let store = mcu_project::BuildStore::open(&state.workspace_root);
                    let canon_key = Path::new(&model.project_path)
                        .canonicalize()
                        .ok()
                        .map(|cp| cp.to_string_lossy().trim_start_matches(r"\\?\").to_string());
                    let mut stripped_stale = 0usize;
                    for tgt in &mut model.targets {
                        let latest_rec = store
                            .latest(&model.project_path, &tgt.name)
                            .ok()
                            .or_else(|| {
                                canon_key
                                    .as_deref()
                                    .and_then(|ck| store.latest(ck, &tgt.name).ok())
                            });
                        if let Some(rec) = latest_rec {
                            if !rec.succeeded {
                                let cutoff_ms = rec.started_at_ms.saturating_add(rec.duration_ms);
                                let before = tgt.artifact_candidates.len();
                                tgt.artifact_candidates.retain(|c| {
                                    file_mtime_ms(Path::new(c)).is_some_and(|m| m > cutoff_ms)
                                });
                                stripped_stale += before.saturating_sub(tgt.artifact_candidates.len());
                            }
                        }
                    }
                    if stripped_stale > 0 {
                        model.compatibility_notes.push(format!(
                            "Latest build failed; suppressed {stripped_stale} stale ELF/AXF candidate(s)."
                        ));
                    }
                    let base = Path::new(&model.base_dir);
                    let has_sibling_src = base.parent().is_some_and(|parent| {
                        let parent_norm = normalize_lexical(parent);
                        let base_norm = normalize_lexical(base);
                        model.targets.iter().flat_map(|t| t.files.iter()).any(|f| {
                            let fp = Path::new(&f.resolved_path);
                            if let (Some(fnorm), Some(bnorm), Some(pnorm)) =
                                (normalize_lexical(fp), base_norm.as_ref(), parent_norm.as_ref())
                            {
                                !fnorm.starts_with(bnorm) && fnorm.starts_with(pnorm)
                            } else {
                                false
                            }
                        })
                    });
                    let proj_root = if base
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("MDK-ARM"))
                        || has_sibling_src
                    {
                        base.parent().unwrap_or(base)
                    } else {
                        base
                    };
                    // Explicit project root gets both read and write permission;
                    // header include_paths remain strictly READ-ONLY.
                    state.add_allowed_root(base).await;
                    state.add_allowed_root(proj_root).await;
                    state.add_write_root(base).await;
                    state.add_write_root(proj_root).await;
                    *state.active_project_root.lock().await = Some(proj_root.to_path_buf());
                    for tgt in &model.targets {
                        for inc in &tgt.include_paths {
                            let ip = Path::new(inc);
                            if ip.is_dir() {
                                state.add_allowed_root(ip).await;
                            }
                        }
                        for f in &tgt.files {
                            let fp = Path::new(&f.resolved_path);
                            if fp.exists() {
                                if let Some(parent) = fp.parent() {
                                    state.add_allowed_root(parent).await;
                                }
                            }
                        }
                    }
                    write_json(&mut stream, 200, &json!({ "ok": true, "data": model })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("GET", "/api/project/file") => {
            let Some(raw_path) = query_param(query, "path") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing path param" } })).await;
            };
            match state.check_read_access(Path::new(&raw_path)).await {
                PathAccess::Allowed(safe_path) => match std::fs::read(&safe_path) {
                    Ok(raw_bytes) => {
                        let (content, lossy) = match String::from_utf8(raw_bytes) {
                            Ok(s) => (s, false),
                            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
                        };
                        let line_count = content.lines().count();
                        let mtime_ms = file_mtime_ms(&safe_path);
                        let clean_path = safe_path
                            .to_string_lossy()
                            .trim_start_matches(r"\\?\")
                            .to_string();
                        write_json(&mut stream, 200, &json!({
                            "ok": true,
                            "data": { "path": clean_path, "content": content, "line_count": line_count, "mtime_ms": mtime_ms, "lossy_utf8": lossy }
                        })).await
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": e.to_string(), "path": raw_path } })).await
                    }
                    Err(e) => {
                        write_json(&mut stream, 500, &json!({ "ok": false, "error": { "code": "READ_ERROR", "message": e.to_string(), "path": raw_path } })).await
                    }
                },
                PathAccess::MissingInRoot(missing) => {
                    let clean_missing = missing.to_string_lossy().trim_start_matches(r"\\?\").to_string();
                    write_json(&mut stream, 404, &json!({
                        "ok": false,
                        "error": {
                            "code": "NOT_FOUND",
                            "message": format!("File not found inside project root: {clean_missing}"),
                            "path": clean_missing,
                            "next_step": "Create the missing file or update its path in Target Options."
                        }
                    })).await
                }
                PathAccess::OutsideRoot => {
                    write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Path is outside allowed project roots." } })).await
                }
            }
        }
        ("POST", "/api/project/file/save") => {
            #[derive(Deserialize)]
            struct Req {
                path: String,
                content: String,
                #[serde(default)]
                expected_mtime_ms: Option<u64>,
                #[serde(default)]
                force: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_path) = state.is_write_allowed(Path::new(&req.path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Path is outside writable project roots (headers are read-only)." } })).await;
            };
            if !safe_path.is_file() {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Target file does not exist." } })).await;
            }
            if !req.force {
                if let (Some(exp), Some(cur)) = (req.expected_mtime_ms, file_mtime_ms(&safe_path)) {
                    if cur != exp {
                        return write_json(&mut stream, 409, &json!({
                            "ok": false,
                            "error": {
                                "code": "EXTERNAL_MODIFIED",
                                "message": "File was modified on disk outside the editor.",
                                "current_mtime_ms": cur,
                                "expected_mtime_ms": exp
                            }
                        })).await;
                    }
                }
            }
            match std::fs::write(&safe_path, req.content.as_bytes()) {
                Ok(()) => {
                    state.cpp_index_cache.lock().await.clear();
                    let mtime_ms = file_mtime_ms(&safe_path);
                    let clean_path = safe_path
                        .to_string_lossy()
                        .trim_start_matches(r"\\?\")
                        .to_string();
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "path": clean_path, "bytes": req.content.len(), "mtime_ms": mtime_ms }
                    })).await
                }
                Err(e) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
            }
        }
        ("POST", "/api/project/files/stat") => {
            #[derive(Deserialize)]
            struct Req {
                paths: Vec<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            if req.paths.len() > 256 {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "code": "INVALID_INPUT", "message": "Too many paths (max 256)." } })).await;
            }
            let entries = stat_project_paths(&state, &req.paths).await;
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "entries": entries } })).await
        }
        ("POST", "/api/project/file/create") => {
            #[derive(Deserialize)]
            struct Req { path: String, #[serde(default)] content: Option<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.check_write_access(Path::new(&req.path)).await {
                PathAccess::MissingInRoot(target_path) => {
                    if let Some(parent) = target_path.parent() {
                        if let Err(e) = std::fs::create_dir_all(parent) {
                            return write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await;
                        }
                    }
                    let body_text = req.content.unwrap_or_default();
                    match std::fs::write(&target_path, body_text.as_bytes()) {
                        Ok(()) => {
                            if let Some(parent) = target_path.parent() {
                                state.add_allowed_root(parent).await;
                            }
                            state.cpp_index_cache.lock().await.clear();
                            let mtime_ms = file_mtime_ms(&target_path);
                            let clean = target_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
                            write_json(&mut stream, 200, &json!({
                                "ok": true,
                                "data": { "path": clean, "content": body_text, "mtime_ms": mtime_ms }
                            })).await
                        }
                        Err(e) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
                    }
                }
                PathAccess::Allowed(existing) => {
                    let clean = existing.to_string_lossy().trim_start_matches(r"\\?\").to_string();
                    write_json(&mut stream, 409, &json!({ "ok": false, "error": { "message": format!("File already exists: {clean}") } })).await
                }
                PathAccess::OutsideRoot => {
                    write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Path is outside writable project roots." } })).await
                }
            }
        }
        ("GET", "/api/project/git") => {
            let path_param = query_param(query, "path");
            let dir = match state.resolve_git_dir(path_param.as_deref(), false).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let dir_writable = state.is_write_allowed(&dir).await.is_some();
            let dir_bg = dir.clone();
            let report = tokio::task::spawn_blocking(move || mcu_project::git_status(&dir_bg))
                .await
                .unwrap_or_else(|_| mcu_project::git_status(&state.workspace_root));
            if report.is_repo {
                state.add_allowed_root(Path::new(&report.root)).await;
            }
            for sub in &report.submodules {
                let sp = Path::new(&sub.root);
                state.add_allowed_root(sp).await;
                if dir_writable {
                    state.add_write_root(sp).await;
                }
            }
            write_json(&mut stream, 200, &json!({ "ok": true, "data": report })).await
        }
        ("POST", "/api/project/git/show") => {
            #[derive(Deserialize)]
            struct Req { path: Option<String>, hash: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), false).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_commit_detail(&dir, &req.hash))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(r) => write_json(&mut stream, 200, &json!({ "ok": true, "data": r })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/stage") => {
            #[derive(Deserialize, Default)]
            struct Req { path: Option<String>, #[serde(default)] files: Vec<String>, #[serde(default)] all: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), true).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_stage(&dir, &req.files, req.all))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/unstage") => {
            #[derive(Deserialize, Default)]
            struct Req { path: Option<String>, #[serde(default)] files: Vec<String>, #[serde(default)] all: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), true).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_unstage(&dir, &req.files, req.all))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/discard") => {
            #[derive(Deserialize)]
            struct Req { path: Option<String>, file: String, #[serde(default)] untracked: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), true).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_discard(&dir, &req.file, req.untracked))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/commit") => {
            #[derive(Deserialize)]
            struct Req { path: Option<String>, message: String, #[serde(default)] amend: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), true).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_commit(&dir, &req.message, req.amend))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(r) => write_json(&mut stream, 200, &json!({ "ok": true, "data": r })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/diff") => {
            #[derive(Deserialize, Default)]
            struct Req { path: Option<String>, file: Option<String>, #[serde(default)] staged: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), false).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_diff(&dir, req.file.as_deref(), req.staged))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(r) => write_json(&mut stream, 200, &json!({ "ok": true, "data": r })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/git/branch") => {
            #[derive(Deserialize)]
            struct Req { path: Option<String>, branch: String, #[serde(default)] create: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let dir = match state.resolve_git_dir(req.path.as_deref(), true).await {
                Ok(d) => d,
                Err((st, v)) => return write_json(&mut stream, st, &v).await,
            };
            let res = tokio::task::spawn_blocking(move || mcu_project::git_checkout_branch(&dir, &req.branch, req.create))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(r) => write_json(&mut stream, 200, &json!({ "ok": true, "data": r })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/tree/group/add") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: String, group_name: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_add_group(&safe_proj, &req.target, &req.group_name) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/tree/group/rename") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: String, old_name: String, new_name: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_rename_group(&safe_proj, &req.target, &req.old_name, &req.new_name) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/tree/group/delete") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: String, group_name: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_delete_group(&safe_proj, &req.target, &req.group_name) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/tree/file/add") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                file_path: String,
                #[serde(default)]
                create_on_disk: bool,
                #[serde(default)]
                content: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            let abs_candidate = {
                let fp = Path::new(&req.file_path);
                if fp.is_absolute() {
                    fp.to_path_buf()
                } else {
                    safe_proj.parent().unwrap_or(Path::new(".")).join(fp)
                }
            };
            let target_file = match if req.create_on_disk {
                state.check_write_access(&abs_candidate).await
            } else {
                state.check_read_access(&abs_candidate).await
            } {
                PathAccess::Allowed(p) | PathAccess::MissingInRoot(p) => p,
                PathAccess::OutsideRoot => {
                    return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "File path is outside allowed project roots." } })).await;
                }
            };
            let added = match mcu_project::uvprojx_add_file(
                &safe_proj,
                &req.target,
                &req.group_name,
                &target_file,
                req.create_on_disk,
                req.content.as_deref(),
            ) {
                Ok(p) => p.to_string_lossy().trim_start_matches(r"\\?\").to_string(),
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            if let Some(parent) = Path::new(&added).parent() {
                state.add_allowed_root(parent).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "added_path": added, "project": updated } })).await
        }
        ("POST", "/api/project/tree/file/remove") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                file_path: String,
                #[serde(default)]
                delete_from_disk: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            let removed = match mcu_project::uvprojx_remove_file(&safe_proj, &req.target, &req.group_name, &req.file_path) {
                Ok(p) => p,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            if req.delete_from_disk {
                if let Some(safe_disk) = state.is_write_allowed(Path::new(&removed)).await {
                    let _ = std::fs::remove_file(&safe_disk);
                }
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "removed_path": removed, "project": updated } })).await
        }
        ("POST", "/api/project/tree/file/rename") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                old_file_path: String,
                new_name: String,
                #[serde(default = "default_true_flag_rt")]
                rename_on_disk: bool,
            }
            fn default_true_flag_rt() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if req.rename_on_disk {
                let old_p = Path::new(&req.old_file_path);
                if old_p.exists() && state.is_write_allowed(old_p).await.is_none() {
                    return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "File path is outside writable project roots." } })).await;
                }
            }
            let (old_r, new_r) = match mcu_project::uvprojx_rename_file(
                &safe_proj,
                &req.target,
                &req.group_name,
                &req.old_file_path,
                &req.new_name,
                req.rename_on_disk,
            ) {
                Ok(v) => v,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": { "old_path": old_r, "new_path": new_r, "project": updated }
            })).await
        }
        ("POST", "/api/project/tree/file/move") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                from_group: String,
                to_group: String,
                file_path: String,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_move_file(&safe_proj, &req.target, &req.from_group, &req.to_group, &req.file_path) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/tree/file/toggle_exclude") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                file_path: String,
                excluded: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_set_file_excluded(&safe_proj, &req.target, &req.group_name, &req.file_path, req.excluded) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/tree/group/toggle_exclude") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                excluded: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_set_group_excluded(&safe_proj, &req.target, &req.group_name, req.excluded) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let updated = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "project": updated } })).await
        }
        ("POST", "/api/project/file-options/load") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                file_path: String,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed roots." } })).await;
            };
            let opts = match mcu_project::uvprojx_load_file_options(&safe_proj, &req.target, &req.group_name, &req.file_path) {
                Ok(o) => o,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let target_opts = mcu_project::load_target_options(&safe_proj, Some(&req.target)).ok();
            let use_ac6 = target_opts.as_ref().map(|t| t.device.use_ac6).unwrap_or(false);
            let rom_regions: Vec<Value> = target_opts
                .as_ref()
                .map(|t| {
                    t.target
                        .rom_areas
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            json!({
                                "value": i + 1,
                                "label": if a.enabled && !a.start.is_empty() {
                                    format!("{} ({}, {})", a.label, a.start, a.size)
                                } else {
                                    a.label.clone()
                                },
                                "enabled": a.enabled
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let ram_regions: Vec<Value> = target_opts
                .as_ref()
                .map(|t| {
                    t.target
                        .ram_areas
                        .iter()
                        .enumerate()
                        .map(|(i, a)| {
                            json!({
                                "value": i + 1,
                                "label": if a.enabled && !a.start.is_empty() {
                                    format!("{} ({}, {})", a.label, a.start, a.size)
                                } else {
                                    a.label.clone()
                                },
                                "enabled": a.enabled
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "options": opts,
                    "use_ac6": use_ac6,
                    "rom_regions": rom_regions,
                    "ram_regions": ram_regions
                }
            })).await
        }
        ("POST", "/api/project/file-options/save") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: String,
                group_name: String,
                old_file_path: String,
                options: mcu_project::FileCompileOptions,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            if let Err(e) = mcu_project::uvprojx_save_file_options(
                &safe_proj,
                &req.target,
                &req.group_name,
                &req.old_file_path,
                &req.options,
            ) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            state.cpp_index_cache.lock().await.clear();
            let lookup_path = if req.options.file_path.trim().is_empty() {
                req.old_file_path.as_str()
            } else {
                req.options.file_path.trim()
            };
            let updated_opts = mcu_project::uvprojx_load_file_options(&safe_proj, &req.target, &req.group_name, lookup_path).ok();
            let updated_model = mcu_project::inspect_uvprojx(&safe_proj, None).ok();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": { "options": updated_opts, "project": updated_model }
            })).await
        }
        ("GET", "/api/packs/list") => {
            let proj_param = query_param(query, "project_path");
            let target_param = query_param(query, "target");
            let ws = state.workspace_root.clone();
            let (proj_packs, default_url) = if let Some(ref pp) = proj_param {
                if pp.to_ascii_lowercase().ends_with(".uvprojx") {
                    if let Some(safe) = state.is_path_allowed(Path::new(pp)).await {
                        let model = mcu_project::inspect_uvprojx(&safe, target_param.as_deref()).ok();
                        let opts = mcu_project::load_target_options(&safe, target_param.as_deref()).ok();
                        let packs = model
                            .and_then(|m| m.targets.into_iter().next())
                            .map(|t| t.packs)
                            .unwrap_or_default();
                        let url = opts.map(|o| o.device.pack_url).filter(|s| !s.is_empty());
                        (packs, url)
                    } else {
                        (Vec::new(), None)
                    }
                } else {
                    (Vec::new(), None)
                }
            } else {
                (Vec::new(), None)
            };
            let overview = tokio::task::spawn_blocking(move || {
                let roots = mcu_project::discover_pack_roots(&ws);
                let default_root = mcu_project::default_install_root(&ws);
                let installed = mcu_project::list_installed_packs(&roots);
                let enriched = mcu_project::enrich_project_packs(&proj_packs, &installed, default_url.as_deref());
                mcu_project::PacksOverview {
                    pack_roots: roots.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
                    default_root: default_root.to_string_lossy().into_owned(),
                    project_packs: enriched,
                    installed_packs: installed,
                    catalog: mcu_project::builtin_pack_catalog(),
                }
            })
            .await
            .unwrap();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": overview })).await
        }
        ("POST", "/api/packs/install") => {
            #[derive(Deserialize)]
            struct Req {
                source: String,
                url: Option<String>,
                vendor: Option<String>,
                name: Option<String>,
                version: Option<String>,
                local_path: Option<String>,
                pack_root: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let pack_root = if let Some(ref pr) = req.pack_root.as_deref().filter(|s| !s.trim().is_empty()) {
                let p = PathBuf::from(pr);
                if !mcu_project::is_allowed_pack_root(&state.workspace_root, &p) {
                    return write_json(&mut stream, 403, &json!({
                        "ok": false,
                        "error": { "code": "UNAUTHORIZED", "message": "Pack root directory is not allowed." }
                    })).await;
                }
                p
            } else {
                mcu_project::default_install_root(&state.workspace_root)
            };

            let res = if req.source == "local" {
                let Some(ref lp) = req.local_path.as_deref().filter(|s| !s.trim().is_empty()) else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing local_path" } })).await;
                };
                let Some(safe_local) = state.is_path_allowed(Path::new(lp)).await else {
                    return write_json(&mut stream, 403, &json!({
                        "ok": false,
                        "error": { "code": "UNAUTHORIZED", "message": "Local pack file is outside allowed roots." }
                    })).await;
                };
                let v = req.vendor;
                let n = req.name;
                let ver = req.version;
                tokio::task::spawn_blocking(move || {
                    mcu_project::install_pack_from_file(&safe_local, &pack_root, v.as_deref(), n.as_deref(), ver.as_deref())
                })
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")))
            } else {
                let dl_url = if let Some(u) = req.url.as_deref().filter(|s| !s.trim().is_empty()) {
                    u.trim().to_string()
                } else if let (Some(v), Some(n)) = (req.vendor.as_deref(), req.name.as_deref()) {
                    mcu_project::build_pack_download_url(v, n, req.version.as_deref().unwrap_or(""), None)
                } else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Provide url or vendor+name." } })).await;
                };
                tokio::task::spawn_blocking(move || mcu_project::download_and_install_pack(&dl_url, &pack_root))
                    .await
                    .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")))
            };
            match res {
                Ok(p) => write_json(&mut stream, 200, &json!({ "ok": true, "data": p })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/packs/uninstall") => {
            #[derive(Deserialize)]
            struct Req { pack_root: String, vendor: String, name: String, version: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let pr = PathBuf::from(&req.pack_root);
            if !mcu_project::is_allowed_pack_root(&state.workspace_root, &pr) {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Pack root directory is not allowed." }
                })).await;
            }
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::uninstall_pack(&pr, &req.vendor, &req.name, &req.version)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "uninstalled": true } })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/packs/search") => {
            #[derive(Deserialize, Default)]
            struct Req { #[serde(default)] query: String, #[serde(default)] online: bool }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let q = req.query.trim().to_ascii_lowercase();
            let mut entries = mcu_project::builtin_pack_catalog();
            let mut online_error: Option<String> = None;
            if req.online {
                let cached = {
                    let g = state.pack_index_cache.lock().await;
                    g.as_ref().and_then(|(t, list)| {
                        if t.elapsed().as_secs() < 1800 { Some(list.clone()) } else { None }
                    })
                };
                let online_list = if let Some(c) = cached {
                    Ok(c)
                } else {
                    let fetched = tokio::task::spawn_blocking(mcu_project::fetch_online_pack_index)
                        .await
                        .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
                    if let Ok(ref list) = fetched {
                        *state.pack_index_cache.lock().await = Some((Instant::now(), list.clone()));
                    }
                    fetched
                };
                match online_list {
                    Ok(list) => entries = list,
                    Err(e) => online_error = Some(e.message),
                }
            }
            let filtered: Vec<_> = entries
                .into_iter()
                .filter(|e| {
                    q.is_empty()
                        || e.vendor.to_ascii_lowercase().contains(&q)
                        || e.name.to_ascii_lowercase().contains(&q)
                        || e.description.to_ascii_lowercase().contains(&q)
                })
                .take(80)
                .collect();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": { "entries": filtered, "online_error": online_error }
            })).await
        }
        ("POST", "/api/project/migrate/preview") => {
            #[derive(Deserialize)]
            struct Req {
                uvprojx_path: String,
                target: Option<String>,
                out_dir: String,
                #[serde(default)]
                options: Option<mcu_project::MigrationOptions>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.uvprojx_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Source .uvprojx is outside allowed roots." } })).await;
            };
            let out_dir = PathBuf::from(&req.out_dir);
            let opts = req.options.unwrap_or_default();
            let tgt = req.target;
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::preview_uvprojx_to_cmake(&safe_proj, tgt.as_deref(), &out_dir, &opts)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(pv) => write_json(&mut stream, 200, &json!({ "ok": true, "data": pv })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/migrate") => {
            #[derive(Deserialize)]
            struct Req {
                uvprojx_path: String,
                target: Option<String>,
                out_dir: String,
                #[serde(default)]
                options: Option<mcu_project::MigrationOptions>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.uvprojx_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Source .uvprojx is outside allowed roots." } })).await;
            };
            let out_dir = match state.check_write_access(Path::new(&req.out_dir)).await {
                PathAccess::Allowed(p) | PathAccess::MissingInRoot(p) => p,
                PathAccess::OutsideRoot => {
                    return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Output directory is outside writable roots." } })).await;
                }
            };
            let opts = req.options.unwrap_or_default();
            let tgt = req.target;
            let out_clone = out_dir.clone();
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::migrate_uvprojx_to_cmake_with_options(&safe_proj, tgt.as_deref(), &out_clone, &opts)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(pv) => {
                    state.add_allowed_root(&out_dir).await;
                    state.add_write_root(&out_dir).await;
                    write_json(&mut stream, 200, &json!({ "ok": true, "data": pv })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/build") => {
            #[derive(Deserialize)]
            struct Req { path: String, target: Option<String>, tool: Option<String>, #[serde(default)] trusted: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let ws = state.workspace_root.clone();
            let proj = PathBuf::from(&req.path);
            let tool = req.tool.map(PathBuf::from);
            let target = req.target;
            let trusted = req.trusted;
            let is_keil = req.path.to_ascii_lowercase().ends_with(".uvprojx");
            let is_csolution = mcu_project::is_csolution_path(&proj);
            let res = tokio::task::spawn_blocking(move || {
                if is_keil {
                    mcu_project::build_uvprojx(&ws, &proj, target.as_deref(), tool.as_deref(), trusted)
                } else if is_csolution {
                    mcu_project::build_csolution(&ws, &proj, target.as_deref(), tool.as_deref(), BuildMode::Build, trusted)
                } else {
                    let preset = target.unwrap_or_else(|| "Debug".into());
                    mcu_project::build_cmake(&ws, &proj, &preset, tool.as_deref(), BuildMode::Build, trusted)
                }
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::Build, e.to_string(), false, "Retry build.")));
            match res {
                Ok(rec) => write_json(&mut stream, 200, &json!({ "ok": true, "data": rec })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/build/start") => {
            #[derive(Deserialize)]
            struct Req {
                path: String,
                target: Option<String>,
                tool: Option<String>,
                #[serde(default)]
                mode: Option<String>,
                #[serde(default)]
                trusted: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let proj = PathBuf::from(&req.path);
            let tool = req.tool.map(PathBuf::from);
            let build_mode = BuildMode::parse(req.mode.as_deref());
            let is_keil = req.path.to_ascii_lowercase().ends_with(".uvprojx");
            let is_csolution = mcu_project::is_csolution_path(&proj);
            if is_csolution {
                let ws = state.workspace_root.clone();
                let ctx = req.target;
                let trusted = req.trusted;
                let res = tokio::task::spawn_blocking(move || {
                    mcu_project::build_csolution(&ws, &proj, ctx.as_deref(), tool.as_deref(), build_mode, trusted)
                })
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::Build, e.to_string(), false, "Retry build.")));
                return match res {
                    Ok(rec) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "completed": true, "record": rec } })).await,
                    Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                };
            }
            if !is_keil {
                let ws = state.workspace_root.clone();
                let preset = req.target.unwrap_or_else(|| "Debug".into());
                let trusted = req.trusted;
                let res = tokio::task::spawn_blocking(move || {
                    mcu_project::build_cmake(&ws, &proj, &preset, tool.as_deref(), build_mode, trusted)
                })
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::Build, e.to_string(), false, "Retry build.")));
                return match res {
                    Ok(rec) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "completed": true, "record": rec } })).await,
                    Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                };
            }
            let (tgt, disclosure) = match mcu_project::prepare_uvprojx_build(&proj, req.target.as_deref(), tool.as_deref()) {
                Ok(v) => v,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            if !req.trusted {
                let err = McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::Build,
                    "Build execution requires explicit trust confirmation.",
                    false,
                    "Review tool path, working directory, target, and scripts before confirming build.",
                )
                .with_details(serde_json::to_value(&disclosure).unwrap_or_default());
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": err })).await;
            }
            let ws = state.workspace_root.clone();
            let build_dir = ws.join(".mcu-studio").join("logs");
            if let Err(e) = std::fs::create_dir_all(&build_dir) {
                return write_json(&mut stream, 500, &json!({ "ok": false, "error": McuError::io(FailureStage::Build, e) })).await;
            }
            let started = now_unix_ms();
            let job_id = format!("job-{started}");
            let log_file = build_dir.join(format!("uv4-{started}.log"));
            let _ = std::fs::write(&log_file, b"");

            let job = Arc::new(Mutex::new(UiBuildJob {
                job_id: job_id.clone(),
                log_file: log_file.clone(),
                started_instant: Instant::now(),
                running: true,
                child_pid: None,
                cancelled: false,
                record: None,
                error: None,
            }));
            state.build_jobs.lock().await.insert(job_id.clone(), Arc::clone(&job));

            let job_bg = Arc::clone(&job);
            let disc_bg = disclosure.clone();
            let tgt_bg = tgt.clone();
            let proj_bg = proj.clone();
            let log_bg = log_file.clone();
            tokio::task::spawn_blocking(move || {
                let t0 = Instant::now();
                let mut cmd = Command::new(&disc_bg.tool_path);
                mcu_engine::hide_console_window(&mut cmd);
                let spawn_res = cmd
                    .arg(build_mode.uv4_flag())
                    .arg(&proj_bg)
                    .arg("-t")
                    .arg(&tgt_bg.name)
                    .arg("-j0")
                    .arg("-o")
                    .arg(&log_bg)
                    .current_dir(&disc_bg.working_dir)
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn();
                let outcome = match spawn_res {
                    Ok(child) => {
                        {
                            let mut g = job_bg.blocking_lock();
                            g.child_pid = Some(child.id());
                        }
                        match child.wait_with_output() {
                            Ok(output) => {
                                let duration_ms = t0.elapsed().as_millis() as u64;
                                let was_cancelled = job_bg.blocking_lock().cancelled;
                                if was_cancelled {
                                    Err(McuError::new(
                                        ErrorCode::Cancelled,
                                        FailureStage::Build,
                                        "Build cancelled by user.",
                                        false,
                                        "Start a new build when ready.",
                                    ))
                                } else {
                                    mcu_project::finalize_uvprojx_build(
                                        &ws,
                                        &proj_bg,
                                        &tgt_bg,
                                        &disc_bg,
                                        started,
                                        duration_ms,
                                        output.status.code(),
                                        &log_bg,
                                        &output.stdout,
                                        &output.stderr,
                                    )
                                }
                            }
                            Err(e) => Err(McuError::io(FailureStage::Build, e)),
                        }
                    }
                    Err(e) => Err(McuError::io(FailureStage::Build, e)),
                };
                let mut g = job_bg.blocking_lock();
                g.running = false;
                g.child_pid = None;
                match outcome {
                    Ok(rec) => g.record = Some(rec),
                    Err(e) => g.error = Some(e),
                }
            });

            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "job_id": job_id,
                    "target": tgt.name,
                    "tool_path": disclosure.tool_path,
                    "working_dir": disclosure.working_dir,
                    "started_at_ms": started,
                }
            })).await
        }
        ("POST", "/api/project/build/cancel") => {
            #[derive(Deserialize, Default)]
            struct Req { job_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let job_opt = {
                let jobs = state.build_jobs.lock().await;
                if let Some(ref jid) = req.job_id {
                    jobs.get(jid).cloned()
                } else {
                    let mut found = None;
                    for j in jobs.values() {
                        if j.lock().await.running {
                            found = Some(Arc::clone(j));
                            break;
                        }
                    }
                    found
                }
            };
            let Some(job) = job_opt else {
                return write_json(&mut stream, 404, &json!({
                    "ok": false,
                    "error": { "code": "NOT_FOUND", "message": "No matching active build job found." }
                })).await;
            };
            let (jid, pid_opt) = {
                let mut g = job.lock().await;
                g.cancelled = true;
                (g.job_id.clone(), g.child_pid)
            };
            if let Some(pid) = pid_opt {
                #[cfg(windows)]
                {
                    let mut cmd = Command::new("taskkill");
                    mcu_engine::hide_console_window(&mut cmd);
                    let _ = cmd
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .output();
                }
                #[cfg(not(windows))]
                {
                    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
                }
            }
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": { "job_id": jid, "cancelled": true }
            })).await
        }
        ("POST", "/api/project/cubemx/status") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                #[serde(default)]
                target: Option<String>,
                #[serde(default)]
                bound_ioc: Option<String>,
                #[serde(default)]
                cubemx_path: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            state.add_allowed_root(&proj_root).await;
            let override_path = req.cubemx_path.as_deref().filter(|s| !s.trim().is_empty()).map(Path::new);
            let cubemx_tool = mcu_project::inspect_cubemx_tool(override_path);
            let ioc_candidates = mcu_project::discover_ioc_files(&safe_proj);
            let bound_safe = if let Some(b) = req.bound_ioc.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                state
                    .is_path_allowed(Path::new(b))
                    .await
                    .filter(|p| p.is_file())
                    .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
            } else {
                None
            };
            let selected_ioc = bound_safe.or_else(|| ioc_candidates.first().cloned());
            let ioc_summary = selected_ioc
                .as_deref()
                .and_then(|p| mcu_project::parse_ioc_summary(Path::new(p)).ok());
            let snapshots = mcu_project::list_project_snapshots(
                &mcu_project::default_snapshot_store_dir(),
                &proj_root,
            );
            let is_csolution = mcu_project::is_csolution_path(&safe_proj);
            let csolution_tools = mcu_project::inspect_cmsis_tools();
            let has_cubemx_generator = if is_csolution {
                mcu_project::inspect_csolution(&safe_proj, req.target.as_deref())
                    .ok()
                    .is_some_and(|m| {
                        m.targets.iter().any(|t| {
                            t.generators.iter().any(|g| g.eq_ignore_ascii_case("cubemx"))
                                || !t.cgen_files.is_empty()
                        })
                    })
            } else {
                false
            };
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "cubemx_tool": cubemx_tool,
                    "project_root": proj_root.to_string_lossy(),
                    "ioc_candidates": ioc_candidates,
                    "selected_ioc": selected_ioc,
                    "ioc_summary": ioc_summary,
                    "snapshots": snapshots,
                    "is_csolution": is_csolution,
                    "csolution_tools": csolution_tools,
                    "has_cubemx_generator": has_cubemx_generator,
                }
            })).await
        }
        ("POST", "/api/project/cubemx/snapshot") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                #[serde(default)]
                target: Option<String>,
                #[serde(default)]
                ioc_path: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            let proj_str = req.project_path;
            let tgt = req.target;
            let ioc = req.ioc_path;
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::create_project_snapshot(
                    &mcu_project::default_snapshot_store_dir(),
                    &proj_root,
                    &proj_str,
                    tgt.as_deref(),
                    ioc.as_deref(),
                )
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "Retry snapshot.")));
            match res {
                Ok(snap) => write_json(&mut stream, 200, &json!({ "ok": true, "data": snap })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/cubemx/open") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                #[serde(default)]
                target: Option<String>,
                #[serde(default)]
                ioc_path: Option<String>,
                #[serde(default)]
                cubemx_path: Option<String>,
                #[serde(default = "default_true")]
                create_snapshot: bool,
                #[serde(default)]
                mode: Option<String>,
            }
            fn default_true() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            let snapshot = if req.create_snapshot {
                let pr = proj_root.clone();
                let ps = req.project_path.clone();
                let tg = req.target.clone();
                let ip = req.ioc_path.clone();
                match tokio::task::spawn_blocking(move || {
                    mcu_project::create_project_snapshot(
                        &mcu_project::default_snapshot_store_dir(),
                        &pr,
                        &ps,
                        tg.as_deref(),
                        ip.as_deref(),
                    )
                })
                .await
                {
                    Ok(Ok(s)) => Some(s),
                    Ok(Err(e)) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                    Err(e) => return write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
                }
            } else {
                None
            };
            if req.mode.as_deref() == Some("csolution_generator") {
                let p = safe_proj.clone();
                let tg = req.target.clone();
                let res = tokio::task::spawn_blocking(move || {
                    mcu_project::run_csolution_generator(&p, tg.as_deref(), "CubeMX", None)
                })
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::Build, e.to_string(), false, "Retry generator.")));
                return match res {
                    Ok(gen_res) => {
                        state.cpp_index_cache.lock().await.clear();
                        write_json(&mut stream, 200, &json!({
                            "ok": true,
                            "data": {
                                "launched": gen_res.succeeded,
                                "pid": null,
                                "snapshot": snapshot,
                                "mode": "csolution_generator",
                                "generator_result": gen_res,
                            }
                        })).await
                    }
                    Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                };
            }
            let Some(ioc_raw) = req.ioc_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "code": "INVALID_INPUT", "message": "未选择 .ioc 配置文件。" } })).await;
            };
            let Some(safe_ioc) = state.is_path_allowed(Path::new(ioc_raw)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": ".ioc path is outside allowed project roots." } })).await;
            };
            let override_path = req.cubemx_path.as_deref().filter(|s| !s.trim().is_empty()).map(Path::new);
            let Some(exe) = mcu_project::find_cubemx_executable(override_path) else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "未检测到本机 STM32CubeMX，仍可正常打开和构建已有源码。" } })).await;
            };
            match mcu_project::launch_cubemx_gui(&exe, &safe_ioc) {
                Ok(pid) => write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": {
                        "launched": true,
                        "pid": pid,
                        "snapshot": snapshot,
                        "mode": "gui",
                    }
                })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/cubemx/generate") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                #[serde(default)]
                target: Option<String>,
                #[serde(default)]
                ioc_path: Option<String>,
                #[serde(default)]
                cubemx_path: Option<String>,
                #[serde(default = "default_true")]
                create_snapshot: bool,
                #[serde(default)]
                mode: Option<String>,
            }
            fn default_true() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            let store_dir = mcu_project::default_snapshot_store_dir();
            let snapshot = if req.create_snapshot {
                let sd = store_dir.clone();
                let pr = proj_root.clone();
                let ps = req.project_path.clone();
                let tg = req.target.clone();
                let ip = req.ioc_path.clone();
                match tokio::task::spawn_blocking(move || {
                    mcu_project::create_project_snapshot(&sd, &pr, &ps, tg.as_deref(), ip.as_deref())
                })
                .await
                {
                    Ok(Ok(s)) => Some(s),
                    Ok(Err(e)) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                    Err(e) => return write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
                }
            } else {
                None
            };

            let gen_outcome = if req.mode.as_deref() == Some("csolution_generator") {
                let p = safe_proj.clone();
                let tg = req.target.clone();
                match tokio::task::spawn_blocking(move || {
                    mcu_project::run_csolution_generator(&p, tg.as_deref(), "CubeMX", None)
                })
                .await
                {
                    Ok(Ok(r)) => json!({
                        "ok": r.succeeded,
                        "exit_code": r.exit_code,
                        "duration_ms": 0,
                        "summary": if r.succeeded { "CMSIS CubeMX generator completed" } else { "CMSIS CubeMX generator failed" },
                        "log": r.log,
                        "cgen_files": r.cgen_files,
                    }),
                    Ok(Err(e)) => json!({
                        "ok": false,
                        "exit_code": null,
                        "duration_ms": 0,
                        "summary": e.message,
                        "log": "",
                    }),
                    Err(e) => json!({
                        "ok": false,
                        "exit_code": null,
                        "duration_ms": 0,
                        "summary": e.to_string(),
                        "log": "",
                    }),
                }
            } else {
                let Some(ioc_raw) = req.ioc_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "code": "INVALID_INPUT", "message": "未选择 .ioc 配置文件。" } })).await;
                };
                let Some(safe_ioc) = state.is_path_allowed(Path::new(ioc_raw)).await else {
                    return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": ".ioc path is outside allowed project roots." } })).await;
                };
                let override_path = req.cubemx_path.as_deref().filter(|s| !s.trim().is_empty()).map(Path::new);
                let Some(exe) = mcu_project::find_cubemx_executable(override_path) else {
                    return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "未检测到本机 STM32CubeMX。" } })).await;
                };
                match tokio::task::spawn_blocking(move || mcu_project::generate_cubemx_cli(&exe, &safe_ioc, 120)).await {
                    Ok(Ok(r)) => json!({
                        "ok": r.succeeded,
                        "exit_code": r.exit_code,
                        "duration_ms": r.duration_ms,
                        "summary": r.summary,
                        "log": format!("{}\n{}", r.stdout, r.stderr).trim().to_string(),
                    }),
                    Ok(Err(e)) => json!({
                        "ok": false,
                        "exit_code": null,
                        "duration_ms": 0,
                        "summary": e.message,
                        "log": "",
                    }),
                    Err(e) => json!({
                        "ok": false,
                        "exit_code": null,
                        "duration_ms": 0,
                        "summary": e.to_string(),
                        "log": "",
                    }),
                }
            };

            let diff = if let Some(ref snap) = snapshot {
                let sd = store_dir.clone();
                let pr = proj_root.clone();
                let sid = snap.snapshot_id.clone();
                tokio::task::spawn_blocking(move || mcu_project::diff_project_snapshot(&sd, &pr, &sid))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
            } else {
                None
            };

            state.cpp_index_cache.lock().await.clear();
            let import_res = {
                let p = safe_proj.clone();
                let tg = req.target.clone();
                tokio::task::spawn_blocking(move || mcu_project::inspect_project(&p, tg.as_deref()))
                    .await
                    .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")))
            };
            let import_json = match import_res {
                Ok(model) => {
                    state.add_allowed_root(Path::new(&model.base_dir)).await;
                    json!({ "ok": true, "error": null, "project": model })
                }
                Err(e) => json!({ "ok": false, "error": e.message, "project": null }),
            };

            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "snapshot": snapshot,
                    "generate": gen_outcome,
                    "import": import_json,
                    "diff": diff,
                }
            })).await
        }
        ("POST", "/api/project/cubemx/diff") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                snapshot_id: String,
                #[serde(default)]
                target: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            let sid = req.snapshot_id;
            let diff_res = tokio::task::spawn_blocking(move || {
                mcu_project::diff_project_snapshot(&mcu_project::default_snapshot_store_dir(), &proj_root, &sid)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match diff_res {
                Ok(diff) => {
                    state.cpp_index_cache.lock().await.clear();
                    let project = mcu_project::inspect_project(&safe_proj, req.target.as_deref()).ok();
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "diff": diff, "project": project }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/cubemx/restore") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                snapshot_id: String,
                #[serde(default)]
                target: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." } })).await;
            };
            let proj_root = mcu_project::resolve_cubemx_project_root(&safe_proj);
            let sid = req.snapshot_id;
            let res = tokio::task::spawn_blocking(move || {
                mcu_project::restore_project_snapshot(&mcu_project::default_snapshot_store_dir(), &proj_root, &sid)
            })
            .await
            .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "")));
            match res {
                Ok(restore) => {
                    state.cpp_index_cache.lock().await.clear();
                    let project = mcu_project::inspect_project(&safe_proj, req.target.as_deref()).ok();
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "restore": restore, "project": project }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("GET", "/api/project/build/status") => {
            let Some(job_id) = query_param(query, "job_id") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing job_id param" } })).await;
            };
            let job_opt = state.build_jobs.lock().await.get(&job_id).cloned();
            let Some(job) = job_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "message": format!("Build job '{job_id}' not found") } })).await;
            };
            let g = job.lock().await;
            let live_log = std::fs::read(&g.log_file)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            let elapsed_ms = g.record.as_ref().map(|r| r.duration_ms).unwrap_or_else(|| g.started_instant.elapsed().as_millis() as u64);
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "job_id": g.job_id,
                    "running": g.running,
                    "cancelled": g.cancelled,
                    "elapsed_ms": elapsed_ms,
                    "live_log": live_log,
                    "record": g.record,
                    "error": g.error,
                }
            })).await
        }
        ("POST", "/api/project/options/get") => {
            #[derive(Deserialize)]
            struct Req { path: String, target: Option<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_path) = state.is_path_allowed(Path::new(&req.path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed roots." } })).await;
            };
            match mcu_project::load_target_options(&safe_path, req.target.as_deref()) {
                Ok(opts) => write_json(&mut stream, 200, &json!({ "ok": true, "data": opts })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/project/options/save") => {
            #[derive(Deserialize)]
            struct Req { path: String, options: Value }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_path) = state.is_write_allowed(Path::new(&req.path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            let Ok(options) = serde_json::from_value::<TargetOptions>(req.options) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid TargetOptions payload" } })).await;
            };
            if let Err(e) = mcu_project::save_target_options(&safe_path, &options) {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await;
            }
            let updated_opts = mcu_project::load_target_options(&safe_path, Some(&options.target_name)).ok();
            let updated_model = mcu_project::inspect_uvprojx(&safe_path, None).ok();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": { "options": updated_opts, "project": updated_model }
            })).await
        }
        ("POST", "/api/project/memory") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: Option<String>,
                target: Option<String>,
                elf_path: Option<String>,
                raw_log: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let opts = if let Some(ref p) = req.project_path {
                if p.to_ascii_lowercase().ends_with(".uvprojx") {
                    if let Some(safe) = state.is_path_allowed(Path::new(p)).await {
                        mcu_project::load_target_options(&safe, req.target.as_deref()).ok()
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let segs = if let Some(ref ep) = req.elf_path {
                let p = Path::new(ep);
                if p.exists() {
                    state.load_symbols_cached(p).await.ok().map(|idx| idx.artifact.segments.clone()).unwrap_or_default()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            let summary = mcu_project::compute_memory_usage(opts.as_ref(), &segs, req.raw_log.as_deref());
            write_json(&mut stream, 200, &json!({ "ok": true, "data": summary })).await
        }
        ("POST", "/api/svd/tree") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: Option<String>,
                target: Option<String>,
                svd_path: Option<String>,
                device: Option<String>,
                peripheral: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let mut svd_hint = req.svd_path.clone().unwrap_or_default();
            let mut device_hint = req.device.clone();
            let mut proj_buf: Option<PathBuf> = None;
            if let Some(ref p) = req.project_path {
                if p.to_ascii_lowercase().ends_with(".uvprojx") {
                    if let Some(safe) = state.is_path_allowed(Path::new(p)).await {
                        if let Ok(opts) = mcu_project::load_target_options(&safe, req.target.as_deref()) {
                            if svd_hint.trim().is_empty() {
                                svd_hint = opts.target.svd_file;
                            }
                            if device_hint.is_none() && !opts.device.device.is_empty() {
                                device_hint = Some(opts.device.device);
                            }
                        }
                        proj_buf = Some(safe);
                    }
                }
            }
            let resolved = mcu_project::resolve_svd_path(
                &state.workspace_root,
                proj_buf.as_deref(),
                &svd_hint,
                device_hint.as_deref(),
            );
            let Some(svd_file) = resolved else {
                return write_json(&mut stream, 404, &json!({
                    "ok": false,
                    "error": { "code": "NOT_FOUND", "message": "No matching CMSIS-SVD file found." }
                })).await;
            };
            let db = match state.load_svd_cached(&svd_file).await {
                Ok(d) => d,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let mut counts: BTreeMap<String, (usize, u64)> = BTreeMap::new();
            for r in &db.registers {
                let entry = counts.entry(r.peripheral.clone()).or_insert((0, r.address));
                entry.0 += 1;
                if r.address < entry.1 {
                    entry.1 = r.address;
                }
            }
            let peripherals: Vec<Value> = counts
                .iter()
                .map(|(name, (count, base))| json!({ "name": name, "register_count": count, "base_address": base }))
                .collect();
            let active_periph = req
                .peripheral
                .filter(|p| !p.trim().is_empty())
                .or_else(|| counts.keys().next().cloned());
            let registers: Vec<Value> = if let Some(ref p_name) = active_periph {
                db.registers
                    .iter()
                    .filter(|r| r.peripheral.eq_ignore_ascii_case(p_name))
                    .map(|r| {
                        json!({
                            "peripheral": r.peripheral,
                            "name": r.name,
                            "description": r.description,
                            "address": r.address,
                            "size_bits": r.size_bits,
                            "access": r.access,
                            "read_action": r.read_action,
                            "has_read_side_effect": r.has_read_side_effect(),
                            "has_write_side_effect": r.has_write_side_effect(),
                            "fields": r.fields,
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "svd_path": svd_file.to_string_lossy(),
                    "active_peripheral": active_periph,
                    "peripherals": peripherals,
                    "registers": registers,
                }
            })).await
        }
        ("POST", "/api/svd/read") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                svd_path: String,
                peripheral: String,
                register: String,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let ipc = IpcRequest::RegisterRead {
                session_id: req.session_id,
                svd_path: req.svd_path,
                peripheral: req.peripheral,
                register: req.register,
                is_polling: false,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/lang/index") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: Option<String>, #[serde(default)] force: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.get_or_build_cpp_index(&req.project_path, req.target.as_deref(), req.force).await {
                Ok(idx) => write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": { "file_count": idx.file_count(), "symbol_count": idx.symbol_count() }
                })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/lang/goto") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                target: Option<String>,
                file: String,
                #[serde(default)]
                line: usize,
                symbol: Option<String>,
                line_text: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let idx = match state.get_or_build_cpp_index(&req.project_path, req.target.as_deref(), false).await {
                Ok(i) => i,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let res = idx.goto(&req.file, req.line, req.symbol.as_deref(), req.line_text.as_deref());
            write_json(&mut stream, 200, &json!({ "ok": true, "data": res })).await
        }
        ("POST", "/api/lang/hover") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: Option<String>, symbol: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let idx = match state.get_or_build_cpp_index(&req.project_path, req.target.as_deref(), false).await {
                Ok(i) => i,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let res = idx.goto("", 0, Some(&req.symbol), None);
            write_json(&mut stream, 200, &json!({ "ok": true, "data": res.matches.first() })).await
        }
        ("POST", "/api/project/search") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: Option<String>,
                target: Option<String>,
                query: String,
                #[serde(default = "default_ft")]
                file_types: String,
                #[serde(default = "default_li")]
                look_in: String,
                #[serde(default = "default_true_flag")]
                include_subfolders: bool,
                #[serde(default)]
                match_case: bool,
                #[serde(default)]
                whole_word: bool,
                #[serde(default)]
                use_regex: bool,
                max_matches: Option<usize>,
            }
            fn default_ft() -> String { "*.*".into() }
            fn default_li() -> String { "current_project".into() }
            fn default_true_flag() -> bool { true }

            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(proj_path) = req.project_path.as_deref().filter(|s| !s.trim().is_empty()) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Open a project before searching." } })).await;
            };
            let Some(safe_proj) = state.is_path_allowed(Path::new(proj_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed roots." } })).await;
            };

            let files: Vec<PathBuf> = if req.look_in == "project_folder" {
                let base_dir = if safe_proj.is_file() {
                    safe_proj.parent().unwrap_or(Path::new(".")).to_path_buf()
                } else {
                    safe_proj.clone()
                };
                let search_root = if base_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("MDK-ARM"))
                {
                    base_dir.parent().unwrap_or(&base_dir).to_path_buf()
                } else {
                    base_dir
                };
                state.add_allowed_root(&search_root).await;
                let ft = req.file_types.clone();
                let rec = req.include_subfolders;
                tokio::task::spawn_blocking(move || collect_folder_files(&search_root, rec, &ft, 3000))
                    .await
                    .unwrap_or_default()
            } else {
                let idx = match state.get_or_build_cpp_index(&safe_proj.to_string_lossy(), req.target.as_deref(), false).await {
                    Ok(i) => i,
                    Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                };
                let mut merged = idx.files.clone();
                let mut seen: std::collections::HashSet<String> = merged
                    .iter()
                    .map(|p| p.to_string_lossy().to_ascii_lowercase())
                    .collect();
                let p_clone = safe_proj.clone();
                let tgt_clone = req.target.clone();
                if let Ok(model) = tokio::task::spawn_blocking(move || {
                    mcu_project::inspect_project(&p_clone, tgt_clone.as_deref())
                })
                .await
                .unwrap_or_else(|_| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, "join failed", false, "")))
                {
                    if let Some(tgt) = model.targets.first() {
                        for f in &tgt.files {
                            let fp = PathBuf::from(&f.resolved_path);
                            if fp.is_file() {
                                let k = fp.to_string_lossy().to_ascii_lowercase();
                                if seen.insert(k) {
                                    merged.push(fp);
                                }
                            }
                        }
                    }
                }
                merged
            };

            let opts = SearchOptions {
                query: req.query,
                file_types: req.file_types,
                look_in: req.look_in,
                include_subfolders: req.include_subfolders,
                match_case: req.match_case,
                whole_word: req.whole_word,
                use_regex: req.use_regex,
                max_matches: req.max_matches.unwrap_or(1000),
            };
            let res = tokio::task::spawn_blocking(move || search_files(&opts, &files))
                .await
                .unwrap_or_else(|e| Err(McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "Retry search.")));
            match res {
                Ok(sr) => write_json(&mut stream, 200, &json!({ "ok": true, "data": sr })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/lang/file_symbols") => {
            #[derive(Deserialize)]
            struct Req { file: String, content: Option<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let syms = if let Some(ref c) = req.content {
                parse_cpp_file_symbols(&req.file, c)
            } else {
                let Some(safe_path) = state.is_path_allowed(Path::new(&req.file)).await else {
                    return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Path is outside allowed roots." } })).await;
                };
                match std::fs::read(&safe_path) {
                    Ok(bytes) => parse_cpp_file_symbols(&safe_path.to_string_lossy(), &String::from_utf8_lossy(&bytes)),
                    Err(e) => return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
                }
            };
            write_json(&mut stream, 200, &json!({ "ok": true, "data": syms })).await
        }
        ("POST", "/api/symbols") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                #[serde(default)]
                filter: String,
                #[serde(default)]
                ram_only: bool,
                #[serde(default)]
                scalar32_only: bool,
                #[serde(default)]
                offset: usize,
                limit: Option<usize>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.load_symbols_cached(Path::new(&req.elf_path)).await {
                Ok(idx) => {
                    let needle = req.filter.to_ascii_lowercase();
                    let mut vars: Vec<_> = idx
                        .variables
                        .iter()
                        .filter(|v| {
                            if req.ram_only
                                && !matches!(
                                    v.region_kind,
                                    MemoryRegionKind::LiveSharedRam | MemoryRegionKind::GeneralRam
                                )
                            {
                                return false;
                            }
                            if req.scalar32_only && !v.scalar_type.map(|t| t.is_natural_32bit()).unwrap_or(false) {
                                return false;
                            }
                            needle.is_empty()
                                || v.name.to_ascii_lowercase().contains(&needle)
                                || v.qualified_name.to_ascii_lowercase().contains(&needle)
                        })
                        .collect();
                    vars.sort_by_key(|v| {
                        let exact = !needle.is_empty()
                            && (v.name.eq_ignore_ascii_case(&req.filter)
                                || v.qualified_name.eq_ignore_ascii_case(&req.filter));
                        (!exact, v.address.is_none(), v.address.unwrap_or(u64::MAX), &v.name)
                    });
                    let matched = vars.len();
                    let take = req.limit.unwrap_or(150).min(500);
                    let list: Vec<_> = vars.into_iter().skip(req.offset).take(take).cloned().collect();
                    let has_more = req.offset + list.len() < matched;
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": {
                            "artifact": idx.artifact,
                            "total": idx.variables.len(),
                            "matched": matched,
                            "offset": req.offset,
                            "limit": take,
                            "has_more": has_more,
                            "variables": list,
                        }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/symbols/resolve") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                query: String,
                #[serde(default)]
                source_file: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.load_symbols_cached(Path::new(&req.elf_path)).await {
                Ok(idx) => match idx.resolve_with_source(&req.query, req.source_file.as_deref()) {
                    Ok(var) => write_json(&mut stream, 200, &json!({ "ok": true, "data": var })).await,
                    Err(e) => {
                        let status = if e.code == ErrorCode::SymbolAmbiguous {
                            409
                        } else if e.code == ErrorCode::NotFound {
                            404
                        } else {
                            400
                        };
                        write_json(&mut stream, status, &json!({ "ok": false, "error": e })).await
                    }
                },
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("GET", "/api/telemetry/ports") => {
            let ports = mcu_telemetry::list_ports();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "ports": ports } })).await
        }
        ("GET", "/api/telemetry/status") => {
            let status = state.telemetry.status().await;
            let channels = state.telemetry.get_channels().await;
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "status": status, "channels": channels } })).await
        }
        ("POST", "/api/telemetry/connect") => {
            #[derive(Deserialize)]
            struct Req {
                #[serde(default = "default_demo_src")]
                source: String,
                #[serde(default)]
                port: Option<String>,
                #[serde(default = "default_baud")]
                baud: u32,
                #[serde(default = "default_passive_mode")]
                mode: String,
                #[serde(default = "default_ch_count")]
                channel_count: usize,
                #[serde(default = "default_demo_hz")]
                demo_hz: u32,
                #[serde(default)]
                udp_bind: Option<String>,
                #[serde(default)]
                udp_remote: Option<String>,
            }
            fn default_demo_src() -> String { "demo".into() }
            fn default_baud() -> u32 { 921_600 }
            fn default_passive_mode() -> String { "passive".into() }
            fn default_ch_count() -> usize { 4 }
            fn default_demo_hz() -> u32 { 100 }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state
                .telemetry
                .connect(
                    req.source,
                    req.port,
                    req.baud,
                    req.mode,
                    req.channel_count,
                    req.demo_hz,
                    req.udp_bind,
                    req.udp_remote,
                )
                .await
            {
                Ok(status) => write_json(&mut stream, 200, &json!({ "ok": true, "data": status })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/disconnect") => {
            state.telemetry.disconnect().await;
            let status = state.telemetry.status().await;
            write_json(&mut stream, 200, &json!({ "ok": true, "data": status })).await
        }
        ("POST", "/api/telemetry/channels") => {
            #[derive(Deserialize)]
            struct Req {
                channels: Vec<mcu_telemetry::TelemetryChannel>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let saved = state.telemetry.set_channels(req.channels).await;
            let gen = state.telemetry.generation();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "channels": saved, "generation": gen } })).await
        }
        ("POST", "/api/telemetry/channels/rebind") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.load_symbols_cached(Path::new(&req.elf_path)).await {
                Ok(idx) => {
                    let channels = state.telemetry.rebind_channels(&idx).await;
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": {
                            "channels": channels,
                            "axon_fingerprint": idx.artifact.axon_fingerprint,
                            "axon_fingerprint_source": idx.artifact.axon_fingerprint_source,
                        }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/telemetry/config/push") => {
            #[derive(Deserialize, Default)]
            struct Req {
                #[serde(default)]
                max_channels: Option<usize>,
                #[serde(default)]
                elf_path: Option<String>,
                #[serde(default)]
                fingerprint: Option<u32>,
            }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let mut fp = req.fingerprint;
            let mut ram_ranges: Vec<(u64, u64)> = Vec::new();
            if let Some(ref elf) = req.elf_path.filter(|s| !s.trim().is_empty()) {
                if let Ok(idx) = state.load_symbols_cached(Path::new(elf)).await {
                    if fp.is_none() {
                        fp = idx.artifact.axon_fingerprint;
                    }
                    for r in &idx.regions {
                        if matches!(
                            r.kind,
                            MemoryRegionKind::LiveSharedRam | MemoryRegionKind::GeneralRam
                        ) {
                            ram_ranges.push((r.start, r.end));
                        }
                    }
                }
            }
            let extra = if ram_ranges.is_empty() {
                None
            } else {
                Some(ram_ranges.as_slice())
            };
            match state
                .telemetry
                .push_axon_config(
                    req.max_channels.unwrap_or(mcu_telemetry::DEFAULT_MAX_CHANNELS),
                    fp,
                    extra,
                )
                .await
            {
                Ok((bytes, used_fp, ch_count)) => write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": {
                        "bytes_sent": bytes,
                        "fingerprint": used_fp,
                        "channel_count": ch_count,
                        "generation": state.telemetry.generation(),
                    }
                })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/sdk/detect") => {
            #[derive(Deserialize, Default)]
            struct Req {
                #[serde(default)]
                project_path: Option<String>,
                #[serde(default)]
                target_name: Option<String>,
                #[serde(default)]
                elf_path: Option<String>,
            }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let mut device = String::new();
            let mut project_kind = "unknown".to_string();
            let mut install_dir = String::new();
            let mut detected_port = "bare_metal".to_string();
            let mut detection_reason = "未打开工程，默认裸机 (PRIMASK)".to_string();
            let mut ram_regions: Vec<mcu_telemetry::sdk_generator::RamRegionSpec> = Vec::new();
            let mut scan_haystack = String::new();

            fn parse_hex_or_dec_u32(s: &str) -> Option<u32> {
                let t = s.trim();
                if t.is_empty() {
                    return None;
                }
                if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    t.parse::<u32>().ok()
                }
            }

            if let Some(ref proj_str) = req.project_path.as_ref().filter(|s| !s.trim().is_empty()) {
                let proj_path = Path::new(proj_str.trim());
                let uv_dir = proj_path.parent().unwrap_or_else(|| Path::new("."));
                let base_dir = if uv_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| matches!(n.to_ascii_lowercase().as_str(), "mdk-arm" | "mdk" | "keil"))
                    .unwrap_or(false)
                {
                    if let Some(parent) = uv_dir.parent() {
                        if parent.join("Middlewares").exists() || parent.join("Core").exists() {
                            parent
                        } else {
                            uv_dir
                        }
                    } else {
                        uv_dir
                    }
                } else {
                    uv_dir
                };
                let raw_install = base_dir
                    .join("Middlewares")
                    .join("AxonTelemetry")
                    .to_string_lossy()
                    .to_string();
                install_dir = raw_install
                    .strip_prefix(r"\\?\")
                    .or_else(|| raw_install.strip_prefix("//?/"))
                    .unwrap_or(&raw_install)
                    .to_string();

                let is_uvprojx = proj_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("uvprojx"))
                    .unwrap_or(false);

                if is_uvprojx {
                    project_kind = "uvprojx".to_string();
                    if let Ok(model) =
                        mcu_project::inspect_uvprojx(proj_path, req.target_name.as_deref())
                    {
                        if let Some(tgt) = model.targets.first() {
                            device = tgt.device.clone().unwrap_or_default();
                            for g in &tgt.groups {
                                scan_haystack.push_str(g);
                                scan_haystack.push('\n');
                            }
                            for f in &tgt.files {
                                scan_haystack.push_str(&f.path);
                                scan_haystack.push('\n');
                            }
                        }
                    }
                    if let Ok(opts) =
                        mcu_project::load_target_options(proj_path, req.target_name.as_deref())
                    {
                        if device.is_empty() {
                            device = opts.device.device.clone();
                        }
                        scan_haystack.push_str(&opts.c_cpp.include_paths);
                        scan_haystack.push('\n');
                        scan_haystack.push_str(&opts.c_cpp.defines);
                        scan_haystack.push('\n');
                        for slot in &opts.target.ram_areas {
                            if !slot.enabled {
                                continue;
                            }
                            if let (Some(start), Some(size)) = (
                                parse_hex_or_dec_u32(&slot.start),
                                parse_hex_or_dec_u32(&slot.size),
                            ) {
                                if size > 0 {
                                    if let Some(end) = start.checked_add(size) {
                                        ram_regions.push(
                                            mcu_telemetry::sdk_generator::RamRegionSpec {
                                                name: if slot.label.trim().is_empty() {
                                                    format!("RAM_{}", ram_regions.len())
                                                } else {
                                                    slot.label.trim().to_string()
                                                },
                                                start,
                                                end,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                } else {
                    project_kind = "cmake".to_string();
                }

                let lower = scan_haystack.to_ascii_lowercase();
                if lower.contains("freertos")
                    || lower.contains("cmsis_os")
                    || lower.contains("tasks.c")
                    || lower.contains("portmacro")
                {
                    detected_port = "freertos".to_string();
                    detection_reason = "检测到 FreeRTOS（工程组/源码/头文件路径）".to_string();
                } else if lower.contains("rtthread")
                    || lower.contains("rt-thread")
                    || lower.contains("threadx")
                    || lower.contains("tx_api")
                {
                    detected_port = "custom".to_string();
                    detection_reason =
                        "检测到第三方 RTOS，已切换自定义临界区（保留 axon_port_user.h）"
                            .to_string();
                } else {
                    detected_port = "bare_metal".to_string();
                    detection_reason = "未检测到 RTOS，默认裸机 (PRIMASK)".to_string();
                }
            }

            if let Some(ref elf) = req.elf_path.as_ref().filter(|s| !s.trim().is_empty()) {
                if let Ok(idx) = state.load_symbols_cached(Path::new(elf.trim())).await {
                    for r in &idx.regions {
                        if matches!(
                            r.kind,
                            MemoryRegionKind::LiveSharedRam | MemoryRegionKind::GeneralRam
                        ) && r.start < r.end
                            && r.end <= u32::MAX as u64
                        {
                            let s = r.start as u32;
                            let e = r.end as u32;
                            let exists = ram_regions.iter().any(|x| x.start <= s && x.end >= e);
                            if !exists {
                                ram_regions.push(mcu_telemetry::sdk_generator::RamRegionSpec {
                                    name: format!("ELF_RAM_{}", ram_regions.len()),
                                    start: s,
                                    end: e,
                                });
                            }
                        }
                    }
                }
            }

            if ram_regions.is_empty() {
                ram_regions = mcu_telemetry::sdk_generator::default_ram_regions();
            }

            let already_installed = !install_dir.is_empty()
                && Path::new(&install_dir).join("axon_telemetry.c").exists();
            let options = mcu_telemetry::sdk_generator::SdkOptions {
                port: detected_port.clone(),
                ram_regions,
                ..mcu_telemetry::sdk_generator::SdkOptions::default()
            };

            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "device": device,
                    "project_kind": project_kind,
                    "install_dir": install_dir,
                    "already_installed": already_installed,
                    "detected_port": detected_port,
                    "detection_reason": detection_reason,
                    "options": options,
                }
            })).await
        }
        ("POST", "/api/telemetry/sdk/preview") => {
            #[derive(Deserialize)]
            struct Req {
                options: mcu_telemetry::sdk_generator::SdkOptions,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match mcu_telemetry::sdk_generator::generate_sdk_files(&req.options) {
                Ok(files) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "files": files } })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/sdk/install") => {
            #[derive(Deserialize)]
            struct Req {
                #[serde(default)]
                project_path: Option<String>,
                #[serde(default)]
                target_name: Option<String>,
                #[serde(default)]
                install_dir: Option<String>,
                options: mcu_telemetry::sdk_generator::SdkOptions,
                #[serde(default = "default_true")]
                register_in_project: bool,
            }
            fn default_true() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let files = match mcu_telemetry::sdk_generator::generate_sdk_files(&req.options) {
                Ok(f) => f,
                Err(msg) => {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await;
                }
            };
            let install_path = if let Some(ref d) = req.install_dir.as_ref().filter(|s| !s.trim().is_empty()) {
                PathBuf::from(d.trim())
            } else if let Some(ref p) = req.project_path.as_ref().filter(|s| !s.trim().is_empty()) {
                let proj_path = Path::new(p.trim());
                let uv_dir = proj_path.parent().unwrap_or_else(|| Path::new("."));
                uv_dir.join("Middlewares").join("AxonTelemetry")
            } else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "请先打开工程或指定安装目录。" } })).await;
            };

            let files_written = match mcu_telemetry::sdk_generator::write_sdk_to_dir(&files, &install_path) {
                Ok(w) => w,
                Err(msg) => {
                    return write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": msg } })).await;
                }
            };
            state.add_allowed_root(&install_path).await;
            state.add_write_root(&install_path).await;
            let examples_dir = install_path.join("examples");
            if examples_dir.is_dir() {
                state.add_allowed_root(&examples_dir).await;
                state.add_write_root(&examples_dir).await;
            }

            let mut uvprojx_updated = false;
            let mut always_build_set = false;
            let mut include_path_added = false;
            let mut include_path_value = String::new();

            if req.register_in_project {
                if let Some(ref p) = req.project_path.as_ref().filter(|s| !s.trim().is_empty()) {
                    let proj_path = Path::new(p.trim());
                    let is_uvprojx = proj_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("uvprojx"))
                        .unwrap_or(false);
                    if is_uvprojx {
                        let target = if let Some(ref tn) = req.target_name.as_ref().filter(|s| !s.trim().is_empty()) {
                            tn.trim().to_string()
                        } else if let Ok(model) = mcu_project::inspect_uvprojx(proj_path, None) {
                            model.targets.first().map(|t| t.name.clone()).unwrap_or_default()
                        } else {
                            String::new()
                        };
                        if !target.is_empty() {
                            let _ = mcu_project::uvprojx_add_group(proj_path, &target, "AxonTelemetry");
                            let tel_c = install_path.join("axon_telemetry.c");
                            let stamp_c = install_path.join("axon_build_stamp.c");
                            let _ = mcu_project::uvprojx_add_file(
                                proj_path,
                                &target,
                                "AxonTelemetry",
                                &tel_c,
                                false,
                                None,
                            );
                            let _ = mcu_project::uvprojx_add_file(
                                proj_path,
                                &target,
                                "AxonTelemetry",
                                &stamp_c,
                                false,
                                None,
                            );
                            if mcu_project::uvprojx_set_file_always_build(
                                proj_path,
                                &target,
                                "AxonTelemetry",
                                &stamp_c.to_string_lossy(),
                                true,
                            )
                            .is_ok()
                            {
                                always_build_set = true;
                            }
                            if let Ok(mut opts) = mcu_project::load_target_options(proj_path, Some(&target)) {
                                let uv_dir = proj_path.parent().unwrap_or_else(|| Path::new("."));
                                let rel_inc = mcu_project::compute_keil_rel_path(uv_dir, &install_path);
                                include_path_value = rel_inc.clone();
                                let norm = |s: &str| s.trim().replace('\\', "/").trim_end_matches('/').to_ascii_lowercase();
                                let target_norm = norm(&rel_inc);
                                let exists = opts
                                    .c_cpp
                                    .include_paths
                                    .split(';')
                                    .any(|entry| norm(entry) == target_norm);
                                if !exists && !rel_inc.is_empty() {
                                    if opts.c_cpp.include_paths.trim().is_empty() {
                                        opts.c_cpp.include_paths = rel_inc;
                                    } else {
                                        opts.c_cpp.include_paths = format!(
                                            "{};{}",
                                            opts.c_cpp.include_paths.trim_end_matches(';'),
                                            rel_inc
                                        );
                                    }
                                    if mcu_project::save_target_options(proj_path, &opts).is_ok() {
                                        include_path_added = true;
                                    }
                                }
                            }
                            uvprojx_updated = true;
                        }
                    }
                }
            }

            let raw_install_out = install_path.to_string_lossy().to_string();
            let clean_install_out = raw_install_out
                .strip_prefix(r"\\?\")
                .or_else(|| raw_install_out.strip_prefix("//?/"))
                .unwrap_or(&raw_install_out)
                .to_string();
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "install_dir": clean_install_out,
                    "files_written": files_written,
                    "uvprojx_updated": uvprojx_updated,
                    "always_build_set": always_build_set,
                    "include_path_added": include_path_added,
                    "include_path_value": include_path_value,
                }
            })).await
        }
        ("POST", "/api/telemetry/record/start") => {
            #[derive(Deserialize, Default)]
            struct Req {
                #[serde(default)]
                path: Option<String>,
            }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let p = req.path.filter(|s| !s.trim().is_empty()).map(PathBuf::from);
            match state.telemetry.start_recording(p).await {
                Ok(path) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "path": path } })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/record/stop") => {
            match state.telemetry.stop_recording().await {
                Ok(Some((path, samples))) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "path": path, "samples": samples } })).await,
                Ok(None) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "path": null, "samples": 0 } })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/replay") => {
            #[derive(Deserialize)]
            struct Req {
                path: String,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match mcu_telemetry::load_telemetry_csv(Path::new(&req.path)) {
                Ok(data) => write_json(&mut stream, 200, &json!({ "ok": true, "data": data })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("POST", "/api/telemetry/blackbox/arm") => {
            let Ok(cfg) = serde_json::from_slice::<mcu_telemetry::BlackboxTriggerConfig>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid blackbox config" } })).await;
            };
            let st = state.telemetry.arm_blackbox(cfg).await;
            write_json(&mut stream, 200, &json!({ "ok": true, "data": st })).await
        }
        ("POST", "/api/telemetry/blackbox/dump") => {
            match state.telemetry.dump_blackbox().await {
                Ok(path) => write_json(&mut stream, 200, &json!({ "ok": true, "data": { "path": path } })).await,
                Err(msg) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": msg } })).await,
            }
        }
        ("GET", "/api/scope-stream") => {
            let token = query_param(query, "token").unwrap_or_default();
            if token != state.session_token {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Missing or invalid stream token." }
                })).await;
            }
            let headers_out = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
            if stream.write_all(headers_out.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                return Ok(());
            }
            let mut rx = state.telemetry.subscribe();
            let mut payload = Vec::with_capacity(4096);
            loop {
                match rx.recv().await {
                    Ok(mcu_telemetry::TelemetryWsEvent::Batch { samples, .. }) => {
                        if !encode_axsc_packet(state.telemetry.generation(), &samples, &mut payload) {
                            continue;
                        }
                        let chunk_head = format!("{:x}\r\n", payload.len());
                        if stream.write_all(chunk_head.as_bytes()).await.is_err()
                            || stream.write_all(&payload).await.is_err()
                            || stream.write_all(b"\r\n").await.is_err()
                            || stream.flush().await.is_err()
                        {
                            break;
                        }
                    }
                    Ok(_) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            let _ = stream.write_all(b"0\r\n\r\n").await;
            let _ = stream.flush().await;
            Ok(())
        }
        ("GET", "/api/telemetry/ws") => {
            let token = query_param(query, "token").unwrap_or_default();
            if token != state.session_token {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Missing or invalid WebSocket token." }
                })).await;
            }
            let Some(ws_key) = headers.get("sec-websocket-key").cloned() else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing Sec-WebSocket-Key" } })).await;
            };
            let accept = crate::ws::compute_ws_accept(&ws_key);
            let resp_head = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if stream.write_all(resp_head.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                return Ok(());
            }
            let mut rx = state.telemetry.subscribe();
            let (mut reader, mut writer) = tokio::io::split(stream);
            let mut bin_buf = Vec::with_capacity(4096);
            let mut last_stats_at = Instant::now() - std::time::Duration::from_secs(2);
            let init_st = state.telemetry.status().await;
            if let Ok(text) = serde_json::to_string(&mcu_telemetry::TelemetryWsEvent::Status { status: init_st }) {
                if crate::ws::write_ws_frame(&mut writer, 0x01, text.as_bytes()).await.is_err() {
                    return Ok(());
                }
            }
            loop {
                tokio::select! {
                    msg = crate::ws::read_ws_frame(&mut reader) => {
                        match msg {
                            Ok(Some(crate::ws::WsMessage::Ping(p))) => {
                                if crate::ws::write_ws_frame(&mut writer, 0x0A, &p).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Some(crate::ws::WsMessage::Close)) | Ok(None) | Err(_) => break,
                            _ => {}
                        }
                    }
                    ev = rx.recv() => {
                        match ev {
                            Ok(mcu_telemetry::TelemetryWsEvent::Batch { samples, dropped_chunks, sync_errors, .. }) => {
                                if encode_axsc_packet(state.telemetry.generation(), &samples, &mut bin_buf) {
                                    if crate::ws::write_ws_frame(&mut writer, 0x02, &bin_buf).await.is_err() {
                                        break;
                                    }
                                }
                                if last_stats_at.elapsed() >= std::time::Duration::from_secs(1) {
                                    last_stats_at = Instant::now();
                                    let stats_json = json!({
                                        "type": "stats",
                                        "dropped_chunks": dropped_chunks,
                                        "sync_errors": sync_errors
                                    });
                                    if let Ok(text) = serde_json::to_string(&stats_json) {
                                        if crate::ws::write_ws_frame(&mut writer, 0x01, text.as_bytes()).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                            Ok(event) => {
                                if let Ok(text) = serde_json::to_string(&event) {
                                    if crate::ws::write_ws_frame(&mut writer, 0x01, text.as_bytes()).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
            Ok(())
        }
        ("POST", "/api/symbols/members") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                type_id: u32,
                base_address: u64,
                #[serde(default)]
                prefix: String,
                #[serde(default)]
                deref: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.load_symbols_cached(Path::new(&req.elf_path)).await {
                Ok(idx) => {
                    let members = idx.expand_type_members(req.type_id, req.base_address, &req.prefix, req.deref);
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "members": members }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/symbols/lookup_addrs") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                addresses: Vec<u64>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            match state.load_symbols_cached(Path::new(&req.elf_path)).await {
                Ok(idx) => {
                    let mut symbols = serde_json::Map::new();
                    for addr in req.addresses.into_iter().take(256) {
                        if let Some(hint) = idx.describe_address(addr) {
                            symbols.insert(
                                format!("0x{addr:08x}"),
                                serde_json::to_value(hint).unwrap_or(Value::Null),
                            );
                        }
                    }
                    write_json(&mut stream, 200, &json!({
                        "ok": true,
                        "data": { "symbols": symbols }
                    })).await
                }
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/live/open") => {
            fn default_true_bool() -> bool { true }
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                probe_serial: String,
                chip: String,
                whitelist_path: Option<String>,
                session_id: Option<String>,
                #[serde(default)]
                halt_on_connect: bool,
                #[serde(default = "default_true_bool")]
                reset_on_connect: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let ipc = IpcRequest::LiveOpen {
                elf_path: req.elf_path,
                probe_serial: req.probe_serial,
                chip: req.chip,
                whitelist_path: req.whitelist_path.filter(|s| !s.trim().is_empty()),
                session_id: req.session_id,
                halt_on_connect: req.halt_on_connect,
                reset_on_connect: req.reset_on_connect,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("GET", "/api/live/status") => {
            let sid = query_param(query, "session_id");
            match send_request(&state.pipe_name, &IpcRequest::LiveList).await {
                Ok(resp) if resp.ok => {
                    let list = resp.data.and_then(|d| d.as_array().cloned()).unwrap_or_default();
                    let active = if let Some(ref s) = sid {
                        list.iter().find(|x| x.get("session_id").and_then(|v| v.as_str()) == Some(s.as_str())).cloned()
                    } else {
                        list.first().cloned()
                    };
                    write_json(&mut stream, 200, &json!({ "ok": true, "data": { "active": active, "sessions": list } })).await
                }
                Ok(resp) => write_json(&mut stream, 400, &serde_json::to_value(resp).unwrap_or_default()).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("POST", "/api/live/close") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::LiveClose { session_id: req.session_id }).await
        }
        ("GET", "/api/debug/state") => {
            let sid = query_param(query, "session_id");
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugState { session_id: sid }).await
        }
        ("POST", "/api/debug/halt") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugHalt { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/reset") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                #[serde(default = "default_true_bool")]
                halt: bool,
            }
            fn default_true_bool() -> bool { true }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or(Req { session_id: None, halt: true });
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugReset { session_id: req.session_id, halt: req.halt }).await
        }
        ("POST", "/api/debug/write_var") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                variable: String,
                new_value: f64,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON (expected variable + new_value)" } })).await;
            };
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugWriteVariable {
                session_id: req.session_id,
                variable: req.variable,
                new_value: req.new_value,
            }).await
        }
        ("POST", "/api/debug/continue") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugContinue { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/step") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugStep { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/step_in") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                #[serde(default = "default_true_bool")]
                source_level: bool,
            }
            fn default_true_bool() -> bool { true }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or(Req { session_id: None, source_level: true });
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugStepIn { session_id: req.session_id, source_level: req.source_level }).await
        }
        ("POST", "/api/debug/step_over") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugStepOver { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/step_out") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugStepOut { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/run_to_line") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                file: String,
                line: u32,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON (expected file + line)" } })).await;
            };
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugRunToLine {
                session_id: req.session_id,
                file: req.file,
                line: req.line,
            }).await
        }
        ("POST", "/api/debug/breakpoint") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                action: String,
                id: Option<u64>,
                kind: Option<mcu_engine::BreakpointKind>,
                address: Option<u64>,
                file: Option<String>,
                line: Option<u32>,
                expression: Option<String>,
                condition: Option<String>,
                hit_count_target: Option<u32>,
                command: Option<String>,
                access: Option<mcu_engine::WatchpointAccess>,
                size: Option<u32>,
                size_unit: Option<String>,
                enabled: Option<bool>,
                clear_all: Option<bool>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON (expected action + breakpoint specification)" } })).await;
            };
            let action = req.action.to_ascii_lowercase();
            let ipc = if action == "clear_all" || req.clear_all == Some(true) {
                IpcRequest::DebugBreakpointRemove {
                    session_id: req.session_id,
                    id: None,
                    address: None,
                    clear_all: true,
                }
            } else if action == "toggle" {
                let Some(id) = req.id else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing breakpoint id for toggle" } })).await;
                };
                IpcRequest::DebugBreakpointToggle {
                    session_id: req.session_id,
                    id,
                    enabled: req.enabled.unwrap_or(true),
                }
            } else if action == "clear" {
                if let Some(id) = req.id {
                    IpcRequest::DebugBreakpointRemove {
                        session_id: req.session_id,
                        id: Some(id),
                        address: req.address,
                        clear_all: false,
                    }
                } else if let (Some(file), Some(line)) = (req.file, req.line) {
                    IpcRequest::DebugSourceBreakpointClear { session_id: req.session_id, file, line }
                } else if let Some(address) = req.address {
                    IpcRequest::DebugBreakpointClear { session_id: req.session_id, address }
                } else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Specify id, address, or file+line to clear" } })).await;
                }
            } else {
                let has_extended = action == "update"
                    || req.id.is_some()
                    || req.kind == Some(mcu_engine::BreakpointKind::Watchpoint)
                    || req.access.is_some()
                    || req.condition.is_some()
                    || req.hit_count_target.is_some()
                    || req.command.is_some()
                    || req.expression.is_some()
                    || req.enabled == Some(false);
                if has_extended {
                    let spec = mcu_engine::BreakpointSpec {
                        id: req.id,
                        kind: req.kind.unwrap_or_default(),
                        address: req.address,
                        file: req.file,
                        line: req.line,
                        expression: req.expression,
                        condition: req.condition,
                        hit_count_target: req.hit_count_target,
                        command: req.command,
                        access: req.access,
                        size: req.size,
                        size_unit: req.size_unit,
                        enabled: req.enabled,
                    };
                    IpcRequest::DebugBreakpointUpsert { session_id: req.session_id, spec }
                } else if let (Some(file), Some(line)) = (req.file, req.line) {
                    IpcRequest::DebugSourceBreakpointSet { session_id: req.session_id, file, line }
                } else if let Some(address) = req.address {
                    IpcRequest::DebugBreakpointSet { session_id: req.session_id, address }
                } else {
                    return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Specify either address, file+line, or expression" } })).await;
                }
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("GET", "/api/debug/disasm") => {
            let sid = query_param(query, "session_id");
            let address = query_param(query, "address").and_then(|s| {
                let t = s.trim();
                if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).ok()
                } else {
                    t.parse::<u64>().ok()
                }
            });
            let count = query_param(query, "count")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(40)
                .clamp(1, 256);
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugDisassemble { session_id: sid, address, count }).await
        }
        ("GET", "/api/debug/memory") => {
            let sid = query_param(query, "session_id");
            let Some(address) = query_param(query, "address").and_then(|s| {
                let t = s.trim();
                if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).ok()
                } else {
                    t.parse::<u64>().ok()
                }
            }) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing or invalid address query parameter" } })).await;
            };
            let length = query_param(query, "length")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(256)
                .clamp(1, 4096);
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::DebugReadMemory { session_id: sid, address, length }).await
        }
        ("POST", "/api/live/poll") => {
            #[derive(Deserialize)]
            struct Req { session_id: Option<String>, vars: Vec<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::PollOnce { session_id: req.session_id, vars: req.vars }).await
        }
        ("GET", "/api/live/whitelist") => {
            let sid = query_param(query, "session_id");
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::WhitelistInfo { session_id: sid }).await
        }
        ("POST", "/api/live/tune") => {
            #[derive(Deserialize)]
            struct Req {
                request_id: Option<String>,
                session_id: Option<String>,
                variable: String,
                expect_raw_bits: Option<u32>,
                expect_value: Option<f64>,
                new_value: f64,
                #[serde(default)]
                mode: Option<String>,
                #[serde(default)]
                operating_mode: Option<String>,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let mode = match req.mode.as_deref() {
                Some("firmware_cooperative") | Some("coop") => TuneMode::FirmwareCooperative,
                _ => TuneMode::DirectRam,
            };
            let ipc = IpcRequest::TuneApply {
                request_id: req.request_id.unwrap_or_else(|| format!("ui-{}", mcu_engine::now_unix_ms())),
                session_id: req.session_id,
                variable: req.variable,
                expect_raw_bits: req.expect_raw_bits,
                expect_value: req.expect_value,
                new_value: req.new_value,
                mode,
                operator: "local_ui".into(),
                grant_id: None,
                require_grant: false,
                operating_mode: req.operating_mode,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("GET", "/api/lang/lsp/status") => {
            let found = tokio::task::spawn_blocking(crate::lsp::find_clangd_executable)
                .await
                .unwrap_or(None);
            let available = found.is_some();
            let path = found.map(|p| p.to_string_lossy().into_owned());
            let engine = if available { "clangd" } else { "cpp_index" };
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "available": available,
                    "path": path,
                    "engine": engine,
                }
            })).await
        }
        ("GET", "/api/lang/lsp/ws") => {
            let token = query_param(query, "token").unwrap_or_default();
            if token != state.session_token {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Missing or invalid WebSocket token." }
                })).await;
            }
            let Some(ws_key) = headers.get("sec-websocket-key").cloned() else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing Sec-WebSocket-Key" } })).await;
            };
            let Some(project_path) = query_param(query, "project_path") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing project_path" } })).await;
            };
            let target = query_param(query, "target").filter(|s| !s.trim().is_empty());
            let Some(safe_proj) = state.is_path_allowed(Path::new(&project_path)).await else {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed roots." }
                })).await;
            };
            let Some(clangd_exe) = tokio::task::spawn_blocking(crate::lsp::find_clangd_executable)
                .await
                .unwrap_or(None)
            else {
                return write_json(&mut stream, 503, &json!({
                    "ok": false,
                    "error": { "code": "NOT_FOUND", "message": "clangd not installed; using built-in cpp_index fallback." }
                })).await;
            };
            let cc_dir = match tokio::task::spawn_blocking(move || {
                crate::lsp::prepare_compile_commands_dir(&safe_proj, target.as_deref())
            })
            .await
            {
                Ok(Ok(dir)) => dir,
                Ok(Err(e)) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
                Err(e) => return write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
            };
            crate::lsp::run_clangd_ws_session(stream, &ws_key, &clangd_exe, &cc_dir).await
        }
        ("POST", "/api/lang/compile_commands") => {
            #[derive(Deserialize)]
            struct Req { project_path: String, target: Option<String> }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let Some(safe_proj) = state.is_write_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({ "ok": false, "error": { "code": "UNAUTHORIZED", "message": "Project path is outside writable roots." } })).await;
            };
            let model = mcu_project::inspect_project(&safe_proj, req.target.as_deref());
            let model = match model {
                Ok(m) => m,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let content = match generate_compile_commands(&model, req.target.as_deref()) {
                Ok(c) => c,
                Err(e) => return write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            };
            let out_path = PathBuf::from(&model.base_dir).join("compile_commands.json");
            let entries_count: usize = serde_json::from_str::<Vec<Value>>(&content).map(|v| v.len()).unwrap_or(0);
            match std::fs::write(&out_path, content.as_bytes()) {
                Ok(()) => write_json(&mut stream, 200, &json!({
                    "ok": true,
                    "data": { "path": out_path.to_string_lossy().trim_start_matches(r"\\?\"), "entries": entries_count }
                })).await,
                Err(e) => write_json(&mut stream, 500, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
            }
        }
        ("GET", "/api/flash/progress") => {
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::FlashProgress).await
        }
        ("POST", "/api/flash/plan") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                probe_serial: String,
                chip: String,
                #[serde(default = "default_true_b")]
                verify: bool,
                #[serde(default)]
                preverify: bool,
                #[serde(default = "default_true_b")]
                reset_and_run: bool,
                #[serde(default)]
                erase_mode: Option<String>,
                #[serde(default)]
                flm_path: Option<String>,
                #[serde(default)]
                ram_start: Option<u64>,
                #[serde(default)]
                ram_size: Option<u64>,
                #[serde(default)]
                dbgconf_path: Option<String>,
                #[serde(default)]
                dbgconf_stop_on_error: bool,
                #[serde(default)]
                protocol: Option<String>,
                #[serde(default)]
                speed_khz: Option<u32>,
            }
            fn default_true_b() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let erase_mode = match req.erase_mode.as_deref() {
                Some("erase_full_chip") | Some("full") => mcu_engine::FlashEraseMode::EraseFullChip,
                Some("do_not_erase") | Some("none") => mcu_engine::FlashEraseMode::DoNotErase,
                _ => mcu_engine::FlashEraseMode::EraseSectors,
            };
            let options = mcu_engine::FlashOptions {
                verify: req.verify,
                preverify: req.preverify,
                reset_and_run: req.reset_and_run,
                erase_mode,
                flm_path: req.flm_path.filter(|s| !s.trim().is_empty()),
                ram_start: req.ram_start,
                ram_size: req.ram_size,
                dbgconf_path: req.dbgconf_path.filter(|s| !s.trim().is_empty()),
                dbgconf_stop_on_error: req.dbgconf_stop_on_error,
                protocol: req.protocol,
                speed_khz: req.speed_khz,
            };
            let ipc = IpcRequest::FlashPlan {
                elf_path: req.elf_path,
                probe_serial: req.probe_serial,
                chip: req.chip,
                options,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/flash/apply") => {
            #[derive(Deserialize)]
            struct Req {
                elf_path: String,
                probe_serial: String,
                chip: String,
                #[serde(default = "default_true_b")]
                verify: bool,
                #[serde(default)]
                preverify: bool,
                #[serde(default = "default_true_b")]
                reset_and_run: bool,
                #[serde(default)]
                erase_mode: Option<String>,
                #[serde(default)]
                flm_path: Option<String>,
                #[serde(default)]
                ram_start: Option<u64>,
                #[serde(default)]
                ram_size: Option<u64>,
                #[serde(default)]
                dbgconf_path: Option<String>,
                #[serde(default)]
                dbgconf_stop_on_error: bool,
                #[serde(default)]
                protocol: Option<String>,
                #[serde(default)]
                speed_khz: Option<u32>,
                #[serde(default)]
                confirm: bool,
            }
            fn default_true_b() -> bool { true }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            if !req.confirm {
                return write_json(&mut stream, 400, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Flash download requires explicit confirmation (confirm=true)." }
                })).await;
            }
            let erase_mode = match req.erase_mode.as_deref() {
                Some("erase_full_chip") | Some("full") => mcu_engine::FlashEraseMode::EraseFullChip,
                Some("do_not_erase") | Some("none") => mcu_engine::FlashEraseMode::DoNotErase,
                _ => mcu_engine::FlashEraseMode::EraseSectors,
            };
            let options = mcu_engine::FlashOptions {
                verify: req.verify,
                preverify: req.preverify,
                reset_and_run: req.reset_and_run,
                erase_mode,
                flm_path: req.flm_path.filter(|s| !s.trim().is_empty()),
                ram_start: req.ram_start,
                ram_size: req.ram_size,
                dbgconf_path: req.dbgconf_path.filter(|s| !s.trim().is_empty()),
                dbgconf_stop_on_error: req.dbgconf_stop_on_error,
                protocol: req.protocol,
                speed_khz: req.speed_khz,
            };
            let ipc = IpcRequest::FlashApply {
                elf_path: req.elf_path,
                probe_serial: req.probe_serial,
                chip: req.chip,
                options,
                operator: "local_ide".into(),
                grant_id: None,
                require_grant: false,
                confirm: true,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/trace/start") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                #[serde(default)]
                config: mcu_engine::TraceConfig,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let ipc = IpcRequest::TraceStart {
                session_id: req.session_id,
                config: req.config,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/trace/stop") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::TraceStop { session_id: req.session_id }).await
        }
        ("POST", "/api/trace/poll") => {
            #[derive(Deserialize, Default)]
            struct Req {
                session_id: Option<String>,
                #[serde(default)]
                after_seq: u64,
                #[serde(default)]
                port_filter: Option<u8>,
                #[serde(default = "default_trace_limit_ui")]
                limit: usize,
            }
            fn default_trace_limit_ui() -> usize { 200 }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let ipc = IpcRequest::TracePoll {
                session_id: req.session_id,
                after_seq: req.after_seq,
                port_filter: req.port_filter,
                limit: req.limit,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/trace/clear") => {
            #[derive(Deserialize, Default)]
            struct Req { session_id: Option<String> }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::TraceClear { session_id: req.session_id }).await
        }
        ("POST", "/api/debug/dbgconf/run") => {
            #[derive(Deserialize)]
            struct Req {
                session_id: Option<String>,
                path: String,
                chip: String,
                #[serde(default)]
                stop_on_error: bool,
                #[serde(default)]
                dry_run: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let ipc = IpcRequest::DbgConfRun {
                session_id: req.session_id,
                path: req.path,
                chip: req.chip,
                stop_on_error: req.stop_on_error,
                dry_run: req.dry_run,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/flash/uv4") => {
            #[derive(Deserialize)]
            struct Req {
                project_path: String,
                #[serde(default)]
                target: Option<String>,
                #[serde(default)]
                probe_serial: Option<String>,
                #[serde(default)]
                confirm: bool,
            }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            if !req.confirm {
                return write_json(&mut stream, 400, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "UV4 flash requires explicit confirmation (confirm=true)." }
                })).await;
            }
            let Some(safe_proj) = state.is_path_allowed(Path::new(&req.project_path)).await else {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Project path is outside allowed project roots." }
                })).await;
            };
            let ipc = IpcRequest::FlashUv4 {
                project_path: safe_proj.to_string_lossy().into_owned(),
                target: req.target,
                probe_serial: req.probe_serial,
                confirm: true,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("POST", "/api/flash/erase") => {
            #[derive(Deserialize)]
            struct Req { probe_serial: String, chip: String, #[serde(default)] confirm: bool }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            if !req.confirm {
                return write_json(&mut stream, 400, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Flash erase requires explicit confirmation (confirm=true)." }
                })).await;
            }
            let ipc = IpcRequest::FlashErase {
                probe_serial: req.probe_serial,
                chip: req.chip,
                confirm: true,
            };
            proxy_ipc(&mut stream, &state.pipe_name, &ipc).await
        }
        ("GET", "/api/term/list") => {
            let terms = state.terminals.lock().await;
            let mut list: Vec<Value> = terms
                .values()
                .map(|t| {
                    let title = t.title.lock().map(|g| g.clone()).unwrap_or_default();
                    let exited = t.output.lock().map(|g| g.exited).unwrap_or(false);
                    json!({
                        "term_id": t.term_id,
                        "shell": t.shell,
                        "title": title,
                        "cwd": t.cwd,
                        "pid": t.pid,
                        "exited": exited,
                    })
                })
                .collect();
            list.sort_by(|a, b| a["term_id"].as_str().cmp(&b["term_id"].as_str()));
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "terminals": list } })).await
        }
        ("POST", "/api/term/create") => {
            use std::io::Read;
            #[derive(Deserialize, Default)]
            struct Req {
                #[serde(default)]
                shell: String,
                cwd: Option<String>,
                title: Option<String>,
                cols: Option<u16>,
                rows: Option<u16>,
            }
            let req = serde_json::from_slice::<Req>(&body).unwrap_or_default();
            let shell = if req.shell.eq_ignore_ascii_case("cmd") {
                "cmd".to_string()
            } else {
                "powershell".to_string()
            };
            let title = req
                .title
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| shell.clone());
            let cwd_path = if let Some(ref c) = req.cwd {
                if let Some(allowed) = state.is_path_allowed(Path::new(c)).await {
                    if allowed.is_dir() { allowed } else { state.workspace_root.clone() }
                } else {
                    state.workspace_root.clone()
                }
            } else {
                state.workspace_root.clone()
            };
            let cwd_str = cwd_path.to_string_lossy().trim_start_matches(r"\\?\").to_string();
            let cols = req.cols.unwrap_or(100);
            let rows = req.rows.unwrap_or(28);

            let pty = match crate::conpty::ConPty::spawn(&shell, &cwd_path, cols, rows) {
                Ok(p) => Arc::new(p),
                Err(e) => {
                    return write_json(&mut stream, 500, &json!({
                        "ok": false,
                        "error": { "code": "IO_ERROR", "message": format!("Failed to spawn ConPTY ({shell}): {e}") }
                    })).await;
                }
            };
            let pid = pty.pid();
            let out_buf = Arc::new(std::sync::Mutex::new(TermOutputBuf::new()));
            let (broadcast_tx, _) = tokio::sync::broadcast::channel::<Vec<u8>>(256);

            if let Some(mut reader) = pty.take_reader() {
                let buf_ref = Arc::clone(&out_buf);
                let tx_ref = broadcast_tx.clone();
                std::thread::spawn(move || {
                    let mut tmp = [0u8; 4096];
                    loop {
                        match reader.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                let chunk = tmp[..n].to_vec();
                                if let Ok(mut g) = buf_ref.lock() {
                                    g.push(&chunk);
                                }
                                let _ = tx_ref.send(chunk);
                            }
                        }
                    }
                });
            }
            let buf_wait = Arc::clone(&out_buf);
            let pty_wait = Arc::clone(&pty);
            std::thread::spawn(move || {
                let code = pty_wait.wait_exit();
                if let Ok(mut g) = buf_wait.lock() {
                    g.exited = true;
                    g.exit_code = code;
                }
            });

            let term_id = format!("term-{}-{pid}", now_unix_ms());
            let sess = Arc::new(UiTerminalSession {
                term_id: term_id.clone(),
                shell: shell.clone(),
                title: std::sync::Mutex::new(title.clone()),
                cwd: cwd_str.clone(),
                pid,
                pty,
                output: out_buf,
                broadcast_tx,
            });
            state.terminals.lock().await.insert(term_id.clone(), sess);
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "term_id": term_id,
                    "shell": shell,
                    "title": title,
                    "cwd": cwd_str,
                    "pid": pid,
                    "exited": false,
                }
            })).await
        }
        ("POST", "/api/term/write") => {
            #[derive(Deserialize)]
            struct Req { term_id: String, input: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let sess_opt = state.terminals.lock().await.get(&req.term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            match sess.pty.write_bytes(req.input.as_bytes()) {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
            }
        }
        ("POST", "/api/term/resize") => {
            #[derive(Deserialize)]
            struct Req { term_id: String, cols: u16, rows: u16 }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let sess_opt = state.terminals.lock().await.get(&req.term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            match sess.pty.resize(req.cols, req.rows) {
                Ok(()) => write_json(&mut stream, 200, &json!({ "ok": true })).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": e.to_string() } })).await,
            }
        }
        ("GET", "/api/term/ws") => {
            let token = query_param(query, "token").unwrap_or_default();
            if token != state.session_token {
                return write_json(&mut stream, 403, &json!({
                    "ok": false,
                    "error": { "code": "UNAUTHORIZED", "message": "Missing or invalid WebSocket token." }
                })).await;
            }
            let Some(term_id) = query_param(query, "term_id") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing term_id" } })).await;
            };
            let Some(ws_key) = headers.get("sec-websocket-key").cloned() else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing Sec-WebSocket-Key" } })).await;
            };
            let sess_opt = state.terminals.lock().await.get(&term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };

            let accept = crate::ws::compute_ws_accept(&ws_key);
            let resp_head = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            if stream.write_all(resp_head.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                return Ok(());
            }

            // Subscribe BEFORE reading snapshot so no PTY output bytes are dropped between snapshot & stream.
            let mut rx = sess.broadcast_tx.subscribe();
            let snapshot = sess.output.lock().map(|g| g.bytes.clone()).unwrap_or_default();
            let (mut reader, mut writer) = tokio::io::split(stream);
            if !snapshot.is_empty() && crate::ws::write_ws_frame(&mut writer, 0x02, &snapshot).await.is_err() {
                return Ok(());
            }

            loop {
                tokio::select! {
                    msg = crate::ws::read_ws_frame(&mut reader) => {
                        match msg {
                            Ok(Some(crate::ws::WsMessage::Binary(bytes))) => {
                                let _ = sess.pty.write_bytes(&bytes);
                            }
                            Ok(Some(crate::ws::WsMessage::Text(text))) => {
                                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                                    match v.get("type").and_then(|t| t.as_str()) {
                                        Some("input") => {
                                            if let Some(d) = v.get("data").and_then(|x| x.as_str()) {
                                                let _ = sess.pty.write_bytes(d.as_bytes());
                                            }
                                        }
                                        Some("resize") => {
                                            let cols = v.get("cols").and_then(|x| x.as_u64()).unwrap_or(100) as u16;
                                            let rows = v.get("rows").and_then(|x| x.as_u64()).unwrap_or(28) as u16;
                                            let _ = sess.pty.resize(cols, rows);
                                        }
                                        _ => { let _ = sess.pty.write_bytes(text.as_bytes()); }
                                    }
                                } else {
                                    let _ = sess.pty.write_bytes(text.as_bytes());
                                }
                            }
                            Ok(Some(crate::ws::WsMessage::Ping(p))) => {
                                if crate::ws::write_ws_frame(&mut writer, 0x0A, &p).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Some(crate::ws::WsMessage::Pong(_))) => {}
                            Ok(Some(crate::ws::WsMessage::Close)) | Ok(None) | Err(_) => break,
                        }
                    }
                    chunk = rx.recv() => {
                        match chunk {
                            Ok(data) => {
                                if crate::ws::write_ws_frame(&mut writer, 0x02, &data).await.is_err() {
                                    break;
                                }
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }
            }
            Ok(())
        }
        ("GET", "/api/term/poll") => {
            let Some(term_id) = query_param(query, "term_id") else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Missing term_id" } })).await;
            };
            let offset: usize = query_param(query, "offset").and_then(|v| v.parse().ok()).unwrap_or(0);
            let sess_opt = state.terminals.lock().await.get(&term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            let (data, next_offset, exited, exit_code) = if let Ok(g) = sess.output.lock() {
                let (d, nxt) = g.read_from(offset);
                (d, nxt, g.exited, g.exit_code)
            } else {
                (String::new(), offset, false, None)
            };
            write_json(&mut stream, 200, &json!({
                "ok": true,
                "data": {
                    "term_id": term_id,
                    "data": data,
                    "next_offset": next_offset,
                    "exited": exited,
                    "exit_code": exit_code,
                }
            })).await
        }
        ("POST", "/api/term/rename") => {
            #[derive(Deserialize)]
            struct Req { term_id: String, title: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let sess_opt = state.terminals.lock().await.get(&req.term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            if let Ok(mut g) = sess.title.lock() {
                *g = req.title.trim().to_string();
            }
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "term_id": req.term_id, "title": req.title.trim() } })).await
        }
        ("POST", "/api/term/clear") => {
            #[derive(Deserialize)]
            struct Req { term_id: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let sess_opt = state.terminals.lock().await.get(&req.term_id).cloned();
            let Some(sess) = sess_opt else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            let next_offset = sess.output.lock().map(|mut g| g.clear()).unwrap_or(0);
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "next_offset": next_offset } })).await
        }
        ("POST", "/api/term/kill") => {
            #[derive(Deserialize)]
            struct Req { term_id: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            let removed = state.terminals.lock().await.remove(&req.term_id);
            let Some(sess) = removed else {
                return write_json(&mut stream, 404, &json!({ "ok": false, "error": { "code": "NOT_FOUND", "message": "Terminal not found." } })).await;
            };
            sess.pty.close();
            write_json(&mut stream, 200, &json!({ "ok": true, "data": { "term_id": req.term_id, "killed": true } })).await
        }
        ("GET", "/api/live/csv") => {
            let sid = query_param(query, "session_id");
            let vars: Vec<String> = query_param(query, "vars")
                .map(|s| s.split(',').map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect())
                .unwrap_or_default();
            let resp = send_request(&state.pipe_name, &IpcRequest::HistoryDump { session_id: sid, limit: 1024 }).await;
            match resp {
                Ok(r) if r.ok => {
                    let batches: Vec<SampleBatch> = r
                        .data
                        .and_then(|d| serde_json::from_value(d).ok())
                        .unwrap_or_default();
                    let csv = build_csv(&batches, &vars);
                    write_http(
                        &mut stream,
                        200,
                        "OK",
                        "text/csv; charset=utf-8",
                        &[("Content-Disposition", "attachment; filename=\"mcu_watch.csv\"")],
                        csv.as_bytes(),
                    ).await
                }
                Ok(r) => write_json(&mut stream, 400, &serde_json::to_value(r).unwrap_or_default()).await,
                Err(e) => write_json(&mut stream, 400, &json!({ "ok": false, "error": e })).await,
            }
        }
        ("GET", "/api/mcp/info") => {
            let current_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("mcu.exe"));
            let exe_path = if current_exe
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("mcu-desktop.exe"))
            {
                let sibling = current_exe.with_file_name("mcu.exe");
                if sibling.is_file() {
                    sibling
                } else {
                    current_exe
                }
            } else {
                current_exe
            };
            let exe_str = exe_path.to_string_lossy().into_owned();
            let pipe_name = state.pipe_name.clone();
            let active_project_root = state
                .active_project_root
                .lock()
                .await
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());
            let agy_add_cmd = format!(
                "agy mcp add rust-mcu-studio -- \"{exe_str}\" --pipe \"{pipe_name}\" mcp --stdio"
            );
            let mcp_json = serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "rust-mcu-studio": {
                        "command": exe_str,
                        "args": ["--pipe", pipe_name, "mcp", "--stdio"]
                    }
                }
            }))
            .unwrap_or_default();
            let proj_line = active_project_root
                .as_deref()
                .map(|p| format!("当前工程目录：{p}\n"))
                .unwrap_or_default();
            let connect_prompt = format!(
                "你已接入 Rust MCU Studio MCP 服务（server: rust-mcu-studio）。\n\
                 {proj_line}\
                 常用工具（下划线命名）：\n\
                 - session_status: 查看当前调试会话与停核计数\n\
                 - project_inspect: 检查当前工作区内的 .uvprojx 或 CMake 工程\n\
                 - watch_poll: 非侵入式按需采样 DWARF 变量（支持 count/hz/duration_ms/save_csv）\n\
                 - memory_read: 安全读取 RAM/Flash（外设 MMIO/PPB 请改用 register_read + SVD）\n\
                 - scope_status / scope_capture / scope_measure: 查看、无侵入录制并分析示波器波形与超调量\n\
                 - tune_propose / build_propose / flash_propose: 写操作仅提交申请，需用户在本机 MCP 授权面板批准\n\
                 请先调用 session_status 确认连接状态。"
            );
            write_json(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "data": {
                        "exe_path": exe_str,
                        "pipe_name": state.pipe_name,
                        "active_project_root": active_project_root,
                        "agy_add_cmd": agy_add_cmd,
                        "mcp_json": mcp_json,
                        "connect_prompt": connect_prompt,
                    }
                }),
            )
            .await
        }
        ("GET", "/api/auth/grants") => proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::AuthList).await,
        ("POST", "/api/auth/approve") => {
            #[derive(Deserialize)]
            struct Req { grant_id: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::AuthApprove { grant_id: req.grant_id, approver: "local_ui".into() }).await
        }
        ("POST", "/api/auth/deny") => {
            #[derive(Deserialize)]
            struct Req { grant_id: String }
            let Ok(req) = serde_json::from_slice::<Req>(&body) else {
                return write_json(&mut stream, 400, &json!({ "ok": false, "error": { "message": "Invalid JSON" } })).await;
            };
            proxy_ipc(&mut stream, &state.pipe_name, &IpcRequest::AuthDeny { grant_id: req.grant_id, approver: "local_ui".into() }).await
        }
        _ => write_json(&mut stream, 404, &json!({ "ok": false, "error": { "message": format!("Not found: {method} {path}") } })).await,
    }
}

async fn proxy_ipc(stream: &mut TcpStream, pipe_name: &str, req: &IpcRequest) -> std::io::Result<()> {
    match send_request(pipe_name, req).await {
        Ok(resp) => {
            let status = write_ipc_resp_status(&resp);
            let val = serde_json::to_value(&resp).unwrap_or_default();
            write_json(stream, status, &val).await
        }
        Err(e) => write_json(stream, 400, &json!({ "ok": false, "error": e })).await,
    }
}

fn open_native_file_dialog(kind: &str, initial_dir: Option<&str>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::ptr::{null, null_mut};

        const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
        const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
        const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
        const OFN_EXPLORER: u32 = 0x0008_0000;
        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
        const WS_POPUP: u32 = 0x8000_0000;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        const HWND_TOPMOST: *mut c_void = -1isize as *mut c_void;

        #[repr(C)]
        struct Rect {
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
        }

        #[repr(C)]
        struct OpenFileNameW {
            l_struct_size: u32,
            hwnd_owner: *mut c_void,
            h_instance: *mut c_void,
            lpstr_filter: *const u16,
            lpstr_custom_filter: *mut u16,
            n_max_cust_filter: u32,
            n_filter_index: u32,
            lpstr_file: *mut u16,
            n_max_file: u32,
            lpstr_file_title: *mut u16,
            n_max_file_title: u32,
            lpstr_initial_dir: *const u16,
            lpstr_title: *const u16,
            flags: u32,
            n_file_offset: u16,
            n_file_extension: u16,
            lpstr_def_ext: *const u16,
            l_cust_data: isize,
            lpfn_hook: *const c_void,
            lp_template_name: *const u16,
            pv_reserved: *mut c_void,
            dw_reserved: u32,
            flags_ex: u32,
        }

        #[link(name = "comdlg32")]
        extern "system" {
            fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
            fn CoUninitialize();
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetForegroundWindow() -> *mut c_void;
            fn GetWindowThreadProcessId(hwnd: *mut c_void, lpdw_process_id: *mut u32) -> u32;
            fn GetWindowRect(hwnd: *mut c_void, lp_rect: *mut Rect) -> i32;
            fn AttachThreadInput(id_attach: u32, id_attach_to: u32, f_attach: i32) -> i32;
            fn CreateWindowExW(
                dw_ex_style: u32,
                lp_class_name: *const u16,
                lp_window_name: *const u16,
                dw_style: u32,
                x: i32,
                y: i32,
                n_width: i32,
                n_height: i32,
                hwnd_parent: *mut c_void,
                h_menu: *mut c_void,
                h_instance: *mut c_void,
                lp_param: *mut c_void,
            ) -> *mut c_void;
            fn SetWindowPos(
                hwnd: *mut c_void,
                hwnd_insert_after: *mut c_void,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                u_flags: u32,
            ) -> i32;
            fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
            fn BringWindowToTop(hwnd: *mut c_void) -> i32;
            fn DestroyWindow(hwnd: *mut c_void) -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThreadId() -> u32;
        }

        fn to_wide_null(s: &str) -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        }
        fn make_filter(pairs: &[(&str, &str)]) -> Vec<u16> {
            let mut out = Vec::new();
            for (label, pattern) in pairs {
                out.extend(label.encode_utf16());
                out.push(0);
                out.extend(pattern.encode_utf16());
                out.push(0);
            }
            out.push(0);
            out
        }

        let (title, filter) = match kind {
            "file" => (
                "Open File",
                make_filter(&[
                    ("Source (*.c; *.cpp; *.h; *.hpp; *.s; *.sct; *.ld)", "*.c;*.cpp;*.cc;*.cxx;*.h;*.hpp;*.hh;*.s;*.S;*.inc;*.sct;*.ld"),
                    ("Keil / CMake Projects", "*.uvprojx;CMakePresets.json;CMakeLists.txt"),
                    ("Firmware (*.axf; *.elf)", "*.axf;*.elf"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
            "elf" => (
                "Select ELF / AXF Firmware",
                make_filter(&[
                    ("Firmware (*.axf; *.elf)", "*.axf;*.elf"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
            "pack" => (
                "Select CMSIS Pack",
                make_filter(&[
                    ("CMSIS Pack (*.pack; *.zip)", "*.pack;*.zip"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
            "ioc" => (
                "Select STM32CubeMX Project",
                make_filter(&[
                    ("STM32CubeMX Project (*.ioc)", "*.ioc"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
            "icon_theme" => (
                "Import VS Code File Icon Theme",
                make_filter(&[
                    ("VS Code Icon Theme (*.json)", "*.json"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
            _ => (
                "Open Project",
                make_filter(&[
                    ("Supported Projects (*.uvprojx; *.csolution.yml; CMake)", "*.uvprojx;*.csolution.yml;*.csolution.yaml;CMakePresets.json;CMakeLists.txt"),
                    ("Keil uVision Project (*.uvprojx)", "*.uvprojx"),
                    ("CMSIS Solution (*.csolution.yml; *.csolution.yaml)", "*.csolution.yml;*.csolution.yaml"),
                    ("CMake Project (CMakePresets.json; CMakeLists.txt)", "CMakePresets.json;CMakeLists.txt"),
                    ("All Files (*.*)", "*.*"),
                ]),
            ),
        };

        let title_w = to_wide_null(title);
        let static_class_w = to_wide_null("STATIC");
        let empty_w = to_wide_null("");
        let init_dir_w = initial_dir
            .filter(|d| !d.trim().is_empty() && Path::new(d).is_dir())
            .map(|d| to_wide_null(d.trim_start_matches(r"\\?\")));
        let mut file_buf = vec![0u16; 4096];

        unsafe {
            let hr = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);

            // Create a hidden, thread-local TOPMOST owner window so GetOpenFileNameW always
            // opens above the browser without cross-process modal deadlocks or breaking Explorer style.
            let fg = GetForegroundWindow();
            let (cx, cy) = if !fg.is_null() {
                let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                if GetWindowRect(fg, &mut r) != 0 {
                    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
                } else {
                    (0, 0)
                }
            } else {
                (0, 0)
            };
            let owner_hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                static_class_w.as_ptr(),
                empty_w.as_ptr(),
                WS_POPUP,
                cx,
                cy,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if !owner_hwnd.is_null() {
                SetWindowPos(owner_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                let fg_tid = if !fg.is_null() { GetWindowThreadProcessId(fg, null_mut()) } else { 0 };
                let cur_tid = GetCurrentThreadId();
                let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;
                SetForegroundWindow(owner_hwnd);
                BringWindowToTop(owner_hwnd);
                if attached {
                    AttachThreadInput(cur_tid, fg_tid, 0);
                }
            }

            let mut ofn: OpenFileNameW = std::mem::zeroed();
            ofn.l_struct_size = std::mem::size_of::<OpenFileNameW>() as u32;
            ofn.hwnd_owner = owner_hwnd;
            ofn.lpstr_filter = filter.as_ptr();
            ofn.n_filter_index = 1;
            ofn.lpstr_file = file_buf.as_mut_ptr();
            ofn.n_max_file = file_buf.len() as u32;
            ofn.lpstr_initial_dir = init_dir_w.as_ref().map(|v| v.as_ptr()).unwrap_or(null());
            ofn.lpstr_title = title_w.as_ptr();
            ofn.flags = OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_EXPLORER;

            let ok = GetOpenFileNameW(&mut ofn);
            if !owner_hwnd.is_null() {
                DestroyWindow(owner_hwnd);
            }
            if hr >= 0 {
                CoUninitialize();
            }
            if ok == 0 {
                return None;
            }
        }
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let s = String::from_utf16_lossy(&file_buf[..end]);
        if s.trim().is_empty() { None } else { Some(PathBuf::from(s)) }
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, initial_dir);
        None
    }
}

fn open_native_folder_dialog(initial_dir: Option<&str>) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::ptr::{null, null_mut};

        const COINIT_APARTMENTTHREADED: u32 = 0x2;
        const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
        const BIF_EDITBOX: u32 = 0x0010;
        const BIF_NEWDIALOGSTYLE: u32 = 0x0040;
        const BFFM_INITIALIZED: u32 = 1;
        const BFFM_SETSELECTIONW: u32 = 0x0400 + 103;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
        const WS_POPUP: u32 = 0x8000_0000;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        const HWND_TOPMOST: *mut c_void = -1isize as *mut c_void;

        #[repr(C)]
        struct BrowseInfoW {
            hwnd_owner: *mut c_void,
            pidl_root: *const c_void,
            psz_display_name: *mut u16,
            lpsz_title: *const u16,
            ul_flags: u32,
            lpfn: Option<unsafe extern "system" fn(*mut c_void, u32, isize, isize) -> i32>,
            l_param: isize,
            i_image: i32,
        }

        #[link(name = "shell32")]
        extern "system" {
            fn SHBrowseForFolderW(lpbi: *mut BrowseInfoW) -> *mut c_void;
            fn SHGetPathFromIDListW(pidl: *const c_void, psz_path: *mut u16) -> i32;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
            fn CoUninitialize();
            fn CoTaskMemFree(pv: *mut c_void);
        }
        #[link(name = "user32")]
        extern "system" {
            fn CreateWindowExW(
                dw_ex_style: u32,
                lp_class_name: *const u16,
                lp_window_name: *const u16,
                dw_style: u32,
                x: i32,
                y: i32,
                n_width: i32,
                n_height: i32,
                hwnd_parent: *mut c_void,
                h_menu: *mut c_void,
                h_instance: *mut c_void,
                lp_param: *mut c_void,
            ) -> *mut c_void;
            fn SetWindowPos(
                hwnd: *mut c_void,
                hwnd_insert_after: *mut c_void,
                x: i32,
                y: i32,
                cx: i32,
                cy: i32,
                u_flags: u32,
            ) -> i32;
            fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
            fn BringWindowToTop(hwnd: *mut c_void) -> i32;
            fn DestroyWindow(hwnd: *mut c_void) -> i32;
            fn SendMessageW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
        }

        unsafe extern "system" fn browse_cb(hwnd: *mut c_void, msg: u32, _lparam: isize, lpdata: isize) -> i32 {
            if msg == BFFM_INITIALIZED && lpdata != 0 {
                SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, lpdata);
            }
            0
        }

        let to_wide_null = |s: &str| -> Vec<u16> {
            s.encode_utf16().chain(std::iter::once(0)).collect()
        };
        let title_w = to_wide_null("Select Include Folder");
        let static_class_w = to_wide_null("STATIC");
        let empty_w = to_wide_null("");
        let init_dir_w = initial_dir
            .filter(|d| !d.trim().is_empty())
            .map(|d| d.trim_start_matches(r"\\?\").trim_start_matches("//?/"))
            .filter(|d| Path::new(d).is_dir())
            .map(to_wide_null);
        let mut display_buf = vec![0u16; 260];
        let mut path_buf = vec![0u16; 4096];

        unsafe {
            let hr = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
            let owner_hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                static_class_w.as_ptr(),
                empty_w.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if !owner_hwnd.is_null() {
                SetWindowPos(owner_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetForegroundWindow(owner_hwnd);
                BringWindowToTop(owner_hwnd);
            }

            let mut bi = BrowseInfoW {
                hwnd_owner: owner_hwnd,
                pidl_root: null(),
                psz_display_name: display_buf.as_mut_ptr(),
                lpsz_title: title_w.as_ptr(),
                ul_flags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
                lpfn: if init_dir_w.is_some() { Some(browse_cb) } else { None },
                l_param: init_dir_w.as_ref().map(|v| v.as_ptr() as isize).unwrap_or(0),
                i_image: 0,
            };
            let pidl = SHBrowseForFolderW(&mut bi);
            let ok = if !pidl.is_null() {
                let res = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
                CoTaskMemFree(pidl);
                res != 0
            } else {
                false
            };
            if !owner_hwnd.is_null() {
                DestroyWindow(owner_hwnd);
            }
            if hr >= 0 {
                CoUninitialize();
            }
            if !ok {
                return None;
            }
        }
        let end = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
        let s = String::from_utf16_lossy(&path_buf[..end]);
        if s.trim().is_empty() { None } else { Some(PathBuf::from(s)) }
    }
    #[cfg(not(windows))]
    {
        let _ = initial_dir;
        None
    }
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn build_csv(batches: &[SampleBatch], requested_vars: &[String]) -> String {
    let vars: Vec<String> = if !requested_vars.is_empty() {
        requested_vars.to_vec()
    } else {
        let mut names = Vec::new();
        for b in batches {
            for e in &b.entries {
                if !names.contains(&e.variable) {
                    names.push(e.variable.clone());
                }
            }
        }
        names
    };
    let mut out = String::new();
    let mut header = vec![
        "seq".into(),
        "session_gen".into(),
        "host_start_ns".into(),
        "host_end_ns".into(),
        "board_tick".into(),
        "quality".into(),
        "source".into(),
    ];
    for v in &vars {
        header.push(csv_escape(&format!("{v}_raw")));
        header.push(csv_escape(&format!("{v}_val")));
    }
    out.push_str(&header.join(","));
    out.push('\n');

    for b in batches {
        let mut cols = vec![
            b.seq.to_string(),
            b.session_generation.to_string(),
            b.host_start_ns.to_string(),
            b.host_end_ns.to_string(),
            b.board_tick.map(|t| t.to_string()).unwrap_or_default(),
            format!("{:?}", b.quality).to_ascii_lowercase(),
            format!("{:?}", b.source).to_ascii_lowercase(),
        ];
        for name in &vars {
            if let Some(e) = b.entries.iter().find(|x| &x.variable == name) {
                let raw_hex = e.raw_bytes.iter().map(|x| format!("{x:02x}")).collect::<String>();
                let val_str = e.value.map(|v| format!("{}", v.as_f64())).unwrap_or_default();
                cols.push(csv_escape(&raw_hex));
                cols.push(csv_escape(&val_str));
            } else {
                cols.push(String::new());
                cols.push(String::new());
            }
        }
        out.push_str(&cols.join(","));
        out.push('\n');
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceEntry {
    #[serde(default)]
    open_files: Vec<String>,
    #[serde(default)]
    active_file: Option<String>,
    #[serde(default)]
    active_target: Option<String>,
    #[serde(default)]
    watch1: Vec<String>,
    #[serde(default)]
    watch2: Vec<String>,
    #[serde(default)]
    whitelist_path: Option<String>,
    #[serde(default)]
    chip: Option<String>,
    #[serde(default)]
    ioc_bindings: BTreeMap<String, String>,
    #[serde(default)]
    scope_udp_remote: Option<String>,
    #[serde(default)]
    scope_udp_bind: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlobalWorkspaceState {
    #[serde(default)]
    last_project: Option<String>,
    #[serde(default)]
    recent_projects: Vec<String>,
    #[serde(default)]
    workspaces: BTreeMap<String, WorkspaceEntry>,
}

fn workspace_state_path() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("rust-mcu-studio").join("workspace-state.json");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home).join(".rust-mcu-studio").join("workspace-state.json");
    }
    std::env::temp_dir().join("rust-mcu-studio-workspace-state.json")
}

fn load_workspace_state() -> GlobalWorkspaceState {
    let path = workspace_state_path();
    let Ok(raw) = std::fs::read_to_string(path) else {
        return GlobalWorkspaceState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_workspace_state(ws: &GlobalWorkspaceState) -> Result<(), String> {
    let path = workspace_state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(ws).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
}

#[cfg(test)]
mod workspace_state_tests {
    use super::*;

    #[test]
    fn global_workspace_state_round_trip() {
        let mut ws = GlobalWorkspaceState {
            last_project: Some("D:/proj/demo.uvprojx".into()),
            recent_projects: vec!["D:/proj/demo.uvprojx".into()],
            workspaces: BTreeMap::new(),
        };
        ws.workspaces.insert(
            "D:/proj/demo.uvprojx".into(),
            WorkspaceEntry {
                open_files: vec!["src/main.c".into(), "inc/ctrl.h".into()],
                active_file: Some("src/main.c".into()),
                active_target: Some("Debug".into()),
                watch1: vec!["g_speed".into()],
                watch2: vec!["motor.rpm".into()],
                whitelist_path: Some("examples/whitelist_wheelleg_safe.toml".into()),
                chip: None,
                ioc_bindings: BTreeMap::new(),
                scope_udp_remote: Some("192.168.1.150:9000".into()),
                scope_udp_bind: Some("0.0.0.0:0".into()),
            },
        );
        let text = serde_json::to_string(&ws).unwrap();
        assert!(text.contains("\"lastProject\""));
        assert!(text.contains("\"openFiles\""));
        assert!(text.contains("\"activeTarget\""));
        assert!(text.contains("\"whitelistPath\""));
        assert!(text.contains("\"scopeUdpRemote\""));
        assert!(text.contains("\"scopeUdpBind\""));
        let decoded: GlobalWorkspaceState = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded, ws);
    }

    #[tokio::test]
    async fn stat_project_paths_reports_existing_missing_and_outside() {
        let base = std::env::temp_dir().join(format!(
            "mcu_ui_stat_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let outside_dir = std::env::temp_dir().join(format!(
            "mcu_ui_stat_outside_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        let existing_file = base.join("main.c");
        std::fs::write(&existing_file, "int main(void) { return 0; }\n").unwrap();
        let missing_file = base.join("deleted.c");
        let outside_file = outside_dir.join("secret.c");
        std::fs::write(&outside_file, "secret\n").unwrap();

        let state = UiState::new("test-pipe".into(), base.clone());
        let paths = vec![
            existing_file.to_string_lossy().into_owned(),
            missing_file.to_string_lossy().into_owned(),
            outside_file.to_string_lossy().into_owned(),
        ];
        let entries = stat_project_paths(&state, &paths).await;
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0]["exists"], true);
        assert!(entries[0]["mtime_ms"].as_u64().is_some());
        assert_eq!(entries[1]["exists"], false);
        assert!(entries[1]["mtime_ms"].is_null());
        assert!(entries[1].get("denied").is_none());
        assert_eq!(entries[2]["exists"], false);
        assert_eq!(entries[2]["denied"], true);

        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn canonicalize_with_missing_tail_handles_verbatim_dotdot() {
        let root = std::env::temp_dir().join(format!(
            "mcu_ui_canon_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mdk = root.join("MDK-ARM");
        std::fs::create_dir_all(&mdk).unwrap();
        let verbatim_candidate = PathBuf::from(format!(
            r"\\?\{}\MDK-ARM\..\App\new.hpp",
            root.to_string_lossy()
        ));
        let (canon, exists) = canonicalize_with_missing_tail(&verbatim_candidate).unwrap();
        assert!(!exists);
        let root_canon = root.canonicalize().unwrap();
        assert!(canon.starts_with(&root_canon));
        assert!(canon.ends_with(Path::new("App").join("new.hpp")));
        assert!(canonicalize_with_missing_tail(Path::new(r"C:\..\..\Windows\system32")).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
