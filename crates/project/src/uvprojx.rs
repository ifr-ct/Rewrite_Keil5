use mcu_engine::{
    BuildScriptRef, ErrorCode, FailureStage, McuError, McuResult, PackRef, ProjectKind,
    ProjectModel, SourceFileEntry, TargetConfig, UnknownField,
};
use quick_xml::events::Event;
use quick_xml::Reader;
use std::path::Path;

pub fn inspect_uvprojx(path: &Path, target_filter: Option<&str>) -> McuResult<ProjectModel> {
    let clean_path = strip_verbatim_path(path);
    let content = std::fs::read_to_string(&clean_path).map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let base_dir = clean_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| Path::new(".").to_path_buf());

    let mut reader = Reader::from_str(&content);
    reader.config_mut().trim_text(true);

    let mut stack: Vec<String> = Vec::new();
    let mut targets: Vec<TargetConfig> = Vec::new();
    let mut cur_target: Option<TargetConfig> = None;
    let mut cur_group_name = String::new();
    let mut cur_group_excluded = false;
    let mut cur_group_defines: Vec<String> = Vec::new();
    let mut cur_group_includes: Vec<String> = Vec::new();
    let mut cur_file: Option<SourceFileEntry> = None;
    let mut packs: Vec<PackRef> = Vec::new();
    let mut cur_pack: Option<PackRef> = None;
    let mut project_unknown: Vec<UnknownField> = Vec::new();

    // Script tracking
    let mut before_make_run = false;
    let mut before_make_cmd = String::new();
    let mut after_make_run = false;
    let mut after_make_cmd = String::new();

    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                stack.push(tag.clone());
                match tag.as_str() {
                    "Target" => {
                        cur_target = Some(TargetConfig {
                            name: String::new(),
                            device: None,
                            vendor: None,
                            cpu: None,
                            compiler: None,
                            board: None,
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
                        });
                        before_make_run = false;
                        before_make_cmd.clear();
                        after_make_run = false;
                        after_make_cmd.clear();
                    }
                    "Group" => {
                        cur_group_name.clear();
                        cur_group_excluded = false;
                        cur_group_defines.clear();
                        cur_group_includes.clear();
                    }
                    "File" => {
                        cur_file = Some(SourceFileEntry {
                            group: cur_group_name.clone(),
                            path: String::new(),
                            resolved_path: String::new(),
                            file_type: String::new(),
                            excluded: cur_group_excluded,
                            defines: cur_group_defines.clone(),
                            include_paths: cur_group_includes.clone(),
                            misc_controls: Vec::new(),
                            provenance: format!("{}:{}", clean_path.display(), cur_group_name),
                        });
                    }
                    "package" => {
                        let mut vendor = String::new();
                        let mut name = String::new();
                        let mut version = String::new();
                        for attr in e.attributes().flatten() {
                            let k = String::from_utf8_lossy(attr.key.as_ref());
                            let v = attr.unescape_value().unwrap_or_default().into_owned();
                            match k.as_ref() {
                                "vendor" => vendor = v,
                                "name" => name = v,
                                "version" => version = v,
                                _ => {}
                            }
                        }
                        packs.push(PackRef {
                            vendor,
                            name,
                            version,
                            installed: None,
                        });
                    }
                    "component" => {
                        let mut vendor = String::new();
                        let mut name = String::new();
                        let mut version = String::new();
                        for attr in e.attributes().flatten() {
                            let k = String::from_utf8_lossy(attr.key.as_ref());
                            let v = attr.unescape_value().unwrap_or_default().into_owned();
                            match k.as_ref() {
                                "Cvendor" => vendor = v,
                                "Cclass" => name = v,
                                "Cversion" => version = v,
                                _ => {}
                            }
                        }
                        cur_pack = Some(PackRef {
                            vendor,
                            name,
                            version,
                            installed: None,
                        });
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if tag == "package" {
                    let mut vendor = String::new();
                    let mut name = String::new();
                    let mut version = String::new();
                    for attr in e.attributes().flatten() {
                        let k = String::from_utf8_lossy(attr.key.as_ref());
                        let v = attr.unescape_value().unwrap_or_default().into_owned();
                        match k.as_ref() {
                            "vendor" => vendor = v,
                            "name" => name = v,
                            "version" => version = v,
                            _ => {}
                        }
                    }
                    packs.push(PackRef {
                        vendor,
                        name,
                        version,
                        installed: None,
                    });
                }
            }
            Ok(Event::Text(e)) => {
                let text = e.unescape().unwrap_or_default().into_owned();
                if text.is_empty() {
                    buf.clear();
                    continue;
                }
                let current_tag = stack.last().map(|s| s.as_str()).unwrap_or("");
                let parent_tag = if stack.len() >= 2 {
                    stack[stack.len() - 2].as_str()
                } else {
                    ""
                };

                if let Some(ref mut f) = cur_file {
                    match current_tag {
                        "FilePath" => {
                            f.path = text.clone();
                            f.resolved_path = resolve_rel(&base_dir, &text);
                            if text.to_ascii_lowercase().contains("startup_") && text.to_ascii_lowercase().ends_with(".s") {
                                if let Some(ref mut t) = cur_target {
                                    t.startup_file = Some(f.resolved_path.clone());
                                }
                            }
                        }
                        "FileType" => f.file_type = text,
                        "IncludeInBuild" => match text.trim() {
                            "0" => f.excluded = true,
                            "1" => f.excluded = false,
                            _ => {}
                        },
                        "Define" => f.defines.extend(split_defines(&text)),
                        "IncludePath" => f.include_paths.extend(split_semicolon(&text)),
                        "MiscControls" => f.misc_controls.push(text),
                        _ => {}
                    }
                } else if stack.iter().any(|s| s == "Group") && !stack.iter().any(|s| s == "File") {
                    match current_tag {
                        "GroupName" => cur_group_name = text,
                        "IncludeInBuild" => {
                            if text.trim() == "0" {
                                cur_group_excluded = true;
                            }
                        }
                        "Define" => cur_group_defines.extend(split_defines(&text)),
                        "IncludePath" => cur_group_includes.extend(split_semicolon(&text)),
                        _ => {}
                    }
                } else if let Some(ref mut t) = cur_target {
                    let in_cads = stack.iter().any(|s| s == "Cads");
                    match (parent_tag, current_tag) {
                        ("Target", "TargetName") => t.name = text,
                        ("TargetOption", "Device") | ("TargetCommonOption", "Device") => t.device = Some(text),
                        ("TargetOption", "Vendor") | ("TargetCommonOption", "Vendor") => t.vendor = Some(text),
                        ("TargetOption", "Cpu") | ("TargetCommonOption", "Cpu") => t.cpu = Some(text),
                        ("TargetCommonOption", "OutputDirectory") => {
                            t.output_dir = Some(resolve_rel(&base_dir, &text));
                        }
                        ("TargetCommonOption", "OutputName") => t.output_name = Some(text),
                        ("LDads", "ScatterFile") => t.scatter_file = Some(resolve_rel(&base_dir, &text)),
                        ("VariousControls", "Define") if in_cads => t.defines.extend(split_defines(&text)),
                        ("VariousControls", "IncludePath") if in_cads => {
                            t.include_paths.extend(
                                split_semicolon(&text)
                                    .into_iter()
                                    .map(|p| resolve_rel(&base_dir, &p)),
                            );
                        }
                        ("VariousControls", "MiscControls") if in_cads => t.misc_controls.push(text),
                        ("BeforeMake", "RunUserProg1") => before_make_run = text.trim() == "1",
                        ("BeforeMake", "UserProg1Name") => before_make_cmd = text,
                        ("AfterMake", "RunUserProg1") => after_make_run = text.trim() == "1",
                        ("AfterMake", "UserProg1Name") => after_make_cmd = text,
                        _ if current_tag.starts_with("Custom") || current_tag == "UnknownVendorExt" => {
                            t.unknown_fields.push(UnknownField {
                                location: stack.join("/"),
                                name: current_tag.to_string(),
                                raw_value: text,
                            });
                        }
                        _ => {}
                    }
                } else if current_tag.starts_with("Custom") {
                    project_unknown.push(UnknownField {
                        location: stack.join("/"),
                        name: current_tag.to_string(),
                        raw_value: text,
                    });
                }
            }
            Ok(Event::End(ref e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                match tag.as_str() {
                    "Group" => {
                        if !cur_group_name.is_empty() {
                            if let Some(ref mut t) = cur_target {
                                if !t.groups.iter().any(|g| g.eq_ignore_ascii_case(&cur_group_name)) {
                                    t.groups.push(cur_group_name.clone());
                                }
                                if cur_group_excluded
                                    && !t
                                        .excluded_groups
                                        .iter()
                                        .any(|g| g.eq_ignore_ascii_case(&cur_group_name))
                                {
                                    t.excluded_groups.push(cur_group_name.clone());
                                }
                            }
                        }
                    }
                    "File" => {
                        if let (Some(f), Some(ref mut t)) = (cur_file.take(), cur_target.as_mut()) {
                            t.files.push(f);
                        }
                    }
                    "component" => {
                        if let Some(p) = cur_pack.take() {
                            packs.push(p);
                        }
                    }
                    "Target" => {
                        if let Some(mut t) = cur_target.take() {
                            if !before_make_cmd.is_empty() {
                                t.scripts.push(BuildScriptRef {
                                    phase: "before_make".into(),
                                    command: before_make_cmd.clone(),
                                    run_flag: before_make_run,
                                    source_location: format!("{}:Target({})/BeforeMake", path.display(), t.name),
                                });
                            }
                            if !after_make_cmd.is_empty() {
                                t.scripts.push(BuildScriptRef {
                                    phase: "after_make".into(),
                                    command: after_make_cmd.clone(),
                                    run_flag: after_make_run,
                                    source_location: format!("{}:Target({})/AfterMake", path.display(), t.name),
                                });
                            }
                            if let (Some(dir), Some(name)) = (&t.output_dir, &t.output_name) {
                                let axf = Path::new(dir).join(format!("{name}.axf"));
                                let elf = Path::new(dir).join(format!("{name}.elf"));
                                if axf.exists() {
                                    t.artifact_candidates.push(axf.to_string_lossy().into_owned());
                                }
                                if elf.exists() {
                                    t.artifact_candidates.push(elf.to_string_lossy().into_owned());
                                }
                            }
                            targets.push(t);
                        }
                    }
                    _ => {}
                }
                stack.pop();
            }
            Ok(Event::Eof) => break,
            Err(e) => {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProjectInspect,
                    format!("XML parse error in {}: {e}", path.display()),
                    false,
                    "Verify the .uvprojx file is valid XML.",
                ));
            }
            _ => {}
        }
        buf.clear();
    }

    // Attach RTE packs to every target
    for t in &mut targets {
        t.packs = packs.clone();
    }

    if let Some(filter) = target_filter {
        targets.retain(|t| t.name == filter);
        if targets.is_empty() {
            return Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Target '{filter}' not found in {}", path.display()),
                false,
                "List targets without --target and pick an existing target name.",
            ));
        }
    }

    let mut notes = vec![
        "Project .uvprojx is only modified on explicit user edit/save operations.".into(),
        "Pre/post-build scripts are recorded as metadata only and never auto-executed.".into(),
    ];
    if !packs.is_empty() {
        notes.push(format!("Detected {} Pack/RTE reference(s); verify local installation before building.", packs.len()));
    }

    let ioc_candidates = crate::cubemx::discover_ioc_files(&clean_path);

    Ok(ProjectModel {
        kind: ProjectKind::KeilUvprojx,
        project_path: clean_path.to_string_lossy().into_owned(),
        base_dir: base_dir.to_string_lossy().into_owned(),
        targets,
        ioc_candidates,
        missing_tools: Vec::new(),
        missing_packs: Vec::new(),
        compatibility_notes: notes,
        unknown_fields: project_unknown,
    })
}

fn strip_verbatim_path(path: &Path) -> std::path::PathBuf {
    let s = path.to_string_lossy();
    let stripped = s
        .strip_prefix(r"\\?\")
        .or_else(|| s.strip_prefix("//?/"))
        .unwrap_or(&s);
    std::path::PathBuf::from(stripped)
}

fn resolve_rel(base: &Path, raw: &str) -> String {
    let trimmed = raw.trim();
    let norm = trimmed.replace('\\', "/");
    let p = Path::new(&norm);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    normalize_lexical_path(&joined).to_string_lossy().into_owned()
}

fn normalize_lexical_path(path: &Path) -> std::path::PathBuf {
    use std::path::Component;
    let clean = strip_verbatim_path(path);
    let mut out = std::path::PathBuf::new();
    for comp in clean.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Prefix(_)) | Some(Component::RootDir) | None) {
                    out.pop();
                } else {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    out
}

fn split_semicolon(s: &str) -> Vec<String> {
    s.split(';')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Splits Keil comma/space separated defines while respecting quoted macro values.
pub fn split_defines(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => {
                cur.push(ch);
                escaped = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                cur.push(ch);
            }
            ',' | ' ' | '\t' | '\r' | '\n' if !in_quotes => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}
