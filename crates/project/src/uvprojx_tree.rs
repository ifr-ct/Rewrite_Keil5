use crate::target_options::{
    ensure_child_container, escape_xml, find_tag_span, find_target_block, set_direct_child_text,
    validate_xml,
};
use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use std::path::{Component, Path, PathBuf};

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
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn normalize_cmp_path(uvprojx_dir: &Path, raw: &str) -> String {
    let clean = raw.trim().replace('\\', "/");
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
        let body = content
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| default_stub_content(&abs_file));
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
    }
}
