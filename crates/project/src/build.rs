use crate::diagnostics::{interpret_uv4_exit_code, parse_diagnostics};
use mcu_engine::{
    now_unix_ms, Artifact, BuildRecord, BuildScriptRef, ErrorCode, FailureStage, McuError,
    McuResult,
};
use mcu_symbols::SymbolIndex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildTrustDisclosure {
    pub tool_path: String,
    pub working_dir: String,
    pub target_or_preset: String,
    pub scripts: Vec<BuildScriptRef>,
    pub requires_trust_confirmation: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct BuildIndex {
    latest_by_key: BTreeMap<String, String>,
}

pub struct BuildStore {
    root: PathBuf,
}

impl BuildStore {
    pub fn open(workspace_root: &Path) -> Self {
        Self {
            root: workspace_root.join(".mcu-studio").join("builds"),
        }
    }

    fn key(project_path: &str, profile: &str) -> String {
        format!("{project_path}::{profile}")
    }

    pub fn record(&self, rec: &BuildRecord) -> McuResult<()> {
        std::fs::create_dir_all(&self.root).map_err(|e| McuError::io(FailureStage::Build, e))?;
        let path = self.root.join(format!("{}.json", rec.build_id));
        std::fs::write(&path, serde_json::to_string_pretty(rec).unwrap_or_default())
            .map_err(|e| McuError::io(FailureStage::Build, e))?;

        let idx_path = self.root.join("index.json");
        let mut idx: BuildIndex = if idx_path.exists() {
            serde_json::from_str(&std::fs::read_to_string(&idx_path).unwrap_or_default()).unwrap_or_default()
        } else {
            BuildIndex::default()
        };
        idx.latest_by_key
            .insert(Self::key(&rec.project_path, &rec.profile), rec.build_id.clone());
        std::fs::write(&idx_path, serde_json::to_string_pretty(&idx).unwrap_or_default())
            .map_err(|e| McuError::io(FailureStage::Build, e))?;
        Ok(())
    }

    pub fn get(&self, build_id: &str) -> McuResult<BuildRecord> {
        if build_id.is_empty()
            || build_id.contains("..")
            || !build_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Build,
                format!("Invalid build_id '{build_id}'"),
                false,
                "Provide a valid build ID without path separators.",
            ));
        }
        let path = self.root.join(format!("{build_id}.json"));
        let raw = std::fs::read_to_string(&path).map_err(|_| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::Build,
                format!("Build record '{build_id}' not found"),
                false,
                "Run a build first or specify an existing ELF path.",
            )
        })?;
        serde_json::from_str(&raw).map_err(|e| McuError::io(FailureStage::Build, e))
    }

    pub fn latest(&self, project_path: &str, profile: &str) -> McuResult<BuildRecord> {
        let idx_path = self.root.join("index.json");
        let raw = std::fs::read_to_string(&idx_path).map_err(|_| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::Build,
                "No build history found in workspace",
                false,
                "Run `mcu build` first.",
            )
        })?;
        let idx: BuildIndex = serde_json::from_str(&raw).map_err(|e| McuError::io(FailureStage::Build, e))?;
        let id = idx
            .latest_by_key
            .get(&Self::key(project_path, profile))
            .ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::Build,
                    format!("No builds found for project '{project_path}' profile '{profile}'"),
                    false,
                    "Run `mcu build` for this project and profile.",
                )
            })?;
        self.get(id)
    }

    /// Resolves `"latest"` or a build ID to a unique verified Artifact.
    /// NEVER falls back to an older artifact if the latest build failed or produced multiple ELFs.
    pub fn resolve_artifact_ref(
        &self,
        project_path: &str,
        profile: &str,
        ref_str: &str,
    ) -> McuResult<Artifact> {
        let rec = if ref_str == "latest" {
            self.latest(project_path, profile)?
        } else {
            self.get(ref_str)?
        };

        if !rec.succeeded {
            return Err(McuError::new(
                ErrorCode::BuildFailed,
                FailureStage::Build,
                format!(
                    "Build '{}' failed ({}); refusing to use any older artifact",
                    rec.build_id, rec.exit_summary
                ),
                false,
                "Inspect diagnostics, fix build errors, and rebuild.",
            )
            .with_details(serde_json::json!({ "diagnostics": rec.diagnostics })));
        }

        if rec.candidate_artifacts.len() > 1 {
            return Err(McuError::new(
                ErrorCode::AmbiguousArtifact,
                FailureStage::Build,
                format!(
                    "Build '{}' produced multiple candidate artifacts: {:?}",
                    rec.build_id, rec.candidate_artifacts
                ),
                false,
                "Specify an explicit ELF/AXF path instead of 'latest'.",
            ));
        }

        rec.artifact.ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::Build,
                format!("Build '{}' succeeded but produced no unique ELF/AXF artifact", rec.build_id),
                false,
                "Check linker output path and rerun build.",
            )
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn record_external_build(
    store: &BuildStore,
    build_id: String,
    project_path: String,
    profile: String,
    target: Option<String>,
    tool_path: String,
    working_dir: String,
    exit_code: Option<i32>,
    is_uv4: bool,
    raw_log: String,
    candidate_artifacts: Vec<String>,
) -> McuResult<BuildRecord> {
    let (succeeded, summary) = match exit_code {
        Some(c) if is_uv4 => {
            let (ok, desc) = interpret_uv4_exit_code(c);
            (ok, desc.to_string())
        }
        Some(0) => (true, "Exit code 0".into()),
        Some(c) => (false, format!("Exit code {c}")),
        None => (false, "Process terminated without exit code".into()),
    };

    let diagnostics = parse_diagnostics(&raw_log);
    let stored_candidates = if succeeded {
        candidate_artifacts
    } else {
        Vec::new()
    };
    let artifact = if succeeded && stored_candidates.len() == 1 {
        let elf_path = Path::new(&stored_candidates[0]);
        if elf_path.exists() {
            SymbolIndex::from_file(elf_path, &build_id, false).ok().map(|mut idx| {
                idx.artifact.profile = profile.clone();
                idx.artifact
            })
        } else {
            None
        }
    } else {
        None
    };

    let rec = BuildRecord {
        build_id,
        project_path,
        profile,
        target,
        tool_path,
        working_dir,
        started_at_ms: now_unix_ms(),
        duration_ms: 0,
        exit_code,
        succeeded,
        exit_summary: summary,
        raw_log,
        diagnostics,
        candidate_artifacts: stored_candidates,
        artifact,
    };
    store.record(&rec)?;
    Ok(rec)
}

#[allow(clippy::too_many_arguments)]
pub fn run_command_build(
    store: &BuildStore,
    disclosure: &BuildTrustDisclosure,
    args: &[String],
    project_path: &str,
    profile: &str,
    target: Option<&str>,
    is_uv4: bool,
    trusted: bool,
    candidate_artifacts: Vec<String>,
) -> McuResult<BuildRecord> {
    if !trusted {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::Build,
            "Build execution requires explicit trust confirmation (--trust).",
            false,
            "Review tool path, working directory, and scripts before passing --trust.",
        )
        .with_details(serde_json::to_value(disclosure).unwrap_or_default()));
    }

    let started = now_unix_ms();
    let t0 = std::time::Instant::now();
    let mut cmd = Command::new(&disclosure.tool_path);
    mcu_engine::hide_console_window(&mut cmd);
    let output = cmd
        .args(args)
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

    let build_id = format!("b-{}", started);
    let mut rec = record_external_build(
        store,
        build_id,
        project_path.to_string(),
        profile.to_string(),
        target.map(|s| s.to_string()),
        disclosure.tool_path.clone(),
        disclosure.working_dir.clone(),
        output.status.code(),
        is_uv4,
        raw_log,
        candidate_artifacts,
    )?;
    rec.duration_ms = duration_ms;
    store.record(&rec)?;
    Ok(rec)
}

/// Discovers Keil µVision `UV4.exe` from an explicit override, `PATH`, or common install directories.
pub fn find_uv4_executable(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("UV4.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    for fixed in [
        r"D:\Program File\Keil v5\UV4\UV4.exe",
        r"C:\Keil_v5\UV4\UV4.exe",
        r"D:\Keil_v5\UV4\UV4.exe",
        r"E:\Keil_v5\UV4\UV4.exe",
        r"C:\Program Files\Keil_v5\UV4\UV4.exe",
    ] {
        let p = PathBuf::from(fixed);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Prepares target metadata, `UV4.exe` discovery, and trust disclosure for a Keil build.
pub fn prepare_uvprojx_build(
    uvprojx_path: &Path,
    target: Option<&str>,
    tool_override: Option<&Path>,
) -> McuResult<(mcu_engine::TargetConfig, BuildTrustDisclosure)> {
    let model = crate::uvprojx::inspect_uvprojx(uvprojx_path, target)?;
    let tgt = model.targets.first().cloned().ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            format!("No target found in {}", uvprojx_path.display()),
            false,
            "Verify target name in the .uvprojx file.",
        )
    })?;

    let uv4_path = find_uv4_executable(tool_override).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            "Keil UV4.exe not found in PATH or standard installation folders.",
            false,
            "Pass --tool <path-to-UV4.exe> or add UV4 to PATH.",
        )
    })?;

    let disclosure = BuildTrustDisclosure {
        tool_path: uv4_path.to_string_lossy().into_owned(),
        working_dir: model.base_dir.clone(),
        target_or_preset: tgt.name.clone(),
        scripts: tgt.scripts.clone(),
        requires_trust_confirmation: true,
    };
    Ok((tgt, disclosure))
}

/// Finalizes and stores a Keil `UV4.exe` build record after the process exits.
#[allow(clippy::too_many_arguments)]
pub fn finalize_uvprojx_build(
    workspace_root: &Path,
    uvprojx_path: &Path,
    tgt: &mcu_engine::TargetConfig,
    disclosure: &BuildTrustDisclosure,
    started_at_ms: u64,
    duration_ms: u64,
    exit_code: Option<i32>,
    log_file: &Path,
    stdout: &[u8],
    stderr: &[u8],
) -> McuResult<BuildRecord> {
    let mut raw_log = std::fs::read(log_file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if raw_log.is_empty() {
        raw_log = String::from_utf8_lossy(stdout).into_owned();
    }
    let stderr_str = String::from_utf8_lossy(stderr);
    if !stderr_str.is_empty() {
        raw_log.push('\n');
        raw_log.push_str(&stderr_str);
    }

    let mut candidates = Vec::new();
    if let (Some(dir), Some(name)) = (&tgt.output_dir, &tgt.output_name) {
        let axf = Path::new(dir).join(format!("{name}.axf"));
        let elf = Path::new(dir).join(format!("{name}.elf"));
        if axf.exists() {
            candidates.push(axf.to_string_lossy().into_owned());
        }
        if elf.exists() {
            candidates.push(elf.to_string_lossy().into_owned());
        }
    }

    let store = BuildStore::open(workspace_root);
    let build_id = format!("b-{started_at_ms}");
    let mut rec = record_external_build(
        &store,
        build_id,
        uvprojx_path.to_string_lossy().into_owned(),
        tgt.name.clone(),
        Some(tgt.name.clone()),
        disclosure.tool_path.clone(),
        disclosure.working_dir.clone(),
        exit_code,
        true,
        raw_log,
        candidates,
    )?;
    rec.duration_ms = duration_ms;
    store.record(&rec)?;
    Ok(rec)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildMode {
    #[default]
    Build,
    Rebuild,
    Clean,
}

impl BuildMode {
    pub fn parse(s: Option<&str>) -> Self {
        match s.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            Some("rebuild") | Some("r") => Self::Rebuild,
            Some("clean") | Some("c") => Self::Clean,
            _ => Self::Build,
        }
    }

    pub fn uv4_flag(self) -> &'static str {
        match self {
            Self::Build => "-b",
            Self::Rebuild => "-r",
            Self::Clean => "-c",
        }
    }
}

/// Discovers `cmake` from an explicit override, `PATH`, or `%LOCALAPPDATA%\Arm\Tools\cmake\bin`.
pub fn find_cmake_executable(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["cmake.exe", "cmake"] {
                let candidate = dir.join(name);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let cand = PathBuf::from(local)
            .join("Arm")
            .join("Tools")
            .join("cmake")
            .join("bin")
            .join(if cfg!(windows) { "cmake.exe" } else { "cmake" });
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Discovers `ninja` from an explicit override, `PATH`, or `%LOCALAPPDATA%\Arm\Tools\ninja`.
pub fn find_ninja_executable(override_path: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_path {
        if p.exists() {
            return Some(p.to_path_buf());
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in ["ninja.exe", "ninja"] {
                let candidate = dir.join(name);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let cand = PathBuf::from(local)
            .join("Arm")
            .join("Tools")
            .join("ninja")
            .join(if cfg!(windows) { "ninja.exe" } else { "ninja" });
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Computes a deterministic SHA-256 fingerprint over build hook scripts.
pub fn disclosure_scripts_sha256(scripts: &[mcu_engine::BuildScriptRef]) -> String {
    let mut joined = String::new();
    for s in scripts {
        joined.push_str(&s.phase);
        joined.push('\x00');
        joined.push_str(&s.command);
        joined.push('\x00');
        joined.push_str(if s.run_flag { "1" } else { "0" });
        joined.push('\x00');
        joined.push_str(&s.source_location);
        joined.push('\n');
    }
    mcu_symbols::elf::sha256_hex(joined.as_bytes())
}

/// Resolves CMake target, build trust disclosure, and expanded `binaryDir`
/// (honoring `CMakePresets.json` `binaryDir` instead of hardcoding `build/<preset>`).
pub fn prepare_cmake_build(
    project_dir: &Path,
    preset: &str,
    tool_override: Option<&Path>,
) -> McuResult<(mcu_engine::TargetConfig, BuildTrustDisclosure, PathBuf)> {
    let model = crate::cmake::inspect_cmake(project_dir, Some(preset))
        .or_else(|_| crate::cmake::inspect_cmake(project_dir, None))?;
    let tgt = model.targets.first().cloned().ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            format!("No CMake target found in {}", project_dir.display()),
            false,
            "Verify CMakePresets.json and CMake File API reply files.",
        )
    })?;
    let cmake_path = find_cmake_executable(tool_override).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::Build,
            "cmake executable not found in PATH.",
            false,
            "Install CMake (and Ninja/arm-none-eabi-gcc) or pass --tool <path-to-cmake.exe>.",
        )
    })?;
    let working_dir = project_dir
        .canonicalize()
        .unwrap_or_else(|_| project_dir.to_path_buf());
    let build_dir = match tgt.output_dir.as_deref().map(str::trim) {
        Some(dir) if !dir.is_empty() => {
            let p = PathBuf::from(dir);
            if p.is_absolute() {
                p
            } else {
                working_dir.join(p)
            }
        }
        _ => working_dir.join("build").join(preset),
    };
    let disclosure = BuildTrustDisclosure {
        tool_path: cmake_path.to_string_lossy().into_owned(),
        working_dir: working_dir.to_string_lossy().into_owned(),
        target_or_preset: preset.to_string(),
        scripts: tgt.scripts.clone(),
        requires_trust_confirmation: true,
    };
    Ok((tgt, disclosure, build_dir))
}

/// Builds a CMake project preset using `cmake --build`.
/// Returns `Unauthorized` with `BuildTrustDisclosure` when `!trusted`,
/// and `NotFound` when `cmake` is not installed.
pub fn build_cmake(
    workspace_root: &Path,
    project_dir: &Path,
    preset: &str,
    tool_override: Option<&Path>,
    mode: BuildMode,
    trusted: bool,
) -> McuResult<BuildRecord> {
    let (tgt, disclosure, build_dir) = prepare_cmake_build(project_dir, preset, tool_override)?;
    if !trusted {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::Build,
            "Build execution requires explicit trust confirmation (--trust).",
            false,
            "Review tool path, working directory, and scripts before passing --trust.",
        )
        .with_details(serde_json::to_value(&disclosure).unwrap_or_default()));
    }

    let mut args = vec!["--build".to_string(), build_dir.to_string_lossy().into_owned()];
    match mode {
        BuildMode::Build => {}
        BuildMode::Rebuild => args.push("--clean-first".to_string()),
        BuildMode::Clean => {
            args.push("--target".to_string());
            args.push("clean".to_string());
        }
    }

    let started = now_unix_ms();
    let t0 = std::time::Instant::now();
    let mut cmd = Command::new(&disclosure.tool_path);
    mcu_engine::hide_console_window(&mut cmd);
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
        crate::cmake::discover_cmake_build_artifacts(project_dir, preset, &build_dir)
    } else {
        Vec::new()
    };

    let store = BuildStore::open(workspace_root);
    let build_id = format!("b-{started}");
    let mut rec = record_external_build(
        &store,
        build_id,
        project_dir.to_string_lossy().into_owned(),
        preset.to_string(),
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

/// Builds a Keil `.uvprojx` target using `UV4.exe -b|-r|-c <project> -t <target> -j0 -o <log>`.
/// Refuses execution when `trusted == false`, returning a `BuildTrustDisclosure` in `details`.
pub fn build_uvprojx(
    workspace_root: &Path,
    uvprojx_path: &Path,
    target: Option<&str>,
    tool_override: Option<&Path>,
    trusted: bool,
) -> McuResult<BuildRecord> {
    build_uvprojx_with_mode(workspace_root, uvprojx_path, target, tool_override, BuildMode::Build, trusted)
}

pub fn build_uvprojx_with_mode(
    workspace_root: &Path,
    uvprojx_path: &Path,
    target: Option<&str>,
    tool_override: Option<&Path>,
    mode: BuildMode,
    trusted: bool,
) -> McuResult<BuildRecord> {
    let (tgt, disclosure) = prepare_uvprojx_build(uvprojx_path, target, tool_override)?;

    if !trusted {
        return Err(McuError::new(
            ErrorCode::Unauthorized,
            FailureStage::Build,
            "Build execution requires explicit trust confirmation.",
            false,
            "Review tool path, working directory, target, and scripts before confirming build.",
        )
        .with_details(serde_json::to_value(&disclosure).unwrap_or_default()));
    }

    let build_dir = workspace_root.join(".mcu-studio").join("logs");
    std::fs::create_dir_all(&build_dir).map_err(|e| McuError::io(FailureStage::Build, e))?;
    let started = now_unix_ms();
    let log_file = build_dir.join(format!("uv4-{started}.log"));

    let t0 = std::time::Instant::now();
    let mut cmd = Command::new(&disclosure.tool_path);
    mcu_engine::hide_console_window(&mut cmd);
    let output = cmd
        .arg(mode.uv4_flag())
        .arg(uvprojx_path)
        .arg("-t")
        .arg(&tgt.name)
        .arg("-j0")
        .arg("-o")
        .arg(&log_file)
        .current_dir(&disclosure.working_dir)
        .output()
        .map_err(|e| McuError::io(FailureStage::Build, e))?;
    let duration_ms = t0.elapsed().as_millis() as u64;

    finalize_uvprojx_build(
        workspace_root,
        uvprojx_path,
        &tgt,
        &disclosure,
        started,
        duration_ms,
        output.status.code(),
        &log_file,
        &output.stdout,
        &output.stderr,
    )
}

/// Flashes a Keil `.uvprojx` target using Keil's native `UV4.exe -f <project> -t <target> -j0 -o <log>` command.
/// Returns `(succeeded, exit_code, summary, raw_log, duration_ms)`.
pub fn flash_uv4(
    workspace_root: &Path,
    uvprojx_path: &Path,
    target: Option<&str>,
    tool_override: Option<&Path>,
) -> McuResult<(bool, Option<i32>, String, String, u64)> {
    let (tgt, disclosure) = prepare_uvprojx_build(uvprojx_path, target, tool_override)?;
    let log_dir = workspace_root.join(".mcu-studio").join("logs");
    std::fs::create_dir_all(&log_dir).map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
    let started = now_unix_ms();
    let log_file = log_dir.join(format!("uv4-flash-{started}.log"));

    let t0 = std::time::Instant::now();
    let mut cmd = Command::new(&disclosure.tool_path);
    mcu_engine::hide_console_window(&mut cmd);
    let output = cmd
        .arg("-f")
        .arg(uvprojx_path)
        .arg("-t")
        .arg(&tgt.name)
        .arg("-j0")
        .arg("-o")
        .arg(&log_file)
        .current_dir(&disclosure.working_dir)
        .output()
        .map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
    let duration_ms = t0.elapsed().as_millis() as u64;

    let mut raw_log = std::fs::read_to_string(&log_file).unwrap_or_default();
    if raw_log.trim().is_empty() {
        raw_log.push_str(&String::from_utf8_lossy(&output.stdout));
        raw_log.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    let exit_code = output.status.code();
    let (ok, desc) = match exit_code {
        Some(c) => {
            let (ok, d) = interpret_uv4_exit_code(c);
            (ok, d.to_string())
        }
        None => (false, "UV4 flash terminated by signal".into()),
    };
    Ok((ok, exit_code, desc, raw_log, duration_ms))
}
