use mcu_engine::{ErrorCode, FailureStage, McuError, McuResult};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const MAX_DIFF_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitFileEntry {
    pub status: String,
    pub index_status: String,
    pub worktree_status: String,
    pub staged: bool,
    pub unstaged: bool,
    pub untracked: bool,
    pub path: String,
    pub resolved_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitBranchInfo {
    pub name: String,
    pub current: bool,
    pub upstream: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitSummary {
    pub hash: String,
    pub subject: String,
    pub author: String,
    pub relative_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitRefBadge {
    pub name: String,
    /// One of "head", "local", "remote", "tag".
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitGraphCommit {
    pub hash: String,
    pub full_hash: String,
    pub parents: Vec<String>,
    pub refs: Vec<GitRefBadge>,
    pub subject: String,
    pub author: String,
    pub relative_time: String,
    pub is_head: bool,
    pub is_incoming: bool,
    #[serde(default)]
    pub on_current_branch: bool,
    pub lane: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitDetail {
    pub hash: String,
    pub diff: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitStatusReport {
    pub is_repo: bool,
    pub root: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub is_submodule: bool,
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub unborn: bool,
    pub entries: Vec<GitFileEntry>,
    pub branches: Vec<GitBranchInfo>,
    pub recent_commits: Vec<GitCommitSummary>,
    #[serde(default)]
    pub graph: Vec<GitGraphCommit>,
    #[serde(default)]
    pub submodules: Vec<GitStatusReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub path: Option<String>,
    pub staged: bool,
    pub diff: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitCommitResult {
    pub hash: String,
    pub summary: String,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitBranchResult {
    pub branch: String,
    pub created: bool,
    pub output: String,
}

fn git_cmd(cwd: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-c").arg("core.quotepath=false").current_dir(cwd);
    mcu_engine::hide_console_window(&mut cmd);
    cmd
}

pub fn git_repo_root(dir: &Path) -> Option<PathBuf> {
    let target = if dir.is_file() { dir.parent()? } else { dir };
    let out = git_cmd(target)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

fn has_head(repo_root: &Path) -> bool {
    git_cmd(repo_root)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn validate_rel_path(raw: &str) -> McuResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Git file path cannot be empty.",
            false,
            "Select a file entry and retry.",
        ));
    }
    let norm = trimmed.replace('\\', "/");
    let p = Path::new(&norm);
    if p.is_absolute() || norm.starts_with('/') || norm.contains(':') {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Expected repository-relative path, got '{trimmed}'."),
            false,
            "Pass a path relative to the repository root.",
        ));
    }
    for comp in p.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProjectInspect,
                format!("Path traversal not allowed in git path '{trimmed}'."),
                false,
                "Pass a path inside the repository.",
            ));
        }
    }
    Ok(norm)
}

fn git_err(msg: impl Into<String>) -> McuError {
    McuError::new(
        ErrorCode::InvalidInput,
        FailureStage::ProjectInspect,
        msg.into(),
        false,
        "Inspect git status/output and retry.",
    )
}

fn parse_branch_header(line: &str) -> (String, Option<String>, u32, u32, bool) {
    // Examples:
    //   ## No commits yet on master
    //   ## master...origin/master [ahead 1, behind 2]
    //   ## feature/foo
    //   ## HEAD (no branch)
    let rest = line.strip_prefix("## ").unwrap_or(line).trim();
    if let Some(b) = rest.strip_prefix("No commits yet on ") {
        let name = b.split("...").next().unwrap_or(b).trim().to_string();
        return (name, None, 0, 0, true);
    }
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let main_part = if let Some((left, right)) = rest.split_once(" [") {
        let inside = right.trim_end_matches(']');
        for tok in inside.split(',') {
            let t = tok.trim();
            if let Some(n) = t.strip_prefix("ahead ") {
                ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = t.strip_prefix("behind ") {
                behind = n.trim().parse().unwrap_or(0);
            }
        }
        left.trim()
    } else {
        rest
    };
    if let Some((b, up)) = main_part.split_once("...") {
        (b.trim().to_string(), Some(up.trim().to_string()), ahead, behind, false)
    } else {
        (main_part.to_string(), None, ahead, behind, false)
    }
}

fn repo_display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn norm_repo_key(path: &Path) -> String {
    let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    canon
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn rel_display_path(base: &Path, sub: &Path) -> String {
    let base_c = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let sub_c = sub.canonicalize().unwrap_or_else(|_| sub.to_path_buf());
    if let Ok(rel) = sub_c.strip_prefix(&base_c) {
        let s = rel.to_string_lossy().replace('/', "\\");
        if !s.is_empty() {
            return s;
        }
    }
    sub.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
}

fn parse_ref_decorations(raw: &str, head_branch: &str) -> (Vec<GitRefBadge>, bool) {
    let mut badges = Vec::new();
    let mut is_head = false;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (badges, is_head);
    }
    for part in trimmed.split(',') {
        let tok = part.trim();
        if tok.is_empty() {
            continue;
        }
        if let Some(target) = tok.strip_prefix("HEAD -> ") {
            is_head = true;
            let name = target.trim().to_string();
            if !name.is_empty() {
                badges.push(GitRefBadge { name, kind: "head".into() });
            }
        } else if tok == "HEAD" {
            is_head = true;
            badges.push(GitRefBadge {
                name: if head_branch.is_empty() { "HEAD".into() } else { head_branch.to_string() },
                kind: "head".into(),
            });
        } else if let Some(tag) = tok.strip_prefix("tag: ") {
            let name = tag.trim().to_string();
            if !name.is_empty() {
                badges.push(GitRefBadge { name, kind: "tag".into() });
            }
        } else if tok.contains('/') && !tok.ends_with("/HEAD") {
            badges.push(GitRefBadge { name: tok.to_string(), kind: "remote".into() });
        } else if !tok.ends_with("/HEAD") {
            badges.push(GitRefBadge { name: tok.to_string(), kind: "local".into() });
        }
    }
    (badges, is_head)
}

fn fetch_graph_log(
    root: &Path,
    args: &[&str],
    head_branch: &str,
    head_full_hash: Option<&str>,
    current_branch_hashes: &std::collections::HashSet<String>,
    is_incoming: bool,
) -> Vec<GitGraphCommit> {
    let mut out_commits = Vec::new();
    let Ok(out) = git_cmd(root).args(args).output() else {
        return out_commits;
    };
    if !out.status.success() {
        return out_commits;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    for line in stdout.lines() {
        let mut parts = line.split('\x1f');
        let hash = parts.next().unwrap_or("").trim().to_string();
        if hash.is_empty() {
            continue;
        }
        let full_hash = parts.next().unwrap_or("").trim().to_string();
        let parents_raw = parts.next().unwrap_or("").trim();
        let parents: Vec<String> = if parents_raw.is_empty() {
            Vec::new()
        } else {
            parents_raw.split_whitespace().map(|s| s.to_string()).collect()
        };
        let refs_raw = parts.next().unwrap_or("");
        let subject = parts.next().unwrap_or("").to_string();
        let author = parts.next().unwrap_or("").to_string();
        let relative_time = parts.next().unwrap_or("").to_string();
        let (refs, ref_head) = parse_ref_decorations(refs_raw, head_branch);
        let is_head = !is_incoming
            && (ref_head || head_full_hash.is_some_and(|h| h == full_hash.as_str()));
        let on_current_branch = is_incoming || current_branch_hashes.contains(&full_hash);
        let lane = if is_incoming { 1 } else { 0 };
        out_commits.push(GitGraphCommit {
            hash,
            full_hash,
            parents,
            refs,
            subject,
            author,
            relative_time,
            is_head,
            is_incoming,
            on_current_branch,
            lane,
        });
    }
    out_commits
}

fn scan_nested_git_dirs(
    dir: &Path,
    depth: u8,
    root_key: &str,
    seen: &mut std::collections::HashSet<String>,
    out: &mut Vec<(PathBuf, bool)>,
) {
    if depth == 0 || out.len() >= 20 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= 20 {
            break;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            ".git" | "target" | "build" | "node_modules" | ".mcu-studio" | ".codegraph" | "objects" | "listings" | "debugconfig" | "rte" | ".vs"
        ) {
            continue;
        }
        let has_git = path.join(".git").exists();
        if has_git {
            let key = norm_repo_key(&path);
            if key != root_key && seen.insert(key) {
                out.push((path.clone(), false));
            }
        }
        scan_nested_git_dirs(&path, depth - 1, root_key, seen, out);
    }
}

fn discover_sub_repos(base_dir: &Path) -> Vec<(PathBuf, bool)> {
    let root_key = norm_repo_key(base_dir);
    let mut seen = std::collections::HashSet::new();
    let mut found: Vec<(PathBuf, bool)> = Vec::new();

    if base_dir.join(".git").exists() {
        if let Ok(out) = git_cmd(base_dir)
            .args(["--no-optional-locks", "submodule", "status", "--recursive"])
            .output()
        {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    let rest = line.trim_start_matches([' ', '-', '+', 'U']);
                    let mut toks = rest.split_whitespace();
                    let _sha = toks.next();
                    if let Some(sub_rel) = toks.next() {
                        let sub_path = base_dir.join(sub_rel.replace('/', "\\"));
                        if sub_path.is_dir() && sub_path.join(".git").exists() {
                            let key = norm_repo_key(&sub_path);
                            if key != root_key && seen.insert(key) {
                                found.push((sub_path, true));
                            }
                        }
                    }
                }
            }
        }
    }

    scan_nested_git_dirs(base_dir, 4, &root_key, &mut seen, &mut found);
    found.truncate(20);
    found.sort_by(|a, b| rel_display_path(base_dir, &a.0).cmp(&rel_display_path(base_dir, &b.0)));
    found
}

fn git_status_single(dir: &Path, parent_base: Option<&Path>, is_submodule: bool) -> GitStatusReport {
    let Some(root) = git_repo_root(dir) else {
        return GitStatusReport {
            is_repo: false,
            root: dir.to_string_lossy().into_owned(),
            name: repo_display_name(dir),
            rel_path: String::new(),
            is_submodule: false,
            branch: String::new(),
            upstream: None,
            ahead: 0,
            behind: 0,
            unborn: false,
            entries: Vec::new(),
            branches: Vec::new(),
            recent_commits: Vec::new(),
            graph: Vec::new(),
            submodules: Vec::new(),
        };
    };

    let mut branch = String::new();
    let mut upstream = None;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut unborn = !has_head(&root);
    let mut entries = Vec::new();

    if let Ok(out) = git_cmd(&root)
        .args(["status", "--porcelain=v1", "-b", "-uall"])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                if line.starts_with("## ") {
                    let (b, up, a, bh, ub) = parse_branch_header(line);
                    branch = b;
                    upstream = up;
                    ahead = a;
                    behind = bh;
                    if ub {
                        unborn = true;
                    }
                    continue;
                }
                if line.len() < 4 {
                    continue;
                }
                let bytes = line.as_bytes();
                let x = bytes[0] as char;
                let y = bytes[1] as char;
                let raw_path = line[3..].trim();
                let path = if let Some((_, new_p)) = raw_path.split_once(" -> ") {
                    new_p.trim().to_string()
                } else {
                    raw_path.to_string()
                };
                let untracked = x == '?' && y == '?';
                let staged = !untracked && x != ' ' && x != '?';
                let unstaged = untracked || (y != ' ' && y != '?');
                let status = format!("{x}{y}").trim().to_string();
                let resolved = root.join(path.replace('/', "\\")).to_string_lossy().into_owned();
                entries.push(GitFileEntry {
                    status,
                    index_status: x.to_string(),
                    worktree_status: y.to_string(),
                    staged,
                    unstaged,
                    untracked,
                    path,
                    resolved_path: resolved,
                });
            }
        }
    }

    let mut branches = Vec::new();
    if let Ok(out) = git_cmd(&root)
        .args(["branch", "--format=%(HEAD)\x1f%(refname:short)\x1f%(upstream:short)"])
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            for line in stdout.lines() {
                let mut parts = line.split('\x1f');
                let head = parts.next().unwrap_or("").trim();
                let name = parts.next().unwrap_or("").trim().to_string();
                let up = parts
                    .next()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if !name.is_empty() {
                    branches.push(GitBranchInfo {
                        name,
                        current: head == "*",
                        upstream: up,
                    });
                }
            }
        }
    }
    if branches.is_empty() && !branch.is_empty() {
        branches.push(GitBranchInfo {
            name: branch.clone(),
            current: true,
            upstream: upstream.clone(),
        });
    }

    let mut recent_commits = Vec::new();
    let mut graph = Vec::new();
    if !unborn {
        if let Ok(out) = git_cmd(&root)
            .args(["log", "-n", "10", "--format=%h\x1f%s\x1f%an\x1f%ar"])
            .output()
        {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    let mut parts = line.split('\x1f');
                    let hash = parts.next().unwrap_or("").to_string();
                    let subject = parts.next().unwrap_or("").to_string();
                    let author = parts.next().unwrap_or("").to_string();
                    let relative_time = parts.next().unwrap_or("").to_string();
                    if !hash.is_empty() {
                        recent_commits.push(GitCommitSummary {
                            hash,
                            subject,
                            author,
                            relative_time,
                        });
                    }
                }
            }
        }

        let head_full_hash = git_cmd(&root)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());

        let mut current_branch_hashes = std::collections::HashSet::new();
        if let Ok(out) = git_cmd(&root).args(["rev-list", "-n", "60", "HEAD"]).output() {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let h = line.trim();
                    if !h.is_empty() {
                        current_branch_hashes.insert(h.to_string());
                    }
                }
            }
        }

        let mut seen_hashes = std::collections::HashSet::new();
        if upstream.is_some() && behind > 0 {
            for c in fetch_graph_log(
                &root,
                &[
                    "log",
                    "HEAD..@{u}",
                    "-n",
                    "20",
                    "--format=%h\x1f%H\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ar",
                ],
                &branch,
                head_full_hash.as_deref(),
                &current_branch_hashes,
                true,
            ) {
                seen_hashes.insert(c.full_hash.clone());
                graph.push(c);
            }
        }
        for c in fetch_graph_log(
            &root,
            &[
                "log",
                "--all",
                "--topo-order",
                "-n",
                "60",
                "--format=%h\x1f%H\x1f%P\x1f%D\x1f%s\x1f%an\x1f%ar",
            ],
            &branch,
            head_full_hash.as_deref(),
            &current_branch_hashes,
            false,
        ) {
            if seen_hashes.insert(c.full_hash.clone()) {
                graph.push(c);
            }
        }
    }

    let rel_path = parent_base
        .map(|b| rel_display_path(b, &root))
        .unwrap_or_default();

    GitStatusReport {
        is_repo: true,
        name: repo_display_name(&root),
        root: root.to_string_lossy().into_owned(),
        rel_path,
        is_submodule,
        branch,
        upstream,
        ahead,
        behind,
        unborn,
        entries,
        branches,
        recent_commits,
        graph,
        submodules: Vec::new(),
    }
}

pub fn git_status(dir: &Path) -> GitStatusReport {
    let base_dir = if dir.is_file() {
        dir.parent().unwrap_or(dir)
    } else {
        dir
    };
    let mut primary = git_status_single(base_dir, None, false);
    let scan_root = if primary.is_repo {
        PathBuf::from(&primary.root)
    } else {
        base_dir.to_path_buf()
    };
    let subs = discover_sub_repos(&scan_root);
    primary.submodules = subs
        .into_iter()
        .map(|(sub_path, is_sub)| git_status_single(&sub_path, Some(&scan_root), is_sub))
        .filter(|r| r.is_repo)
        .collect();
    primary
}

pub fn git_commit_detail(dir: &Path, hash: &str) -> McuResult<GitCommitDetail> {
    let h = hash.trim();
    if h.len() < 4 || h.len() > 40 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            format!("Invalid commit hash: '{hash}'"),
            false,
            "Provide a 4-40 character hexadecimal commit hash.",
        ));
    }
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let out = git_cmd(&root)
        .args(["show", "--stat", "--patch", "--format=fuller", h])
        .output()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !out.status.success() {
        return Err(git_err(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let truncated = raw.len() > MAX_DIFF_BYTES;
    let diff = if truncated {
        let mut end = MAX_DIFF_BYTES;
        while !raw.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}\n... (commit diff truncated at 512 KB) ...", &raw[..end])
    } else {
        raw.into_owned()
    };
    Ok(GitCommitDetail {
        hash: h.to_string(),
        diff,
        truncated,
    })
}

pub fn git_stage(dir: &Path, files: &[String], all: bool) -> McuResult<()> {
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let mut cmd = git_cmd(&root);
    if all || files.is_empty() {
        cmd.args(["add", "-A"]);
    } else {
        cmd.args(["add", "--"]);
        for f in files {
            cmd.arg(validate_rel_path(f)?);
        }
    }
    let out = cmd.output().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !out.status.success() {
        return Err(git_err(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(())
}

pub fn git_unstage(dir: &Path, files: &[String], all: bool) -> McuResult<()> {
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let unborn = !has_head(&root);
    let mut cmd = git_cmd(&root);
    if unborn {
        cmd.args(["rm", "--cached", "-r", "--"]);
        if all || files.is_empty() {
            cmd.arg(".");
        } else {
            for f in files {
                cmd.arg(validate_rel_path(f)?);
            }
        }
    } else {
        cmd.args(["reset", "HEAD"]);
        if !all && !files.is_empty() {
            cmd.arg("--");
            for f in files {
                cmd.arg(validate_rel_path(f)?);
            }
        }
    }
    let out = cmd.output().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if unborn && stderr.contains("did not match any files") {
            return Ok(());
        }
        return Err(git_err(stderr));
    }
    Ok(())
}

pub fn git_discard(dir: &Path, file: &str, untracked: bool) -> McuResult<()> {
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let rel = validate_rel_path(file)?;
    if untracked {
        let full = root.join(rel.replace('/', "\\"));
        let canon_root = root.canonicalize().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        let canon_full = full.canonicalize().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        if !canon_full.starts_with(&canon_root) || canon_full == canon_root {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::ProjectInspect,
                "Refusing to delete path outside repository root.",
                false,
                "Check the file path and retry.",
            ));
        }
        if canon_full.is_dir() {
            std::fs::remove_dir_all(&canon_full)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        } else {
            std::fs::remove_file(&canon_full)
                .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
        }
        return Ok(());
    }
    let out = git_cmd(&root)
        .args(["checkout", "--", &rel])
        .output()
        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !out.status.success() {
        return Err(git_err(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(())
}

pub fn git_commit(dir: &Path, message: &str, amend: bool) -> McuResult<GitCommitResult> {
    let msg = message.trim();
    if msg.is_empty() {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Commit message cannot be empty.",
            false,
            "Enter a commit message before committing.",
        ));
    }
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let mut cmd = git_cmd(&root);
    cmd.arg("commit");
    if amend {
        cmd.arg("--amend");
    }
    cmd.args(["-m", msg]);
    let out = cmd.output().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let combined = format!("{stdout}{stderr}").trim().to_string();
    if !out.status.success() {
        return Err(git_err(if combined.is_empty() {
            "git commit failed.".to_string()
        } else {
            combined
        }));
    }
    let hash = git_cmd(&root)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let summary = msg.lines().next().unwrap_or(msg).to_string();
    Ok(GitCommitResult {
        hash,
        summary,
        output: combined,
    })
}

pub fn git_diff(dir: &Path, file: Option<&str>, staged: bool) -> McuResult<GitDiffResult> {
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let rel_opt = match file.map(str::trim).filter(|s| !s.is_empty()) {
        Some(f) => Some(validate_rel_path(f)?),
        None => None,
    };

    // Synthetic unified diff for untracked files when viewing working tree diff
    if !staged {
        if let Some(ref rel) = rel_opt {
            let tracked = git_cmd(&root)
                .args(["ls-files", "--error-unmatch", "--", rel])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if !tracked {
                let full = root.join(rel.replace('/', "\\"));
                if full.is_file() {
                    let bytes = std::fs::read(&full)
                        .map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
                    if bytes.iter().take(1024).any(|&b| b == 0) {
                        return Ok(GitDiffResult {
                            path: rel_opt.clone(),
                            staged: false,
                            diff: format!("--- /dev/null\n+++ b/{rel}\n(binary file, {} bytes)\n", bytes.len()),
                            truncated: false,
                        });
                    }
                    let text = String::from_utf8_lossy(&bytes);
                    let lines: Vec<&str> = text.lines().collect();
                    let mut diff = format!("--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1,{} @@\n", lines.len());
                    let mut truncated = false;
                    for l in lines {
                        if diff.len() + l.len() + 2 > MAX_DIFF_BYTES {
                            truncated = true;
                            break;
                        }
                        diff.push('+');
                        diff.push_str(l);
                        diff.push('\n');
                    }
                    return Ok(GitDiffResult {
                        path: rel_opt,
                        staged: false,
                        diff,
                        truncated,
                    });
                }
            }
        }
    }

    let mut cmd = git_cmd(&root);
    cmd.arg("diff");
    if staged {
        cmd.arg("--cached");
    }
    if let Some(ref rel) = rel_opt {
        cmd.args(["--", rel]);
    }
    let out = cmd.output().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    if !out.status.success() {
        return Err(git_err(String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let truncated = raw.len() > MAX_DIFF_BYTES;
    let diff = if truncated {
        let mut end = MAX_DIFF_BYTES;
        while !raw.is_char_boundary(end) && end > 0 {
            end -= 1;
        }
        format!("{}\n... (diff truncated at 512 KB) ...", &raw[..end])
    } else {
        raw.into_owned()
    };
    Ok(GitDiffResult {
        path: rel_opt,
        staged,
        diff,
        truncated,
    })
}

pub fn git_checkout_branch(dir: &Path, branch: &str, create: bool) -> McuResult<GitBranchResult> {
    let b = branch.trim();
    if b.is_empty() || b.starts_with('-') {
        return Err(McuError::new(
            ErrorCode::InvalidInput,
            FailureStage::ProjectInspect,
            "Invalid branch name.",
            false,
            "Provide a valid Git branch name.",
        ));
    }
    let root = git_repo_root(dir).ok_or_else(|| git_err("Directory is not a Git repository."))?;
    let valid = git_cmd(&root)
        .args(["check-ref-format", "--branch", b])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !valid {
        return Err(git_err(format!("'{b}' is not a valid branch name.")));
    }
    let mut cmd = git_cmd(&root);
    cmd.arg("checkout");
    if create {
        cmd.arg("-b");
    }
    cmd.arg(b);
    let out = cmd.output().map_err(|e| McuError::io(FailureStage::ProjectInspect, e))?;
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
    .trim()
    .to_string();
    if !out.status.success() {
        return Err(git_err(if combined.is_empty() {
            format!("Failed to checkout branch '{b}'.")
        } else {
            combined
        }));
    }
    Ok(GitBranchResult {
        branch: b.to_string(),
        created: create,
        output: combined,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_repo(dir: &Path) {
        for args in [
            vec!["init"],
            vec!["config", "user.name", "Test User"],
            vec!["config", "user.email", "test@example.com"],
            vec!["config", "core.autocrlf", "false"],
        ] {
            let st = Command::new("git").args(args).current_dir(dir).status().unwrap();
            assert!(st.success());
        }
    }

    #[test]
    fn full_git_lifecycle_including_unborn_unstage() {
        let dir = tempfile::tempdir().unwrap();
        init_repo(dir.path());

        std::fs::write(dir.path().join("main.c"), "int a = 1;\n").unwrap();
        let st0 = git_status(dir.path());
        assert!(st0.is_repo);
        assert!(st0.unborn);
        assert_eq!(st0.entries.len(), 1);
        assert!(st0.entries[0].untracked);

        // Synthetic diff for untracked file
        let d_untracked = git_diff(dir.path(), Some("main.c"), false).unwrap();
        assert!(d_untracked.diff.contains("+int a = 1;"));

        // Stage and unstage on unborn repo (must use git rm --cached)
        git_stage(dir.path(), &["main.c".into()], false).unwrap();
        let st1 = git_status(dir.path());
        assert!(st1.entries[0].staged);
        git_unstage(dir.path(), &["main.c".into()], false).unwrap();
        let st2 = git_status(dir.path());
        assert!(st2.entries[0].untracked);

        // Stage and commit
        git_stage(dir.path(), &[], true).unwrap();
        let c1 = git_commit(dir.path(), "initial commit", false).unwrap();
        assert!(!c1.hash.is_empty());
        let init_branch = git_status(dir.path()).branch;

        // Modify, diff, discard
        std::fs::write(dir.path().join("main.c"), "int a = 2;\n").unwrap();
        let d_mod = git_diff(dir.path(), Some("main.c"), false).unwrap();
        assert!(d_mod.diff.contains("-int a = 1;"));
        assert!(d_mod.diff.contains("+int a = 2;"));
        git_discard(dir.path(), "main.c", false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("main.c")).unwrap(), "int a = 1;\n");

        // Create branch and switch back
        git_checkout_branch(dir.path(), "feat/test", true).unwrap();
        assert_eq!(git_status(dir.path()).branch, "feat/test");
        git_checkout_branch(dir.path(), &init_branch, false).unwrap();
        assert_eq!(git_status(dir.path()).branch, init_branch);
    }

    #[test]
    fn discovers_nested_repo_graph_and_commit_detail() {
        let dir = tempfile::tempdir().unwrap();
        init_repo(dir.path());
        std::fs::write(dir.path().join("root.c"), "int r = 1;\n").unwrap();
        git_stage(dir.path(), &[], true).unwrap();
        let rc = git_commit(dir.path(), "root init", false).unwrap();

        let main_branch = git_status(dir.path()).branch;
        git_checkout_branch(dir.path(), "feat/side", true).unwrap();
        std::fs::write(dir.path().join("side.c"), "int s = 3;\n").unwrap();
        git_stage(dir.path(), &[], true).unwrap();
        let side_c = git_commit(dir.path(), "side commit", false).unwrap();
        git_checkout_branch(dir.path(), &main_branch, false).unwrap();

        let sub = dir.path().join("third_party").join("sub_lib");
        std::fs::create_dir_all(&sub).unwrap();
        init_repo(&sub);
        std::fs::write(sub.join("lib.c"), "int l = 2;\n").unwrap();
        git_stage(&sub, &[], true).unwrap();
        let sc = git_commit(&sub, "sub init", false).unwrap();

        let report = git_status(dir.path());
        assert!(report.is_repo);
        assert!(!report.graph.is_empty());
        assert!(report.graph.iter().any(|c| c.hash == rc.hash && c.is_head && c.on_current_branch));
        assert!(report.graph.iter().any(|c| c.hash == side_c.hash && !c.on_current_branch && !c.parents.is_empty()));
        assert_eq!(report.submodules.len(), 1);
        assert_eq!(report.submodules[0].name, "sub_lib");
        assert!(report.submodules[0].rel_path.contains("sub_lib"));
        assert!(report.submodules[0].graph.iter().any(|c| c.hash == sc.hash));

        let detail = git_commit_detail(dir.path(), &rc.hash).unwrap();
        assert!(detail.diff.contains("root init"));
        assert!(detail.diff.contains("+int r = 1;"));
    }
}
