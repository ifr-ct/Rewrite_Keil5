use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisteredIconTheme {
    pub id: String,
    pub label: String,
    pub source: String, // "builtin" | "vscode" | "custom"
    pub ext_id: Option<String>,
    pub json_path: PathBuf,
    pub root_dir: PathBuf,
    pub has_folder_icons: bool,
    pub removable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IconThemeSummary {
    pub id: String,
    pub label: String,
    pub source: String,
    pub ext_id: Option<String>,
    pub has_folder_icons: bool,
    pub removable: bool,
}

impl From<&RegisteredIconTheme> for IconThemeSummary {
    fn from(t: &RegisteredIconTheme) -> Self {
        Self {
            id: t.id.clone(),
            label: t.label.clone(),
            source: t.source.clone(),
            ext_id: t.ext_id.clone(),
            has_folder_icons: t.has_folder_icons,
            removable: t.removable,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CustomThemeStore {
    themes: Vec<CustomThemeRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CustomThemeRecord {
    id: String,
    label: String,
    json_path: String,
    root_dir: String,
}

fn strip_unc_prefix(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        PathBuf::from(stripped)
    } else {
        p.to_path_buf()
    }
}

fn custom_store_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("rust-mcu-studio").join("custom_icon_themes.json"))
}

fn load_custom_store() -> CustomThemeStore {
    let Some(path) = custom_store_path() else {
        return CustomThemeStore::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_custom_store(store: &CustomThemeStore) -> McuResult<()> {
    let Some(path) = custom_store_path() else {
        return Err(McuError::new(
            ErrorCode::IoError,
            FailureStage::ProjectInspect,
            "Unable to determine local configuration directory for icon themes.",
            false,
            "Verify LOCALAPPDATA or HOME environment variable is set.",
        ));
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    }
    let body = serde_json::to_string_pretty(store)
        .map_err(|e| McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, e.to_string(), false, "Retry saving icon theme store."))?;
    std::fs::write(path, body).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))
}

fn fnv1a_short(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:08x}")
}

fn sanitize_id(raw: &str) -> String {
    let out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "theme".into()
    } else {
        trimmed.to_string()
    }
}

fn json_has_folder_icons(val: &Value) -> bool {
    let check = |obj: &Value| {
        obj.get("folder").is_some()
            || obj.get("folderExpanded").is_some()
            || obj.get("folderNames").and_then(|v| v.as_object()).is_some_and(|m| !m.is_empty())
    };
    check(val) || val.get("light").is_some_and(check)
}

fn read_theme_json_value(path: &Path) -> McuResult<Value> {
    let raw = std::fs::read_to_string(path).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    parse_json_lenient(&raw).map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid icon theme JSON '{}': {e}", path.display()),
            false,
            "Select a valid VS Code file icon theme JSON file.",
        )
    })
}

fn parse_json_lenient(raw: &str) -> Result<Value, serde_json::Error> {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    serde_json::from_str::<Value>(stripped).or_else(|_| {
        // Basic JSONC fallback: strip // line comments outside string literals
        let mut out = String::with_capacity(stripped.len());
        let mut chars = stripped.chars().peekable();
        let mut in_str = false;
        let mut escaped = false;
        while let Some(c) = chars.next() {
            if in_str {
                out.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    in_str = false;
                }
            } else if c == '"' {
                in_str = true;
                out.push(c);
            } else if c == '/' && chars.peek() == Some(&'/') {
                while let Some(nc) = chars.next() {
                    if nc == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        serde_json::from_str::<Value>(&out)
    })
}

fn parse_extension_package(
    pkg_path: &Path,
    source: &str,
    removable: bool,
) -> Vec<RegisteredIconTheme> {
    let Ok(raw) = std::fs::read_to_string(pkg_path) else {
        return Vec::new();
    };
    let Ok(pkg) = parse_json_lenient(&raw) else {
        return Vec::new();
    };
    let Some(root_raw) = pkg_path.parent() else {
        return Vec::new();
    };
    let root_dir = strip_unc_prefix(&root_raw.canonicalize().unwrap_or_else(|_| root_raw.to_path_buf()));
    let publisher = pkg.get("publisher").and_then(|v| v.as_str()).unwrap_or("");
    let name = pkg.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let ext_id = if !publisher.is_empty() && !name.is_empty() {
        Some(format!("{publisher}.{name}"))
    } else if !name.is_empty() {
        Some(name.to_string())
    } else {
        None
    };

    let Some(arr) = pkg
        .get("contributes")
        .and_then(|c| c.get("iconThemes"))
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in arr {
        let Some(rel_path) = entry.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        let joined = root_dir.join(rel_path);
        let Ok(canon) = joined.canonicalize() else {
            continue;
        };
        let json_path = strip_unc_prefix(&canon);
        if !json_path.starts_with(&root_dir) || !json_path.is_file() {
            continue;
        }
        let has_folder_icons = read_theme_json_value(&json_path)
            .map(|v| json_has_folder_icons(&v))
            .unwrap_or(false);
        let raw_id = entry
            .get("id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("icon-theme");
        let label = entry
            .get("label")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(raw_id)
            .to_string();
        let id = if let Some(ref eid) = ext_id {
            format!("{}:{}", sanitize_id(eid), sanitize_id(raw_id))
        } else {
            format!("{}-{}", sanitize_id(raw_id), fnv1a_short(&json_path.to_string_lossy()))
        };
        out.push(RegisteredIconTheme {
            id,
            label,
            source: source.to_string(),
            ext_id: ext_id.clone(),
            json_path,
            root_dir: root_dir.clone(),
            has_folder_icons,
            removable,
        });
    }
    out
}

fn scan_standalone_themes(dir: &Path, source: &str, removable: bool) -> Vec<RegisteredIconTheme> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    let root_dir = strip_unc_prefix(&dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !ext.eq_ignore_ascii_case("json") {
            continue;
        }
        let Ok(val) = read_theme_json_value(&p) else {
            continue;
        };
        if !val.get("iconDefinitions").is_some_and(|v| v.is_object()) {
            continue;
        }
        let json_path = strip_unc_prefix(&p.canonicalize().unwrap_or(p));
        let stem = json_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom-theme");
        let id = format!("custom:{}-{}", sanitize_id(stem), fnv1a_short(&json_path.to_string_lossy()));
        out.push(RegisteredIconTheme {
            id,
            label: stem.to_string(),
            source: source.to_string(),
            ext_id: None,
            json_path,
            root_dir: root_dir.clone(),
            has_folder_icons: json_has_folder_icons(&val),
            removable,
        });
    }
    out
}

pub fn discover_icon_themes(workspace_root: &Path) -> Vec<RegisteredIconTheme> {
    let mut themes = Vec::new();
    let mut seen_paths = HashSet::<String>::new();

    // 1. Built-in official VS Code Seti theme
    themes.push(RegisteredIconTheme {
        id: "vs-seti".into(),
        label: "VS Code Seti (内置)".into(),
        source: "builtin".into(),
        ext_id: Some("vscode.theme-seti".into()),
        json_path: PathBuf::from("builtin://vs-seti-icon-theme.json"),
        root_dir: PathBuf::from("builtin://"),
        has_folder_icons: false,
        removable: false,
    });

    let mut push_unique = |t: RegisteredIconTheme| {
        let key = t.json_path.to_string_lossy().to_ascii_lowercase();
        if seen_paths.insert(key) {
            themes.push(t);
        }
    };

    // 2. Auto-discover local VS Code ecosystem extensions
    let mut ext_roots = Vec::new();
    if let Some(profile) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let home = PathBuf::from(profile);
        ext_roots.push(home.join(".vscode").join("extensions"));
        ext_roots.push(home.join(".vscode-insiders").join("extensions"));
        ext_roots.push(home.join(".cursor").join("extensions"));
        ext_roots.push(home.join(".antigravity").join("extensions"));
    }
    for root in ext_roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let pkg = entry.path().join("package.json");
            if pkg.is_file() {
                for t in parse_extension_package(&pkg, "vscode", false) {
                    push_unique(t);
                }
            }
        }
    }

    // 3. Standalone drop-in folders
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let drop_dir = PathBuf::from(local).join("rust-mcu-studio").join("icon-themes");
        for t in scan_standalone_themes(&drop_dir, "custom", false) {
            push_unique(t);
        }
    }
    let ws_drop = workspace_root.join(".mcu-studio").join("icon-themes");
    for t in scan_standalone_themes(&ws_drop, "custom", false) {
        push_unique(t);
    }

    // 4. Persisted user-imported custom themes
    let store = load_custom_store();
    for rec in store.themes {
        let jp = PathBuf::from(&rec.json_path);
        let rd = PathBuf::from(&rec.root_dir);
        if !jp.is_file() {
            continue;
        }
        let has_folder_icons = read_theme_json_value(&jp)
            .map(|v| json_has_folder_icons(&v))
            .unwrap_or(false);
        push_unique(RegisteredIconTheme {
            id: rec.id,
            label: rec.label,
            source: "custom".into(),
            ext_id: None,
            json_path: strip_unc_prefix(&jp),
            root_dir: strip_unc_prefix(&rd),
            has_folder_icons,
            removable: true,
        });
    }

    themes
}

pub fn import_custom_icon_theme(path: &Path) -> McuResult<Vec<RegisteredIconTheme>> {
    let canon = strip_unc_prefix(&path.canonicalize().map_err(|e| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Icon theme path not found '{}': {e}", path.display()),
            false,
            "Select an existing package.json or *-icon-theme.json file.",
        )
    })?);
    if !canon.is_file() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Icon theme path must be a JSON file.",
            false,
            "Select a VS Code extension package.json or icon-theme.json file.",
        ));
    }

    let file_name = canon
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let imported = if file_name == "package.json" {
        let found = parse_extension_package(&canon, "custom", true);
        if found.is_empty() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Selected package.json contains no valid contributes.iconThemes entries.",
                false,
                "Select a VS Code file icon theme extension package.json or icon-theme.json.",
            ));
        }
        found
    } else {
        let val = read_theme_json_value(&canon)?;
        if !val.get("iconDefinitions").is_some_and(|v| v.is_object()) {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Selected JSON does not contain a VS Code 'iconDefinitions' object.",
                false,
                "Select a valid VS Code *-icon-theme.json file.",
            ));
        }
        let root_dir = canon
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let stem = canon
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom-theme");
        vec![RegisteredIconTheme {
            id: format!("custom:{}-{}", sanitize_id(stem), fnv1a_short(&canon.to_string_lossy())),
            label: stem.to_string(),
            source: "custom".into(),
            ext_id: None,
            json_path: canon,
            root_dir,
            has_folder_icons: json_has_folder_icons(&val),
            removable: true,
        }]
    };

    let mut store = load_custom_store();
    for t in &imported {
        let jp = t.json_path.to_string_lossy().to_string();
        if let Some(existing) = store.themes.iter_mut().find(|r| r.json_path.eq_ignore_ascii_case(&jp)) {
            existing.label = t.label.clone();
            existing.root_dir = t.root_dir.to_string_lossy().to_string();
        } else {
            store.themes.push(CustomThemeRecord {
                id: t.id.clone(),
                label: t.label.clone(),
                json_path: jp,
                root_dir: t.root_dir.to_string_lossy().to_string(),
            });
        }
    }
    save_custom_store(&store)?;
    Ok(imported)
}

pub fn remove_custom_icon_theme(id: &str) -> McuResult<bool> {
    let mut store = load_custom_store();
    let before = store.themes.len();
    store.themes.retain(|t| t.id != id);
    let removed = store.themes.len() != before;
    if removed {
        save_custom_store(&store)?;
    }
    Ok(removed)
}

fn encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

fn is_external_url(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || p.starts_with('/')
}

fn rewrite_asset_urls(theme_id: &str, val: &mut Value, is_builtin_seti: bool) {
    let rewrite = |raw: &str| -> String {
        if is_external_url(raw) {
            return raw.to_string();
        }
        if is_builtin_seti {
            let clean = raw.trim_start_matches("./");
            return format!("/vendor/seti/{clean}");
        }
        format!(
            "/api/ui/icon-asset?id={}&rel={}",
            encode_query_component(theme_id),
            encode_query_component(raw)
        )
    };

    if let Some(fonts) = val.get_mut("fonts").and_then(|v| v.as_array_mut()) {
        for f in fonts {
            if let Some(srcs) = f.get_mut("src").and_then(|v| v.as_array_mut()) {
                for s in srcs {
                    if let Some(p) = s.get("path").and_then(|v| v.as_str()).map(str::to_string) {
                        s["path"] = Value::String(rewrite(&p));
                    }
                }
            }
        }
    }
    if let Some(defs) = val.get_mut("iconDefinitions").and_then(|v| v.as_object_mut()) {
        for def in defs.values_mut() {
            if let Some(p) = def.get("iconPath").and_then(|v| v.as_str()).map(str::to_string) {
                def["iconPath"] = Value::String(rewrite(&p));
            }
        }
    }
    for sub in ["light", "highContrast"] {
        if let Some(sub_val) = val.get_mut(sub) {
            if let Some(defs) = sub_val.get_mut("iconDefinitions").and_then(|v| v.as_object_mut()) {
                for def in defs.values_mut() {
                    if let Some(p) = def.get("iconPath").and_then(|v| v.as_str()).map(str::to_string) {
                        def["iconPath"] = Value::String(rewrite(&p));
                    }
                }
            }
        }
    }
}

pub fn load_icon_theme_json(theme: &RegisteredIconTheme, builtin_seti_json: &[u8]) -> McuResult<Value> {
    let is_builtin = theme.id == "vs-seti" && theme.source == "builtin";
    let mut val: Value = if is_builtin {
        serde_json::from_slice(builtin_seti_json).map_err(|e| {
            McuError::new(ErrorCode::Internal, FailureStage::ProjectInspect, format!("Invalid built-in Seti JSON: {e}"), false, "Rebuild binary.")
        })?
    } else {
        read_theme_json_value(&theme.json_path)?
    };
    rewrite_asset_urls(&theme.id, &mut val, is_builtin);
    Ok(val)
}

pub fn resolve_icon_asset(theme: &RegisteredIconTheme, rel: &str) -> Option<(PathBuf, &'static str)> {
    if theme.source == "builtin" {
        return None;
    }
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let rel_path = Path::new(trimmed);
    if rel_path.is_absolute() {
        return None;
    }
    let base_dir = theme.json_path.parent()?;
    let joined = base_dir.join(rel_path);
    let canon_target = joined.canonicalize().ok()?;
    let canon_root = theme.root_dir.canonicalize().ok()?;
    if !canon_target.starts_with(&canon_root) || !canon_target.is_file() {
        return None;
    }
    let ext = canon_target
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let mime = match ext.as_str() {
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    Some((canon_target, mime))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vscode_package_rewrites_urls_and_blocks_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let ext_root = dir.path().join("demo.icons");
        let icons_dir = ext_root.join("icons");
        let fonts_dir = ext_root.join("fonts");
        std::fs::create_dir_all(&icons_dir).unwrap();
        std::fs::create_dir_all(&fonts_dir).unwrap();
        std::fs::write(icons_dir.join("c.svg"), "<svg></svg>").unwrap();
        std::fs::write(fonts_dir.join("f.woff"), b"WOFF").unwrap();
        std::fs::write(dir.path().join("secret.svg"), "<svg>secret</svg>").unwrap();
        std::fs::write(icons_dir.join("bad.js"), "alert(1)").unwrap();

        std::fs::write(
            ext_root.join("package.json"),
            r#"{
                "publisher": "demo",
                "name": "icons",
                "contributes": {
                    "iconThemes": [
                        { "id": "demo-theme", "label": "Demo Icons", "path": "./icons/theme.json" }
                    ]
                }
            }"#,
        )
        .unwrap();
        std::fs::write(
            icons_dir.join("theme.json"),
            r#"{
                "fonts": [{ "id": "df", "src": [{ "path": "../fonts/f.woff", "format": "woff" }] }],
                "iconDefinitions": {
                    "_c": { "iconPath": "./c.svg" }
                },
                "folder": "_folder",
                "fileExtensions": { "c": "_c" }
            }"#,
        )
        .unwrap();

        let found = parse_extension_package(&ext_root.join("package.json"), "vscode", false);
        assert_eq!(found.len(), 1);
        let t = &found[0];
        assert_eq!(t.id, "demo.icons:demo-theme");
        assert!(t.has_folder_icons);

        let rewritten = load_icon_theme_json(t, b"{}").unwrap();
        let svg_url = rewritten["iconDefinitions"]["_c"]["iconPath"].as_str().unwrap();
        assert!(svg_url.starts_with("/api/ui/icon-asset?id="));
        assert!(svg_url.contains("c.svg"));
        let font_url = rewritten["fonts"][0]["src"][0]["path"].as_str().unwrap();
        assert!(font_url.starts_with("/api/ui/icon-asset?id="));
        assert!(font_url.contains("f.woff"));

        // Safe assets inside extension root succeed
        let (p, mime) = resolve_icon_asset(t, "./c.svg").unwrap();
        assert_eq!(mime, "image/svg+xml");
        assert!(p.ends_with("c.svg"));
        let (_, fmime) = resolve_icon_asset(t, "../fonts/f.woff").unwrap();
        assert_eq!(fmime, "font/woff");

        // Traversal outside root and non-asset extensions MUST be blocked
        assert!(resolve_icon_asset(t, "../../secret.svg").is_none());
        assert!(resolve_icon_asset(t, "./bad.js").is_none());
    }
}
