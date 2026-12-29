use crate::uvprojx::inspect_uvprojx;
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationItem {
    pub item: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationReport {
    pub source_uvprojx: String,
    pub target_name: String,
    pub out_dir: String,
    pub succeeded: bool,
    pub auto_mapped: Vec<MigrationItem>,
    pub manual_review: Vec<MigrationItem>,
    pub blocking: Vec<MigrationItem>,
    pub verification_checklist: Vec<String>,
}

fn default_generator() -> String {
    "Ninja".into()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationOptions {
    #[serde(default = "default_generator")]
    pub generator: String,
    #[serde(default = "default_true")]
    pub emit_arm_gcc_flags: bool,
    #[serde(default = "default_true")]
    pub overwrite: bool,
}

impl Default for MigrationOptions {
    fn default() -> Self {
        Self {
            generator: default_generator(),
            emit_arm_gcc_flags: true,
            overwrite: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationPreview {
    pub report: MigrationReport,
    pub cmake_lists: String,
    pub cmake_presets: String,
    pub report_md: String,
    pub existing_files: Vec<String>,
}

pub fn migrate_uvprojx_to_cmake(
    uvprojx_path: &Path,
    target_filter: Option<&str>,
    out_dir: &Path,
) -> McuResult<MigrationReport> {
    let preview = migrate_uvprojx_to_cmake_with_options(
        uvprojx_path,
        target_filter,
        out_dir,
        &MigrationOptions::default(),
    )?;
    Ok(preview.report)
}

pub fn preview_uvprojx_to_cmake(
    uvprojx_path: &Path,
    target_filter: Option<&str>,
    out_dir: &Path,
    opts: &MigrationOptions,
) -> McuResult<MigrationPreview> {
    build_migration_plan(uvprojx_path, target_filter, out_dir, opts)
}

pub fn migrate_uvprojx_to_cmake_with_options(
    uvprojx_path: &Path,
    target_filter: Option<&str>,
    out_dir: &Path,
    opts: &MigrationOptions,
) -> McuResult<MigrationPreview> {
    let preview = build_migration_plan(uvprojx_path, target_filter, out_dir, opts)?;
    if !opts.overwrite && !preview.existing_files.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!(
                "Output directory already contains: {}. Enable overwrite or choose a new directory.",
                preview.existing_files.join(", ")
            ),
            false,
            "Choose an empty directory or enable overwrite.",
        ));
    }

    std::fs::create_dir_all(out_dir).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    std::fs::write(out_dir.join("CMakeLists.txt"), &preview.cmake_lists)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    std::fs::write(out_dir.join("CMakePresets.json"), &preview.cmake_presets)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    std::fs::write(
        out_dir.join("migration_report.json"),
        serde_json::to_string_pretty(&preview.report).unwrap_or_default(),
    )
    .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    std::fs::write(out_dir.join("migration_report.md"), &preview.report_md)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;

    Ok(preview)
}

fn rel_cmake_path(out_dir: &Path, target_path: &Path, fallback: &str) -> String {
    let base = normalize_abs(out_dir);
    let tgt = normalize_abs(target_path);
    let bc: Vec<Component<'_>> = base.components().collect();
    let tc: Vec<Component<'_>> = tgt.components().collect();

    if let (Some(Component::Prefix(bp)), Some(Component::Prefix(tp))) = (bc.first(), tc.first()) {
        if !bp
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&tp.as_os_str().to_string_lossy())
        {
            return fallback.replace('\\', "/");
        }
    }

    let mut common = 0usize;
    while common < bc.len() && common < tc.len() {
        let eq = match (&bc[common], &tc[common]) {
            (Component::Normal(a), Component::Normal(b)) => {
                a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
            }
            (Component::Prefix(a), Component::Prefix(b)) => a
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy()),
            (a, b) => a == b,
        };
        if !eq {
            break;
        }
        common += 1;
    }

    let mut parts = Vec::new();
    for c in &bc[common..] {
        if matches!(c, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for c in &tc[common..] {
        if let Component::Normal(s) = c {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    if parts.is_empty() {
        fallback.replace('\\', "/")
    } else {
        parts.join("/")
    }
}

fn normalize_abs(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    let clean = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let abs = if Path::new(clean).is_absolute() {
        PathBuf::from(clean)
    } else {
        std::env::current_dir().unwrap_or_default().join(clean)
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn infer_arm_gcc_flags(cpu_str: &str) -> Vec<String> {
    let lower = cpu_str.to_ascii_lowercase();
    let mcpu = if lower.contains("cortex-m7") {
        Some("cortex-m7")
    } else if lower.contains("cortex-m33") {
        Some("cortex-m33")
    } else if lower.contains("cortex-m4") {
        Some("cortex-m4")
    } else if lower.contains("cortex-m3") {
        Some("cortex-m3")
    } else if lower.contains("cortex-m0+") || lower.contains("cortex-m0plus") {
        Some("cortex-m0plus")
    } else if lower.contains("cortex-m0") {
        Some("cortex-m0")
    } else {
        None
    };
    let Some(core) = mcpu else {
        return Vec::new();
    };
    let mut flags = vec![format!("-mcpu={core}"), "-mthumb".into()];
    if lower.contains("dfpu") || lower.contains("fpu3") {
        flags.push("-mfpu=fpv5-d16".into());
        flags.push("-mfloat-abi=hard".into());
    } else if lower.contains("fpu2") || lower.contains("fpu(") {
        flags.push("-mfpu=fpv4-sp-d16".into());
        flags.push("-mfloat-abi=hard".into());
    }
    flags
}

fn build_migration_plan(
    uvprojx_path: &Path,
    target_filter: Option<&str>,
    out_dir: &Path,
    opts: &MigrationOptions,
) -> McuResult<MigrationPreview> {
    let model = inspect_uvprojx(uvprojx_path, target_filter)?;
    let target = model.targets.first().ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            "No target found in .uvprojx for migration",
            false,
            "Check target name in project file.",
        )
    })?;

    let mut existing_files = Vec::new();
    for fname in [
        "CMakeLists.txt",
        "CMakePresets.json",
        "migration_report.json",
        "migration_report.md",
    ] {
        if out_dir.join(fname).exists() {
            existing_files.push(fname.to_string());
        }
    }

    let mut auto_mapped = Vec::new();
    let mut manual_review = Vec::new();
    let mut blocking = Vec::new();

    let mut cmake_sources = Vec::new();
    for f in &target.files {
        if f.excluded {
            manual_review.push(MigrationItem {
                item: f.path.clone(),
                detail: "Excluded from Keil build (IncludeInBuild=0); omitted from CMakeLists.txt.".into(),
            });
            continue;
        }
        let lower = f.path.to_ascii_lowercase();
        if lower.ends_with(".s") {
            blocking.push(MigrationItem {
                item: f.path.clone(),
                detail: "Assembly/startup file requires manual port from ARMCC/ArmClang syntax to GNU gas.".into(),
            });
        } else if lower.ends_with(".c") || lower.ends_with(".cpp") || lower.ends_with(".cc") {
            let rel = rel_cmake_path(out_dir, Path::new(&f.resolved_path), &f.path);
            cmake_sources.push(rel);
            auto_mapped.push(MigrationItem {
                item: f.path.clone(),
                detail: format!("Mapped source file from group '{}'.", f.group),
            });
        } else {
            manual_review.push(MigrationItem {
                item: f.path.clone(),
                detail: format!("File type '{}' requires manual review.", f.file_type),
            });
        }
    }

    for d in &target.defines {
        auto_mapped.push(MigrationItem {
            item: format!("DEFINE:{d}"),
            detail: "Mapped global preprocessor define.".into(),
        });
    }
    let mut cmake_includes = Vec::new();
    for inc in &target.include_paths {
        let rel = rel_cmake_path(out_dir, Path::new(inc), inc);
        cmake_includes.push(rel);
        auto_mapped.push(MigrationItem {
            item: format!("INCLUDE:{inc}"),
            detail: "Mapped include directory.".into(),
        });
    }

    let arm_flags = if opts.emit_arm_gcc_flags {
        target.cpu.as_deref().map(infer_arm_gcc_flags).unwrap_or_default()
    } else {
        Vec::new()
    };

    if let Some(ref cpu) = target.cpu {
        manual_review.push(MigrationItem {
            item: "CPU/FPU/ABI".into(),
            detail: format!("Verify -mcpu, -mfpu, -mfloat-abi, optimization, and runtime lib for: {cpu}"),
        });
    }
    if !target.misc_controls.is_empty() {
        manual_review.push(MigrationItem {
            item: "MiscControls".into(),
            detail: format!("Manually map compiler flags: {:?}", target.misc_controls),
        });
    }
    if let Some(ref sct) = target.scatter_file {
        blocking.push(MigrationItem {
            item: format!("ScatterFile:{sct}"),
            detail: "Custom Keil scatter file cannot be auto-converted to GNU ld script.".into(),
        });
    }
    for script in &target.scripts {
        blocking.push(MigrationItem {
            item: format!("Script:{}", script.phase),
            detail: format!("Pre/post-build script requires manual CMake custom_command: {}", script.command),
        });
    }
    for pack in &target.packs {
        if pack.installed == Some(false) || pack.name.to_ascii_lowercase().contains("missing") {
            blocking.push(MigrationItem {
                item: format!("Pack:{}.{}", pack.vendor, pack.name),
                detail: format!("Missing CMSIS Pack/RTE component version {}.", pack.version),
            });
        } else {
            manual_review.push(MigrationItem {
                item: format!("Pack:{}.{}", pack.vendor, pack.name),
                detail: format!("Verify equivalent CMSIS/HAL source in CMake (version {}).", pack.version),
            });
        }
    }

    let succeeded = blocking.is_empty();
    let checklist = vec![
        "Verify interrupt vector table address (.isr_vector).".into(),
        "Verify initial stack pointer (SP) and reset entry point.".into(),
        "Verify Flash/RAM section bounds and MPU .live non-cacheable alignment.".into(),
        "Verify .data copy and .bss zero-init in startup code.".into(),
        "Compare Flash/RAM usage map against Keil build output.".into(),
        "Verify runtime behavior on target board.".into(),
    ];

    let report = MigrationReport {
        source_uvprojx: uvprojx_path.to_string_lossy().into_owned(),
        target_name: target.name.clone(),
        out_dir: out_dir.to_string_lossy().into_owned(),
        succeeded,
        auto_mapped,
        manual_review,
        blocking,
        verification_checklist: checklist,
    };

    let tgt_id = sanitize_name(&target.name);
    let mut cmake = String::new();
    cmake.push_str("# Auto-generated migration scaffold from Keil .uvprojx (original untouched)\n");
    cmake.push_str(&format!("# Source: {}\n# Target: {}\n", report.source_uvprojx, report.target_name));
    if !succeeded {
        cmake.push_str(&format!(
            "# WARNING: {} blocking item(s) remain. See migration_report.md\n",
            report.blocking.len()
        ));
    }
    cmake.push_str("cmake_minimum_required(VERSION 3.22)\n");
    cmake.push_str(&format!("project({tgt_id}_migrated C ASM)\n\n"));
    cmake.push_str(&format!("add_executable({tgt_id}\n"));
    for s in &cmake_sources {
        cmake.push_str(&format!("    \"{s}\"\n"));
    }
    cmake.push_str(")\n\n");
    if !arm_flags.is_empty() {
        cmake.push_str(&format!("target_compile_options({tgt_id} PRIVATE\n"));
        for fl in &arm_flags {
            cmake.push_str(&format!("    {fl}\n"));
        }
        cmake.push_str(")\n\n");
    }
    if !cmake_includes.is_empty() {
        cmake.push_str(&format!("target_include_directories({tgt_id} PRIVATE\n"));
        for inc in &cmake_includes {
            cmake.push_str(&format!("    \"{inc}\"\n"));
        }
        cmake.push_str(")\n\n");
    }
    if !target.defines.is_empty() {
        cmake.push_str(&format!("target_compile_definitions({tgt_id} PRIVATE\n"));
        for d in &target.defines {
            cmake.push_str(&format!("    {}\n", d));
        }
        cmake.push_str(")\n");
    }

    let generator = if opts.generator.trim().is_empty() {
        "Ninja"
    } else {
        opts.generator.trim()
    };
    let presets = serde_json::json!({
        "version": 6,
        "configurePresets": [{
            "name": tgt_id,
            "binaryDir": "${sourceDir}/build/${presetName}",
            "generator": generator
        }],
        "buildPresets": [{
            "name": tgt_id,
            "configurePreset": tgt_id
        }]
    });
    let cmake_presets = serde_json::to_string_pretty(&presets).unwrap_or_default();

    let mut md = format!(
        "# Keil to CMake Migration Report\n\n- Source: `{}`\n- Target: `{}`\n- Status: **{}**\n\n",
        report.source_uvprojx,
        report.target_name,
        if report.succeeded { "READY" } else { "BLOCKED" }
    );
    md.push_str("## Auto-Mapped\n");
    for i in &report.auto_mapped {
        md.push_str(&format!("- `{}` — {}\n", i.item, i.detail));
    }
    md.push_str("\n## Manual Review\n");
    for i in &report.manual_review {
        md.push_str(&format!("- `{}` — {}\n", i.item, i.detail));
    }
    md.push_str("\n## Blocking Items\n");
    for i in &report.blocking {
        md.push_str(&format!("- `{}` — {}\n", i.item, i.detail));
    }
    md.push_str("\n## Verification Checklist\n");
    for c in &report.verification_checklist {
        md.push_str(&format!("- [ ] {c}\n"));
    }

    Ok(MigrationPreview {
        report,
        cmake_lists: cmake,
        cmake_presets,
        report_md: md,
        existing_files,
    })
}

fn sanitize_name(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_read_only_and_respects_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("demo.uvprojx");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Project><Targets><Target><TargetName>Debug</TargetName>
  <TargetOption><TargetCommonOption>
    <Device>STM32H723VGTx</Device>
    <Cpu>IRAM(0x20000000,0x20000) CPUTYPE("Cortex-M7") FPU3(DFPU)</Cpu>
  </TargetCommonOption></TargetOption>
  <Groups><Group><GroupName>App</GroupName><Files>
    <File><FileName>main.c</FileName><FileType>1</FileType><FilePath>.\main.c</FilePath></File>
  </Files></Group></Groups>
</Target></Targets></Project>"#;
        std::fs::write(&proj, xml).unwrap();

        let out_dir = dir.path().join("cmake_out");
        let opts = MigrationOptions {
            generator: "Ninja".into(),
            emit_arm_gcc_flags: true,
            overwrite: false,
        };
        let pv = preview_uvprojx_to_cmake(&proj, Some("Debug"), &out_dir, &opts).unwrap();
        assert!(!out_dir.exists(), "preview must not create output directory");
        assert!(pv.cmake_lists.contains("-mcpu=cortex-m7"));
        assert!(pv.cmake_lists.contains("-mfpu=fpv5-d16"));

        let res = migrate_uvprojx_to_cmake_with_options(&proj, Some("Debug"), &out_dir, &opts).unwrap();
        assert!(res.report.succeeded);
        assert!(out_dir.join("CMakeLists.txt").exists());
        assert!(out_dir.join("CMakePresets.json").exists());
        assert!(out_dir.join("migration_report.json").exists());
        assert!(out_dir.join("migration_report.md").exists());

        // Second call with overwrite=false must fail
        let err = migrate_uvprojx_to_cmake_with_options(&proj, Some("Debug"), &out_dir, &opts).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }
}
