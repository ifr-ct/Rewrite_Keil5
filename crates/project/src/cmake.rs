use mcu_engine::{
    ErrorCode, FailureStage, McuError, McuResult, ProjectKind, ProjectModel, SourceFileEntry,
    TargetConfig,
};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub fn inspect_cmake(project_dir: &Path, preset_filter: Option<&str>) -> McuResult<ProjectModel> {
    let base_dir = if project_dir.is_file() {
        project_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    } else {
        project_dir.to_path_buf()
    };

    let presets_path = base_dir.join("CMakePresets.json");
    let mut targets = Vec::new();
    let mut notes = vec!["Native CMake project support via CMakePresets.json and File API.".into()];

    if presets_path.exists() {
        let raw = std::fs::read_to_string(&presets_path)
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        let val: Value = serde_json::from_str(&raw).map_err(|e| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Invalid CMakePresets.json: {e}"),
                false,
                "Fix JSON syntax in CMakePresets.json.",
            )
        })?;

        let cfg_presets = val
            .get("configurePresets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        for preset in &cfg_presets {
            let name = preset.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            if let Some(filter) = preset_filter {
                if name != filter {
                    continue;
                }
            }
            let binary_dir_raw = resolve_preset_field(preset, &cfg_presets, "binaryDir")
                .unwrap_or_else(|| format!("build/{name}"));
            let binary_dir_expanded = expand_preset_macros(&binary_dir_raw, &base_dir, &name);
            let binary_dir_path = {
                let p = PathBuf::from(&binary_dir_expanded);
                if p.is_absolute() {
                    p
                } else {
                    base_dir.join(p)
                }
            };
            let binary_dir = binary_dir_path
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string();
            let reply_dir = binary_dir_path.join(".cmake").join("api").join("v1").join("reply");

            let mut target_cfg = TargetConfig {
                name: name.clone(),
                device: None,
                vendor: None,
                cpu: None,
                compiler: None,
                board: None,
                output_dir: Some(binary_dir.clone()),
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

            if reply_dir.exists() {
                read_file_api_reply(&reply_dir, &base_dir, &mut target_cfg)?;
            } else {
                notes.push(format!(
                    "Preset '{name}' has no CMake File API reply yet at {}",
                    reply_dir.display()
                ));
            }
            targets.push(target_cfg);
        }
    } else {
        // Direct reply inspection if a build dir was supplied
        let reply_dir = base_dir.join(".cmake").join("api").join("v1").join("reply");
        if reply_dir.exists() {
            let mut target_cfg = TargetConfig {
                name: "default".into(),
                device: None,
                vendor: None,
                cpu: None,
                compiler: None,
                board: None,
                output_dir: Some(base_dir.to_string_lossy().into_owned()),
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
            read_file_api_reply(&reply_dir, &base_dir, &mut target_cfg)?;
            targets.push(target_cfg);
        } else {
            return Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("No CMakePresets.json or File API reply found in {}", base_dir.display()),
                false,
                "Pass a directory containing CMakePresets.json or .cmake/api/v1/reply/.",
            ));
        }
    }

    if let Some(filter) = preset_filter {
        if targets.is_empty() {
            return Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("CMake preset '{filter}' not found"),
                false,
                "Check configurePresets in CMakePresets.json.",
            ));
        }
    }

    let ioc_candidates = crate::cubemx::discover_ioc_files(&base_dir);

    Ok(ProjectModel {
        kind: ProjectKind::NativeCmake,
        project_path: project_dir.to_string_lossy().into_owned(),
        base_dir: base_dir.to_string_lossy().into_owned(),
        targets,
        ioc_candidates,
        missing_tools: Vec::new(),
        missing_packs: Vec::new(),
        compatibility_notes: notes,
        unknown_fields: Vec::new(),
    })
}

fn resolve_preset_field(preset: &Value, all: &[Value], key: &str) -> Option<String> {
    if let Some(s) = preset.get(key).and_then(|v| v.as_str()) {
        return Some(s.to_string());
    }
    if let Some(inherits) = preset.get("inherits").and_then(|v| v.as_str()) {
        if let Some(parent) = all.iter().find(|p| p.get("name").and_then(|v| v.as_str()) == Some(inherits)) {
            return resolve_preset_field(parent, all, key);
        }
    }
    None
}

fn expand_preset_macros(raw: &str, source_dir: &Path, preset_name: &str) -> String {
    raw.replace("${sourceDir}", &source_dir.to_string_lossy())
        .replace("${presetName}", preset_name)
}

fn collect_cmake_artifacts_recursive(dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name == "CMakeFiles" || name == ".cmake" {
                continue;
            }
            collect_cmake_artifacts_recursive(&path, out);
        } else {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".elf") || lower.ends_with(".axf") {
                let clean = path
                    .canonicalize()
                    .unwrap_or(path)
                    .to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_string();
                if !out.contains(&clean) {
                    out.push(clean);
                }
            }
        }
    }
}

/// Discovers CMake ELF/AXF artifacts after a build completes.
/// First checks CMake File API reply metadata; if empty (e.g. first build without File API),
/// scans `build_dir` recursively while skipping `CMakeFiles` and `.cmake`.
pub fn discover_cmake_build_artifacts(
    project_dir: &Path,
    preset: &str,
    build_dir: &Path,
) -> Vec<String> {
    if let Ok(model) = inspect_cmake(project_dir, Some(preset)).or_else(|_| inspect_cmake(project_dir, None)) {
        if let Some(tgt) = model.targets.first() {
            if !tgt.artifact_candidates.is_empty() {
                return tgt.artifact_candidates.clone();
            }
        }
    }
    let mut found = Vec::new();
    if build_dir.is_dir() {
        collect_cmake_artifacts_recursive(build_dir, &mut found);
        found.sort();
        found.dedup();
    }
    found
}

fn read_file_api_reply(reply_dir: &Path, base_dir: &Path, target_cfg: &mut TargetConfig) -> McuResult<()> {
    let entries = std::fs::read_dir(reply_dir).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let mut index_file: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("index-") && name.ends_with(".json") {
            index_file = Some(entry.path());
        }
    }
    let Some(idx_path) = index_file else {
        return Ok(());
    };
    let idx_val: Value = serde_json::from_str(
        &std::fs::read_to_string(&idx_path).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?,
    )
    .map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid File API index: {e}"),
            false,
            "Re-run cmake configure with File API query.",
        )
    })?;

    let codemodel_file = idx_val
        .get("reply")
        .and_then(|r| r.get("codemodel-v2"))
        .and_then(|c| c.get("jsonFile"))
        .and_then(|v| v.as_str());
    let Some(cm_name) = codemodel_file else {
        return Ok(());
    };
    let cm_val: Value = serde_json::from_str(
        &std::fs::read_to_string(reply_dir.join(cm_name))
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?,
    )
    .map_err(|e| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid codemodel-v2 JSON: {e}"),
            false,
            "Re-run cmake configure.",
        )
    })?;

    if let Some(configs) = cm_val.get("configurations").and_then(|c| c.as_array()) {
        for cfg in configs {
            if let Some(targets) = cfg.get("targets").and_then(|t| t.as_array()) {
                for t in targets {
                    let Some(t_file) = t.get("jsonFile").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Ok(raw) = std::fs::read_to_string(reply_dir.join(t_file)) else {
                        continue;
                    };
                    let Ok(tv) = serde_json::from_str::<Value>(&raw) else {
                        continue;
                    };
                    if let Some(arts) = tv.get("artifacts").and_then(|a| a.as_array()) {
                        for a in arts {
                            if let Some(p) = a.get("path").and_then(|v| v.as_str()) {
                                let lower = p.to_ascii_lowercase();
                                if lower.ends_with(".elf") || lower.ends_with(".axf") {
                                    let raw_path = Path::new(p);
                                    let resolved = if raw_path.is_absolute() {
                                        raw_path.to_path_buf()
                                    } else if let Some(ref out_dir) = target_cfg.output_dir {
                                        PathBuf::from(out_dir).join(raw_path)
                                    } else {
                                        base_dir.join(raw_path)
                                    };
                                    if resolved.exists() {
                                        let cand = resolved
                                            .canonicalize()
                                            .unwrap_or(resolved)
                                            .to_string_lossy()
                                            .trim_start_matches(r"\\?\")
                                            .to_string();
                                        if !target_cfg.artifact_candidates.contains(&cand) {
                                            target_cfg.artifact_candidates.push(cand);
                                        }
                                    }
                                    if target_cfg.output_name.is_none() {
                                        target_cfg.output_name = tv.get("name").and_then(|v| v.as_str()).map(|s| s.to_string());
                                    }
                                }
                            }
                        }
                    }
                    if let Some(groups) = tv.get("compileGroups").and_then(|g| g.as_array()) {
                        for g in groups {
                            if let Some(defs) = g.get("defines").and_then(|d| d.as_array()) {
                                for d in defs {
                                    if let Some(ds) = d.get("define").and_then(|v| v.as_str()) {
                                        if !target_cfg.defines.contains(&ds.to_string()) {
                                            target_cfg.defines.push(ds.to_string());
                                        }
                                    }
                                }
                            }
                            if let Some(incs) = g.get("includes").and_then(|d| d.as_array()) {
                                for inc in incs {
                                    if let Some(ps) = inc.get("path").and_then(|v| v.as_str()) {
                                        let p = Path::new(ps);
                                        let resolved = if p.is_absolute() {
                                            p.to_path_buf()
                                        } else {
                                            base_dir.join(p)
                                        };
                                        let resolved_str = resolved
                                            .canonicalize()
                                            .unwrap_or(resolved)
                                            .to_string_lossy()
                                            .trim_start_matches(r"\\?\")
                                            .to_string();
                                        if !target_cfg.include_paths.contains(&resolved_str) {
                                            target_cfg.include_paths.push(resolved_str);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(srcs) = tv.get("sources").and_then(|s| s.as_array()) {
                        for s in srcs {
                            if let Some(sp) = s.get("path").and_then(|v| v.as_str()) {
                                target_cfg.files.push(SourceFileEntry {
                                    group: tv.get("name").and_then(|v| v.as_str()).unwrap_or("cmake").to_string(),
                                    path: sp.to_string(),
                                    resolved_path: base_dir.join(sp).to_string_lossy().into_owned(),
                                    file_type: "source".into(),
                                    excluded: false,
                                    defines: Vec::new(),
                                    include_paths: Vec::new(),
                                    misc_controls: Vec::new(),
                                    provenance: "cmake-file-api".into(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmake_custom_binary_dir_and_include_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("include")).unwrap();
        std::fs::write(root.join("include/ctrl.h"), "void ctrl_init(void);\n").unwrap();
        std::fs::write(
            root.join("CMakePresets.json"),
            r#"{
                "version": 3,
                "configurePresets": [
                    { "name": "Custom", "binaryDir": "${sourceDir}/out/custom_dir" }
                ]
            }"#,
        )
        .unwrap();
        let reply = root.join("out/custom_dir/.cmake/api/v1/reply");
        std::fs::create_dir_all(&reply).unwrap();
        std::fs::write(
            reply.join("index-1.json"),
            r#"{ "reply": { "codemodel-v2": { "jsonFile": "cm.json" } } }"#,
        )
        .unwrap();
        std::fs::write(
            reply.join("cm.json"),
            r#"{ "configurations": [{ "targets": [{ "jsonFile": "t.json" }] }] }"#,
        )
        .unwrap();
        std::fs::write(
            reply.join("t.json"),
            r#"{
                "name": "app",
                "artifacts": [{ "path": "missing_app.elf" }],
                "compileGroups": [{ "includes": [{ "path": "include" }] }],
                "sources": []
            }"#,
        )
        .unwrap();

        let model = inspect_cmake(root, Some("Custom")).unwrap();
        let tgt = &model.targets[0];
        let expected_out = root.join("out/custom_dir").to_string_lossy().replace('\\', "/");
        let actual_out = tgt.output_dir.as_deref().unwrap_or("").replace('\\', "/");
        assert_eq!(actual_out, expected_out);
        assert!(tgt.artifact_candidates.is_empty(), "non-existent ELF must not be returned");
        assert!(Path::new(&tgt.include_paths[0]).is_absolute(), "include path must be resolved");
    }
}
