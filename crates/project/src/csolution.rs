use crate::build::{
    find_cmake_executable, find_ninja_executable, find_uv4_executable, record_external_build,
    BuildMode, BuildStore, BuildTrustDisclosure,
};
use crate::cubemx::{discover_ioc_files, find_cubemx_executable};
use crate::packs::{default_install_root, discover_pack_roots, list_installed_packs, InstalledPack};
use mcu_engine::{
    now_unix_ms, BuildRecord, ErrorCode, FailureStage, McuError, McuResult, PackRef, ProjectKind,
    ProjectModel, SourceFileEntry, TargetConfig,
};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CmsisToolsStatus {
    pub csolution: Option<String>,
    pub cbuild: Option<String>,
    pub cbridge: Option<String>,
    pub cpackget: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CsolutionGeneratorResult {
    pub succeeded: bool,
    pub exit_code: Option<i32>,
    pub command: String,
    pub log: String,
    pub cgen_files: Vec<String>,
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    PathBuf::from(stripped)
}

pub fn is_csolution_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.ends_with(".csolution.yml") || lower.ends_with(".csolution.yaml")
}

pub fn find_cmsis_tool(tool_name: &str, override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if !p.as_os_str().is_empty() && p.is_file() {
            return Some(strip_verbatim(p));
        }
    }
    let exe_name = if cfg!(windows) {
        format!("{tool_name}.exe")
    } else {
        tool_name.to_string()
    };
    let cmd_name = format!("{tool_name}.cmd");

    for env_key in ["CMSIS_TOOLCHAIN_ROOT", "CMSIS_TOOLBOX_ROOT"] {
        if let Ok(val) = std::env::var(env_key) {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            let base = PathBuf::from(trimmed);
            for cand in [
                base.join(&exe_name),
                base.join("bin").join(&exe_name),
                base.join(&cmd_name),
                base.join("bin").join(&cmd_name),
            ] {
                if cand.is_file() {
                    return Some(strip_verbatim(&cand));
                }
            }
        }
    }

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in [exe_name.as_str(), cmd_name.as_str(), tool_name] {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(strip_verbatim(&cand));
                }
            }
        }
    }

    let mut fixed_bins = vec![
        PathBuf::from(r"C:\Keil_v5\ARM\cmsis-toolbox\bin"),
        PathBuf::from(r"D:\Program File\Keil v5\ARM\cmsis-toolbox\bin"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let t = local.trim();
        if !t.is_empty() {
            fixed_bins.push(PathBuf::from(t).join("Arm").join("Tools").join("cmsis-toolbox").join("bin"));
        }
    }
    for bin in fixed_bins {
        for name in [exe_name.as_str(), cmd_name.as_str(), tool_name] {
            let cand = bin.join(name);
            if cand.is_file() {
                return Some(strip_verbatim(&cand));
            }
        }
    }

    if let Ok(profile) = std::env::var("USERPROFILE") {
        let artifacts = PathBuf::from(profile).join(".vcpkg").join("artifacts");
        if let Ok(registries) = std::fs::read_dir(artifacts) {
            for reg in registries.flatten() {
                let tool_dir = reg
                    .path()
                    .join("tools")
                    .join("open-cmsis-pack-cmsis-toolbox");
                if let Ok(vers) = std::fs::read_dir(tool_dir) {
                    for ver in vers.flatten() {
                        let bin = ver.path().join("bin");
                        for name in [exe_name.as_str(), cmd_name.as_str(), tool_name] {
                            let cand = bin.join(name);
                            if cand.is_file() {
                                return Some(strip_verbatim(&cand));
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

pub fn inspect_cmsis_tools() -> CmsisToolsStatus {
    CmsisToolsStatus {
        csolution: find_cmsis_tool("csolution", None).map(|p| p.to_string_lossy().into_owned()),
        cbuild: find_cmsis_tool("cbuild", None).map(|p| p.to_string_lossy().into_owned()),
        cbridge: find_cmsis_tool("cbridge", None).map(|p| p.to_string_lossy().into_owned()),
        cpackget: find_cmsis_tool("cpackget", None).map(|p| p.to_string_lossy().into_owned()),
    }
}

pub fn parse_pack_spec(spec: &str) -> Option<PackRef> {
    let raw = spec.trim();
    if raw.is_empty() {
        return None;
    }
    let (vendor_name, version) = match raw.split_once('@') {
        Some((vn, ver)) => (vn.trim(), ver.trim().to_string()),
        None => (raw, String::new()),
    };
    let (vendor, name) = vendor_name.split_once("::")?;
    let v = vendor.trim();
    let n = name.trim();
    if v.is_empty() || n.is_empty() {
        return None;
    }
    Some(PackRef {
        vendor: v.to_string(),
        name: n.to_string(),
        version,
        installed: None,
    })
}

fn is_pack_installed(pref: &PackRef, installed: &[InstalledPack]) -> bool {
    installed.iter().any(|p| {
        p.vendor.eq_ignore_ascii_case(&pref.vendor) && p.name.eq_ignore_ascii_case(&pref.name)
    })
}

pub fn context_matches(
    project: &str,
    build_type: Option<&str>,
    target_type: &str,
    filter: &str,
) -> bool {
    let f = filter.trim();
    if f.is_empty() || f == "*" {
        return true;
    }
    let (proj_part, rest) = if f.starts_with('.') || f.starts_with('+') {
        (None, f)
    } else if let Some(pos) = f.find(|c| c == '.' || c == '+') {
        (Some(&f[..pos]), &f[pos..])
    } else {
        (Some(f), "")
    };

    if let Some(pp) = proj_part {
        if !pp.is_empty() && pp != "*" && !pp.eq_ignore_ascii_case(project) {
            return false;
        }
    }

    let (bt_part, tt_part) = if let Some(plus) = rest.find('+') {
        let bt = rest[..plus].strip_prefix('.').filter(|s| !s.is_empty());
        let tt = rest[plus + 1..].trim();
        (bt, if tt.is_empty() { None } else { Some(tt) })
    } else if let Some(bt) = rest.strip_prefix('.') {
        (if bt.is_empty() { None } else { Some(bt) }, None)
    } else {
        (None, None)
    };

    if let Some(bt) = bt_part {
        if bt != "*" && !build_type.is_some_and(|cur| cur.eq_ignore_ascii_case(bt)) {
            return false;
        }
    }
    if let Some(tt) = tt_part {
        if tt != "*" && !target_type.eq_ignore_ascii_case(tt) {
            return false;
        }
    }
    true
}

fn value_as_str_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                Vec::new()
            } else {
                vec![t.to_string()]
            }
        }
        Some(Value::Sequence(seq)) => seq
            .iter()
            .filter_map(|item| item.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn node_matches_context(
    node: &Value,
    project: &str,
    build_type: Option<&str>,
    target_type: &str,
) -> bool {
    let for_ctx = value_as_str_list(node.get("for-context"));
    if !for_ctx.is_empty()
        && !for_ctx
            .iter()
            .any(|f| context_matches(project, build_type, target_type, f))
    {
        return false;
    }
    let not_for = value_as_str_list(node.get("not-for-context"));
    if not_for
        .iter()
        .any(|f| context_matches(project, build_type, target_type, f))
    {
        return false;
    }
    true
}

fn expand_vars(raw: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = raw.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("${k}$"), v);
    }
    out
}

fn resolve_path_clean(base: &Path, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let p = Path::new(trimmed);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(trimmed)
    };
    let clean = joined.canonicalize().unwrap_or(joined);
    strip_verbatim(&clean).to_string_lossy().into_owned()
}

fn push_unique_str(vec: &mut Vec<String>, item: String) {
    let t = item.trim().to_string();
    if !t.is_empty() && !vec.iter().any(|x| x == &t) {
        vec.push(t);
    }
}

fn push_unique_pack(vec: &mut Vec<PackRef>, pref: PackRef) {
    if !vec
        .iter()
        .any(|p| p.vendor.eq_ignore_ascii_case(&pref.vendor) && p.name.eq_ignore_ascii_case(&pref.name))
    {
        vec.push(pref);
    }
}

fn parse_yaml_file(path: &Path) -> McuResult<Value> {
    let clean = strip_verbatim(path);
    let raw = std::fs::read_to_string(&clean).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    serde_yaml::from_str(&raw).map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid YAML in {}: {e}", clean.display()),
            false,
            "Fix YAML syntax errors in the CMSIS Solution files.",
        )
    })
}

fn extract_defines(node: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(seq) = node.get("define").and_then(Value::as_sequence) {
        for item in seq {
            match item {
                Value::String(s) => out.push(s.trim().to_string()),
                Value::Mapping(m) => {
                    for (k, v) in m {
                        if let Some(ks) = k.as_str() {
                            match v {
                                Value::Null => out.push(ks.to_string()),
                                Value::String(vs) => out.push(format!("{ks}={vs}")),
                                Value::Number(vn) => out.push(format!("{ks}={vn}")),
                                Value::Bool(vb) => out.push(format!("{ks}={vb}")),
                                _ => out.push(ks.to_string()),
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn extract_packs(node: &Value) -> Vec<PackRef> {
    let mut out = Vec::new();
    if let Some(seq) = node.get("packs").and_then(Value::as_sequence) {
        for item in seq {
            if let Some(s) = item.get("pack").and_then(Value::as_str) {
                if let Some(p) = parse_pack_spec(s) {
                    out.push(p);
                }
            }
        }
    }
    out
}

fn extract_groups_into_target(
    node: &Value,
    yaml_base: &Path,
    project: &str,
    build_type: Option<&str>,
    target_type: &str,
    provenance: &str,
    tgt: &mut TargetConfig,
) {
    let Some(groups) = node.get("groups").and_then(Value::as_sequence) else {
        return;
    };
    for grp in groups {
        if !node_matches_context(grp, project, build_type, target_type) {
            continue;
        }
        let gname = grp
            .get("group")
            .and_then(Value::as_str)
            .unwrap_or("Sources")
            .trim()
            .to_string();
        push_unique_str(&mut tgt.groups, gname.clone());
        let g_defines = extract_defines(grp);
        let g_incs: Vec<String> = value_as_str_list(grp.get("add-path"))
            .into_iter()
            .map(|p| resolve_path_clean(yaml_base, &p))
            .collect();

        if let Some(files) = grp.get("files").and_then(Value::as_sequence) {
            for f in files {
                if !node_matches_context(f, project, build_type, target_type) {
                    continue;
                }
                let Some(raw_path) = f.get("file").and_then(Value::as_str) else {
                    continue;
                };
                let resolved = resolve_path_clean(yaml_base, raw_path);
                let ext = Path::new(raw_path)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let file_type = match ext.as_str() {
                    "c" => "c".to_string(),
                    "cpp" | "cc" | "cxx" => "cpp".to_string(),
                    "s" | "asm" => "asm".to_string(),
                    "h" | "hpp" | "hh" | "inc" => "header".to_string(),
                    "ld" | "sct" => "linker".to_string(),
                    _ => ext,
                };
                if tgt
                    .files
                    .iter()
                    .any(|e| e.resolved_path.eq_ignore_ascii_case(&resolved))
                {
                    continue;
                }
                let mut f_defines = g_defines.clone();
                for d in extract_defines(f) {
                    push_unique_str(&mut f_defines, d);
                }
                let mut f_incs = g_incs.clone();
                for inc in value_as_str_list(f.get("add-path")) {
                    push_unique_str(&mut f_incs, resolve_path_clean(yaml_base, &inc));
                }
                tgt.files.push(SourceFileEntry {
                    group: gname.clone(),
                    path: raw_path.to_string(),
                    resolved_path: resolved,
                    file_type,
                    excluded: false,
                    defines: f_defines,
                    include_paths: f_incs,
                    misc_controls: Vec::new(),
                    provenance: provenance.to_string(),
                });
            }
        }
    }
}

fn collect_cgen_from_dir(
    dir: &Path,
    proj_stem: &str,
    expected_name: &str,
    strict_project_match: bool,
    out: &mut Vec<PathBuf>,
    seen: &mut HashSet<String>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.to_string_lossy().to_ascii_lowercase().ends_with(".cgen.yml") {
            matches.push(strip_verbatim(&p));
        }
    }
    let has_exact = matches.iter().any(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase() == expected_name)
    });
    let stem_lower = proj_stem.to_ascii_lowercase();
    for clean in matches {
        let fname_lower = clean
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_ascii_lowercase())
            .unwrap_or_default();
        if strict_project_match && has_exact && fname_lower != expected_name {
            continue;
        }
        if strict_project_match && !has_exact && !fname_lower.starts_with(&stem_lower) {
            continue;
        }
        let key = clean.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) {
            out.push(clean);
        }
    }
}

fn find_cgen_files(sol_dir: &Path, proj_dir: &Path, proj_stem: &str, target_type: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let expected_name = format!("{proj_stem}.cgen.yml").to_ascii_lowercase();
    // Official global.generator.yml path: $SolutionDir()$/STM32CubeMX/$TargetType$/
    collect_cgen_from_dir(&sol_dir.join("STM32CubeMX").join(target_type), proj_stem, &expected_name, true, &mut out, &mut seen);
    if proj_dir != sol_dir {
        collect_cgen_from_dir(&proj_dir.join("STM32CubeMX").join(target_type), proj_stem, &expected_name, true, &mut out, &mut seen);
    }
    if out.is_empty() {
        collect_cgen_from_dir(&sol_dir.join("STM32CubeMX"), proj_stem, &expected_name, true, &mut out, &mut seen);
        if proj_dir != sol_dir {
            collect_cgen_from_dir(&proj_dir.join("STM32CubeMX"), proj_stem, &expected_name, false, &mut out, &mut seen);
            if let Ok(entries) = std::fs::read_dir(proj_dir.join("STM32CubeMX")) {
                for entry in entries.flatten() {
                    if entry.path().is_dir() {
                        collect_cgen_from_dir(&entry.path(), proj_stem, &expected_name, false, &mut out, &mut seen);
                    }
                }
            }
        }
    }
    out
}

fn detect_generators_in_node(node: &Value, tgt: &mut TargetConfig) {
    if let Some(gens) = node.get("generators").and_then(Value::as_mapping) {
        for (k, _) in gens {
            if let Some(name) = k.as_str() {
                push_unique_str(&mut tgt.generators, name.to_string());
            }
        }
    }
    if let Some(comps) = node.get("components").and_then(Value::as_sequence) {
        for c in comps {
            if let Some(comp_name) = c.get("component").and_then(Value::as_str) {
                if comp_name.to_ascii_lowercase().contains("cubemx") {
                    push_unique_str(&mut tgt.generators, "CubeMX".to_string());
                }
            }
        }
    }
}

fn apply_cgen_file(
    cgen_path: &Path,
    project: &str,
    build_type: Option<&str>,
    target_type: &str,
    tgt: &mut TargetConfig,
) {
    let Ok(val) = parse_yaml_file(cgen_path) else {
        return;
    };
    let clean = strip_verbatim(cgen_path);
    push_unique_str(&mut tgt.cgen_files, clean.to_string_lossy().into_owned());
    push_unique_str(&mut tgt.generators, "CubeMX".to_string());
    let base = clean.parent().unwrap_or_else(|| Path::new("."));
    let node = val.get("generator-import").unwrap_or(&val);

    if tgt.device.is_none() {
        tgt.device = node.get("for-device").and_then(Value::as_str).map(str::to_string);
    }
    if tgt.board.is_none() {
        tgt.board = node.get("for-board").and_then(Value::as_str).map(str::to_string);
    }
    for d in extract_defines(node) {
        push_unique_str(&mut tgt.defines, d);
    }
    for inc in value_as_str_list(node.get("add-path")) {
        push_unique_str(&mut tgt.include_paths, resolve_path_clean(base, &inc));
    }
    for p in extract_packs(node) {
        push_unique_pack(&mut tgt.packs, p);
    }
    if let Some(linker) = node.get("linker").and_then(Value::as_sequence) {
        for l in linker {
            if let Some(script) = l.get("script").and_then(Value::as_str) {
                let resolved = resolve_path_clean(base, script);
                if resolved.to_ascii_lowercase().ends_with(".sct") {
                    if tgt.scatter_file.is_none() {
                        tgt.scatter_file = Some(resolved.clone());
                    }
                } else if tgt.linker_script.is_none() {
                    tgt.linker_script = Some(resolved);
                }
            }
        }
    }
    extract_groups_into_target(
        node,
        base,
        project,
        build_type,
        target_type,
        &clean.to_string_lossy(),
        tgt,
    );
}

fn normalize_device_spec(raw: &str) -> (Option<String>, String) {
    let trimmed = raw.trim();
    let (vendor, rest) = match trimmed.split_once("::") {
        Some((v, r)) => (Some(v.trim().to_string()).filter(|s| !s.is_empty()), r.trim()),
        None => (None, trimmed),
    };
    let device = rest
        .split(':')
        .next()
        .unwrap_or(rest)
        .trim()
        .to_string();
    (vendor, device)
}

fn expand_pack_root_var(raw: &str, pack_root: Option<&Path>) -> String {
    if let Some(root) = pack_root {
        let root_str = strip_verbatim(root).to_string_lossy().replace('\\', "/");
        raw.replace("${CMSIS_PACK_ROOT}", &root_str)
    } else {
        raw.to_string()
    }
}

fn find_keil_armclang_bin() -> Option<PathBuf> {
    if let Some(uv4) = find_uv4_executable(None) {
        if let Some(keil_root) = uv4.parent().and_then(Path::parent) {
            let bin = keil_root.join("ARM").join("ARMCLANG").join("bin");
            if bin.join(if cfg!(windows) { "armclang.exe" } else { "armclang" }).is_file() {
                return Some(strip_verbatim(&bin));
            }
        }
    }
    None
}

fn configure_cmsis_command_env(cmd: &mut Command, working_dir: &Path) {
    let mut prepend: Vec<PathBuf> = Vec::new();
    if let Some(cb) = find_cmsis_tool("cbuild", None) {
        if let Some(dir) = cb.parent() {
            prepend.push(dir.to_path_buf());
        }
    }
    if let Some(cm) = find_cmake_executable(None) {
        if let Some(dir) = cm.parent() {
            prepend.push(dir.to_path_buf());
        }
    }
    if let Some(nj) = find_ninja_executable(None) {
        if let Some(dir) = nj.parent() {
            prepend.push(dir.to_path_buf());
        }
    }
    let cubemx = find_cubemx_executable(None);
    if let Some(ref exe) = cubemx {
        if let Some(dir) = exe.parent() {
            prepend.push(dir.to_path_buf());
        }
    }
    let armclang_bin = find_keil_armclang_bin();
    if let Some(ref bin) = armclang_bin {
        prepend.push(bin.clone());
    }
    if !prepend.is_empty() {
        let mut paths = prepend;
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    if std::env::var_os("CMSIS_PACK_ROOT").is_none() {
        let root = default_install_root(working_dir);
        cmd.env("CMSIS_PACK_ROOT", root);
    }
    if std::env::var_os("STM32CubeMX_PATH").is_none() {
        if let Some(exe) = cubemx {
            cmd.env("STM32CubeMX_PATH", exe);
        }
    }
    let has_ac6_env = std::env::vars().any(|(k, _)| k.starts_with("AC6_TOOLCHAIN_"));
    if !has_ac6_env {
        if let Some(bin) = armclang_bin {
            cmd.env("AC6_TOOLCHAIN_6_13_1", bin);
        }
    }
}

fn find_cbuild_files(sol_dir: &Path, sol_stem: &str) -> BTreeMap<String, PathBuf> {
    let mut map = BTreeMap::new();
    let idx_path = sol_dir.join(format!("{sol_stem}.cbuild-idx.yml"));
    if let Ok(idx_val) = parse_yaml_file(&idx_path) {
        if let Some(cbuilds) = idx_val
            .get("build-idx")
            .and_then(|b| b.get("cbuilds"))
            .and_then(Value::as_sequence)
        {
            for entry in cbuilds {
                let ctx_opt = entry
                    .get("context")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        let proj = entry.get("project").and_then(Value::as_str)?;
                        let cfg = entry.get("configuration").and_then(Value::as_str)?;
                        Some(format!("{proj}{cfg}"))
                    });
                let Some(ctx) = ctx_opt else {
                    continue;
                };
                if let Some(rel) = entry.get("cbuild").and_then(Value::as_str) {
                    let full = PathBuf::from(resolve_path_clean(sol_dir, rel));
                    if full.is_file() {
                        map.insert(ctx, full);
                    }
                }
            }
        }
    }
    map
}

fn apply_cbuild_overlay(cbuild_path: &Path, pack_root: Option<&Path>, tgt: &mut TargetConfig) {
    let Ok(val) = parse_yaml_file(cbuild_path) else {
        return;
    };
    let Some(build) = val.get("build") else {
        return;
    };
    let base = cbuild_path.parent().unwrap_or_else(|| Path::new("."));
    if let Some(dev) = build.get("device").and_then(Value::as_str) {
        if !dev.trim().is_empty() {
            let (vendor, clean_dev) = normalize_device_spec(dev);
            if vendor.is_some() && tgt.vendor.is_none() {
                tgt.vendor = vendor;
            }
            if !clean_dev.is_empty() {
                tgt.device = Some(clean_dev);
            }
        }
    }
    if let Some(core) = build
        .get("processor")
        .and_then(|p| p.get("core"))
        .and_then(Value::as_str)
    {
        if !core.trim().is_empty() {
            tgt.cpu = Some(core.trim().to_string());
        }
    }
    if let Some(brd) = build.get("board").and_then(Value::as_str) {
        if !brd.trim().is_empty() {
            tgt.board = Some(brd.trim().to_string());
        }
    }
    if let Some(comp) = build.get("compiler").and_then(Value::as_str) {
        if !comp.trim().is_empty() {
            tgt.compiler = Some(comp.trim().to_string());
        }
    }
    for d in extract_defines(build) {
        push_unique_str(&mut tgt.defines, d);
    }
    for inc in value_as_str_list(build.get("add-path")) {
        let expanded = expand_pack_root_var(&inc, pack_root);
        push_unique_str(&mut tgt.include_paths, resolve_path_clean(base, &expanded));
    }
    for p in extract_packs(build) {
        push_unique_pack(&mut tgt.packs, p);
    }
    if let Some(out_dir) = build
        .get("output-dirs")
        .and_then(|o| o.get("outdir"))
        .and_then(Value::as_str)
    {
        tgt.output_dir = Some(resolve_path_clean(base, out_dir));
    }
    if let Some(linker) = build.get("linker").and_then(Value::as_mapping) {
        if let Some(script) = linker.get(Value::String("script".into())).and_then(Value::as_str) {
            let expanded = expand_pack_root_var(script, pack_root);
            let resolved = resolve_path_clean(base, &expanded);
            if resolved.to_ascii_lowercase().ends_with(".sct")
                || resolved.to_ascii_lowercase().ends_with(".sct.src")
            {
                tgt.scatter_file = Some(resolved);
            } else {
                tgt.linker_script = Some(resolved);
            }
        }
    } else if let Some(linkers) = build.get("linker").and_then(Value::as_sequence) {
        for l in linkers {
            if let Some(script) = l.get("script").and_then(Value::as_str) {
                let expanded = expand_pack_root_var(script, pack_root);
                let resolved = resolve_path_clean(base, &expanded);
                if resolved.to_ascii_lowercase().ends_with(".sct")
                    || resolved.to_ascii_lowercase().ends_with(".sct.src")
                {
                    tgt.scatter_file = Some(resolved);
                } else {
                    tgt.linker_script = Some(resolved);
                }
            }
        }
    }
    if let Some(components) = build.get("components").and_then(Value::as_sequence) {
        let prov = cbuild_path.to_string_lossy().into_owned();
        for comp in components {
            let comp_id = comp.get("component").and_then(Value::as_str).unwrap_or("");
            let class_name = comp_id
                .split("::")
                .nth(1)
                .and_then(|s| s.split(':').next())
                .map(|s| format!("::{s}"))
                .unwrap_or_else(|| "::CMSIS".to_string());
            for d in extract_defines(comp) {
                push_unique_str(&mut tgt.defines, d);
            }
            for inc in value_as_str_list(comp.get("add-path")) {
                let expanded = expand_pack_root_var(&inc, pack_root);
                push_unique_str(&mut tgt.include_paths, resolve_path_clean(base, &expanded));
            }
            if let Some(files) = comp.get("files").and_then(Value::as_sequence) {
                for f in files {
                    let attr = f.get("attr").and_then(Value::as_str).unwrap_or("");
                    if attr.eq_ignore_ascii_case("template") {
                        continue;
                    }
                    let cat = f.get("category").and_then(Value::as_str).unwrap_or("");
                    if matches!(cat.to_ascii_lowercase().as_str(), "doc" | "include" | "other") {
                        continue;
                    }
                    let Some(raw_file) = f.get("file").and_then(Value::as_str) else {
                        continue;
                    };
                    let expanded = expand_pack_root_var(raw_file, pack_root);
                    let resolved = resolve_path_clean(base, &expanded);
                    let lower = resolved.to_ascii_lowercase();
                    if lower.ends_with(".sct") || lower.ends_with(".sct.src") {
                        if tgt.scatter_file.is_none() {
                            tgt.scatter_file = Some(resolved.clone());
                        }
                    } else if lower.ends_with(".ld") {
                        if tgt.linker_script.is_none() {
                            tgt.linker_script = Some(resolved.clone());
                        }
                    }
                    if tgt
                        .files
                        .iter()
                        .any(|e| e.resolved_path.eq_ignore_ascii_case(&resolved))
                    {
                        continue;
                    }
                    let ext = Path::new(&resolved)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    let file_type = match ext.as_str() {
                        "c" => "c".to_string(),
                        "cpp" | "cc" | "cxx" => "cpp".to_string(),
                        "s" | "asm" => "asm".to_string(),
                        "h" | "hpp" | "hh" | "inc" => "header".to_string(),
                        _ => ext,
                    };
                    push_unique_str(&mut tgt.groups, class_name.clone());
                    tgt.files.push(SourceFileEntry {
                        group: class_name.clone(),
                        path: raw_file.to_string(),
                        resolved_path: resolved,
                        file_type,
                        excluded: false,
                        defines: Vec::new(),
                        include_paths: Vec::new(),
                        misc_controls: Vec::new(),
                        provenance: prov.clone(),
                    });
                }
            }
        }
    }
    if let Some(gen_imports) = build.get("generator-import").and_then(Value::as_sequence) {
        for gi in gen_imports {
            if let Some(rel) = gi.get("file").and_then(Value::as_str) {
                let p = PathBuf::from(resolve_path_clean(base, rel));
                push_unique_str(&mut tgt.cgen_files, p.to_string_lossy().into_owned());
                push_unique_str(&mut tgt.generators, "CubeMX".to_string());
            }
        }
    }
    if let Some(outputs) = build.get("output").and_then(Value::as_sequence) {
        let out_base = tgt
            .output_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| base.to_path_buf());
        for o in outputs {
            let typ = o.get("type").and_then(Value::as_str).unwrap_or("");
            if typ.eq_ignore_ascii_case("elf") || typ.eq_ignore_ascii_case("axf") {
                if let Some(file) = o.get("file").and_then(Value::as_str) {
                    let resolved = resolve_path_clean(&out_base, file);
                    if tgt.output_name.is_none() {
                        tgt.output_name = Path::new(&resolved)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(str::to_string);
                    }
                    push_unique_str(&mut tgt.artifact_candidates, resolved);
                }
            }
        }
    }
    extract_groups_into_target(build, base, "", None, "", &cbuild_path.to_string_lossy(), tgt);
}

pub fn inspect_csolution(path: &Path, context_filter: Option<&str>) -> McuResult<ProjectModel> {
    let clean_path = strip_verbatim(path);
    let sol_dir = clean_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let sol_val = parse_yaml_file(&clean_path)?;
    let sol = sol_val.get("solution").unwrap_or(&sol_val);

    let sol_stem = clean_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| {
            let lower = s.to_ascii_lowercase();
            if lower.ends_with(".csolution.yml") {
                &s[..s.len() - ".csolution.yml".len()]
            } else if lower.ends_with(".csolution.yaml") {
                &s[..s.len() - ".csolution.yaml".len()]
            } else {
                s
            }
        })
        .unwrap_or("solution");

    let sol_compiler = sol.get("compiler").and_then(Value::as_str).map(str::to_string);
    let sol_packs = extract_packs(sol);
    let sol_defines = extract_defines(sol);
    let sol_includes = value_as_str_list(sol.get("add-path"));

    let target_types = sol
        .get("target-types")
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    let build_types = sol
        .get("build-types")
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    let projects = sol
        .get("projects")
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();

    let cbuild_map = find_cbuild_files(&sol_dir, sol_stem);
    let pack_roots = discover_pack_roots(&sol_dir);
    let primary_pack_root = pack_roots.first().cloned();
    let installed_packs = list_installed_packs(&pack_roots);
    let mut targets = Vec::new();
    let mut missing_packs_acc: Vec<PackRef> = Vec::new();
    let mut uses_cubemx_gen = false;

    for proj_node in &projects {
        let Some(proj_rel) = proj_node.get("project").and_then(Value::as_str) else {
            continue;
        };
        let proj_path = PathBuf::from(resolve_path_clean(&sol_dir, proj_rel));
        let proj_dir = proj_path.parent().unwrap_or(&sol_dir).to_path_buf();
        let proj_stem = proj_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| {
                let lower = s.to_ascii_lowercase();
                if lower.ends_with(".cproject.yml") {
                    &s[..s.len() - ".cproject.yml".len()]
                } else if lower.ends_with(".cproject.yaml") {
                    &s[..s.len() - ".cproject.yaml".len()]
                } else {
                    s
                }
            })
            .unwrap_or("project")
            .to_string();

        let proj_val = parse_yaml_file(&proj_path).ok();
        let proj_root = proj_val
            .as_ref()
            .and_then(|v| v.get("project").or(Some(v)));

        let bt_entries: Vec<Option<Value>> = if build_types.is_empty() {
            vec![None]
        } else {
            build_types.iter().cloned().map(Some).collect()
        };

        for tt in &target_types {
            let tt_name = tt
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if tt_name.is_empty() {
                continue;
            }
            for bt_opt in &bt_entries {
                let bt_name = bt_opt
                    .as_ref()
                    .and_then(|b| b.get("type"))
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                if !node_matches_context(proj_node, &proj_stem, bt_name.as_deref(), &tt_name) {
                    continue;
                }

                let context_name = match &bt_name {
                    Some(bt) => format!("{proj_stem}.{bt}+{tt_name}"),
                    None => format!("{proj_stem}+{tt_name}"),
                };

                if let Some(filter) = context_filter {
                    let ft = filter.trim();
                    if !ft.is_empty() && !ft.eq_ignore_ascii_case(&context_name) {
                        continue;
                    }
                }

                let mut vars: BTreeMap<String, String> = BTreeMap::new();
                if let Some(var_seq) = tt.get("variables").and_then(Value::as_sequence) {
                    for vm in var_seq {
                        if let Some(m) = vm.as_mapping() {
                            for (k, v) in m {
                                if let (Some(ks), Some(vs)) = (k.as_str(), v.as_str()) {
                                    vars.insert(ks.to_string(), vs.to_string());
                                }
                            }
                        }
                    }
                }

                let (dev_vendor, dev_clean) = tt
                    .get("device")
                    .and_then(Value::as_str)
                    .map(normalize_device_spec)
                    .map(|(v, d)| (v, Some(d)))
                    .unwrap_or((None, None));
                let mut tgt = TargetConfig {
                    name: context_name.clone(),
                    device: dev_clean,
                    vendor: dev_vendor,
                    cpu: None,
                    compiler: bt_opt
                        .as_ref()
                        .and_then(|b| b.get("compiler"))
                        .and_then(Value::as_str)
                        .or_else(|| tt.get("compiler").and_then(Value::as_str))
                        .map(str::to_string)
                        .or_else(|| sol_compiler.clone()),
                    board: tt.get("board").and_then(Value::as_str).map(str::to_string),
                    output_dir: None,
                    output_name: None,
                    scatter_file: None,
                    startup_file: None,
                    linker_script: None,
                    defines: Vec::new(),
                    include_paths: Vec::new(),
                    misc_controls: Vec::new(),
                    groups: Vec::new(),
                    excluded_groups: Vec::new(),
                    files: Vec::new(),
                    scripts: Vec::new(),
                    packs: Vec::new(),
                    artifact_candidates: Vec::new(),
                    generators: Vec::new(),
                    cgen_files: Vec::new(),
                    unknown_fields: Vec::new(),
                };

                for d in &sol_defines {
                    push_unique_str(&mut tgt.defines, d.clone());
                }
                for d in extract_defines(tt) {
                    push_unique_str(&mut tgt.defines, d);
                }
                if let Some(bt) = bt_opt {
                    for d in extract_defines(bt) {
                        push_unique_str(&mut tgt.defines, d);
                    }
                }
                for inc in &sol_includes {
                    push_unique_str(&mut tgt.include_paths, resolve_path_clean(&sol_dir, inc));
                }
                for inc in value_as_str_list(tt.get("add-path")) {
                    push_unique_str(&mut tgt.include_paths, resolve_path_clean(&sol_dir, &inc));
                }
                for p in &sol_packs {
                    push_unique_pack(&mut tgt.packs, p.clone());
                }
                for p in extract_packs(tt) {
                    push_unique_pack(&mut tgt.packs, p);
                }

                if let Some(pr) = proj_root {
                    for d in extract_defines(pr) {
                        push_unique_str(&mut tgt.defines, d);
                    }
                    for inc in value_as_str_list(pr.get("add-path")) {
                        push_unique_str(&mut tgt.include_paths, resolve_path_clean(&proj_dir, &inc));
                    }
                    for p in extract_packs(pr) {
                        push_unique_pack(&mut tgt.packs, p);
                    }
                    detect_generators_in_node(pr, &mut tgt);
                    if let Some(linker) = pr.get("linker").and_then(Value::as_sequence) {
                        for l in linker {
                            if !node_matches_context(l, &proj_stem, bt_name.as_deref(), &tt_name) {
                                continue;
                            }
                            if let Some(script) = l.get("script").and_then(Value::as_str) {
                                let resolved = resolve_path_clean(&proj_dir, &expand_vars(script, &vars));
                                if resolved.to_ascii_lowercase().ends_with(".sct") {
                                    tgt.scatter_file = Some(resolved);
                                } else {
                                    tgt.linker_script = Some(resolved);
                                }
                            }
                        }
                    }
                    extract_groups_into_target(
                        pr,
                        &proj_dir,
                        &proj_stem,
                        bt_name.as_deref(),
                        &tt_name,
                        &proj_path.to_string_lossy(),
                        &mut tgt,
                    );

                    // Merge matching .clayer.yml layers
                    if let Some(layers) = pr.get("layers").and_then(Value::as_sequence) {
                        for lyr in layers {
                            if !node_matches_context(lyr, &proj_stem, bt_name.as_deref(), &tt_name) {
                                continue;
                            }
                            let Some(raw_layer) = lyr.get("layer").and_then(Value::as_str) else {
                                continue;
                            };
                            let expanded = expand_vars(raw_layer, &vars);
                            let lyr_path = PathBuf::from(resolve_path_clean(&proj_dir, &expanded));
                            let lyr_base = lyr_path.parent().unwrap_or(&proj_dir);
                            if let Ok(lyr_val) = parse_yaml_file(&lyr_path) {
                                let lnode = lyr_val.get("layer").unwrap_or(&lyr_val);
                                for d in extract_defines(lnode) {
                                    push_unique_str(&mut tgt.defines, d);
                                }
                                for inc in value_as_str_list(lnode.get("add-path")) {
                                    push_unique_str(&mut tgt.include_paths, resolve_path_clean(lyr_base, &inc));
                                }
                                for p in extract_packs(lnode) {
                                    push_unique_pack(&mut tgt.packs, p);
                                }
                                detect_generators_in_node(lnode, &mut tgt);
                                extract_groups_into_target(
                                    lnode,
                                    lyr_base,
                                    &proj_stem,
                                    bt_name.as_deref(),
                                    &tt_name,
                                    &lyr_path.to_string_lossy(),
                                    &mut tgt,
                                );
                            }
                        }
                    }
                }

                // Merge CubeMX .cgen.yml if present
                for cgen_path in find_cgen_files(&sol_dir, &proj_dir, &proj_stem, &tt_name) {
                    apply_cgen_file(&cgen_path, &proj_stem, bt_name.as_deref(), &tt_name, &mut tgt);
                }

                // Overlay authoritative .cbuild.yml output metadata if present
                if let Some(cbuild_path) = cbuild_map.get(&context_name) {
                    apply_cbuild_overlay(cbuild_path, primary_pack_root.as_deref(), &mut tgt);
                }

                if tgt.startup_file.is_none() {
                    tgt.startup_file = tgt
                        .files
                        .iter()
                        .find(|f| {
                            let lower = f.path.to_ascii_lowercase();
                            lower.contains("startup_") || (lower.contains("startup") && (lower.ends_with(".s") || lower.ends_with(".c")))
                        })
                        .map(|f| f.resolved_path.clone());
                }

                for pref in &mut tgt.packs {
                    let ok = is_pack_installed(pref, &installed_packs);
                    pref.installed = Some(ok);
                    if !ok {
                        push_unique_pack(&mut missing_packs_acc, pref.clone());
                    }
                }

                if tgt
                    .generators
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case("cubemx"))
                {
                    uses_cubemx_gen = true;
                }

                targets.push(tgt);
            }
        }
    }

    let tools = inspect_cmsis_tools();
    let mut missing_tools = Vec::new();
    if tools.csolution.is_none() {
        missing_tools.push("csolution".into());
    }
    if tools.cbuild.is_none() {
        missing_tools.push("cbuild".into());
    }
    if uses_cubemx_gen {
        if tools.cbridge.is_none() {
            missing_tools.push("cbridge".into());
        }
        if find_cubemx_executable(None).is_none() {
            missing_tools.push("STM32CubeMX".into());
        }
    }

    let mut notes = vec!["CMSIS Solution project parsed via .csolution.yml / .cproject.yml / .clayer.yml.".into()];
    if !missing_tools.is_empty() {
        notes.push(format!("Missing toolchain component(s): {}", missing_tools.join(", ")));
    }
    for mp in &missing_packs_acc {
        let ver = if mp.version.is_empty() {
            String::new()
        } else {
            format!("@{}", mp.version)
        };
        notes.push(format!("Missing CMSIS pack: {}::{}{}", mp.vendor, mp.name, ver));
    }

    let ioc_candidates = discover_ioc_files(&clean_path);

    Ok(ProjectModel {
        kind: ProjectKind::CmsisSolution,
        project_path: clean_path.to_string_lossy().into_owned(),
        base_dir: sol_dir.to_string_lossy().into_owned(),
        targets,
        ioc_candidates,
        missing_tools,
        missing_packs: missing_packs_acc,
        compatibility_notes: notes,
        unknown_fields: Vec::new(),
    })
}

pub fn prepare_csolution_build(
    csolution_path: &Path,
    context: Option<&str>,
    tool_override: Option<&Path>,
) -> McuResult<(TargetConfig, BuildTrustDisclosure)> {
    let model = inspect_csolution(csolution_path, context)?;
    let tgt = model.targets.first().cloned().ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            format!("No matching build context found in {}", csolution_path.display()),
            false,
            "Select a valid CMSIS Solution context (<Project>.<BuildType>+<TargetType>).",
        )
    })?;
    let cbuild = find_cmsis_tool("cbuild", tool_override).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            "cbuild executable not found (CMSIS-Toolbox is not installed or not in PATH).",
            false,
            "Install Arm CMSIS-Toolbox or pass --tool <path-to-cbuild.exe>.",
        )
    })?;
    let working_dir = csolution_path
        .parent()
        .map(strip_verbatim)
        .unwrap_or_else(|| PathBuf::from("."));
    let disclosure = BuildTrustDisclosure {
        tool_path: cbuild.to_string_lossy().into_owned(),
        working_dir: working_dir.to_string_lossy().into_owned(),
        target_or_preset: tgt.name.clone(),
        scripts: tgt.scripts.clone(),
        requires_trust_confirmation: true,
    };
    Ok((tgt, disclosure))
}

fn collect_elf_under(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_elf_under(&p, out);
        } else {
            let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".elf") || lower.ends_with(".axf") {
                let clean = strip_verbatim(&p.canonicalize().unwrap_or(p))
                    .to_string_lossy()
                    .into_owned();
                push_unique_str(out, clean);
            }
        }
    }
}

pub fn build_csolution(
    workspace_root: &Path,
    csolution_path: &Path,
    context: Option<&str>,
    tool_override: Option<&Path>,
    mode: BuildMode,
    trusted: bool,
) -> McuResult<BuildRecord> {
    let (tgt, disclosure) = prepare_csolution_build(csolution_path, context, tool_override)?;
    if !trusted {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::Build,
            "Build execution requires explicit trust confirmation (--trust).",
            false,
            "Review tool path, working directory, and context before passing --trust.",
        )
        .with_details(serde_json::to_value(&disclosure).unwrap_or_default()));
    }

    let mut args = vec![
        strip_verbatim(csolution_path).to_string_lossy().into_owned(),
        "--context".to_string(),
        tgt.name.clone(),
    ];
    match mode {
        BuildMode::Build => args.push("--update-rte".to_string()),
        BuildMode::Rebuild => {
            args.push("--rebuild".to_string());
            args.push("--update-rte".to_string());
        }
        BuildMode::Clean => args.push("--clean".to_string()),
    }

    let started = now_unix_ms();
    let t0 = std::time::Instant::now();
    let mut cmd = Command::new(&disclosure.tool_path);
    mcu_engine::hide_console_window(&mut cmd);
    configure_cmsis_command_env(&mut cmd, Path::new(&disclosure.working_dir));
    let output = cmd
        .args(&args)
        .current_dir(&disclosure.working_dir)
        .output()
        .map_err(|e| McuError::io(FailureStage::Build, e))?;
    let duration_ms = t0.elapsed().as_millis() as u64;

    let mut raw_log = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        raw_log.push('\n');
        raw_log.push_str(&stderr);
    }

    let candidates = if mode != BuildMode::Clean && output.status.code() == Some(0) {
        let mut found = Vec::new();
        if let Ok(after) = inspect_csolution(csolution_path, Some(&tgt.name)) {
            if let Some(t) = after.targets.first() {
                found = t.artifact_candidates.clone();
            }
        }
        if found.is_empty() {
            let out_dir = Path::new(&disclosure.working_dir).join("out");
            if out_dir.is_dir() {
                collect_elf_under(&out_dir, &mut found);
            }
        }
        found
    } else {
        Vec::new()
    };

    let store = BuildStore::open(workspace_root);
    let build_id = format!("b-{started}");
    let mut rec = record_external_build(
        &store,
        build_id,
        strip_verbatim(csolution_path).to_string_lossy().into_owned(),
        tgt.name.clone(),
        Some(tgt.name),
        disclosure.tool_path,
        disclosure.working_dir,
        output.status.code(),
        false,
        raw_log,
        candidates,
    )?;
    rec.duration_ms = duration_ms;
    store.record(&rec)?;
    Ok(rec)
}

pub fn run_csolution_generator(
    csolution_path: &Path,
    context: Option<&str>,
    generator_id: &str,
    tool_override: Option<&Path>,
) -> McuResult<CsolutionGeneratorResult> {
    let csolution = find_cmsis_tool("csolution", tool_override).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            "csolution executable not found (CMSIS-Toolbox is not installed or not in PATH).",
            false,
            "Install Arm CMSIS-Toolbox before running CubeMX generator.",
        )
    })?;
    let clean_sol = strip_verbatim(csolution_path);
    let working_dir = clean_sol.parent().unwrap_or_else(|| Path::new("."));
    let mut args = vec![
        "run".to_string(),
        clean_sol.to_string_lossy().into_owned(),
        "-g".to_string(),
        generator_id.to_string(),
    ];
    if let Some(ctx) = context.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("-c".to_string());
        args.push(ctx.to_string());
    }
    let command_str = format!("{} {}", csolution.display(), args.join(" "));
    let mut cmd = Command::new(&csolution);
    mcu_engine::hide_console_window(&mut cmd);
    configure_cmsis_command_env(&mut cmd, working_dir);
    let output = cmd
        .args(&args)
        .current_dir(working_dir)
        .output()
        .map_err(|e| McuError::io(FailureStage::Build, e))?;
    let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.is_empty() {
        log.push('\n');
        log.push_str(&stderr);
    }
    let cgen_files = inspect_csolution(&clean_sol, context)
        .ok()
        .and_then(|m| m.targets.first().map(|t| t.cgen_files.clone()))
        .unwrap_or_default();
    let exit_code = output.status.code();
    Ok(CsolutionGeneratorResult {
        succeeded: exit_code == Some(0),
        exit_code,
        command: command_str,
        log,
        cgen_files,
    })
}
