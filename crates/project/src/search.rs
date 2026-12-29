use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchOptions {
    pub query: String,
    #[serde(default = "default_file_types")]
    pub file_types: String,
    #[serde(default = "default_look_in")]
    pub look_in: String,
    #[serde(default = "default_true")]
    pub include_subfolders: bool,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default)]
    pub whole_word: bool,
    #[serde(default)]
    pub use_regex: bool,
    #[serde(default = "default_max_matches")]
    pub max_matches: usize,
}

fn default_file_types() -> String {
    "*.*".into()
}
fn default_look_in() -> String {
    "current_project".into()
}
fn default_true() -> bool {
    true
}
fn default_max_matches() -> usize {
    1000
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchMatch {
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub length: usize,
    pub line_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchResult {
    pub header: String,
    pub footer: String,
    pub matches: Vec<SearchMatch>,
    pub matching_lines: usize,
    pub matching_files: usize,
    pub total_files_searched: usize,
    pub truncated: bool,
}

const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SKIP_DIRS: &[&str] = &[".git", "target", ".mcu-studio", "node_modules", ".vs"];

fn clean_display_path(p: &Path) -> String {
    let s = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    s.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_string()
}

fn glob_match_ci(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn matches_file_types(path: &Path, file_types: &str) -> bool {
    let trimmed = file_types.trim();
    if trimmed.is_empty() || trimmed == "*.*" || trimmed == "*" {
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    trimmed
        .split([';', ','])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .any(|pat| {
            if pat == "*.*" || pat == "*" {
                true
            } else {
                glob_match_ci(pat, name)
            }
        })
}

pub fn collect_folder_files(
    dir: &Path,
    recursive: bool,
    file_types: &str,
    max_files: usize,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk_folder(dir, recursive, file_types, max_files, &mut seen, &mut out);
    out
}

fn walk_folder(
    dir: &Path,
    recursive: bool,
    file_types: &str,
    max_files: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<PathBuf>,
) {
    if out.len() >= max_files || !dir.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= max_files {
            break;
        }
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                let is_skip = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| SKIP_DIRS.iter().any(|s| n.eq_ignore_ascii_case(s)));
                if !is_skip {
                    walk_folder(&path, true, file_types, max_files, seen, out);
                }
            }
        } else if path.is_file() && matches_file_types(&path, file_types) {
            let key = clean_display_path(&path).to_ascii_lowercase();
            if seen.insert(key) {
                out.push(path);
            }
        }
    }
}

pub fn search_files(opts: &SearchOptions, files: &[PathBuf]) -> McuResult<SearchResult> {
    if opts.query.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Search query cannot be empty.",
            false,
            "Enter text or regex pattern in 'Find what'.",
        ));
    }

    let core_pat = if opts.use_regex {
        opts.query.clone()
    } else {
        regex::escape(&opts.query)
    };
    let final_pat = if opts.whole_word {
        format!(r"\b(?:{core_pat})\b")
    } else {
        core_pat
    };

    let re = RegexBuilder::new(&final_pat)
        .case_insensitive(!opts.match_case)
        .build()
        .map_err(|e| {
            McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Invalid search pattern: {e}"),
                false,
                "Check regular expression syntax or disable 'Regular expression'.",
            )
        })?;

    let cap = opts.max_matches.clamp(1, 5000);
    let mut matches: Vec<SearchMatch> = Vec::new();
    let mut matching_files = HashSet::new();
    let mut total_files_searched = 0usize;
    let mut truncated = false;

    for path in files {
        if !path.is_file() || !matches_file_types(path, &opts.file_types) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        if meta.len() > MAX_SEARCH_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if bytes.iter().take(512).any(|&b| b == 0) {
            continue;
        }
        total_files_searched += 1;
        let text = String::from_utf8_lossy(&bytes);
        let display_file = clean_display_path(path);

        for (idx, line_str) in text.lines().enumerate() {
            if let Some(m) = re.find(line_str) {
                let col_chars = line_str[..m.start()].chars().count() + 1;
                let len_chars = line_str[m.start()..m.end()].chars().count();
                matches.push(SearchMatch {
                    file: display_file.clone(),
                    line: idx + 1,
                    column: col_chars,
                    length: len_chars,
                    line_text: line_str.to_string(),
                });
                matching_files.insert(display_file.clone());
                if matches.len() >= cap {
                    truncated = true;
                    break;
                }
            }
        }
        if truncated {
            break;
        }
    }

    let matching_lines = matches.len();
    let matching_file_count = matching_files.len();

    let mut flags = Vec::new();
    if opts.include_subfolders && opts.look_in == "project_folder" {
        flags.push("Subfolders");
    }
    if opts.match_case {
        flags.push("Match case");
    }
    if opts.whole_word {
        flags.push("Whole word");
    }
    if opts.use_regex {
        flags.push("Regular expression");
    }
    let look_label = match opts.look_in.as_str() {
        "current_document" => "Current Document",
        "open_documents" => "All Open Documents",
        "project_folder" => "Project Folder",
        _ => "Current Project",
    };
    let ft_label = if opts.file_types.trim().is_empty() {
        "*.*"
    } else {
        opts.file_types.trim()
    };
    let flag_part = if flags.is_empty() {
        String::new()
    } else {
        format!("{}, ", flags.join(", "))
    };
    let header = format!(
        "Find all \"{}\", {}{}, \"{}\"",
        opts.query, flag_part, look_label, ft_label
    );
    let mut footer = format!(
        "Matching lines: {matching_lines}    Matching files: {matching_file_count}    Total files searched: {total_files_searched}"
    );
    if truncated {
        footer.push_str(&format!("    (truncated at {cap} matches)"));
    }

    Ok(SearchResult {
        header,
        footer,
        matches,
        matching_lines,
        matching_files: matching_file_count,
        total_files_searched,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_with_keil_options_and_formats_output() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("ctrl.cpp");
        let f2 = dir.path().join("ctrl.h");
        let f3 = dir.path().join("notes.txt");
        std::fs::write(&f1, "void ControlLoop()\n{\n  control_tick++;\n  ControlLoop();\n}\n").unwrap();
        std::fs::write(&f2, "void ControlLoop(void);\nint ControlLoopEx(void);\n").unwrap();
        std::fs::write(&f3, "ControlLoop in docs\n").unwrap();

        let opts = SearchOptions {
            query: "ControlLoop".into(),
            file_types: "*.c;*.cpp;*.h".into(),
            look_in: "current_project".into(),
            include_subfolders: false,
            match_case: true,
            whole_word: true,
            use_regex: false,
            max_matches: 100,
        };
        let files = vec![f1.clone(), f2.clone(), f3.clone()];
        let res = search_files(&opts, &files).unwrap();
        assert_eq!(res.matching_lines, 3);
        assert_eq!(res.matching_files, 2);
        assert_eq!(res.total_files_searched, 2);
        assert!(res.header.starts_with(r#"Find all "ControlLoop", Match case, Whole word, Current Project, "*.c;*.cpp;*.h""#));
        assert!(res.footer.contains("Matching lines: 3"));
        assert!(res.footer.contains("Matching files: 2"));
        assert!(res.footer.contains("Total files searched: 2"));

        // Regex search
        let re_opts = SearchOptions {
            query: r"Control\w+\(".into(),
            file_types: "*.h".into(),
            look_in: "project_folder".into(),
            include_subfolders: true,
            match_case: true,
            whole_word: false,
            use_regex: true,
            max_matches: 100,
        };
        let re_res = search_files(&re_opts, &files).unwrap();
        assert_eq!(re_res.matching_lines, 2);
        assert_eq!(re_res.matching_files, 1);
    }
}
