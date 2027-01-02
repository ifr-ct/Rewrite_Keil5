use mcu_engine::{now_unix_ms, ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_SNAPSHOT_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SNAPSHOTS_PER_PROJECT: usize = 8;
const MAX_INIT_HINTS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxToolInfo {
    pub found: bool,
    pub path: Option<String>,
    pub cli_generate_supported: bool,
    pub jre_present: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IocPinSummary {
    pub pin: String,
    pub signal: String,
    pub label: Option<String>,
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IocSummary {
    pub path: String,
    pub file_name: String,
    pub mcu_name: Option<String>,
    pub mcu_family: Option<String>,
    pub package: Option<String>,
    pub cube_version: Option<String>,
    pub firmware_package: Option<String>,
    pub toolchain: Option<String>,
    pub project_name: Option<String>,
    pub peripherals: Vec<String>,
    pub gpio_pins: Vec<IocPinSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotFileMeta {
    pub sha256: String,
    pub size: u64,
    pub mtime_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxSnapshotManifest {
    pub snapshot_id: String,
    pub project_root: String,
    pub project_path: String,
    pub target: Option<String>,
    pub ioc_path: Option<String>,
    pub created_at_ms: u64,
    pub files: BTreeMap<String, SnapshotFileMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxSnapshotSummary {
    pub snapshot_id: String,
    pub project_root: String,
    pub project_path: String,
    pub target: Option<String>,
    pub ioc_path: Option<String>,
    pub created_at_ms: u64,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffFileEntry {
    pub rel_path: String,
    pub abs_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitCodeHint {
    pub rel_path: String,
    pub abs_path: String,
    pub line: usize,
    pub symbol: String,
    pub preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxDiffReport {
    pub snapshot_id: String,
    pub project_root: String,
    pub added: Vec<DiffFileEntry>,
    pub modified: Vec<DiffFileEntry>,
    pub deleted: Vec<DiffFileEntry>,
    pub init_hints: Vec<InitCodeHint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxRestoreReport {
    pub snapshot_id: String,
    pub restored_count: usize,
    pub removed_added_count: usize,
    pub restored_files: Vec<String>,
    pub removed_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CubeMxGenerateResult {
    pub succeeded: bool,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub summary: String,
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    PathBuf::from(stripped)
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn file_mtime_ms(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn parse_registry_cubemx_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let keys = [
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            r"HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ];
        for key in keys {
            let mut cmd = Command::new("reg.exe");
            mcu_engine::hide_console_window(&mut cmd);
            let Ok(out) = cmd.args(["query", key, "/s", "/f", "STM32CubeMX"]).output() else {
                continue;
            };
            if !out.status.success() {
                continue;
            }
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                let trimmed = line.trim();
                let upper = trimmed.to_ascii_uppercase();
                if !(upper.starts_with("DISPLAYICON") || upper.starts_with("INSTALLLOCATION")) {
                    continue;
                }
                let Some(val) = trimmed.split("REG_SZ").nth(1).map(str::trim) else {
                    continue;
                };
                let cleaned = val.trim_matches('"');
                let cleaned = cleaned.split(',').next().unwrap_or(cleaned).trim();
                if cleaned.is_empty() {
                    continue;
                }
                let p = PathBuf::from(cleaned);
                if p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.to_ascii_lowercase().contains("stm32cubemx"))
                {
                    return Some(strip_verbatim(&p));
                }
                if p.is_dir() {
                    let exe = p.join("STM32CubeMX.exe");
                    if exe.is_file() {
                        return Some(strip_verbatim(&exe));
                    }
                }
            }
        }
    }
    None
}

pub fn find_cubemx_executable(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if !p.as_os_str().is_empty() && p.is_file() {
            return Some(strip_verbatim(p));
        }
    }
    for env_key in ["STM32CUBEMX_PATH", "CUBEMX_PATH"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_file() {
                    return Some(strip_verbatim(&p));
                }
                if p.is_dir() {
                    let exe = p.join("STM32CubeMX.exe");
                    if exe.is_file() {
                        return Some(strip_verbatim(&exe));
                    }
                }
            }
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["STM32CubeMX.exe", "STM32CubeMX"] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(strip_verbatim(&cand));
                }
            }
        }
    }
    let mut fixed = vec![
        PathBuf::from(r"C:\Program Files\STMicroelectronics\STM32Cube\STM32CubeMX\STM32CubeMX.exe"),
        PathBuf::from(r"D:\Program File\STM32CubeMX\STM32CubeMX.exe"),
        PathBuf::from(r"C:\ST\STM32CubeMX\STM32CubeMX.exe"),
        PathBuf::from(r"D:\ST\STM32CubeMX\STM32CubeMX.exe"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            fixed.push(PathBuf::from(t).join("Programs").join("STM32CubeMX").join("STM32CubeMX.exe"));
        }
    }
    for cand in fixed {
        if cand.is_file() {
            return Some(strip_verbatim(&cand));
        }
    }
    parse_registry_cubemx_exe()
}

pub fn inspect_cubemx_tool(override_path: Option<&Path>) -> CubeMxToolInfo {
    match find_cubemx_executable(override_path) {
        Some(exe) => {
            let jre_present = exe
                .parent()
                .map(|dir| {
                    dir.join("jre").join("bin").join("java.exe").is_file()
                        || dir.join("jre").join("bin").join("java").is_file()
                })
                .unwrap_or(false);
            let note = if jre_present {
                "已检测到本机 STM32CubeMX 与 bundled JRE，支持独立窗口打开和 CLI (-q) 代码生成。".into()
            } else {
                "已检测到本机 STM32CubeMX，但未检测到同级 jre/bin/java，CLI 生成可能依赖系统 Java。".into()
            };
            CubeMxToolInfo {
                found: true,
                path: Some(exe.to_string_lossy().into_owned()),
                cli_generate_supported: true,
                jre_present,
                note,
            }
        }
        None => CubeMxToolInfo {
            found: false,
            path: None,
            cli_generate_supported: false,
            jre_present: false,
            note: "未检测到本机 STM32CubeMX，仍可正常打开和构建已有源码。".into(),
        },
    }
}

pub fn resolve_cubemx_project_root(project_path: &Path) -> PathBuf {
    let clean = strip_verbatim(project_path);
    let base = if clean.is_file() {
        clean.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    } else {
        clean.clone()
    };
    let is_uvprojx = clean
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("uvprojx"));
    if is_uvprojx {
        if let Some(parent) = base.parent() {
            let dir_name_is_mdk = base
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("MDK-ARM"));
            let parent_has_ioc_or_src = has_ioc_in_dir(parent)
                || parent.join("Core").is_dir()
                || parent.join("Drivers").is_dir();
            if dir_name_is_mdk || parent_has_ioc_or_src {
                return strip_verbatim(parent);
            }
        }
    }
    strip_verbatim(&base)
}

fn has_ioc_in_dir(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.path()
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("ioc"))
    })
}

fn should_skip_ioc_scan_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git"
            | ".mcu-studio"
            | "build"
            | "out"
            | "objects"
            | "listings"
            | "debug"
            | "release"
            | "target"
            | "rte"
            | "drivers"
            | "middlewares"
            | "node_modules"
    )
}

fn scan_ioc_recursive(dir: &Path, depth: u8, out: &mut Vec<PathBuf>, seen: &mut HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if depth > 0 && !should_skip_ioc_scan_dir(&name) {
                scan_ioc_recursive(&path, depth - 1, out, seen);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ioc"))
        {
            let clean = strip_verbatim(&path);
            let key = clean.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
            if seen.insert(key) {
                out.push(clean);
            }
        }
    }
}

pub fn discover_ioc_files(project_path: &Path) -> Vec<String> {
    let root = resolve_cubemx_project_root(project_path);
    if !root.is_dir() {
        return Vec::new();
    }
    let stem_hint = project_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.trim_end_matches(".csolution").to_ascii_lowercase())
        .unwrap_or_default();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    scan_ioc_recursive(&root, 2, &mut found, &mut seen);
    found.sort_by_key(|p| {
        let in_root = p.parent().is_some_and(|par| par == root);
        let stem_match = !stem_hint.is_empty()
            && p.file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.to_ascii_lowercase() == stem_hint);
        (!in_root, !stem_match, p.to_string_lossy().to_ascii_lowercase())
    });
    found
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

pub fn parse_ioc_summary(ioc_path: &Path) -> McuResult<IocSummary> {
    let clean = strip_verbatim(ioc_path);
    let raw = std::fs::read_to_string(&clean).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let mut props: BTreeMap<String, String> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim().to_string();
        let val = v.trim().replace("\\:", ":");
        props.insert(key, val);
    }

    let get_non_empty = |k: &str| {
        props
            .get(k)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };

    let mcu_name = get_non_empty("Mcu.UserName").or_else(|| get_non_empty("Mcu.Name"));
    let mut peripherals: Vec<String> = props
        .iter()
        .filter(|(k, v)| {
            k.starts_with("Mcu.IP")
                && k != &"Mcu.IPNb"
                && k[6..].chars().all(|c| c.is_ascii_digit())
                && !v.trim().is_empty()
        })
        .map(|(_, v)| v.trim().to_string())
        .collect();
    peripherals.sort();
    peripherals.dedup();

    let mut pins_map: BTreeMap<String, IocPinSummary> = BTreeMap::new();
    for (k, v) in &props {
        let Some((pin, field)) = k.split_once('.') else {
            continue;
        };
        if pin == "Mcu"
            || pin == "ProjectManager"
            || pin == "NVIC"
            || pin == "RCC"
            || pin == "GPIO"
            || pin == "PinOutPanel"
            || pin == "File"
            || pin == "MxCube"
            || pin == "MxDb"
        {
            continue;
        }
        if !matches!(field, "Signal" | "GPIO_Label" | "Mode") {
            continue;
        }
        let entry = pins_map.entry(pin.to_string()).or_insert_with(|| IocPinSummary {
            pin: pin.to_string(),
            signal: String::new(),
            label: None,
            mode: None,
        });
        match field {
            "Signal" => entry.signal = v.trim().to_string(),
            "GPIO_Label" => {
                let t = v.trim();
                if !t.is_empty() {
                    entry.label = Some(t.to_string());
                }
            }
            "Mode" => {
                let t = v.trim();
                if !t.is_empty() {
                    entry.mode = Some(t.to_string());
                }
            }
            _ => {}
        }
    }
    let gpio_pins: Vec<IocPinSummary> = pins_map
        .into_values()
        .filter(|p| p.signal.starts_with("GPIO_") || p.label.is_some())
        .collect();

    Ok(IocSummary {
        path: clean.to_string_lossy().into_owned(),
        file_name: clean
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string(),
        mcu_name,
        mcu_family: get_non_empty("Mcu.Family"),
        package: get_non_empty("Mcu.Package"),
        cube_version: get_non_empty("MxCube.Version"),
        firmware_package: get_non_empty("ProjectManager.FirmwarePackage"),
        toolchain: get_non_empty("ProjectManager.TargetToolchain"),
        project_name: get_non_empty("ProjectManager.ProjectName"),
        peripherals,
        gpio_pins,
    })
}

pub fn default_snapshot_store_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata)
            .join("rust-mcu-studio")
            .join("cubemx-snapshots");
    }
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        return PathBuf::from(home)
            .join(".rust-mcu-studio")
            .join("cubemx-snapshots");
    }
    std::env::temp_dir().join("rust-mcu-studio-cubemx-snapshots")
}

fn validate_snapshot_id(snapshot_id: &str) -> McuResult<&str> {
    let t = snapshot_id.trim();
    if t.is_empty()
        || !t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid CubeMX snapshot_id '{snapshot_id}'"),
            false,
            "Provide a snapshot ID containing only ASCII letters, digits, '-' or '_'.",
        ));
    }
    Ok(t)
}

fn validate_rel_path(rel: &str) -> McuResult<PathBuf> {
    if rel.trim().is_empty() || rel.contains(':') || rel.starts_with('/') || rel.starts_with('\\') {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::ProjectInspect,
            format!("Unsafe snapshot relative path '{rel}'"),
            false,
            "Refusing to access path outside project root.",
        ));
    }
    let norm = rel.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&norm).components() {
        match comp {
            Component::Normal(seg) => {
                if seg.eq_ignore_ascii_case(".git") {
                    return Err(McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::ProjectInspect,
                        "Refusing to modify .git directory during snapshot restore.",
                        false,
                        "Use git directly for repository metadata.",
                    ));
                }
                out.push(seg);
            }
            _ => {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::ProjectInspect,
                    format!("Unsafe snapshot relative path traversal '{rel}'"),
                    false,
                    "Refusing to access path outside project root.",
                ));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Empty snapshot relative path",
            false,
            "Snapshot manifest is invalid.",
        ));
    }
    Ok(out)
}

fn should_skip_snapshot_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        ".git"
            | ".mcu-studio"
            | "build"
            | "out"
            | "target"
            | "objects"
            | "listings"
            | "debugconfig"
            | "rte"
            | "node_modules"
    )
}

pub fn should_snapshot_rel_path(rel: &Path, size: u64) -> bool {
    if size > MAX_SNAPSHOT_FILE_BYTES {
        return false;
    }
    for comp in rel.components() {
        if let Component::Normal(seg) = comp {
            if let Some(s) = seg.to_str() {
                if should_skip_snapshot_dir(s) {
                    return false;
                }
            }
        }
    }
    let ext = rel
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if let Some(e) = ext.as_deref() {
        if matches!(
            e,
            "o" | "obj"
                | "d"
                | "crf"
                | "axf"
                | "elf"
                | "hex"
                | "bin"
                | "lst"
                | "map"
                | "dep"
                | "lnp"
                | "fed"
                | "uvguix"
                | "uvoptx"
                | "dbgconf"
                | "scvd"
                | "pack"
                | "zip"
                | "rar"
                | "7z"
        ) {
            return false;
        }
    }
    true
}

fn project_bucket_dir(store_root: &Path, project_root: &Path) -> PathBuf {
    let key = strip_verbatim(project_root)
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let hash = sha256_bytes(key.as_bytes());
    store_root.join(&hash[..16])
}

fn collect_snapshot_files(root: &Path, cur: &Path, out: &mut Vec<(String, PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(cur) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !should_skip_snapshot_dir(&name) {
                collect_snapshot_files(root, &path, out);
            }
        } else if path.is_file() {
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let size = meta.len();
            if should_snapshot_rel_path(rel, size) {
                let rel_norm = rel.to_string_lossy().replace('\\', "/");
                out.push((rel_norm, path, size));
            }
        }
    }
}

fn load_manifest(snap_dir: &Path) -> McuResult<CubeMxSnapshotManifest> {
    let raw = std::fs::read_to_string(snap_dir.join("manifest.json")).map_err(|_| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Snapshot manifest not found in {}", snap_dir.display()),
            false,
            "Create a snapshot before running diff or restore.",
        )
    })?;
    serde_json::from_str(&raw).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))
}

fn prune_old_snapshots(bucket: &Path) {
    let Ok(entries) = std::fs::read_dir(bucket) else {
        return;
    };
    let mut list: Vec<(u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Ok(m) = load_manifest(&p) {
                list.push((m.created_at_ms, p));
            }
        }
    }
    list.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_dir) in list.into_iter().skip(MAX_SNAPSHOTS_PER_PROJECT) {
        let _ = std::fs::remove_dir_all(old_dir);
    }
}

pub fn create_project_snapshot(
    store_root: &Path,
    project_root: &Path,
    project_path: &str,
    target: Option<&str>,
    ioc_path: Option<&str>,
) -> McuResult<CubeMxSnapshotSummary> {
    let clean_root = strip_verbatim(project_root);
    if !clean_root.is_dir() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Project root not found: {}", clean_root.display()),
            false,
            "Open a valid project directory before creating a snapshot.",
        ));
    }
    let created_at_ms = now_unix_ms();
    let bucket = project_bucket_dir(store_root, &clean_root);
    std::fs::create_dir_all(&bucket).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    let mut snapshot_id = format!("snap-{created_at_ms}");
    let mut suffix = 1u32;
    while bucket.join(&snapshot_id).exists() {
        snapshot_id = format!("snap-{created_at_ms}-{suffix}");
        suffix += 1;
    }

    let snap_dir = bucket.join(&snapshot_id);
    let files_dir = snap_dir.join("files");
    std::fs::create_dir_all(&files_dir).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    let mut discovered = Vec::new();
    collect_snapshot_files(&clean_root, &clean_root, &mut discovered);
    discovered.sort_by(|a, b| a.0.cmp(&b.0));

    let mut manifest_files = BTreeMap::new();
    for (rel_norm, abs_path, size) in discovered {
        let Ok(bytes) = std::fs::read(&abs_path) else {
            continue;
        };
        let dst = files_dir.join(rel_norm.replace('/', std::path::MAIN_SEPARATOR_STR));
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }
        std::fs::write(&dst, &bytes).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        manifest_files.insert(
            rel_norm,
            SnapshotFileMeta {
                sha256: sha256_bytes(&bytes),
                size,
                mtime_ms: file_mtime_ms(&abs_path),
            },
        );
    }

    let file_count = manifest_files.len();
    let manifest = CubeMxSnapshotManifest {
        snapshot_id: snapshot_id.clone(),
        project_root: clean_root.to_string_lossy().into_owned(),
        project_path: project_path.to_string(),
        target: target.map(str::to_string),
        ioc_path: ioc_path.map(str::to_string),
        created_at_ms,
        files: manifest_files,
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    std::fs::write(snap_dir.join("manifest.json"), json)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    prune_old_snapshots(&bucket);

    Ok(CubeMxSnapshotSummary {
        snapshot_id,
        project_root: manifest.project_root,
        project_path: manifest.project_path,
        target: manifest.target,
        ioc_path: manifest.ioc_path,
        created_at_ms,
        file_count,
    })
}

pub fn list_project_snapshots(store_root: &Path, project_root: &Path) -> Vec<CubeMxSnapshotSummary> {
    let bucket = project_bucket_dir(store_root, project_root);
    let Ok(entries) = std::fs::read_dir(&bucket) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        if let Ok(m) = load_manifest(&p) {
            out.push(CubeMxSnapshotSummary {
                snapshot_id: m.snapshot_id,
                project_root: m.project_root,
                project_path: m.project_path,
                target: m.target,
                ioc_path: m.ioc_path,
                created_at_ms: m.created_at_ms,
                file_count: m.files.len(),
            });
        }
    }
    out.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms));
    out
}

fn scan_init_hints(rel_path: &str, abs_path: &Path, out: &mut Vec<InitCodeHint>) {
    if out.len() >= MAX_INIT_HINTS {
        return;
    }
    let is_c_or_h = abs_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "c" | "h" | "cpp" | "hpp"));
    if !is_c_or_h {
        return;
    }
    let Ok(bytes) = std::fs::read(abs_path) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes);
    let abs_str = strip_verbatim(abs_path).to_string_lossy().into_owned();
    for (idx, line) in text.lines().enumerate() {
        if out.len() >= MAX_INIT_HINTS {
            break;
        }
        let trimmed = line.trim();
        let symbol = if let Some(pos) = trimmed.find("MX_") {
            let tail = &trimmed[pos..];
            if let Some(end) = tail.find("_Init(") {
                let sym = &tail[..end + 5];
                if !trimmed.ends_with(';') {
                    Some(sym.to_string())
                } else {
                    None
                }
            } else {
                None
            }
        } else if trimmed.contains("HAL_GPIO_Init(") {
            Some("HAL_GPIO_Init".to_string())
        } else if trimmed.contains("GPIO_InitStruct.Pin") {
            Some("GPIO_InitStruct.Pin".to_string())
        } else {
            None
        };
        if let Some(sym) = symbol {
            out.push(InitCodeHint {
                rel_path: rel_path.to_string(),
                abs_path: abs_str.clone(),
                line: idx + 1,
                symbol: sym,
                preview: trimmed.chars().take(120).collect(),
            });
        }
    }
}

pub fn diff_project_snapshot(
    store_root: &Path,
    project_root: &Path,
    snapshot_id: &str,
) -> McuResult<CubeMxDiffReport> {
    let sid = validate_snapshot_id(snapshot_id)?;
    let clean_root = strip_verbatim(project_root);
    let snap_dir = project_bucket_dir(store_root, &clean_root).join(sid);
    let manifest = load_manifest(&snap_dir)?;

    let mut current_files = Vec::new();
    collect_snapshot_files(&clean_root, &clean_root, &mut current_files);
    let mut current_map: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (rel_norm, abs_path, _) in current_files {
        current_map.insert(rel_norm, abs_path);
    }

    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut deleted = Vec::new();
    let mut init_hints = Vec::new();

    for (rel, abs_path) in &current_map {
        match manifest.files.get(rel) {
            None => {
                added.push(DiffFileEntry {
                    rel_path: rel.clone(),
                    abs_path: strip_verbatim(abs_path).to_string_lossy().into_owned(),
                });
                scan_init_hints(rel, abs_path, &mut init_hints);
            }
            Some(old_meta) => {
                let Ok(bytes) = std::fs::read(abs_path) else {
                    continue;
                };
                if sha256_bytes(&bytes) != old_meta.sha256 {
                    modified.push(DiffFileEntry {
                        rel_path: rel.clone(),
                        abs_path: strip_verbatim(abs_path).to_string_lossy().into_owned(),
                    });
                    scan_init_hints(rel, abs_path, &mut init_hints);
                }
            }
        }
    }

    for rel in manifest.files.keys() {
        if !current_map.contains_key(rel) {
            let abs = clean_root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            deleted.push(DiffFileEntry {
                rel_path: rel.clone(),
                abs_path: abs.to_string_lossy().into_owned(),
            });
        }
    }

    Ok(CubeMxDiffReport {
        snapshot_id: sid.to_string(),
        project_root: clean_root.to_string_lossy().into_owned(),
        added,
        modified,
        deleted,
        init_hints,
    })
}

pub fn restore_project_snapshot(
    store_root: &Path,
    project_root: &Path,
    snapshot_id: &str,
) -> McuResult<CubeMxRestoreReport> {
    let sid = validate_snapshot_id(snapshot_id)?;
    let clean_root = strip_verbatim(project_root);
    let snap_dir = project_bucket_dir(store_root, &clean_root).join(sid);
    let files_dir = snap_dir.join("files");
    let manifest = load_manifest(&snap_dir)?;

    let mut restored_files = Vec::new();
    for rel in manifest.files.keys() {
        let rel_path = validate_rel_path(rel)?;
        let src = files_dir.join(&rel_path);
        let dst = clean_root.join(&rel_path);
        let needs_restore = match (std::fs::read(&src), std::fs::read(&dst)) {
            (Ok(src_bytes), Ok(dst_bytes)) => src_bytes != dst_bytes,
            (Ok(_), Err(_)) => true,
            (Err(_), _) => false,
        };
        if needs_restore {
            let bytes = std::fs::read(&src).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
            if let Some(parent) = dst.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
            }
            std::fs::write(&dst, bytes).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
            restored_files.push(rel.clone());
        }
    }

    let mut current_files = Vec::new();
    collect_snapshot_files(&clean_root, &clean_root, &mut current_files);
    let mut removed_files = Vec::new();
    for (rel, abs_path, _) in current_files {
        if !manifest.files.contains_key(&rel) {
            let _ = validate_rel_path(&rel)?;
            if std::fs::remove_file(&abs_path).is_ok() {
                removed_files.push(rel);
            }
        }
    }

    Ok(CubeMxRestoreReport {
        snapshot_id: sid.to_string(),
        restored_count: restored_files.len(),
        removed_added_count: removed_files.len(),
        restored_files,
        removed_files,
    })
}

pub fn launch_cubemx_gui(cubemx_exe: &Path, ioc_path: &Path) -> McuResult<u32> {
    if !cubemx_exe.is_file() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("STM32CubeMX executable not found: {}", cubemx_exe.display()),
            false,
            "Install STM32CubeMX or specify its path manually.",
        ));
    }
    if !ioc_path.is_file() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("CubeMX .ioc file not found: {}", ioc_path.display()),
            false,
            "Select an existing .ioc file.",
        ));
    }
    // Intentionally do NOT hide console/window for interactive GUI launch.
    let child = Command::new(cubemx_exe)
        .arg(strip_verbatim(ioc_path))
        .spawn()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    Ok(child.id())
}

pub fn generate_cubemx_cli(
    cubemx_exe: &Path,
    ioc_path: &Path,
    timeout_secs: u64,
) -> McuResult<CubeMxGenerateResult> {
    if !cubemx_exe.is_file() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("STM32CubeMX executable not found: {}", cubemx_exe.display()),
            false,
            "Install STM32CubeMX or specify its path manually.",
        ));
    }
    if !ioc_path.is_file() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("CubeMX .ioc file not found: {}", ioc_path.display()),
            false,
            "Select an existing .ioc file.",
        ));
    }

    let clean_ioc = strip_verbatim(ioc_path)
        .to_string_lossy()
        .replace('\\', "/");
    let script_path = std::env::temp_dir().join(format!("mcu-studio-cubemx-{}.script", now_unix_ms()));
    let script_content = format!("config load \"{clean_ioc}\"\nproject generate\nexit\n");
    std::fs::write(&script_path, script_content)
        .map_err(|e| McuError::io(FailureStage::Build, e))?;

    let t0 = Instant::now();
    let timeout = Duration::from_secs(timeout_secs.max(5));
    let mut cmd = Command::new(cubemx_exe);
    mcu_engine::hide_console_window(&mut cmd);
    let spawn_res = cmd
        .arg("-q")
        .arg(&script_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();

    let mut child = match spawn_res {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&script_path);
            return Err(McuError::io(FailureStage::Build, e));
        }
    };

    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if t0.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => break None,
        }
    };
    let _ = std::fs::remove_file(&script_path);
    let duration_ms = t0.elapsed().as_millis() as u64;

    if timed_out {
        return Err(McuError::new(
            ErrorCode::CoopTimeout,
            FailureStage::Build,
            format!("STM32CubeMX CLI code generation timed out after {}s.", timeout.as_secs()),
            false,
            "Open the .ioc in STM32CubeMX GUI to check for migration prompts or dialogs.",
        ));
    }

    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut out) = child.stdout.take() {
        use std::io::Read;
        let _ = out.read_to_string(&mut stdout);
    }
    if let Some(mut err) = child.stderr.take() {
        use std::io::Read;
        let _ = err.read_to_string(&mut stderr);
    }

    let exit_code = status.and_then(|s| s.code());
    let succeeded = exit_code == Some(0);
    let summary = if succeeded {
        format!("CubeMX CLI generation completed in {duration_ms} ms")
    } else {
        format!("CubeMX CLI generation failed (exit_code={exit_code:?})")
    };

    Ok(CubeMxGenerateResult {
        succeeded,
        exit_code,
        duration_ms,
        stdout,
        stderr,
        summary,
    })
}
