use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult, PackRef};
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledPack {
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub path: String,
    pub root: String,
    pub description: String,
    pub url: String,
    pub svd_count: usize,
    pub flm_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectPackStatus {
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub installed: bool,
    pub exact_match: bool,
    pub installed_versions: Vec<String>,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackCatalogEntry {
    pub vendor: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PacksOverview {
    pub pack_roots: Vec<String>,
    pub default_root: String,
    pub project_packs: Vec<ProjectPackStatus>,
    pub installed_packs: Vec<InstalledPack>,
    pub catalog: Vec<PackCatalogEntry>,
}

pub fn default_install_root(workspace_root: &Path) -> PathBuf {
    if let Ok(env_root) = std::env::var("CMSIS_PACK_ROOT") {
        let t = env_root.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    for candidate in [
        PathBuf::from(r"D:\Documents\Keil_Pack"),
        PathBuf::from(r"C:\Keil_v5\ARM\PACK"),
        PathBuf::from(r"D:\Program File\Keil v5\ARM\PACK"),
    ] {
        if candidate.is_dir() {
            return candidate;
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join("Arm").join("Packs");
        }
    }
    workspace_root.join(".mcu-studio").join("packs")
}

pub fn discover_pack_roots(workspace_root: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(env_root) = std::env::var("CMSIS_PACK_ROOT") {
        let t = env_root.trim();
        if !t.is_empty() {
            candidates.push(PathBuf::from(t));
        }
    }
    candidates.push(PathBuf::from(r"D:\Documents\Keil_Pack"));
    candidates.push(PathBuf::from(r"C:\Keil_v5\ARM\PACK"));
    candidates.push(PathBuf::from(r"D:\Program File\Keil v5\ARM\PACK"));
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            candidates.push(PathBuf::from(t).join("Arm").join("Packs"));
        }
    }
    candidates.push(workspace_root.join(".mcu-studio").join("packs"));

    let def = default_install_root(workspace_root);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in candidates {
        let key = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        let is_def = key == def.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        if (p.is_dir() || is_def) && seen.insert(key) {
            out.push(p);
        }
    }
    out
}

fn norm_lower(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

pub fn is_allowed_pack_root(workspace_root: &Path, candidate: &Path) -> bool {
    let cand_norm = norm_lower(candidate);
    if cand_norm.is_empty() {
        return false;
    }
    for r in discover_pack_roots(workspace_root) {
        if norm_lower(&r) == cand_norm {
            return true;
        }
    }
    let ws_mcu = norm_lower(&workspace_root.join(".mcu-studio"));
    if cand_norm == ws_mcu || cand_norm.starts_with(&(ws_mcu + "\\")) {
        return true;
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let arm_packs = norm_lower(&PathBuf::from(local).join("Arm").join("Packs"));
        if cand_norm == arm_packs || cand_norm.starts_with(&(arm_packs + "\\")) {
            return true;
        }
    }
    false
}

pub fn validate_pack_segment(s: &str) -> McuResult<&str> {
    let t = s.trim();
    if t.is_empty()
        || t == "."
        || t == ".."
        || t.contains('/')
        || t.contains('\\')
        || !t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid CMSIS pack identifier segment: '{s}'"),
            false,
            "Use ASCII letters, digits, '.', '_', or '-'.",
        ));
    }
    Ok(t)
}

#[derive(Default)]
struct PdscMeta {
    vendor: String,
    name: String,
    version: String,
    description: String,
    url: String,
}

fn parse_pdsc_file(path: &Path) -> PdscMeta {
    let Ok(xml) = std::fs::read_to_string(path) else {
        return PdscMeta::default();
    };
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let mut stack = Vec::new();
    let mut meta = PdscMeta::default();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "release" && meta.version.is_empty() && stack.iter().any(|s| s == "releases") {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"version" {
                            meta.version = attr.unescape_value().unwrap_or_default().into_owned();
                        }
                    }
                }
                stack.push(tag);
            }
            Ok(Event::Empty(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "release" && meta.version.is_empty() && stack.iter().any(|s| s == "releases") {
                    for attr in e.attributes().flatten() {
                        if attr.key.as_ref() == b"version" {
                            meta.version = attr.unescape_value().unwrap_or_default().into_owned();
                        }
                    }
                }
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().unwrap_or_default().trim().to_string();
                if text.is_empty() {
                    buf.clear();
                    continue;
                }
                if stack.len() == 2 && stack[0] == "package" {
                    match stack[1].as_str() {
                        "vendor" if meta.vendor.is_empty() => meta.vendor = text,
                        "name" if meta.name.is_empty() => meta.name = text,
                        "description" if meta.description.is_empty() => meta.description = text,
                        "url" if meta.url.is_empty() => meta.url = text,
                        _ => {}
                    }
                }
            }
            Ok(Event::End(_)) => {
                stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    meta
}

fn count_pack_assets(dir: &Path, depth: u8, svd: &mut usize, flm: &mut usize) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            match p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .as_deref()
            {
                Some("svd") => *svd += 1,
                Some("flm") => *flm += 1,
                _ => {}
            }
        } else if p.is_dir() {
            count_pack_assets(&p, depth - 1, svd, flm);
        }
    }
}

pub fn list_installed_packs(roots: &[PathBuf]) -> Vec<InstalledPack> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let Ok(vendors) = std::fs::read_dir(root) else {
            continue;
        };
        for v_ent in vendors.flatten() {
            let v_path = v_ent.path();
            if !v_path.is_dir() {
                continue;
            }
            let vendor = v_ent.file_name().to_string_lossy().into_owned();
            if vendor.starts_with('.') {
                continue;
            }
            let Ok(names) = std::fs::read_dir(&v_path) else {
                continue;
            };
            for n_ent in names.flatten() {
                let n_path = n_ent.path();
                if !n_path.is_dir() {
                    continue;
                }
                let name = n_ent.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(versions) = std::fs::read_dir(&n_path) else {
                    continue;
                };
                for ver_ent in versions.flatten() {
                    let ver_path = ver_ent.path();
                    if !ver_path.is_dir() {
                        continue;
                    }
                    let version = ver_ent.file_name().to_string_lossy().into_owned();
                    if version.starts_with('.') {
                        continue;
                    }
                    let key = format!(
                        "{}::{}::{}",
                        vendor.to_ascii_lowercase(),
                        name.to_ascii_lowercase(),
                        version.to_ascii_lowercase()
                    );
                    if !seen.insert(key) {
                        continue;
                    }
                    let pdsc_path = ver_path.join(format!("{vendor}.{name}.pdsc"));
                    let meta = if pdsc_path.is_file() {
                        parse_pdsc_file(&pdsc_path)
                    } else {
                        PdscMeta::default()
                    };
                    let mut svd_count = 0;
                    let mut flm_count = 0;
                    count_pack_assets(&ver_path, 4, &mut svd_count, &mut flm_count);
                    out.push(InstalledPack {
                        vendor: vendor.clone(),
                        name: name.clone(),
                        version,
                        path: ver_path.to_string_lossy().into_owned(),
                        root: root.to_string_lossy().into_owned(),
                        description: meta.description,
                        url: meta.url,
                        svd_count,
                        flm_count,
                    });
                }
            }
        }
    }

    out.sort_by(|a, b| {
        a.vendor
            .to_ascii_lowercase()
            .cmp(&b.vendor.to_ascii_lowercase())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| b.version.cmp(&a.version))
    });
    out
}

pub fn build_pack_download_url(vendor: &str, name: &str, version: &str, base_url: Option<&str>) -> String {
    let base = base_url
        .map(str::trim)
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .unwrap_or("https://www.keil.com/pack/");
    let sep = if base.ends_with('/') { "" } else { "/" };
    if version.trim().is_empty() {
        format!("{base}{sep}{vendor}.{name}.pack")
    } else {
        format!("{base}{sep}{vendor}.{name}.{version}.pack")
    }
}

pub fn enrich_project_packs(
    project_packs: &[PackRef],
    installed: &[InstalledPack],
    default_pack_url: Option<&str>,
) -> Vec<ProjectPackStatus> {
    let mut by_pkg: HashMap<(String, String), Vec<String>> = HashMap::new();
    for p in installed {
        by_pkg
            .entry((p.vendor.to_ascii_lowercase(), p.name.to_ascii_lowercase()))
            .or_default()
            .push(p.version.clone());
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for pref in project_packs {
        let key = (
            pref.vendor.to_ascii_lowercase(),
            pref.name.to_ascii_lowercase(),
            pref.version.to_ascii_lowercase(),
        );
        if pref.vendor.trim().is_empty() || pref.name.trim().is_empty() || !seen.insert(key) {
            continue;
        }
        let versions = by_pkg
            .get(&(
                pref.vendor.to_ascii_lowercase(),
                pref.name.to_ascii_lowercase(),
            ))
            .cloned()
            .unwrap_or_default();
        let exact_match = !pref.version.is_empty()
            && versions.iter().any(|v| v.eq_ignore_ascii_case(&pref.version));
        let installed_any = !versions.is_empty();
        let download_url = build_pack_download_url(
            &pref.vendor,
            &pref.name,
            &pref.version,
            default_pack_url,
        );
        out.push(ProjectPackStatus {
            vendor: pref.vendor.clone(),
            name: pref.name.clone(),
            version: pref.version.clone(),
            installed: installed_any,
            exact_match,
            installed_versions: versions,
            download_url,
        });
    }
    out
}

pub fn parse_pack_filename(path: &Path) -> Option<(String, String, String)> {
    let stem = path.file_stem()?.to_str()?;
    // Expected format: Vendor.Name.Version (Version may contain dots like 3.1.0)
    let mut parts = stem.splitn(3, '.');
    let vendor = parts.next()?.trim().to_string();
    let name = parts.next()?.trim().to_string();
    let version = parts.next()?.trim().to_string();
    if vendor.is_empty() || name.is_empty() || version.is_empty() {
        return None;
    }
    Some((vendor, name, version))
}

fn check_zip_entries_safe(pack_file: &Path) -> McuResult<()> {
    #[cfg(windows)]
    let out = {
        let mut cmd = Command::new("tar.exe");
        mcu_engine::hide_console_window(&mut cmd);
        cmd.arg("-tf")
            .arg(pack_file)
            .output()
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?
    };
    #[cfg(not(windows))]
    let out = Command::new("unzip")
        .args(["-Z1"])
        .arg(pack_file)
        .output()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    if !out.status.success() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!(
                "Failed to inspect pack archive: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
            false,
            "Verify the file is a valid .pack ZIP archive.",
        ));
    }

    let list = String::from_utf8_lossy(&out.stdout);
    for raw_line in list.lines() {
        let entry = raw_line.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with('/') || entry.starts_with('\\') || entry.contains(':') {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Unsafe archive entry path rejected: '{entry}'"),
                false,
                "Refusing to extract archive with absolute or drive-prefixed paths.",
            ));
        }
        let norm = entry.replace('\\', "/");
        for comp in Path::new(&norm).components() {
            if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProjectInspect,
                    format!("Unsafe archive entry path traversal rejected: '{entry}'"),
                    false,
                    "Refusing to extract archive containing '..' segments.",
                ));
            }
        }
    }
    Ok(())
}

fn extract_archive(pack_file: &Path, staging: &Path) -> McuResult<()> {
    #[cfg(windows)]
    {
        let mut tar_cmd = Command::new("tar.exe");
        mcu_engine::hide_console_window(&mut tar_cmd);
        let tar_out = tar_cmd
            .arg("-xf")
            .arg(pack_file)
            .arg("-C")
            .arg(staging)
            .output();
        if let Ok(o) = tar_out {
            if o.status.success() {
                return Ok(());
            }
        }
        // Fallback: copy to .zip and use PowerShell Expand-Archive
        let tmp_zip = staging.with_extension("zip");
        std::fs::copy(pack_file, &tmp_zip)
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        let mut ps_cmd = Command::new("powershell");
        mcu_engine::hide_console_window(&mut ps_cmd);
        let ps_out = ps_cmd
            .args([
                "-NoProfile",
                "-Command",
                "Expand-Archive -LiteralPath $args[0] -DestinationPath $args[1] -Force",
            ])
            .arg(&tmp_zip)
            .arg(staging)
            .output();
        let _ = std::fs::remove_file(&tmp_zip);
        match ps_out {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!(
                    "Failed to extract pack archive: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
                false,
                "Ensure the .pack file is a valid ZIP archive.",
            )),
            Err(e) => Err(McuError::io(FailureStage::ProjectInspect, e)),
        }
    }
    #[cfg(not(windows))]
    {
        let out = Command::new("unzip")
            .args(["-oq"])
            .arg(pack_file)
            .arg("-d")
            .arg(staging)
            .output()
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        if !out.status.success() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!(
                    "Failed to extract pack archive: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                false,
                "Ensure the .pack file is a valid ZIP archive.",
            ));
        }
        Ok(())
    }
}

pub fn install_pack_from_file(
    pack_file: &Path,
    pack_root: &Path,
    vendor_hint: Option<&str>,
    name_hint: Option<&str>,
    version_hint: Option<&str>,
) -> McuResult<InstalledPack> {
    if !pack_file.is_file() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Pack file not found: {}", pack_file.display()),
            false,
            "Select an existing .pack file.",
        ));
    }

    // Verify ZIP magic signature
    let mut magic = [0u8; 4];
    {
        use std::io::Read;
        let mut f = std::fs::File::open(pack_file)
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        f.read_exact(&mut magic).map_err(|_| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Pack file is too small or not a valid ZIP archive.",
                false,
                "Verify the downloaded .pack file.",
            )
        })?;
    }
    if magic != [b'P', b'K', 0x03, 0x04] {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "File does not have a valid ZIP/.pack header.",
            false,
            "Select a genuine CMSIS .pack archive.",
        ));
    }

    check_zip_entries_safe(pack_file)?;

    std::fs::create_dir_all(pack_root)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let staging = pack_root.join(format!(
        ".staging-{}-{}",
        mcu_engine::now_unix_ms(),
        std::process::id()
    ));
    std::fs::create_dir_all(&staging)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    let result = (|| -> McuResult<InstalledPack> {
        extract_archive(pack_file, &staging)?;

        let mut pdsc_meta = PdscMeta::default();
        if let Ok(entries) = std::fs::read_dir(&staging) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdsc"))
                {
                    pdsc_meta = parse_pdsc_file(&p);
                    break;
                }
            }
        }

        let fn_parsed = parse_pack_filename(pack_file);
        let vendor = if !pdsc_meta.vendor.is_empty() {
            pdsc_meta.vendor
        } else if let Some(v) = vendor_hint.filter(|s| !s.trim().is_empty()) {
            v.trim().to_string()
        } else if let Some((v, _, _)) = fn_parsed.as_ref() {
            v.clone()
        } else {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Could not determine pack vendor from .pdsc or filename.",
                false,
                "Name the file Vendor.Name.Version.pack or provide a valid .pdsc.",
            ));
        };
        let name = if !pdsc_meta.name.is_empty() {
            pdsc_meta.name
        } else if let Some(n) = name_hint.filter(|s| !s.trim().is_empty()) {
            n.trim().to_string()
        } else if let Some((_, n, _)) = fn_parsed.as_ref() {
            n.clone()
        } else {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Could not determine pack name from .pdsc or filename.",
                false,
                "Name the file Vendor.Name.Version.pack or provide a valid .pdsc.",
            ));
        };
        let version = if !pdsc_meta.version.is_empty() {
            pdsc_meta.version
        } else if let Some(ver) = version_hint.filter(|s| !s.trim().is_empty()) {
            ver.trim().to_string()
        } else if let Some((_, _, ver)) = fn_parsed {
            ver
        } else {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Could not determine pack version from .pdsc or filename.",
                false,
                "Name the file Vendor.Name.Version.pack or provide a valid .pdsc.",
            ));
        };

        let vendor = validate_pack_segment(&vendor)?.to_string();
        let name = validate_pack_segment(&name)?.to_string();
        let version = validate_pack_segment(&version)?.to_string();

        let dest = pack_root.join(&vendor).join(&name).join(&version);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }
        if dest.exists() {
            std::fs::remove_dir_all(&dest)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }
        std::fs::rename(&staging, &dest)
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

        let mut svd_count = 0;
        let mut flm_count = 0;
        count_pack_assets(&dest, 4, &mut svd_count, &mut flm_count);

        Ok(InstalledPack {
            vendor,
            name,
            version,
            path: dest.to_string_lossy().into_owned(),
            root: pack_root.to_string_lossy().into_owned(),
            description: pdsc_meta.description,
            url: pdsc_meta.url,
            svd_count,
            flm_count,
        })
    })();

    if result.is_err() && staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

pub fn download_and_install_pack(url: &str, pack_root: &Path) -> McuResult<InstalledPack> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://") && !trimmed.starts_with("http://") {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Only http:// and https:// pack URLs are allowed, got '{trimmed}'."),
            false,
            "Provide a valid HTTPS CMSIS Pack download URL.",
        ));
    }

    let dl_dir = pack_root.join(".downloads");
    std::fs::create_dir_all(&dl_dir)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let file_part = trimmed
        .split('?')
        .next()
        .unwrap_or(trimmed)
        .rsplit('/')
        .next()
        .filter(|s| s.ends_with(".pack") || s.ends_with(".zip"))
        .unwrap_or("downloaded.pack");
    let tmp_file = dl_dir.join(format!("{}-{}", mcu_engine::now_unix_ms(), file_part));

    #[cfg(windows)]
    let curl_bin = "curl.exe";
    #[cfg(not(windows))]
    let curl_bin = "curl";

    let mut cmd = Command::new(curl_bin);
    mcu_engine::hide_console_window(&mut cmd);
    let out = cmd
        .args([
            "-fsSL",
            "--retry",
            "2",
            "--connect-timeout",
            "15",
            "--max-time",
            "300",
            "-L",
            "-o",
        ])
        .arg(&tmp_file)
        .arg(trimmed)
        .output()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp_file);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!(
                "Failed to download pack from {trimmed}: {}",
                if stderr.is_empty() { "network or HTTP error" } else { &stderr }
            ),
            true,
            "Check network access/URL, or download the .pack manually and install via Local .pack.",
        ));
    }

    let res = install_pack_from_file(&tmp_file, pack_root, None, None, None);
    let _ = std::fs::remove_file(&tmp_file);
    res
}

pub fn uninstall_pack(pack_root: &Path, vendor: &str, name: &str, version: &str) -> McuResult<()> {
    let v = validate_pack_segment(vendor)?;
    let n = validate_pack_segment(name)?;
    let ver = validate_pack_segment(version)?;

    let target = pack_root.join(v).join(n).join(ver);
    if !target.exists() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Pack {v}::{n}@{ver} not found in {}", pack_root.display()),
            false,
            "Refresh the installed packs list.",
        ));
    }
    let canon_root = pack_root
        .canonicalize()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let canon_target = target
        .canonicalize()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::ProjectInspect,
            "Refusing to remove pack outside pack root.",
            false,
            "Select a valid installed pack.",
        ));
    }
    std::fs::remove_dir_all(&canon_target)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    Ok(())
}

pub fn builtin_pack_catalog() -> Vec<PackCatalogEntry> {
    vec![
        PackCatalogEntry {
            vendor: "ARM".into(),
            name: "CMSIS".into(),
            version: "5.9.0".into(),
            url: "https://www.keil.com/pack/ARM.CMSIS.5.9.0.pack".into(),
            description: "CMSIS Core, DSP, RTOS2, and Driver interfaces.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32H7xx_DFP".into(),
            version: "3.1.0".into(),
            url: "https://www.keil.com/pack/Keil.STM32H7xx_DFP.3.1.0.pack".into(),
            description: "STMicroelectronics STM32H7 Series Device Family Pack.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32F4xx_DFP".into(),
            version: "2.17.1".into(),
            url: "https://www.keil.com/pack/Keil.STM32F4xx_DFP.2.17.1.pack".into(),
            description: "STMicroelectronics STM32F4 Series Device Family Pack.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32F1xx_DFP".into(),
            version: "2.4.1".into(),
            url: "https://www.keil.com/pack/Keil.STM32F1xx_DFP.2.4.1.pack".into(),
            description: "STMicroelectronics STM32F1 Series Device Family Pack.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32G4xx_DFP".into(),
            version: "1.5.0".into(),
            url: "https://www.keil.com/pack/Keil.STM32G4xx_DFP.1.5.0.pack".into(),
            description: "STMicroelectronics STM32G4 Series Device Family Pack.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32L4xx_DFP".into(),
            version: "2.6.2".into(),
            url: "https://www.keil.com/pack/Keil.STM32L4xx_DFP.2.6.2.pack".into(),
            description: "STMicroelectronics STM32L4 Series Device Family Pack.".into(),
        },
        PackCatalogEntry {
            vendor: "Keil".into(),
            name: "STM32U5xx_DFP".into(),
            version: "2.2.0".into(),
            url: "https://www.keil.com/pack/Keil.STM32U5xx_DFP.2.2.0.pack".into(),
            description: "STMicroelectronics STM32U5 Series Device Family Pack.".into(),
        },
    ]
}

pub fn fetch_online_pack_index() -> McuResult<Vec<PackCatalogEntry>> {
    #[cfg(windows)]
    let curl_bin = "curl.exe";
    #[cfg(not(windows))]
    let curl_bin = "curl";

    let mut cmd = Command::new(curl_bin);
    mcu_engine::hide_console_window(&mut cmd);
    let out = cmd
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "https://www.keil.com/pack/index.pidx",
        ])
        .output()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    if !out.status.success() {
        return Err(McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            "Failed to fetch online Keil index.pidx.",
            true,
            "Check network access or use the built-in catalog / local .pack install.",
        ));
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let mut reader = Reader::from_str(&xml);
    let mut buf = Vec::new();
    let mut out_list = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Empty(ref e)) | Ok(Event::Start(ref e)) => {
                if e.name().as_ref() == b"pdsc" {
                    let mut vendor = String::new();
                    let mut name = String::new();
                    let mut version = String::new();
                    let mut url_base = String::new();
                    for attr in e.attributes().flatten() {
                        let k = attr.key.as_ref();
                        let v = attr.unescape_value().unwrap_or_default().into_owned();
                        match k {
                            b"vendor" => vendor = v,
                            b"name" => name = v,
                            b"version" => version = v,
                            b"url" => url_base = v,
                            _ => {}
                        }
                    }
                    if !vendor.is_empty() && !name.is_empty() {
                        let full_url = build_pack_download_url(
                            &vendor,
                            &name,
                            &version,
                            if url_base.is_empty() { None } else { Some(&url_base) },
                        );
                        out_list.push(PackCatalogEntry {
                            vendor,
                            name,
                            version,
                            url: full_url,
                            description: "From keil.com/pack/index.pidx".into(),
                        });
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(out_list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    /// Pure-Rust uncompressed (STORE) ZIP builder for offline .pack tests.
    fn build_store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in entries {
            let nb = name.as_bytes();
            let crc = crc32_ieee(data);
            let len = data.len() as u32;
            let local_off = out.len() as u32;

            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // compression = STORE
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(nb);
            out.extend_from_slice(data);

            // Central directory header
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&len.to_le_bytes());
            cd.extend_from_slice(&len.to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);
        // EOCD
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn installs_lists_enriches_and_uninstalls_local_pack() {
        let dir = tempfile::tempdir().unwrap();
        let pack_root = dir.path().join("packs");
        let pack_file = dir.path().join("TestVendor.Demo_DFP.1.2.3.pack");
        let pdsc = br#"<?xml version="1.0" encoding="utf-8"?>
<package>
  <vendor>TestVendor</vendor>
  <name>Demo_DFP</name>
  <description>Offline test DFP</description>
  <url>https://example.com/packs/</url>
  <releases><release version="1.2.3">init</release></releases>
</package>"#;
        let zip_bytes = build_store_zip(&[
            ("TestVendor.Demo_DFP.pdsc", pdsc),
            ("CMSIS/SVD/Demo.svd", b"<device/>"),
            ("CMSIS/Flash/Demo.FLM", b"FLM"),
        ]);
        std::fs::write(&pack_file, zip_bytes).unwrap();

        let installed = install_pack_from_file(&pack_file, &pack_root, None, None, None).unwrap();
        assert_eq!(installed.vendor, "TestVendor");
        assert_eq!(installed.name, "Demo_DFP");
        assert_eq!(installed.version, "1.2.3");
        assert_eq!(installed.svd_count, 1);
        assert_eq!(installed.flm_count, 1);

        let all = list_installed_packs(&[pack_root.clone()]);
        assert_eq!(all.len(), 1);

        let enriched = enrich_project_packs(
            &[PackRef {
                vendor: "TestVendor".into(),
                name: "Demo_DFP".into(),
                version: "1.2.3".into(),
                installed: None,
            }],
            &all,
            None,
        );
        assert!(enriched[0].installed);
        assert!(enriched[0].exact_match);

        uninstall_pack(&pack_root, "TestVendor", "Demo_DFP", "1.2.3").unwrap();
        assert!(list_installed_packs(&[pack_root]).is_empty());
    }

    #[test]
    fn rejects_zip_slip_pack_archive() {
        let dir = tempfile::tempdir().unwrap();
        let pack_root = dir.path().join("packs");
        let pack_file = dir.path().join("Evil.Pack.1.0.0.pack");
        let zip_bytes = build_store_zip(&[("../evil.txt", b"pwned")]);
        std::fs::write(&pack_file, zip_bytes).unwrap();

        let err = install_pack_from_file(&pack_file, &pack_root, None, None, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(!dir.path().join("evil.txt").exists());
    }
}
