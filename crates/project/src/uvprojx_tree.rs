use crate::target_options::{
    ensure_child_container, escape_xml, find_tag_span, find_target_block, set_direct_child_text,
    validate_xml,
};
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

pub fn infer_keil_file_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("c") => "1",
        Some("s") | Some("asm") => "2",
        Some("o") | Some("obj") => "3",
        Some("lib") | Some("a") => "4",
        Some("cpp") | Some("cc") | Some("cxx") => "8",
        _ => "5",
    }
}

fn default_stub_content(path: &Path) -> String {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("h") | Some("hpp") | Some("hh") => {
            "#pragma once\n\n/* Created by Rust MCU Studio */\n".to_string()
        }
        _ => "/* Created by Rust MCU Studio */\n".to_string(),
    }
}

fn normalize_path_components(path: &Path) -> Vec<Component<'_>> {
    let mut out = Vec::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.last(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

fn component_eq_ignore_case(a: &Component<'_>, b: &Component<'_>) -> bool {
    match (a, b) {
        (Component::Prefix(pa), Component::Prefix(pb)) => pa
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
        (Component::RootDir, Component::RootDir) => true,
        (Component::Normal(na), Component::Normal(nb)) => {
            na.to_string_lossy().eq_ignore_ascii_case(&nb.to_string_lossy())
        }
        _ => a == b,
    }
}

pub fn compute_keil_rel_path(uvprojx_dir: &Path, file_path: &Path) -> String {
    let base_clean = strip_verbatim(uvprojx_dir);
    let file_clean = strip_verbatim(file_path);
    let base_abs = if base_clean.is_absolute() {
        base_clean
    } else {
        std::env::current_dir().unwrap_or_default().join(base_clean)
    };
    let file_abs = if file_clean.is_absolute() {
        file_clean
    } else {
        base_abs.join(file_clean)
    };

    let base_comps = normalize_path_components(&base_abs);
    let file_comps = normalize_path_components(&file_abs);

    // Differing drive letters / prefixes -> keep absolute path with backslashes
    if let (Some(Component::Prefix(bp)), Some(Component::Prefix(fp))) =
        (base_comps.first(), file_comps.first())
    {
        if !bp
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&fp.as_os_str().to_string_lossy())
        {
            return file_abs.to_string_lossy().replace('/', "\\");
        }
    }

    let mut common = 0usize;
    while common < base_comps.len()
        && common < file_comps.len()
        && component_eq_ignore_case(&base_comps[common], &file_comps[common])
    {
        common += 1;
    }

    let mut parts = Vec::new();
    for c in &base_comps[common..] {
        if matches!(c, Component::Normal(_)) {
            parts.push("..".to_string());
        }
    }
    for c in &file_comps[common..] {
        if let Component::Normal(s) = c {
            parts.push(s.to_string_lossy().into_owned());
        }
    }

    if parts.is_empty() {
        return file_abs
            .file_name()
            .map(|n| format!(".\\{}", n.to_string_lossy()))
            .unwrap_or_else(|| ".".to_string());
    }
    let joined = parts.join("\\");
    if parts[0] != ".." {
        format!(".\\{joined}")
    } else {
        joined
    }
}

fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")) {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn normalize_cmp_path(uvprojx_dir: &Path, raw: &str) -> String {
    let trimmed = raw.trim();
    let no_verbatim = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    let clean = no_verbatim.replace('\\', "/");
    let p = Path::new(&clean);
    let abs = if p.is_absolute() {
        strip_verbatim(p)
    } else {
        strip_verbatim(&uvprojx_dir.join(p))
    };
    let comps = normalize_path_components(&abs);
    let mut pb = PathBuf::new();
    for c in comps {
        pb.push(c);
    }
    pb.to_string_lossy().replace('/', "\\").to_ascii_lowercase()
}

fn unescape_xml_minimal(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn find_group_span(target_seg: &str, group_name: &str) -> Option<(usize, usize, usize, usize)> {
    let (_, gs, ge, _) = find_tag_span(target_seg, "Groups", 0)?;
    let groups_inner = &target_seg[gs..ge];
    let mut pos = 0usize;
    let mut ci_match = None;
    while let Some((open_s, in_s, in_e, close_e)) = find_tag_span(groups_inner, "Group", pos) {
        let g_inner = &groups_inner[in_s..in_e];
        if let Some((_, ns, ne, _)) = find_tag_span(g_inner, "GroupName", 0) {
            let name = unescape_xml_minimal(g_inner[ns..ne].trim());
            let abs = (gs + open_s, gs + in_s, gs + in_e, gs + close_e);
            if name == group_name {
                return Some(abs);
            }
            if ci_match.is_none() && name.eq_ignore_ascii_case(group_name) {
                ci_match = Some(abs);
            }
        }
        pos = close_e;
    }
    ci_match
}

fn find_file_span_in_group(
    group_seg: &str,
    uvprojx_dir: &Path,
    raw_or_resolved: &str,
) -> Option<(usize, usize, usize, usize)> {
    let (_, fs, fe, _) = find_tag_span(group_seg, "Files", 0)?;
    if fs == fe {
        return None;
    }
    let files_inner = &group_seg[fs..fe];
    let needle_raw = raw_or_resolved.trim().replace('/', "\\").to_ascii_lowercase();
    let needle_norm = normalize_cmp_path(uvprojx_dir, raw_or_resolved);

    let mut pos = 0usize;
    while let Some((open_s, in_s, in_e, close_e)) = find_tag_span(files_inner, "File", pos) {
        let f_inner = &files_inner[in_s..in_e];
        if let Some((_, ps, pe, _)) = find_tag_span(f_inner, "FilePath", 0) {
            let fp = unescape_xml_minimal(f_inner[ps..pe].trim());
            let fp_raw = fp.replace('/', "\\").to_ascii_lowercase();
            let fp_norm = normalize_cmp_path(uvprojx_dir, &fp);
            if fp_raw == needle_raw || fp_norm == needle_norm {
                return Some((fs + open_s, fs + in_s, fs + in_e, fs + close_e));
            }
        }
        pos = close_e;
    }
    None
}

fn expand_self_closing_tag(xml: &mut String, parent_tag: &str, child_tag: &str, indent: &str) {
    let Some((_, ps, pe, _)) = find_tag_span(xml, parent_tag, 0) else {
        return;
    };
    let slice = &xml[ps..pe];
    if let Some((cs, ins, ine, ce)) = find_tag_span(slice, child_tag, 0) {
        if ins == ine && ine == ce {
            // Self-closing tag like `<Files/>`
            let expanded = format!("<{child_tag}>\n{indent}</{child_tag}>");
            xml.replace_range((ps + cs)..(ps + ce), &expanded);
        }
    } else {
        ensure_child_container(xml, parent_tag, child_tag, indent);
    }
}

fn insert_file_snippet_into_group(group_seg: &mut String, file_snippet: &str) -> McuResult<()> {
    expand_self_closing_tag(group_seg, "Group", "Files", "          ");
    let (_, _, files_inner_end, _) = find_tag_span(group_seg, "Files", 0).ok_or_else(|| {
        McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Failed to locate or create <Files> container inside <Group>.",
            false,
            "Verify the .uvprojx file structure.",
        )
    })?;
    let trimmed_before = group_seg[..files_inner_end].trim_end_matches([' ', '\t']);
    let needs_nl = !trimmed_before.ends_with('\n');
    let mut insert = String::new();
    if needs_nl {
        insert.push('\n');
    }
    insert.push_str(file_snippet);
    if !file_snippet.ends_with('\n') {
        insert.push('\n');
    }
    insert.push_str("          ");
    group_seg.insert_str(files_inner_end, &insert);
    Ok(())
}

fn remove_span_with_line(seg: &mut String, start: usize, end: usize) {
    let mut rem_start = start;
    while rem_start > 0 {
        let prev = seg.as_bytes()[rem_start - 1];
        if prev == b' ' || prev == b'\t' {
            rem_start -= 1;
        } else {
            break;
        }
    }
    let mut rem_end = end;
    if seg[rem_end..].starts_with("\r\n") {
        rem_end += 2;
    } else if seg[rem_end..].starts_with('\n') {
        rem_end += 1;
    }
    seg.replace_range(rem_start..rem_end, "");
}

fn patch_uvprojx_target<F, R>(uvprojx_path: &Path, target_name: &str, f: F) -> McuResult<R>
where
    F: FnOnce(&mut String, &Path) -> McuResult<R>,
{
    let original = std::fs::read_to_string(uvprojx_path)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let (t_start, t_end) = find_target_block(&original, target_name).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Target '{target_name}' not found in {}", uvprojx_path.display()),
            false,
            "Reload the project and select an existing target.",
        )
    })?;
    let base_dir = uvprojx_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut seg = original[t_start..t_end].to_string();
    let result = f(&mut seg, &base_dir)?;

    let mut updated = String::with_capacity(original.len() + seg.len());
    updated.push_str(&original[..t_start]);
    updated.push_str(&seg);
    updated.push_str(&original[t_end..]);

    validate_xml(&updated, uvprojx_path)?;
    std::fs::write(uvprojx_path, updated.as_bytes())
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    Ok(result)
}

pub fn uvprojx_add_group(uvprojx_path: &Path, target_name: &str, group_name: &str) -> McuResult<()> {
    let gname = group_name.trim();
    if gname.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Group name cannot be empty.",
            false,
            "Provide a non-empty group name.",
        ));
    }
    patch_uvprojx_target(uvprojx_path, target_name, |seg, _| {
        if find_group_span(seg, gname).is_some() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Group '{gname}' already exists in target '{target_name}'."),
                false,
                "Choose a different group name.",
            ));
        }
        expand_self_closing_tag(seg, "Target", "Groups", "      ");
        let (_, _, groups_end, _) = find_tag_span(seg, "Groups", 0).ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Failed to locate or create <Groups> container.",
                false,
                "Verify the .uvprojx file structure.",
            )
        })?;
        let snippet = format!(
            "        <Group>\n          <GroupName>{}</GroupName>\n          <Files>\n          </Files>\n        </Group>\n      ",
            escape_xml(gname)
        );
        seg.insert_str(groups_end, &snippet);
        Ok(())
    })
}

pub fn uvprojx_rename_group(
    uvprojx_path: &Path,
    target_name: &str,
    old_name: &str,
    new_name: &str,
) -> McuResult<()> {
    let old_n = old_name.trim();
    let new_n = new_name.trim();
    if new_n.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "New group name cannot be empty.",
            false,
            "Provide a non-empty group name.",
        ));
    }
    patch_uvprojx_target(uvprojx_path, target_name, |seg, _| {
        if !old_n.eq_ignore_ascii_case(new_n) && find_group_span(seg, new_n).is_some() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Group '{new_n}' already exists."),
                false,
                "Choose a unique group name.",
            ));
        }
        let (g_open, _, _, g_close) = find_group_span(seg, old_n).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{old_n}' not found in target '{target_name}'."),
                false,
                "Refresh the project tree and retry.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        set_direct_child_text(&mut group_seg, "Group", "GroupName", new_n, "          ");
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(())
    })
}

pub fn uvprojx_delete_group(uvprojx_path: &Path, target_name: &str, group_name: &str) -> McuResult<()> {
    let gname = group_name.trim();
    patch_uvprojx_target(uvprojx_path, target_name, |seg, _| {
        let (g_open, _, _, g_close) = find_group_span(seg, gname).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{gname}' not found in target '{target_name}'."),
                false,
                "Refresh the project tree and retry.",
            )
        })?;
        remove_span_with_line(seg, g_open, g_close);
        Ok(())
    })
}

pub fn uvprojx_add_file(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    file_path: &Path,
    create_on_disk: bool,
    content: Option<&str>,
) -> McuResult<PathBuf> {
    let gname = group_name.trim();
    let base_dir = uvprojx_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let abs_file = if file_path.is_absolute() {
        strip_verbatim(file_path)
    } else {
        strip_verbatim(&base_dir.join(file_path))
    };
    let file_name = abs_file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                "Invalid file path.",
                false,
                "Provide a valid file path with a filename.",
            )
        })?
        .to_string();

    if create_on_disk && !abs_file.exists() {
        if let Some(parent) = abs_file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }
        let body = match content {
            Some(s) => s.to_string(),
            None => default_stub_content(&abs_file),
        };
        std::fs::write(&abs_file, body.as_bytes())
            .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    }

    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, gname).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{gname}' not found in target '{target_name}'."),
                false,
                "Create the group first or select an existing group.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let rel_path = compute_keil_rel_path(dir, &abs_file);
        if find_file_span_in_group(&group_seg, dir, &rel_path).is_some()
            || find_file_span_in_group(&group_seg, dir, &abs_file.to_string_lossy()).is_some()
        {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("File '{file_name}' already exists in group '{gname}'."),
                false,
                "Choose a different file name.",
            ));
        }
        let ftype = infer_keil_file_type(&abs_file);
        let snippet = format!(
            "            <File>\n              <FileName>{}</FileName>\n              <FileType>{ftype}</FileType>\n              <FilePath>{}</FilePath>\n            </File>",
            escape_xml(&file_name),
            escape_xml(&rel_path)
        );
        insert_file_snippet_into_group(&mut group_seg, &snippet)?;
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(abs_file.clone())
    })
}

pub fn uvprojx_remove_file(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    file_path: &str,
) -> McuResult<String> {
    let gname = group_name.trim();
    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, gname).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{gname}' not found."),
                false,
                "Refresh the project tree and retry.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let (f_open, f_in_s, f_in_e, f_close) =
            find_file_span_in_group(&group_seg, dir, file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{file_path}' not found in group '{gname}'."),
                    false,
                    "Refresh the project tree and retry.",
                )
            })?;
        let resolved = find_tag_span(&group_seg[f_in_s..f_in_e], "FilePath", 0)
            .map(|(_, ps, pe, _)| {
                let raw = unescape_xml_minimal(group_seg[f_in_s + ps..f_in_s + pe].trim());
                let raw_slash = raw.replace('\\', "/");
                let p = Path::new(&raw_slash);
                if p.is_absolute() {
                    strip_verbatim(p).to_string_lossy().into_owned()
                } else {
                    strip_verbatim(&dir.join(p)).to_string_lossy().into_owned()
                }
            })
            .unwrap_or_else(|| file_path.to_string());
        remove_span_with_line(&mut group_seg, f_open, f_close);
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(resolved)
    })
}

pub fn uvprojx_rename_file(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    old_file_path: &str,
    new_name: &str,
    rename_on_disk: bool,
) -> McuResult<(String, String)> {
    let new_n = new_name.trim();
    if new_n.is_empty()
        || new_n == "."
        || new_n == ".."
        || new_n.contains('/')
        || new_n.contains('\\')
        || new_n.contains(':')
    {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "New filename must be a single file name without path separators.",
            false,
            "Enter a filename like 'driver_v2.c'.",
        ));
    }

    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, group_name.trim()).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{group_name}' not found."),
                false,
                "Refresh the project tree and retry.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let (f_open, f_in_s, f_in_e, f_close) =
            find_file_span_in_group(&group_seg, dir, old_file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{old_file_path}' not found in group '{group_name}'."),
                    false,
                    "Refresh the project tree and retry.",
                )
            })?;
        let raw_fp = find_tag_span(&group_seg[f_in_s..f_in_e], "FilePath", 0)
            .map(|(_, ps, pe, _)| unescape_xml_minimal(group_seg[f_in_s + ps..f_in_s + pe].trim()))
            .unwrap_or_else(|| old_file_path.to_string());
        let old_abs = {
            let raw_slash = raw_fp.replace('\\', "/");
            let p = Path::new(&raw_slash);
            if p.is_absolute() {
                strip_verbatim(p)
            } else {
                strip_verbatim(&dir.join(p))
            }
        };
        let new_abs = old_abs
            .parent()
            .map(|p| p.join(new_n))
            .unwrap_or_else(|| PathBuf::from(new_n));

        if rename_on_disk && old_abs.exists() && old_abs != new_abs {
            if new_abs.exists() {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProjectInspect,
                    format!("Destination file already exists: {}", new_abs.display()),
                    false,
                    "Choose a different filename.",
                ));
            }
            std::fs::rename(&old_abs, &new_abs)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }

        let new_rel = compute_keil_rel_path(dir, &new_abs);
        let new_type = infer_keil_file_type(&new_abs);
        let mut file_seg = group_seg[f_open..f_close].to_string();
        set_direct_child_text(&mut file_seg, "File", "FileName", new_n, "              ");
        set_direct_child_text(&mut file_seg, "File", "FileType", new_type, "              ");
        set_direct_child_text(&mut file_seg, "File", "FilePath", &new_rel, "              ");
        group_seg.replace_range(f_open..f_close, &file_seg);
        seg.replace_range(g_open..g_close, &group_seg);

        Ok((
            old_abs.to_string_lossy().into_owned(),
            new_abs.to_string_lossy().into_owned(),
        ))
    })
}

pub fn uvprojx_move_file(
    uvprojx_path: &Path,
    target_name: &str,
    from_group: &str,
    to_group: &str,
    file_path: &str,
) -> McuResult<()> {
    let from_g = from_group.trim();
    let to_g = to_group.trim();
    if from_g.eq_ignore_ascii_case(to_g) {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Source and destination groups are the same.",
            false,
            "Pick a different target group.",
        ));
    }
    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (fg_open, _, _, fg_close) = find_group_span(seg, from_g).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Source group '{from_g}' not found."),
                false,
                "Refresh the project tree.",
            )
        })?;
        if find_group_span(seg, to_g).is_none() {
            return Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Destination group '{to_g}' not found."),
                false,
                "Create the destination group first.",
            ));
        }

        let mut from_seg = seg[fg_open..fg_close].to_string();
        let (f_open, _, _, f_close) =
            find_file_span_in_group(&from_seg, dir, file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{file_path}' not found in group '{from_g}'."),
                    false,
                    "Refresh the project tree.",
                )
            })?;
        let file_snippet = format!("            {}", &from_seg[f_open..f_close]);
        remove_span_with_line(&mut from_seg, f_open, f_close);
        seg.replace_range(fg_open..fg_close, &from_seg);

        // Re-locate destination group after modifying `seg`
        let (tg_open, _, _, tg_close) = find_group_span(seg, to_g).unwrap();
        let mut to_seg = seg[tg_open..tg_close].to_string();
        if find_file_span_in_group(&to_seg, dir, file_path).is_some() {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("File '{file_path}' already exists in group '{to_g}'."),
                false,
                "Remove the duplicate entry first.",
            ));
        }
        insert_file_snippet_into_group(&mut to_seg, &file_snippet)?;
        seg.replace_range(tg_open..tg_close, &to_seg);
        Ok(())
    })
}

pub fn uvprojx_set_file_excluded(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    file_path: &str,
    excluded: bool,
) -> McuResult<()> {
    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, group_name.trim()).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{group_name}' not found."),
                false,
                "Refresh the project tree.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let (f_open, _, _, f_close) =
            find_file_span_in_group(&group_seg, dir, file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{file_path}' not found in group '{group_name}'."),
                    false,
                    "Refresh the project tree.",
                )
            })?;
        let mut file_seg = group_seg[f_open..f_close].to_string();
        ensure_child_container(&mut file_seg, "File", "FileOption", "              ");
        ensure_child_container(&mut file_seg, "FileOption", "CommonProperty", "                ");
        set_direct_child_text(
            &mut file_seg,
            "CommonProperty",
            "IncludeInBuild",
            if excluded { "0" } else { "1" },
            "                  ",
        );
        group_seg.replace_range(f_open..f_close, &file_seg);
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(())
    })
}

pub fn uvprojx_set_file_always_build(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    file_path: &str,
    always_build: bool,
) -> McuResult<()> {
    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, group_name.trim()).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{group_name}' not found."),
                false,
                "Refresh the project tree.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let (f_open, _, _, f_close) =
            find_file_span_in_group(&group_seg, dir, file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{file_path}' not found in group '{group_name}'."),
                    false,
                    "Refresh the project tree.",
                )
            })?;
        let mut file_seg = group_seg[f_open..f_close].to_string();
        ensure_child_container(&mut file_seg, "File", "FileOption", "              ");
        ensure_child_container(&mut file_seg, "FileOption", "CommonProperty", "                ");
        set_direct_child_text(
            &mut file_seg,
            "CommonProperty",
            "AlwaysBuild",
            if always_build { "1" } else { "0" },
            "                  ",
        );
        group_seg.replace_range(f_open..f_close, &file_seg);
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(())
    })
}

pub fn uvprojx_set_group_excluded(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    excluded: bool,
) -> McuResult<()> {
    patch_uvprojx_target(uvprojx_path, target_name, |seg, _| {
        let (g_open, _, _, g_close) = find_group_span(seg, group_name.trim()).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{group_name}' not found."),
                false,
                "Refresh the project tree.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        ensure_child_container(&mut group_seg, "Group", "GroupOption", "          ");
        if let Some((go_open, _, _, go_close)) = find_tag_span(&group_seg, "GroupOption", 0) {
            let mut go_seg = group_seg[go_open..go_close].to_string();
            ensure_child_container(&mut go_seg, "GroupOption", "CommonProperty", "            ");
            set_direct_child_text(
                &mut go_seg,
                "CommonProperty",
                "IncludeInBuild",
                if excluded { "0" } else { "1" },
                "              ",
            );
            group_seg.replace_range(go_open..go_close, &go_seg);
        }
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(())
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileCommonProperties {
    pub include_in_build: u8,
    pub always_build: u8,
    pub generate_assembly_file: u8,
    pub assemble_assembly_file: u8,
    pub publics_only: u8,
    pub stop_on_exit_code: u8,
    pub custom_argument: String,
    pub compr_img: u8,
    pub code_const_region: u8,
    pub zi_region: u8,
    pub other_data_region: u8,
}

impl Default for FileCommonProperties {
    fn default() -> Self {
        Self {
            include_in_build: 2,
            always_build: 2,
            generate_assembly_file: 2,
            assemble_assembly_file: 2,
            publics_only: 2,
            stop_on_exit_code: 11,
            custom_argument: String::new(),
            compr_img: 1,
            code_const_region: 0,
            zi_region: 0,
            other_data_region: 0,
        }
    }
}

impl FileCommonProperties {
    pub fn has_custom_values(&self) -> bool {
        self.include_in_build != 2
            || self.always_build != 2
            || self.generate_assembly_file != 2
            || self.assemble_assembly_file != 2
            || self.publics_only != 2
            || self.stop_on_exit_code != 11
            || !self.custom_argument.trim().is_empty()
            || self.compr_img != 1
            || self.code_const_region != 0
            || self.zi_region != 0
            || self.other_data_region != 0
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileCCppOptions {
    pub optim: u8,
    pub warnings: u8,
    pub ac6_c_lang: u8,
    pub ac6_cpp_lang: u8,
    pub optimize_for_time: u8,
    pub split_ldm_stm: u8,
    pub one_elf_section_per_func: u8,
    pub strict_ansi: u8,
    pub enum_is_int: u8,
    pub plain_char_is_signed: u8,
    pub ropi: u8,
    pub rwpi: u8,
    pub thumb_mode: u8,
    pub c99_mode: u8,
    pub gnu_extensions: u8,
    pub execute_only: u8,
    pub ac6_lto: u8,
    pub ac6_warnings_as_errors: u8,
    pub ac6_rtti: u8,
    pub defines: String,
    pub undefines: String,
    pub include_paths: String,
    pub misc_controls: String,
}

impl Default for FileCCppOptions {
    fn default() -> Self {
        Self {
            optim: 0,
            warnings: 0,
            ac6_c_lang: 0,
            ac6_cpp_lang: 0,
            optimize_for_time: 2,
            split_ldm_stm: 2,
            one_elf_section_per_func: 2,
            strict_ansi: 2,
            enum_is_int: 2,
            plain_char_is_signed: 2,
            ropi: 2,
            rwpi: 2,
            thumb_mode: 2,
            c99_mode: 2,
            gnu_extensions: 2,
            execute_only: 2,
            ac6_lto: 2,
            ac6_warnings_as_errors: 2,
            ac6_rtti: 2,
            defines: String::new(),
            undefines: String::new(),
            include_paths: String::new(),
            misc_controls: String::new(),
        }
    }
}

impl FileCCppOptions {
    pub fn has_custom_values(&self) -> bool {
        self.optim != 0
            || self.warnings != 0
            || self.ac6_c_lang != 0
            || self.ac6_cpp_lang != 0
            || self.optimize_for_time != 2
            || self.split_ldm_stm != 2
            || self.one_elf_section_per_func != 2
            || self.strict_ansi != 2
            || self.enum_is_int != 2
            || self.plain_char_is_signed != 2
            || self.ropi != 2
            || self.rwpi != 2
            || self.thumb_mode != 2
            || self.c99_mode != 2
            || self.gnu_extensions != 2
            || self.execute_only != 2
            || self.ac6_lto != 2
            || self.ac6_warnings_as_errors != 2
            || self.ac6_rtti != 2
            || !self.defines.trim().is_empty()
            || !self.undefines.trim().is_empty()
            || !self.include_paths.trim().is_empty()
            || !self.misc_controls.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct FileCompileOptions {
    pub group_name: String,
    pub file_name: String,
    pub file_path: String,
    pub resolved_path: String,
    pub file_type: String,
    pub exists_on_disk: bool,
    pub size_bytes: Option<u64>,
    pub last_modified_ms: Option<u64>,
    pub properties: FileCommonProperties,
    pub c_cpp: FileCCppOptions,
}

impl FileCompileOptions {
    pub fn has_custom_file_options(&self) -> bool {
        self.properties.has_custom_values() || self.c_cpp.has_custom_values()
    }
}

fn read_child_text(xml: &str, tag: &str) -> Option<String> {
    let (_, ins, ine, _) = find_tag_span(xml, tag, 0)?;
    Some(unescape_xml_minimal(xml[ins..ine].trim()))
}

fn read_child_u8(xml: &str, tag: &str, default: u8) -> u8 {
    read_child_text(xml, tag)
        .and_then(|s| s.parse::<u8>().ok())
        .unwrap_or(default)
}

fn file_option_has_unknown_sections(fo_inner: &str) -> bool {
    let mut rest = fo_inner.to_string();
    for known in ["CommonProperty", "FileArmAds"] {
        while let Some((s, _, _, e)) = find_tag_span(&rest, known, 0) {
            rest.replace_range(s..e, "");
        }
    }
    rest.contains('<')
}

pub fn uvprojx_load_file_options(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    file_path: &str,
) -> McuResult<FileCompileOptions> {
    let original = std::fs::read_to_string(uvprojx_path)
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let (t_start, t_end) = find_target_block(&original, target_name).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Target '{target_name}' not found in {}", uvprojx_path.display()),
            false,
            "Reload the project and select an existing target.",
        )
    })?;
    let base_dir = uvprojx_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let target_seg = &original[t_start..t_end];
    let (g_open, _, _, g_close) = find_group_span(target_seg, group_name.trim()).ok_or_else(|| {
        McuError::new(
            ErrorCode::NotFound,
            FailureStage::ProjectInspect,
            format!("Group '{group_name}' not found in target '{target_name}'."),
            false,
            "Refresh the project tree and retry.",
        )
    })?;
    let group_seg = &target_seg[g_open..g_close];
    let (_, f_in_s, f_in_e, _) =
        find_file_span_in_group(group_seg, &base_dir, file_path).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("File '{file_path}' not found in group '{group_name}'."),
                false,
                "Refresh the project tree and retry.",
            )
        })?;
    let f_inner = &group_seg[f_in_s..f_in_e];

    let stored_path = read_child_text(f_inner, "FilePath").unwrap_or_else(|| file_path.to_string());
    let file_name = read_child_text(f_inner, "FileName").unwrap_or_else(|| {
        Path::new(&stored_path.replace('\\', "/"))
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string()
    });
    let file_type = read_child_text(f_inner, "FileType")
        .unwrap_or_else(|| infer_keil_file_type(Path::new(&stored_path)).to_string());

    let abs_path = {
        let p_str = stored_path.replace('\\', "/");
        let p = Path::new(&p_str);
        if p.is_absolute() {
            strip_verbatim(p)
        } else {
            strip_verbatim(&base_dir.join(p))
        }
    };
    let (exists_on_disk, size_bytes, last_modified_ms) = match std::fs::metadata(&abs_path) {
        Ok(m) if m.is_file() => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64);
            (true, Some(m.len()), mtime)
        }
        _ => (false, None, None),
    };

    let mut properties = FileCommonProperties::default();
    let mut c_cpp = FileCCppOptions::default();

    if let Some((_, fo_s, fo_e, _)) = find_tag_span(f_inner, "FileOption", 0) {
        let fo_inner = &f_inner[fo_s..fo_e];
        if let Some((_, cp_s, cp_e, _)) = find_tag_span(fo_inner, "CommonProperty", 0) {
            let cp = &fo_inner[cp_s..cp_e];
            properties.include_in_build = read_child_u8(cp, "IncludeInBuild", 2);
            properties.always_build = read_child_u8(cp, "AlwaysBuild", 2);
            properties.generate_assembly_file = read_child_u8(cp, "GenerateAssemblyFile", 2);
            properties.assemble_assembly_file = read_child_u8(cp, "AssembleAssemblyFile", 2);
            properties.publics_only = read_child_u8(cp, "PublicsOnly", 2);
            properties.stop_on_exit_code = read_child_u8(cp, "StopOnExitCode", 11);
            properties.custom_argument = read_child_text(cp, "CustomArgument").unwrap_or_default();
            properties.compr_img = read_child_u8(cp, "ComprImg", 1);
            properties.code_const_region = read_child_u8(cp, "RVCTCodeConst", 0);
            properties.zi_region = read_child_u8(cp, "RVCTZI", 0);
            properties.other_data_region = read_child_u8(cp, "RVCTOtherData", 0);
        }
        if let Some((_, fa_s, fa_e, _)) = find_tag_span(fo_inner, "FileArmAds", 0) {
            let fa = &fo_inner[fa_s..fa_e];
            if let Some((_, cs, ce, _)) = find_tag_span(fa, "Cads", 0) {
                let cads = &fa[cs..ce];
                c_cpp.optim = read_child_u8(cads, "Optim", 0);
                c_cpp.warnings = read_child_u8(cads, "wLevel", 0);
                c_cpp.ac6_c_lang = read_child_u8(cads, "v6Lang", 0);
                c_cpp.ac6_cpp_lang = read_child_u8(cads, "v6LangP", 0);
                c_cpp.optimize_for_time = read_child_u8(cads, "oTime", 2);
                c_cpp.split_ldm_stm = read_child_u8(cads, "SplitLS", 2);
                c_cpp.one_elf_section_per_func = read_child_u8(cads, "OneElfS", 2);
                c_cpp.strict_ansi = read_child_u8(cads, "Strict", 2);
                c_cpp.enum_is_int = read_child_u8(cads, "EnumInt", 2);
                c_cpp.plain_char_is_signed = read_child_u8(cads, "PlainCh", 2);
                c_cpp.ropi = read_child_u8(cads, "Ropi", 2);
                c_cpp.rwpi = read_child_u8(cads, "Rwpi", 2);
                c_cpp.thumb_mode = read_child_u8(cads, "uThumb", 2);
                c_cpp.c99_mode = read_child_u8(cads, "uC99", 2);
                c_cpp.gnu_extensions = read_child_u8(cads, "uGnu", 2);
                c_cpp.execute_only = read_child_u8(cads, "useXO", 2);
                c_cpp.ac6_lto = read_child_u8(cads, "v6Lto", 2);
                c_cpp.ac6_warnings_as_errors = read_child_u8(cads, "v6WtE", 2);
                c_cpp.ac6_rtti = read_child_u8(cads, "v6Rtti", 2);
                if let Some((_, vs, ve, _)) = find_tag_span(cads, "VariousControls", 0) {
                    let vc = &cads[vs..ve];
                    c_cpp.defines = read_child_text(vc, "Define").unwrap_or_default();
                    c_cpp.undefines = read_child_text(vc, "Undefine").unwrap_or_default();
                    c_cpp.include_paths = read_child_text(vc, "IncludePath").unwrap_or_default();
                    c_cpp.misc_controls = read_child_text(vc, "MiscControls").unwrap_or_default();
                }
            }
        }
    }

    Ok(FileCompileOptions {
        group_name: group_name.to_string(),
        file_name,
        file_path: stored_path,
        resolved_path: abs_path.to_string_lossy().replace('/', "\\"),
        file_type,
        exists_on_disk,
        size_bytes,
        last_modified_ms,
        properties,
        c_cpp,
    })
}

pub fn uvprojx_save_file_options(
    uvprojx_path: &Path,
    target_name: &str,
    group_name: &str,
    old_file_path: &str,
    opts: &FileCompileOptions,
) -> McuResult<()> {
    let ftype = opts.file_type.trim();
    if ftype.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "File type cannot be empty.",
            false,
            "Select a valid Keil file type.",
        ));
    }
    patch_uvprojx_target(uvprojx_path, target_name, |seg, dir| {
        let (g_open, _, _, g_close) = find_group_span(seg, group_name.trim()).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProjectInspect,
                format!("Group '{group_name}' not found."),
                false,
                "Refresh the project tree.",
            )
        })?;
        let mut group_seg = seg[g_open..g_close].to_string();
        let (f_open, _, _, f_close) =
            find_file_span_in_group(&group_seg, dir, old_file_path).ok_or_else(|| {
                McuError::new(
                    ErrorCode::NotFound,
                    FailureStage::ProjectInspect,
                    format!("File '{old_file_path}' not found in group '{group_name}'."),
                    false,
                    "Refresh the project tree.",
                )
            })?;
        let mut file_seg = group_seg[f_open..f_close].to_string();

        set_direct_child_text(&mut file_seg, "File", "FileType", ftype, "              ");
        let new_fp = opts.file_path.trim();
        if !new_fp.is_empty() {
            let old_fp = read_child_text(&file_seg, "FilePath").unwrap_or_default();
            if new_fp != old_fp {
                set_direct_child_text(&mut file_seg, "File", "FilePath", new_fp, "              ");
                if let Some(base) = Path::new(&new_fp.replace('\\', "/"))
                    .file_name()
                    .and_then(|n| n.to_str())
                {
                    set_direct_child_text(&mut file_seg, "File", "FileName", base, "              ");
                }
            }
        }

        let has_custom = opts.has_custom_file_options();
        let existing_fo = find_tag_span(&file_seg, "FileOption", 0);
        if !has_custom {
            if let Some((fo_open, fo_ins, fo_ine, fo_close)) = existing_fo {
                if !file_option_has_unknown_sections(&file_seg[fo_ins..fo_ine]) {
                    remove_span_with_line(&mut file_seg, fo_open, fo_close);
                    group_seg.replace_range(f_open..f_close, &file_seg);
                    seg.replace_range(g_open..g_close, &group_seg);
                    return Ok(());
                }
            } else {
                group_seg.replace_range(f_open..f_close, &file_seg);
                seg.replace_range(g_open..g_close, &group_seg);
                return Ok(());
            }
        }

        ensure_child_container(&mut file_seg, "File", "FileOption", "              ");
        ensure_child_container(&mut file_seg, "FileOption", "CommonProperty", "                ");
        let p = &opts.properties;
        for (tag, val) in [
            ("IncludeInBuild", p.include_in_build.to_string()),
            ("AlwaysBuild", p.always_build.to_string()),
            ("GenerateAssemblyFile", p.generate_assembly_file.to_string()),
            ("AssembleAssemblyFile", p.assemble_assembly_file.to_string()),
            ("PublicsOnly", p.publics_only.to_string()),
            ("StopOnExitCode", p.stop_on_exit_code.to_string()),
            ("CustomArgument", p.custom_argument.clone()),
            ("ComprImg", p.compr_img.to_string()),
            ("RVCTCodeConst", p.code_const_region.to_string()),
            ("RVCTZI", p.zi_region.to_string()),
            ("RVCTOtherData", p.other_data_region.to_string()),
        ] {
            set_direct_child_text(&mut file_seg, "CommonProperty", tag, &val, "                  ");
        }

        let has_cads_already = find_tag_span(&file_seg, "FileArmAds", 0)
            .and_then(|(_, s, e, _)| find_tag_span(&file_seg[s..e], "Cads", 0))
            .is_some();
        if opts.c_cpp.has_custom_values() || has_cads_already {
            ensure_child_container(&mut file_seg, "FileOption", "FileArmAds", "                ");
            ensure_child_container(&mut file_seg, "FileArmAds", "Cads", "                  ");
            ensure_child_container(&mut file_seg, "Cads", "VariousControls", "                    ");
            let c = &opts.c_cpp;
            for (tag, val) in [
                ("Optim", c.optim.to_string()),
                ("wLevel", c.warnings.to_string()),
                ("v6Lang", c.ac6_c_lang.to_string()),
                ("v6LangP", c.ac6_cpp_lang.to_string()),
                ("oTime", c.optimize_for_time.to_string()),
                ("SplitLS", c.split_ldm_stm.to_string()),
                ("OneElfS", c.one_elf_section_per_func.to_string()),
                ("Strict", c.strict_ansi.to_string()),
                ("EnumInt", c.enum_is_int.to_string()),
                ("PlainCh", c.plain_char_is_signed.to_string()),
                ("Ropi", c.ropi.to_string()),
                ("Rwpi", c.rwpi.to_string()),
                ("uThumb", c.thumb_mode.to_string()),
                ("uC99", c.c99_mode.to_string()),
                ("uGnu", c.gnu_extensions.to_string()),
                ("useXO", c.execute_only.to_string()),
                ("v6Lto", c.ac6_lto.to_string()),
                ("v6WtE", c.ac6_warnings_as_errors.to_string()),
                ("v6Rtti", c.ac6_rtti.to_string()),
            ] {
                set_direct_child_text(&mut file_seg, "Cads", tag, &val, "                    ");
            }
            for (tag, val) in [
                ("Define", c.defines.as_str()),
                ("Undefine", c.undefines.as_str()),
                ("IncludePath", c.include_paths.as_str()),
                ("MiscControls", c.misc_controls.as_str()),
            ] {
                set_direct_child_text(
                    &mut file_seg,
                    "VariousControls",
                    tag,
                    val,
                    "                      ",
                );
            }
        }

        group_seg.replace_range(f_open..f_close, &file_seg);
        seg.replace_range(g_open..g_close, &group_seg);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uvprojx::inspect_uvprojx;

    const SAMPLE_UVPROJX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Project>
  <Targets>
    <Target>
      <TargetName>Debug</TargetName>
      <TargetOption>
        <TargetCommonOption>
          <Device>STM32H723VGTx</Device>
          <UnknownVendorExt>KEEP_ME</UnknownVendorExt>
        </TargetCommonOption>
      </TargetOption>
      <Groups>
        <Group>
          <GroupName>Application</GroupName>
          <Files>
            <File>
              <FileName>main.c</FileName>
              <FileType>1</FileType>
              <FilePath>..\Core\Src\main.c</FilePath>
            </File>
          </Files>
        </Group>
      </Groups>
    </Target>
    <Target>
      <TargetName>Release</TargetName>
      <TargetOption><TargetCommonOption><Device>STM32H723VGTx</Device></TargetCommonOption></TargetOption>
    </Target>
  </Targets>
  <RTE><packages><package vendor="Keil" name="STM32H7xx_DFP" version="3.1.0"/></packages></RTE>
</Project>"#;

    #[test]
    fn round_trips_groups_and_files_non_destructively() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("MDK-ARM").join("demo.uvprojx");
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::write(&proj, SAMPLE_UVPROJX).unwrap();

        // Add empty group
        uvprojx_add_group(&proj, "Debug", "Drivers").unwrap();
        let m1 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        assert!(m1.targets[0].groups.contains(&"Drivers".to_string()));

        // Add file on disk into Drivers
        let new_file = dir.path().join("Core").join("Src").join("drv.c");
        uvprojx_add_file(&proj, "Debug", "Drivers", &new_file, true, None).unwrap();
        assert!(new_file.exists());
        let m2 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        assert_eq!(m2.targets[0].files.len(), 2);

        // Toggle exclude
        uvprojx_set_file_excluded(&proj, "Debug", "Drivers", &new_file.to_string_lossy(), true).unwrap();
        let m3 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        assert!(m3.targets[0].files.iter().find(|f| f.path.contains("drv.c")).unwrap().excluded);

        // Rename file on disk and XML (preserves FileOption / excluded flag)
        let (old_r, new_r) =
            uvprojx_rename_file(&proj, "Debug", "Drivers", &new_file.to_string_lossy(), "drv_v2.c", true).unwrap();
        assert!(!Path::new(&old_r).exists());
        assert!(Path::new(&new_r).exists());
        let m4 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        let renamed_entry = m4.targets[0].files.iter().find(|f| f.path.contains("drv_v2.c")).unwrap();
        assert!(renamed_entry.excluded);

        // Move file from Drivers to Application (preserves FileOption)
        uvprojx_move_file(&proj, "Debug", "Drivers", "Application", &new_r).unwrap();
        let m5 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        let moved = m5.targets[0].files.iter().find(|f| f.path.contains("drv_v2.c")).unwrap();
        assert_eq!(moved.group, "Application");
        assert!(moved.excluded);

        // Rename and delete empty group
        uvprojx_rename_group(&proj, "Debug", "Drivers", "HAL").unwrap();
        let m6 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        assert!(m6.targets[0].groups.contains(&"HAL".to_string()));
        uvprojx_delete_group(&proj, "Debug", "HAL").unwrap();

        // Remove file from Application
        uvprojx_remove_file(&proj, "Debug", "Application", &new_r).unwrap();
        let m7 = inspect_uvprojx(&proj, Some("Debug")).unwrap();
        assert_eq!(m7.targets[0].files.len(), 1);

        // Add group to Release target (which originally had NO <Groups> tag!)
        uvprojx_add_group(&proj, "Release", "Boot").unwrap();
        let mr = inspect_uvprojx(&proj, Some("Release")).unwrap();
        assert_eq!(mr.targets[0].groups, vec!["Boot"]);

        // Unknown XML and RTE remain untouched
        let raw = std::fs::read_to_string(&proj).unwrap();
        assert!(raw.contains("<UnknownVendorExt>KEEP_ME</UnknownVendorExt>"));
        assert!(raw.contains("STM32H7xx_DFP"));

        // Set AlwaysBuild on a file in a newly added group
        uvprojx_add_group(&proj, "Debug", "AxonTelemetry").unwrap();
        let stamp_file = dir.path().join("axon_build_stamp.c");
        uvprojx_add_file(&proj, "Debug", "AxonTelemetry", &stamp_file, true, Some("const char s[] = \"1\";\n")).unwrap();
        uvprojx_set_file_always_build(&proj, "Debug", "AxonTelemetry", &stamp_file.to_string_lossy(), true).unwrap();
        let raw2 = std::fs::read_to_string(&proj).unwrap();
        assert!(raw2.contains("<AlwaysBuild>1</AlwaysBuild>"));
    }

    #[test]
    fn add_file_empty_content_and_custom_extension() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("MDK-ARM").join("demo.uvprojx");
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::write(&proj, SAMPLE_UVPROJX).unwrap();

        let empty_hpp = dir.path().join("Core").join("Inc").join("my_types.hpp");
        uvprojx_add_file(&proj, "Debug", "Application", &empty_hpp, true, Some("")).unwrap();
        assert!(empty_hpp.exists());
        assert_eq!(std::fs::read(&empty_hpp).unwrap().len(), 0);

        let custom_ext = dir.path().join("Core").join("Inc").join("notes.custom");
        uvprojx_add_file(&proj, "Debug", "Application", &custom_ext, true, Some("")).unwrap();
        assert!(custom_ext.exists());
        assert_eq!(std::fs::read(&custom_ext).unwrap().len(), 0);
    }

    #[test]
    fn file_options_round_trip_and_reset_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("MDK-ARM").join("demo.uvprojx");
        let main_c = dir.path().join("Core").join("Src").join("main.c");
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::create_dir_all(main_c.parent().unwrap()).unwrap();
        std::fs::write(&proj, SAMPLE_UVPROJX).unwrap();
        std::fs::write(&main_c, "int main(void){}\n").unwrap();

        let mut opts = uvprojx_load_file_options(&proj, "Debug", "Application", "..\\Core\\Src\\main.c").unwrap();
        assert_eq!(opts.file_type, "1");
        assert!(opts.exists_on_disk);
        assert_eq!(opts.size_bytes, Some(17));
        assert!(!opts.has_custom_file_options());

        opts.properties.always_build = 1;
        opts.properties.include_in_build = 1;
        opts.properties.stop_on_exit_code = 3;
        opts.properties.custom_argument = "--custom-flag".into();
        opts.properties.code_const_region = 2;
        opts.c_cpp.optim = 4;
        opts.c_cpp.defines = "FOO=1,BAR=2".into();
        opts.c_cpp.include_paths = "..\\Extra\\Inc".into();
        opts.c_cpp.misc_controls = "-Wno-unused".into();
        opts.c_cpp.c99_mode = 1;

        uvprojx_save_file_options(&proj, "Debug", "Application", "..\\Core\\Src\\main.c", &opts).unwrap();
        let reloaded = uvprojx_load_file_options(&proj, "Debug", "Application", "..\\Core\\Src\\main.c").unwrap();
        assert_eq!(reloaded.properties.always_build, 1);
        assert_eq!(reloaded.properties.include_in_build, 1);
        assert_eq!(reloaded.properties.stop_on_exit_code, 3);
        assert_eq!(reloaded.properties.custom_argument, "--custom-flag");
        assert_eq!(reloaded.properties.code_const_region, 2);
        assert_eq!(reloaded.c_cpp.optim, 4);
        assert_eq!(reloaded.c_cpp.defines, "FOO=1,BAR=2");
        assert_eq!(reloaded.c_cpp.include_paths, "..\\Extra\\Inc");
        assert_eq!(reloaded.c_cpp.misc_controls, "-Wno-unused");
        assert_eq!(reloaded.c_cpp.c99_mode, 1);

        let xml_after = std::fs::read_to_string(&proj).unwrap();
        assert!(xml_after.contains("<UnknownVendorExt>KEEP_ME</UnknownVendorExt>"));

        // Reset to defaults removes <FileOption> cleanly
        let mut reset_opts = reloaded;
        reset_opts.properties = FileCommonProperties::default();
        reset_opts.c_cpp = FileCCppOptions::default();
        uvprojx_save_file_options(&proj, "Debug", "Application", "..\\Core\\Src\\main.c", &reset_opts).unwrap();
        let xml_reset = std::fs::read_to_string(&proj).unwrap();
        assert!(!xml_reset.contains("<FileOption>"));
        assert!(xml_reset.contains("<UnknownVendorExt>KEEP_ME</UnknownVendorExt>"));
    }

    #[test]
    fn verbatim_path_exclude_and_restore_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("MDK-ARM").join("demo.uvprojx");
        let main_c = dir.path().join("Core").join("Src").join("main.c");
        std::fs::create_dir_all(proj.parent().unwrap()).unwrap();
        std::fs::create_dir_all(main_c.parent().unwrap()).unwrap();
        std::fs::write(&proj, SAMPLE_UVPROJX).unwrap();
        std::fs::write(&main_c, "int main(void){}\n").unwrap();

        let verbatim_proj = PathBuf::from(format!(r"\\?\{}", proj.to_string_lossy()));
        uvprojx_set_file_excluded(&verbatim_proj, "Debug", "Application", &main_c.to_string_lossy(), true).unwrap();
        let m1 = inspect_uvprojx(&verbatim_proj, Some("Debug")).unwrap();
        assert!(!m1.project_path.contains(r"\\?\"));
        let f1 = &m1.targets[0].files[0];
        assert!(f1.excluded);
        assert!(!f1.resolved_path.contains(r"\\?\"));
        assert!(!f1.resolved_path.contains(".."));

        // Simulate restoring via a verbatim path with forward slashes & '..'
        let ugly_path = format!(r"\\?\{}\MDK-ARM\..\Core\Src\main.c", dir.path().to_string_lossy());
        uvprojx_set_file_excluded(&verbatim_proj, "Debug", "Application", &ugly_path, false).unwrap();
        let m2 = inspect_uvprojx(&verbatim_proj, Some("Debug")).unwrap();
        assert!(!m2.targets[0].files[0].excluded);

        // Group exclude and restore round-trip
        uvprojx_set_group_excluded(&verbatim_proj, "Debug", "Application", true).unwrap();
        let m3 = inspect_uvprojx(&verbatim_proj, Some("Debug")).unwrap();
        assert!(m3.targets[0].excluded_groups.contains(&"Application".to_string()));
        uvprojx_set_group_excluded(&verbatim_proj, "Debug", "Application", false).unwrap();
        let m4 = inspect_uvprojx(&verbatim_proj, Some("Debug")).unwrap();
        assert!(!m4.targets[0].excluded_groups.contains(&"Application".to_string()));
    }
}
