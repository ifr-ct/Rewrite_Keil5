use gimli::{DwarfSections, EndianSlice, RunTimeEndian};
use object::{Object, ObjectSection};
use std::borrow::Cow;

#[derive(Debug, Clone)]
pub struct LineEntry {
    pub address: u64,
    pub end_address: u64,
    pub file: String,
    pub file_norm: String,
    pub file_base: String,
    pub line: u32,
    pub column: u32,
    pub is_stmt: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub address: u64,
    pub end_address: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLineAddress {
    pub address: u64,
    pub file: String,
    pub line: u32,
    pub requested_line: u32,
    pub exact: bool,
}

/// Normalize a file path for cross-platform DWARF / Windows comparison.
pub fn normalize_source_path(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .strip_prefix(r"\\?\")
        .unwrap_or(raw.trim())
        .replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    let has_leading_slash = trimmed.starts_with('/');
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if let Some(last) = parts.last() {
                if *last != ".." && !last.ends_with(':') {
                    parts.pop();
                    continue;
                }
            }
            parts.push(seg);
        } else {
            parts.push(seg);
        }
    }
    let joined = parts.join("/");
    let out = if has_leading_slash && !joined.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    };
    out.to_ascii_lowercase()
}

pub fn source_basename(norm_path: &str) -> String {
    norm_path
        .rsplit('/')
        .next()
        .unwrap_or(norm_path)
        .to_ascii_lowercase()
}

fn join_dwarf_path(comp_dir: Option<&str>, dir: Option<&str>, file_name: &str) -> String {
    let is_abs = |p: &str| {
        p.starts_with('/')
            || p.starts_with('\\')
            || (p.len() >= 2 && p.as_bytes()[1] == b':')
    };
    if is_abs(file_name) {
        return file_name.to_string();
    }
    match (comp_dir, dir) {
        (_, Some(d)) if !d.is_empty() && is_abs(d) => format!("{}/{}", d.trim_end_matches(['/', '\\']), file_name),
        (Some(cd), Some(d)) if !cd.is_empty() && !d.is_empty() => format!(
            "{}/{}/{}",
            cd.trim_end_matches(['/', '\\']),
            d.trim_end_matches(['/', '\\']),
            file_name
        ),
        (_, Some(d)) if !d.is_empty() => format!("{}/{}", d.trim_end_matches(['/', '\\']), file_name),
        (Some(cd), _) if !cd.is_empty() => format!("{}/{}", cd.trim_end_matches(['/', '\\']), file_name),
        _ => file_name.to_string(),
    }
}

pub fn parse_debug_lines(file: &object::File<'_>) -> Vec<LineEntry> {
    let endian = if file.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };

    let load_section = |id: gimli::SectionId| -> Result<Cow<'_, [u8]>, gimli::Error> {
        Ok(match file.section_by_name(id.name()) {
            Some(sec) => sec.uncompressed_data().unwrap_or(Cow::Borrowed(&[])),
            None => Cow::Borrowed(&[]),
        })
    };

    let Ok(dwarf_cow) = DwarfSections::load(load_section) else {
        return Vec::new();
    };
    let dwarf = dwarf_cow.borrow(|s| EndianSlice::new(s.as_ref(), endian));

    let mut out: Vec<LineEntry> = Vec::new();
    let mut units = dwarf.units();
    while let Ok(Some(header)) = units.next() {
        let Ok(unit) = dwarf.unit(header) else {
            continue;
        };
        let Some(program) = unit.line_program.clone() else {
            continue;
        };

        let comp_dir = unit
            .comp_dir
            .as_ref()
            .map(|s| s.to_string_lossy().into_owned());

        let mut rows = program.rows();
        let mut seq_start = out.len();
        while let Ok(Some((line_header, row))) = rows.next_row() {
            let addr = row.address() & !1;
            if row.end_sequence() {
                if out.len() > seq_start {
                    if let Some(prev) = out.last_mut() {
                        if prev.end_address == 0 && addr > prev.address {
                            prev.end_address = addr;
                        }
                    }
                }
                seq_start = out.len();
                continue;
            }

            // Fill previous row's end_address in the same sequence.
            if out.len() > seq_start {
                if let Some(prev) = out.last_mut() {
                    if prev.end_address == 0 && addr > prev.address {
                        prev.end_address = addr;
                    }
                }
            }

            let line_no = row.line().map(|l| l.get() as u32).unwrap_or(0);
            if line_no == 0 {
                continue;
            }
            let column = match row.column() {
                gimli::ColumnType::LeftEdge => 0,
                gimli::ColumnType::Column(c) => c.get() as u32,
            };

            let Some(file_entry) = row.file(line_header) else {
                continue;
            };
            let file_name = dwarf
                .attr_string(&unit, file_entry.path_name())
                .ok()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            if file_name.is_empty() {
                continue;
            }
            let dir_name = file_entry
                .directory(line_header)
                .and_then(|d| dwarf.attr_string(&unit, d).ok())
                .map(|s| s.to_string_lossy().into_owned());

            let full_path = join_dwarf_path(comp_dir.as_deref(), dir_name.as_deref(), &file_name);
            let file_norm = normalize_source_path(&full_path);
            let file_base = source_basename(&file_norm);

            out.push(LineEntry {
                address: addr,
                end_address: 0,
                file: full_path,
                file_norm,
                file_base,
                line: line_no,
                column,
                is_stmt: row.is_stmt(),
            });
        }
    }

    out.sort_by_key(|e| (e.address, e.line));

    // Infer missing end_address for consecutive entries only when close and non-overlapping.
    for i in 0..out.len() {
        if out[i].end_address == 0 {
            if let Some(next) = out.get(i + 1) {
                if next.address > out[i].address && next.address - out[i].address < 0x1000 {
                    out[i].end_address = next.address;
                }
            }
        }
    }

    out
}

pub fn resolve_address_to_line(
    lines: &[LineEntry],
    raw_pc: u64,
    func_end: Option<u64>,
) -> Option<SourceLocation> {
    if lines.is_empty() {
        return None;
    }
    let pc = raw_pc & !1;
    let idx = lines.partition_point(|e| e.address <= pc);
    if idx == 0 {
        return None;
    }
    let entry = &lines[idx - 1];
    let limit = if entry.end_address > entry.address {
        entry.end_address
    } else if let Some(fe) = func_end.filter(|&fe| fe > entry.address) {
        fe
    } else {
        entry.address.saturating_add(0x1000)
    };
    if pc >= limit {
        return None;
    }
    Some(SourceLocation {
        file: entry.file.clone(),
        line: entry.line,
        column: entry.column,
        address: entry.address,
        end_address: entry.end_address,
    })
}

fn strip_leading_parent_segments(norm: &str) -> &str {
    let mut s = norm;
    while let Some(rest) = s.strip_prefix("../") {
        s = rest;
    }
    s
}

pub fn resolve_line_to_address(
    lines: &[LineEntry],
    file_query: &str,
    line: u32,
) -> Option<ResolvedLineAddress> {
    if lines.is_empty() || line == 0 {
        return None;
    }
    let q_norm = normalize_source_path(file_query);
    let q_base = source_basename(&q_norm);

    // Priority 1: exact normalized path match
    let mut matched: Vec<&LineEntry> = lines
        .iter()
        .filter(|e| e.file_norm == q_norm)
        .collect();

    // Priority 2: path suffix match in either direction (stripping leading `../` from ArmCC paths)
    if matched.is_empty() {
        let q_rel = strip_leading_parent_segments(&q_norm);
        let q_suffix = format!("/{q_rel}");
        matched = lines
            .iter()
            .filter(|e| {
                let e_rel = strip_leading_parent_segments(&e.file_norm);
                let e_suffix = format!("/{e_rel}");
                e_rel == q_rel || e_rel.ends_with(&q_suffix) || q_rel.ends_with(&e_suffix)
            })
            .collect();
    }

    // Priority 3: unique basename match
    if matched.is_empty() && !q_base.is_empty() {
        let by_base: Vec<&LineEntry> = lines
            .iter()
            .filter(|e| e.file_base == q_base)
            .collect();
        if !by_base.is_empty() {
            let first_norm = &by_base[0].file_norm;
            let unique = by_base.iter().all(|e| e.file_norm == *first_norm);
            if unique {
                matched = by_base;
            }
        }
    }

    if matched.is_empty() {
        return None;
    }

    // Prefer exact line with is_stmt, lowest address
    let exact = matched
        .iter()
        .copied()
        .filter(|e| e.line == line)
        .min_by_key(|e| (!e.is_stmt, e.address));

    if let Some(e) = exact {
        return Some(ResolvedLineAddress {
            address: e.address,
            file: e.file.clone(),
            line: e.line,
            requested_line: line,
            exact: true,
        });
    }

    // Snap forward up to 20 lines to nearest executable line
    let snapped = matched
        .iter()
        .copied()
        .filter(|e| e.line > line && e.line <= line.saturating_add(20))
        .min_by_key(|e| (e.line, !e.is_stmt, e.address));

    snapped.map(|e| ResolvedLineAddress {
        address: e.address,
        file: e.file.clone(),
        line: e.line,
        requested_line: line,
        exact: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_normalization_handles_windows_and_dotdot() {
        assert_eq!(
            normalize_source_path(r"\\?\D:\proj\src\..\src\control.c"),
            "d:/proj/src/control.c"
        );
        assert_eq!(source_basename("d:/proj/src/control.c"), "control.c");
    }

    #[test]
    fn line_resolution_exact_suffix_and_snap() {
        let lines = vec![
            LineEntry {
                address: 0x0800_0200,
                end_address: 0x0800_0204,
                file: "/workspace/src/control.c".into(),
                file_norm: "/workspace/src/control.c".into(),
                file_base: "control.c".into(),
                line: 20,
                column: 0,
                is_stmt: true,
            },
            LineEntry {
                address: 0x0800_0208,
                end_address: 0x0800_020C,
                file: "/workspace/src/control.c".into(),
                file_norm: "/workspace/src/control.c".into(),
                file_base: "control.c".into(),
                line: 22,
                column: 0,
                is_stmt: true,
            },
        ];

        assert_eq!(
            resolve_address_to_line(&lines, 0x0800_0201, None).unwrap().line,
            20
        );
        assert_eq!(
            resolve_line_to_address(&lines, "src\\control.c", 22)
                .unwrap()
                .address,
            0x0800_0208
        );
        let snapped = resolve_line_to_address(&lines, "control.c", 21).unwrap();
        assert!(!snapped.exact);
        assert_eq!(snapped.line, 22);
        assert_eq!(snapped.address, 0x0800_0208);
    }

    #[test]
    fn line_resolution_matches_armcc_relative_parent_paths() {
        let lines = vec![LineEntry {
            address: 0x0800_1234,
            end_address: 0x0800_1238,
            file: "../Core/Src/main.c".into(),
            file_norm: normalize_source_path("../Core/Src/main.c"),
            file_base: "main.c".into(),
            line: 108,
            column: 0,
            is_stmt: true,
        }];

        let res = resolve_line_to_address(&lines, r"D:\proj\main\Core\Src\main.c", 108)
            .expect("should match ArmCC ../Core/Src/main.c against full Windows path");
        assert!(res.exact);
        assert_eq!(res.address, 0x0800_1234);
        assert_eq!(res.line, 108);
    }
}
