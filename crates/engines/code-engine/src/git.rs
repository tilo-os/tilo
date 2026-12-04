//! Git status and per-file diff hunks for the code editor.
//!
//! Runs `git` against the project folder when it is a git repository, and
//! degrades cleanly (`is_repo: false` / empty hunks) when the folder is not
//! tracked by git or `git` is unavailable.

use std::path::Path;
use std::process::Command;

use serde::Serialize;

/// Repository status summary for the project sidebar and status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RepoStatus {
    pub is_repo: bool,
    pub branch: String,
    pub ahead: usize,
    pub behind: usize,
    pub files: Vec<FileStatus>,
}

/// One changed file in `git status --porcelain=v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileStatus {
    /// Path relative to the repository root (forward slashes).
    pub path: String,
    /// Compact status code: `M`, `A`, `D`, `R`, `?`, or `U`.
    pub status: String,
}

/// Per-file diff summary for gutter indicators and jump-to-change navigation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct FileDiff {
    pub added: usize,
    pub deleted: usize,
    pub hunks: Vec<DiffHunk>,
}

/// One changed hunk in a file, with 0-based line number for direct `reveal_line`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiffHunk {
    /// `added`, `modified`, or `deleted`.
    pub kind: String,
    /// 0-based line index in the working tree file.
    pub line: usize,
    /// Number of affected lines in the hunk.
    pub count: usize,
    /// Short preview of the hunk's first changed line.
    pub summary: String,
}

/// Query `git status --porcelain=v1 -b` for `root`.
#[must_use]
pub fn status(root: &Path) -> RepoStatus {
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain=v1", "-b", "--untracked-files=normal"])
        .output()
    else {
        return RepoStatus::default();
    };
    if !output.status.success() {
        return RepoStatus::default();
    }
    parse_porcelain_status(&String::from_utf8_lossy(&output.stdout))
}

/// Query `git diff --unified=0 -- <path>` for `file` inside `root`.
#[must_use]
pub fn diff_file(root: &Path, file: &Path) -> FileDiff {
    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--unified=0", "--no-color", "--"])
        .arg(file)
        .output()
    else {
        return FileDiff::default();
    };
    if !output.status.success() {
        return FileDiff::default();
    }
    parse_unified_diff(&String::from_utf8_lossy(&output.stdout))
}

/// Parse `git status --porcelain=v1 -b` output.
#[must_use]
pub fn parse_porcelain_status(raw: &str) -> RepoStatus {
    let mut result = RepoStatus {
        is_repo: true,
        ..RepoStatus::default()
    };
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            parse_branch_header(rest, &mut result);
            continue;
        }
        let (Some(code), Some(path_raw)) = (line.get(..2), line.get(3..)) else {
            continue;
        };
        let mut path = path_raw.trim();
        if let Some((_, renamed)) = path.rsplit_once(" -> ") {
            path = renamed;
        }
        let path = path.trim_matches('"').to_owned();
        let status = classify_porcelain(code).to_owned();
        result.files.push(FileStatus { path, status });
    }
    result
}

fn parse_branch_header(rest: &str, out: &mut RepoStatus) {
    let (head, tracking) = match rest.split_once(" [") {
        Some((h, t)) => (h, Some(t)),
        None => (rest, None),
    };
    let branch = head
        .strip_prefix("No commits yet on ")
        .or_else(|| head.strip_prefix("Initial commit on "))
        .unwrap_or(head);
    let branch = branch.split("...").next().unwrap_or(branch).trim();
    out.branch = branch.to_owned();

    if let Some(meta) = tracking {
        let meta = meta.trim_end_matches(']');
        for part in meta.split(", ") {
            if let Some(n) = part.strip_prefix("ahead ") {
                out.ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                out.behind = n.trim().parse().unwrap_or(0);
            }
        }
    }
}

fn classify_porcelain(code: &str) -> &'static str {
    if code == "??" {
        "?"
    } else if code.contains('U') || code == "AA" || code == "DD" {
        "U"
    } else if code.contains('R') {
        "R"
    } else if code.contains('D') {
        "D"
    } else if code.contains('A') {
        "A"
    } else {
        "M"
    }
}

/// Parse `git diff --unified=0` output into structured hunks.
#[must_use]
pub fn parse_unified_diff(raw: &str) -> FileDiff {
    let mut diff = FileDiff::default();
    let mut current: Option<DiffHunk> = None;

    for line in raw.lines() {
        if let Some(header) = line.strip_prefix("@@ ") {
            if let Some(hunk) = current.take() {
                diff.hunks.push(hunk);
            }
            if let Some((old_count, new_start, new_count)) = parse_hunk_header(header) {
                let kind = if old_count == 0 {
                    "added"
                } else if new_count == 0 {
                    "deleted"
                } else {
                    "modified"
                };
                let zero_line = new_start.saturating_sub(1);
                let count = if new_count > 0 { new_count } else { old_count };
                current = Some(DiffHunk {
                    kind: kind.to_owned(),
                    line: zero_line,
                    count,
                    summary: String::new(),
                });
            }
            continue;
        }
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if let Some(added) = line.strip_prefix('+') {
            diff.added += 1;
            if let Some(hunk) = current.as_mut()
                && hunk.summary.is_empty()
            {
                hunk.summary = format!("+ {}", added.trim());
            }
        } else if let Some(deleted) = line.strip_prefix('-') {
            diff.deleted += 1;
            if let Some(hunk) = current.as_mut()
                && hunk.summary.is_empty()
            {
                hunk.summary = format!("- {}", deleted.trim());
            }
        }
    }
    if let Some(hunk) = current {
        diff.hunks.push(hunk);
    }
    diff
}

fn parse_hunk_header(header: &str) -> Option<(usize, usize, usize)> {
    let (range, _) = header.split_once(" @@")?;
    let mut parts = range.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let (_, old_count) = parse_range_pair(old_part)?;
    let (new_start, new_count) = parse_range_pair(new_part)?;
    Some((old_count, new_start, new_count))
}

fn parse_range_pair(spec: &str) -> Option<(usize, usize)> {
    match spec.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((spec.parse().ok()?, 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_branch_and_files() {
        let sample = "## main...origin/main [ahead 2, behind 1]\n M src/lib.rs\n?? notes.md\nA  src/new.rs\nR  old.rs -> src/renamed.rs\n";
        let st = parse_porcelain_status(sample);
        assert!(st.is_repo);
        assert_eq!(st.branch, "main");
        assert_eq!(st.ahead, 2);
        assert_eq!(st.behind, 1);
        assert_eq!(st.files.len(), 4);
        assert_eq!(st.files[0].path, "src/lib.rs");
        assert_eq!(st.files[0].status, "M");
        assert_eq!(st.files[1].status, "?");
        assert_eq!(st.files[2].status, "A");
        assert_eq!(st.files[3].path, "src/renamed.rs");
        assert_eq!(st.files[3].status, "R");
    }

    #[test]
    fn parses_unified_diff_hunks() {
        let sample = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,0 +6,2 @@
+let a = 1;
+let b = 2;
@@ -12 +14 @@
-let old = 0;
+let new = 1;
@@ -20,2 +21,0 @@
-gone1();
-gone2();
";
        let d = parse_unified_diff(sample);
        assert_eq!(d.added, 3);
        assert_eq!(d.deleted, 3);
        assert_eq!(d.hunks.len(), 3);
        assert_eq!(d.hunks[0].kind, "added");
        assert_eq!(d.hunks[0].line, 5);
        assert_eq!(d.hunks[0].count, 2);
        assert_eq!(d.hunks[0].summary, "+ let a = 1;");
        assert_eq!(d.hunks[1].kind, "modified");
        assert_eq!(d.hunks[1].line, 13);
        assert_eq!(d.hunks[2].kind, "deleted");
        assert_eq!(d.hunks[2].line, 20);
        assert_eq!(d.hunks[2].count, 2);
    }
}
