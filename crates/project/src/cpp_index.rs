use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CppSymbol {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: usize,
    pub signature: String,
    pub is_definition: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GotoResult {
    pub kind: String,
    pub matches: Vec<CppSymbol>,
}

#[derive(Debug, Clone)]
pub struct CppIndex {
    pub base_dir: PathBuf,
    pub include_dirs: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
    pub symbols_by_name: HashMap<String, Vec<CppSymbol>>,
    pub symbols_by_file: HashMap<String, Vec<CppSymbol>>,
}

const MAX_INDEX_FILES: usize = 2500;

fn is_header_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("h" | "hpp" | "hh" | "hxx" | "inc")
    )
}

fn is_source_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("c" | "cpp" | "cc" | "cxx" | "s")
    )
}

fn normalize_path_key(p: &Path) -> String {
    let s = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    s.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .to_ascii_lowercase()
}

fn clean_display_path(p: &Path) -> String {
    let s = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    s.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string()
}

fn collect_headers(dir: &Path, depth: u8, seen: &mut HashSet<String>, out: &mut Vec<PathBuf>) {
    if depth == 0 || out.len() >= MAX_INDEX_FILES || !dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_INDEX_FILES {
            break;
        }
        let path = entry.path();
        if path.is_file() && is_header_ext(&path) {
            let key = normalize_path_key(&path);
            if seen.insert(key) {
                out.push(path);
            }
        } else if path.is_dir() {
            collect_headers(&path, depth - 1, seen, out);
        }
    }
}

impl CppIndex {
    pub fn build(base_dir: &Path, source_files: &[String], include_paths: &[String]) -> Self {
        let mut seen = HashSet::new();
        let mut files: Vec<PathBuf> = Vec::new();
        let mut include_dirs: Vec<PathBuf> = Vec::new();

        for src in source_files {
            if files.len() >= MAX_INDEX_FILES {
                break;
            }
            let p = PathBuf::from(src);
            if p.is_file() && (is_source_ext(&p) || is_header_ext(&p)) {
                let key = normalize_path_key(&p);
                if seen.insert(key) {
                    files.push(p);
                }
            }
        }

        for inc in include_paths {
            let raw = PathBuf::from(inc);
            let dir = if raw.is_absolute() {
                raw
            } else {
                base_dir.join(raw)
            };
            if dir.is_dir() {
                include_dirs.push(dir.clone());
                collect_headers(&dir, 3, &mut seen, &mut files);
            }
        }

        let mut symbols_by_name: HashMap<String, Vec<CppSymbol>> = HashMap::new();
        let mut symbols_by_file: HashMap<String, Vec<CppSymbol>> = HashMap::new();

        for path in &files {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let content = String::from_utf8_lossy(&bytes);
            let display = clean_display_path(path);
            let syms = parse_cpp_file_symbols(&display, &content);
            for sym in &syms {
                symbols_by_name
                    .entry(sym.name.clone())
                    .or_default()
                    .push(sym.clone());
            }
            symbols_by_file.insert(normalize_path_key(path), syms);
        }

        Self {
            base_dir: base_dir.to_path_buf(),
            include_dirs,
            files,
            symbols_by_name,
            symbols_by_file,
        }
    }

    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn symbol_count(&self) -> usize {
        self.symbols_by_name.values().map(|v| v.len()).sum()
    }

    pub fn resolve_include(&self, current_file: &Path, include_spec: &str) -> Option<PathBuf> {
        let norm_spec = include_spec.replace('\\', "/");
        let spec_path = Path::new(&norm_spec);

        if let Some(parent) = current_file.parent() {
            let cand = parent.join(spec_path);
            if cand.is_file() {
                return Some(cand);
            }
        }
        for dir in &self.include_dirs {
            let cand = dir.join(spec_path);
            if cand.is_file() {
                return Some(cand);
            }
        }
        let base_cand = self.base_dir.join(spec_path);
        if base_cand.is_file() {
            return Some(base_cand);
        }
        if let Some(fname) = spec_path.file_name().and_then(|n| n.to_str()) {
            for f in &self.files {
                if f.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case(fname))
                {
                    return Some(f.clone());
                }
            }
        }
        None
    }

    pub fn goto(
        &self,
        current_file: &str,
        line: usize,
        symbol: Option<&str>,
        line_text: Option<&str>,
    ) -> GotoResult {
        if let Some(lt) = line_text {
            if let Some(inc) = extract_include_spec(lt) {
                if let Some(target_path) = self.resolve_include(Path::new(current_file), &inc) {
                    return GotoResult {
                        kind: "include".into(),
                        matches: vec![CppSymbol {
                            name: inc,
                            kind: "include".into(),
                            file: clean_display_path(&target_path),
                            line: 1,
                            signature: lt.trim().to_string(),
                            is_definition: true,
                        }],
                    };
                }
                return GotoResult {
                    kind: "include".into(),
                    matches: Vec::new(),
                };
            }
        }

        let Some(name) = symbol.map(str::trim).filter(|s| !s.is_empty()) else {
            return GotoResult {
                kind: "symbol".into(),
                matches: Vec::new(),
            };
        };

        let mut matches = self
            .symbols_by_name
            .get(name)
            .cloned()
            .or_else(|| {
                name.rsplit("::")
                    .next()
                    .filter(|short| *short != name)
                    .and_then(|short| self.symbols_by_name.get(short).cloned())
            })
            .unwrap_or_default();
        let cur_key = normalize_path_key(Path::new(current_file));
        let cur_match = matches
            .iter()
            .find(|m| normalize_path_key(Path::new(&m.file)) == cur_key && m.line == line)
            .cloned();

        matches.sort_by_key(|m| {
            let same_file = normalize_path_key(Path::new(&m.file)) == cur_key;
            let same_pos = same_file && m.line == line;
            if let Some(ref cur) = cur_match {
                // Toggle decl -> def or def -> decl in other locations
                let is_opposite = m.is_definition != cur.is_definition;
                (
                    same_pos,
                    !is_opposite,
                    !m.is_definition,
                    same_file,
                    m.line,
                )
            } else {
                (
                    false,
                    !m.is_definition,
                    !same_file,
                    false,
                    m.line,
                )
            }
        });

        GotoResult {
            kind: "symbol".into(),
            matches,
        }
    }

    pub fn file_symbols(&self, file_path: &str, override_content: Option<&str>) -> Vec<CppSymbol> {
        if let Some(content) = override_content {
            return parse_cpp_file_symbols(file_path, content);
        }
        let key = normalize_path_key(Path::new(file_path));
        if let Some(syms) = self.symbols_by_file.get(&key) {
            return syms.clone();
        }
        if let Ok(bytes) = std::fs::read(file_path) {
            let content = String::from_utf8_lossy(&bytes);
            return parse_cpp_file_symbols(file_path, &content);
        }
        Vec::new()
    }
}

fn extract_include_spec(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
    if let Some(inner) = rest.strip_prefix('"') {
        let end = inner.find('"')?;
        return Some(inner[..end].to_string());
    }
    if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        return Some(inner[..end].to_string());
    }
    None
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes.iter().all(|&b| is_ident_char(b))
}

fn is_control_keyword(s: &str) -> bool {
    matches!(
        s,
        "if" | "else" | "for" | "while" | "do" | "switch" | "case" | "default" | "return"
            | "catch" | "sizeof" | "alignof" | "decltype" | "typeof" | "new" | "delete"
            | "static_assert" | "noexcept"
    )
}

fn strip_comments_and_strings(line: &str, in_block_comment: &mut bool) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    let mut in_str: Option<u8> = None;

    while i < bytes.len() {
        if *in_block_comment {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = in_str {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block_comment = true;
            i += 2;
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            in_str = Some(bytes[i]);
            i += 1;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn next_non_empty_starts_with_brace(lines: &[&str], idx: usize) -> bool {
    for &raw in lines.iter().skip(idx + 1).take(3) {
        let t = raw.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        return t.starts_with('{');
    }
    false
}

pub fn parse_cpp_file_symbols(file_path: &str, content: &str) -> Vec<CppSymbol> {
    let lines: Vec<&str> = content.lines().collect();
    let mut syms = Vec::new();
    let mut in_block_comment = false;
    let mut brace_depth: i32 = 0;
    let mut in_enum_depth: Option<i32> = None;

    for (idx, &raw_line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let clean = strip_comments_and_strings(raw_line, &mut in_block_comment);
        let trimmed = clean.trim();
        let sig = raw_line.trim().to_string();
        let open_braces = clean.matches('{').count() as i32;
        let close_braces = clean.matches('}').count() as i32;
        let next_depth = (brace_depth + open_braces - close_braces).max(0);

        if trimmed.is_empty() {
            if let Some(ed) = in_enum_depth {
                if next_depth < ed {
                    in_enum_depth = None;
                }
            }
            brace_depth = next_depth;
            continue;
        }

        // Preprocessor macro
        if let Some(rest) = trimmed.strip_prefix('#') {
            if let Some(def_rest) = rest.trim_start().strip_prefix("define") {
                let name = def_rest
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .find(|s| !s.is_empty());
                if let Some(n) = name {
                    if is_ident(n) {
                        syms.push(CppSymbol {
                            name: n.to_string(),
                            kind: "macro".into(),
                            file: file_path.to_string(),
                            line: line_no,
                            signature: sig,
                            is_definition: true,
                        });
                    }
                }
            }
            brace_depth = next_depth;
            continue;
        }

        // Enumerator entries inside an enum { ... } block
        if let Some(ed) = in_enum_depth {
            if brace_depth >= ed {
                let body = trimmed.trim_start_matches('{').trim();
                for part in body.split(',') {
                    let entry = part.split('=').next().unwrap_or("").trim();
                    let entry = entry.trim_end_matches('}').trim();
                    if is_ident(entry) && !is_control_keyword(entry) {
                        syms.push(CppSymbol {
                            name: entry.to_string(),
                            kind: "enum".into(),
                            file: file_path.to_string(),
                            line: line_no,
                            signature: sig.clone(),
                            is_definition: true,
                        });
                    }
                }
            }
            if next_depth < ed || trimmed.contains("};") {
                in_enum_depth = None;
            }
            brace_depth = next_depth;
            continue;
        }

        // Top-level or shallow class/namespace scope declarations
        if brace_depth <= 2 {
            // namespace Name
            if let Some(rest) = trimmed.strip_prefix("namespace ") {
                if let Some(name) = rest
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .next()
                {
                    if is_ident(name) {
                        syms.push(CppSymbol {
                            name: name.to_string(),
                            kind: "namespace".into(),
                            file: file_path.to_string(),
                            line: line_no,
                            signature: sig.clone(),
                            is_definition: true,
                        });
                    }
                }
            }
            // struct / class / union / enum [class] Name
            else if let Some((kind, name)) = parse_aggregate_decl(trimmed) {
                let is_fwd = trimmed.ends_with(';') && !trimmed.contains('{');
                syms.push(CppSymbol {
                    name,
                    kind: kind.to_string(),
                    file: file_path.to_string(),
                    line: line_no,
                    signature: sig.clone(),
                    is_definition: !is_fwd,
                });
                if kind == "enum" && !is_fwd {
                    let starts_here = open_braces > 0 || next_non_empty_starts_with_brace(&lines, idx);
                    if starts_here && close_braces == 0 {
                        in_enum_depth = Some(brace_depth + 1);
                    }
                }
            }
            // Anonymous enum { ... } or typedef enum { ... }
            else if (trimmed.starts_with("enum") || trimmed.starts_with("typedef enum"))
                && !trimmed.ends_with(';')
                && (open_braces > 0 || next_non_empty_starts_with_brace(&lines, idx))
            {
                if close_braces == 0 {
                    in_enum_depth = Some(brace_depth + 1);
                }
            }
            // typedef ... Name;
            else if trimmed.starts_with("typedef ") && trimmed.ends_with(';') && !trimmed.contains('(') {
                let body = trimmed.trim_end_matches(';').trim();
                if let Some(name) = body.split_whitespace().last() {
                    let clean_name = name.trim_start_matches(['*', '&']);
                    if is_ident(clean_name) && !is_control_keyword(clean_name) {
                        syms.push(CppSymbol {
                            name: clean_name.to_string(),
                            kind: "typedef".into(),
                            file: file_path.to_string(),
                            line: line_no,
                            signature: sig.clone(),
                            is_definition: true,
                        });
                    }
                }
            }
            // Function definition or declaration
            else if let Some((name, is_def)) = parse_function_decl(trimmed, &lines, idx) {
                syms.push(CppSymbol {
                    name,
                    kind: "function".into(),
                    file: file_path.to_string(),
                    line: line_no,
                    signature: sig.clone(),
                    is_definition: is_def,
                });
            }
            // Global / namespace-level variable or constant
            else if let Some((name, is_def)) = parse_variable_decl(trimmed) {
                syms.push(CppSymbol {
                    name,
                    kind: "variable".into(),
                    file: file_path.to_string(),
                    line: line_no,
                    signature: sig,
                    is_definition: is_def,
                });
            }
        }

        brace_depth = next_depth;
    }
    syms
}

fn parse_aggregate_decl(trimmed: &str) -> Option<(&'static str, String)> {
    for (kw, kind) in [
        ("enum class ", "enum"),
        ("enum ", "enum"),
        ("struct ", "struct"),
        ("class ", "class"),
        ("union ", "struct"),
    ] {
        if let Some(rest) = trimmed.strip_prefix(kw) {
            let name = rest
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()?;
            if is_ident(name) {
                return Some((kind, name.to_string()));
            }
        }
    }
    None
}

fn parse_function_decl(trimmed: &str, lines: &[&str], idx: usize) -> Option<(String, bool)> {
    if trimmed.contains('=') && !trimmed.contains("= 0;") && !trimmed.contains("=0;") {
        return None;
    }
    let paren_open = trimmed.find('(')?;
    let paren_close = trimmed.rfind(')')?;
    if paren_close < paren_open {
        return None;
    }
    let tail = trimmed[paren_close + 1..].trim();
    let has_brace_here = tail.contains('{');
    let has_semi = tail.ends_with(';');
    let is_def = has_brace_here || (!has_semi && tail.is_empty() && next_non_empty_starts_with_brace(lines, idx));
    if !is_def && !has_semi {
        return None;
    }

    let before = trimmed[..paren_open].trim();
    if before.is_empty() || before.starts_with('.') || before.contains("->") {
        return None;
    }
    let raw_tok = before.split_whitespace().last()?;
    let stripped = raw_tok.trim_start_matches(['*', '&', '~']);
    let short_name = stripped.rsplit("::").next()?;
    if !is_ident(short_name) || is_control_keyword(short_name) {
        return None;
    }
    // Reject bare function call statements like `HAL_Init();`
    if before.split_whitespace().count() == 1 && !stripped.contains("::") && has_semi {
        return None;
    }
    Some((short_name.to_string(), is_def))
}

fn parse_variable_decl(trimmed: &str) -> Option<(String, bool)> {
    if trimmed.contains('(') || trimmed.starts_with("using ") || trimmed.starts_with("return ") {
        return None;
    }
    let is_extern = trimmed.starts_with("extern ");
    let has_eq = trimmed.contains('=');
    let ends_semi = trimmed.ends_with(';');
    if !has_eq && !ends_semi {
        return None;
    }
    let lhs = trimmed.split('=').next()?.trim().trim_end_matches(';').trim();
    let tokens: Vec<&str> = lhs.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let first = tokens[0];
    if matches!(first, "public:" | "private:" | "protected:" | "case" | "goto" | "break" | "continue") {
        return None;
    }
    let last = tokens.last()?;
    let no_arr = last.split('[').next()?;
    let clean = no_arr.trim_start_matches(['*', '&']);
    let name = clean.rsplit("::").next()?;
    if !is_ident(name) || is_control_keyword(name) {
        return None;
    }
    Some((name.to_string(), !is_extern))
}

/// Generates a standard `compile_commands.json` database for clangd / LSP tooling.
pub fn generate_compile_commands(
    model: &mcu_engine::ProjectModel,
    target_name: Option<&str>,
) -> mcu_engine::McuResult<String> {
    let tgt = if let Some(name) = target_name {
        model.targets.iter().find(|t| t.name == name)
    } else {
        model.targets.first()
    }
    .ok_or_else(|| {
        mcu_engine::McuError::new(
            mcu_engine::ErrorCode::NotFound,
            mcu_engine::FailureStage::ProjectInspect,
            "Target not found for compile_commands.json generation.",
            false,
            "Open a valid project target first.",
        )
    })?;

    let dir = clean_display_path(Path::new(&model.base_dir));
    let mut entries = Vec::new();
    for f in &tgt.files {
        if f.excluded {
            continue;
        }
        let fp = Path::new(&f.resolved_path);
        let ext = fp
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "c" | "cpp" | "cc" | "cxx") {
            continue;
        }
        let is_cpp = matches!(ext.as_str(), "cpp" | "cc" | "cxx");
        let mut args = vec![if is_cpp { "arm-none-eabi-g++".to_string() } else { "arm-none-eabi-gcc".to_string() }];
        args.push(if is_cpp { "-std=c++17".to_string() } else { "-std=c99".to_string() });
        for d in tgt.defines.iter().chain(f.defines.iter()) {
            args.push(format!("-D{d}"));
        }
        for inc in tgt.include_paths.iter().chain(f.include_paths.iter()) {
            args.push(format!("-I{}", clean_display_path(Path::new(inc))));
        }
        let file_clean = clean_display_path(fp);
        args.push("-c".to_string());
        args.push(file_clean.clone());
        entries.push(serde_json::json!({
            "directory": dir,
            "file": file_clean,
            "arguments": args,
        }));
    }
    serde_json::to_string_pretty(&entries).map_err(|e| {
        mcu_engine::McuError::new(
            mcu_engine::ErrorCode::Internal,
            mcu_engine::FailureStage::ProjectInspect,
            e.to_string(),
            false,
            "Retry generating compile_commands.json.",
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_cpp_symbols_and_resolves_includes() {
        let dir = tempfile::tempdir().unwrap();
        let inc = dir.path().join("Inc");
        let src = dir.path().join("Src");
        std::fs::create_dir_all(&inc).unwrap();
        std::fs::create_dir_all(&src).unwrap();

        let header = inc.join("Controller.hpp");
        std::fs::write(
            &header,
            r#"#pragma once
#define MAX_TORQUE 10.0f
struct GainTable { float kp; };
class Controller {
public:
  void Update(float dt);
};
extern const float Klqr_gain_coefficient[2];
// void CommentedOut(void);
"#,
        )
        .unwrap();

        let cpp = src.join("Controller.cpp");
        std::fs::write(
            &cpp,
            r#"#include "Controller.hpp"
const float Klqr_gain_coefficient[2] = { 1.0f, 2.0f };
void Controller::Update(float dt) {
  if (dt > 0.0f) {
    return;
  }
}
"#,
        )
        .unwrap();

        let idx = CppIndex::build(
            dir.path(),
            &[cpp.to_string_lossy().into_owned()],
            &[inc.to_string_lossy().into_owned()],
        );
        assert_eq!(idx.file_count(), 2);

        // #include jump
        let inc_res = idx.goto(
            &cpp.to_string_lossy(),
            1,
            None,
            Some(r#"#include "Controller.hpp""#),
        );
        assert_eq!(inc_res.kind, "include");
        assert_eq!(inc_res.matches.len(), 1);
        assert!(inc_res.matches[0].file.ends_with("Controller.hpp"));

        // Function definition lookup from header declaration
        let fn_res = idx.goto(&header.to_string_lossy(), 6, Some("Update"), None);
        assert_eq!(fn_res.matches.len(), 2);
        assert!(fn_res.matches[0].is_definition);
        assert!(fn_res.matches[0].file.ends_with("Controller.cpp"));
        assert_eq!(fn_res.matches[0].line, 3);

        // Commented-out function must NOT be indexed
        assert!(!idx.symbols_by_name.contains_key("CommentedOut"));
        // Macro, struct, variable indexed
        assert!(idx.symbols_by_name.contains_key("MAX_TORQUE"));
        assert!(idx.symbols_by_name.contains_key("GainTable"));
        assert!(idx.symbols_by_name.contains_key("Klqr_gain_coefficient"));

        // Enum enumerators and namespace constants
        let extra = parse_cpp_file_symbols(
            "types.hpp",
            r#"enum ChassisState {
  CHASSIS_IDLE = 0,
  CHASSIS_LIFECYCLE_ACTIVE = 1,
};
namespace detail {
  const unsigned kBalanceEntryTicks = 100U;
}
"#,
        );
        let names: Vec<&str> = extra.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"CHASSIS_IDLE"));
        assert!(names.contains(&"CHASSIS_LIFECYCLE_ACTIVE"));
        assert!(names.contains(&"kBalanceEntryTicks"));
    }
}
