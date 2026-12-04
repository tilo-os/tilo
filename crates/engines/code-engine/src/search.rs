//! Project text search: find a string across every text file under the project
//! root, without the UI thread ever waiting for the filesystem. The platform
//! search lists what it finds (see `search_provider.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};

use crate::disk;

pub const MAX_HITS: usize = 5_000;

/// A no-match query must not be able to turn an arbitrarily huge checkout into
/// a forever-running background job. The result panel calls this out as a
/// partial search through its existing `truncated` state.
pub const MAX_FILES_SCANNED: usize = 100_000;

const MAX_DIRECTORY_ENTRIES: usize = 50_000;

const SEARCH_CHANNEL_BATCH_CAPACITY: usize = 8;

const BATCH: usize = 64;

/// Characters of context kept around a match in the preview line. Long minified
/// lines would otherwise blow out the results list.
const PREVIEW_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub needle: String,
    pub case_sensitive: bool,
    /// Match only where the needle stands alone as a word, so searching `fs`
    /// does not bury you in `offset`, `refs` and `fsync`.
    pub whole_word: bool,
}

impl Query {
    pub fn new(needle: &str) -> Self {
        Query {
            needle: needle.to_string(),
            case_sensitive: false,
            whole_word: false,
        }
    }

    pub fn case_sensitive(mut self, on: bool) -> Self {
        self.case_sensitive = on;
        self
    }

    pub fn whole_word(mut self, on: bool) -> Self {
        self.whole_word = on;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.needle.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    pub rel: String,
    pub line: usize,
    pub col: usize,
    pub len: usize,
    pub preview: String,
    pub preview_offset: usize,
}

#[derive(Debug)]
pub enum Msg {
    Hits(Vec<Hit>),
    Done { files: usize, truncated: bool },
}

pub struct Job {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    /// What stops the walk.
    #[must_use]
    pub fn canceller(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// The walk's next message, once it is sent; `None` once the walk has let go.
    pub fn wait_next(&mut self) -> Option<Msg> {
        self.rx.recv().ok()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub fn drain(&mut self) -> Vec<Msg> {
        let mut out = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            out.push(msg);
        }
        out
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub fn start(root: &Path, query: Query) -> Job {
    let (tx, rx) = std::sync::mpsc::sync_channel(SEARCH_CHANNEL_BATCH_CAPACITY);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let root = root.to_path_buf();
    let worker_query = query;
    let _ = std::thread::Builder::new()
        .name("code-editor-search".into())
        .spawn(move || {
            walk(&root, &worker_query, &worker_cancel, &mut |msg| {
                send_cancellable(&tx, msg, &worker_cancel)
            });
        });
    Job { rx, cancel }
}

fn send_cancellable(tx: &SyncSender<Msg>, mut msg: Msg, cancel: &AtomicBool) -> bool {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        match tx.try_send(msg) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(returned)) => {
                msg = returned;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
    }
}

/// The walk itself, factored out of the thread so tests can drive it
/// synchronously and assert on exactly the messages a real search emits.
///
/// `emit` returns `false` when the receiver is gone, which ends the walk — a
/// closed window must not keep a thread scanning a repository.
pub fn walk(root: &Path, query: &Query, cancel: &AtomicBool, emit: &mut dyn FnMut(Msg) -> bool) {
    let mut files = 0usize;
    let mut hits_total = 0usize;
    let mut batch: Vec<Hit> = Vec::with_capacity(BATCH);
    let mut truncated = false;

    if query.is_empty() {
        emit(Msg::Done {
            files: 0,
            truncated: false,
        });
        return;
    }

    // An explicit stack rather than recursion: a deep or symlink-looped tree
    // must not blow the worker's stack.
    let mut stack = vec![root.to_path_buf()];
    'walk: while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut dirs = Vec::new();
        let mut paths = Vec::new();
        for entry in entries.flatten() {
            if dirs.len().saturating_add(paths.len()) >= MAX_DIRECTORY_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || disk::is_ignored_dir(&name) {
                continue;
            }
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                dirs.push(entry.path());
            } else if ft.is_file() {
                paths.push(entry.path());
            }
        }
        paths.sort();
        dirs.sort();

        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if files >= MAX_FILES_SCANNED {
                truncated = true;
                break 'walk;
            }
            let Ok(loaded) = disk::load(&path) else {
                continue;
            };
            let text = loaded.text;
            files += 1;
            let rel = relative_display(root, &path);
            for (idx, line) in text.lines().enumerate() {
                for (col, len) in line_matches(line, query) {
                    let (preview, preview_offset) = clip_preview(line, col);
                    batch.push(Hit {
                        path: path.clone(),
                        rel: rel.clone(),
                        line: idx + 1,
                        col,
                        len,
                        preview,
                        preview_offset,
                    });
                    hits_total += 1;
                    if batch.len() >= BATCH && !emit(Msg::Hits(std::mem::take(&mut batch))) {
                        return;
                    }
                    if hits_total >= MAX_HITS {
                        truncated = true;
                        break 'walk;
                    }
                }
            }
        }
        for d in dirs.into_iter().rev() {
            stack.push(d);
        }
    }

    if !batch.is_empty() && !emit(Msg::Hits(batch)) {
        return;
    }
    emit(Msg::Done { files, truncated });
}

/// Every match of `query` in one line, as `(char_col, char_len)` pairs.
///
/// Columns are in *characters*, not bytes, because that is what the editor's
/// caret model and the CRDT's `Text` are addressed in — converting at the edges
/// here is what keeps a match on a line containing `é` from landing one column
/// off.
///
/// Matches do not overlap: after a hit, scanning resumes past its end, so
/// searching `aa` in `aaaa` finds two matches rather than three.
pub fn line_matches(line: &str, query: &Query) -> Vec<(usize, usize)> {
    if query.needle.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = if query.case_sensitive {
        line.chars().collect()
    } else {
        line.chars().flat_map(char::to_lowercase).collect()
    };
    let needle: Vec<char> = if query.case_sensitive {
        query.needle.chars().collect()
    } else {
        query.needle.chars().flat_map(char::to_lowercase).collect()
    };
    if !query.case_sensitive && hay.len() != line.chars().count() {
        return line_matches(
            line,
            &Query {
                case_sensitive: true,
                ..query.clone()
            },
        );
    }
    if needle.is_empty() || needle.len() > hay.len() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay.get(i..i + needle.len()) == Some(needle.as_slice())
            && (!query.whole_word || is_word_bounded(&hay, i, needle.len()))
        {
            out.push((i, needle.len()));
            i += needle.len();
            continue;
        }
        i += 1;
    }
    out
}

fn is_word_bounded(hay: &[char], start: usize, len: usize) -> bool {
    let before_ok = start == 0 || hay.get(start - 1).is_none_or(|&c| !is_word_char(c));
    let after = start + len;
    let after_ok = after >= hay.len() || hay.get(after).is_none_or(|&c| !is_word_char(c));
    before_ok && after_ok
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn clip_preview(line: &str, col: usize) -> (String, usize) {
    let chars: Vec<char> = line.chars().collect();
    // Drop leading indentation — every hit in a deeply nested block would
    // otherwise start with twenty spaces and no content.
    let indent = chars
        .iter()
        .take_while(|c| c.is_whitespace())
        .count()
        .min(col);
    let mut start = indent;
    if col - start > PREVIEW_LIMIT / 2 {
        start = col - PREVIEW_LIMIT / 2;
    }
    let end = (start + PREVIEW_LIMIT).min(chars.len());
    let preview: String = chars.get(start..end).unwrap_or(&[]).iter().collect();
    (preview, start)
}

pub fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).map_or_else(
        |_| path.to_string_lossy().to_string(),
        |p| p.to_string_lossy().to_string(),
    )
}

/// Summary of a project-wide find-and-replace pass.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ReplaceSummary {
    pub files_changed: usize,
    pub replacements: usize,
    pub changed_paths: Vec<String>,
}

/// Replace every match of `query` with `replacement` across all text files under `root`,
/// skipping ignored/VCS/binary files using the same rules as project search.
pub fn replace_in_project(root: &Path, query: &Query, replacement: &str) -> ReplaceSummary {
    let mut summary = ReplaceSummary::default();
    if query.is_empty() {
        return summary;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut matched_files: Vec<PathBuf> = Vec::new();
    walk(root, query, &cancel, &mut |msg| {
        if let Msg::Hits(hits) = msg {
            for hit in hits {
                if matched_files.last() != Some(&hit.path) && !matched_files.contains(&hit.path) {
                    matched_files.push(hit.path);
                }
            }
        }
        true
    });

    for path in matched_files {
        let Ok(loaded) = disk::load(&path) else {
            continue;
        };
        let (updated, count) = replace_text(&loaded.text, query, replacement);
        if count == 0 {
            continue;
        }
        if disk::save(&path, &updated, Some(&loaded.stamp)).is_ok() {
            summary.files_changed += 1;
            summary.replacements += count;
            summary.changed_paths.push(relative_display(root, &path));
        }
    }
    summary
}

/// Replace all matches of `query` in `text`, preserving original line endings.
#[must_use]
pub fn replace_text(text: &str, query: &Query, replacement: &str) -> (String, usize) {
    if query.is_empty() {
        return (text.to_owned(), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut total = 0usize;
    for chunk in text.split_inclusive('\n') {
        let (line_body, ending) = if let Some(stripped) = chunk.strip_suffix("\r\n") {
            (stripped, "\r\n")
        } else if let Some(stripped) = chunk.strip_suffix('\n') {
            (stripped, "\n")
        } else {
            (chunk, "")
        };
        let matches = line_matches(line_body, query);
        if matches.is_empty() {
            out.push_str(chunk);
            continue;
        }
        let chars: Vec<char> = line_body.chars().collect();
        let mut cursor = 0usize;
        for (col, len) in matches {
            for &ch in chars.get(cursor..col).unwrap_or(&[]) {
                out.push(ch);
            }
            out.push_str(replacement);
            cursor = col + len;
            total += 1;
        }
        for &ch in chars.get(cursor..).unwrap_or(&[]) {
            out.push(ch);
        }
        out.push_str(ending);
    }
    (out, total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(n: &str) -> Query {
        Query::new(n)
    }

    tilo_test_env::scenario! {
        fn search_matches_lines_walks_trees_and_stops_when_told;

        phase line_matches_use_character_columns_and_honour_query_options;
        {
            finds_every_occurrence_in_a_line();
            overlapping_matches_are_not_double_counted();
            case_insensitive_by_default_and_exact_when_asked();
            columns_are_characters_not_bytes();
            case_folding_that_changes_length_does_not_shift_columns();
            whole_word_rejects_substrings();
            an_empty_needle_matches_nothing();
        }

        phase tree_search_reports_source_hits_skips_non_source_and_clips_previews;
        {
            searches_the_tree_and_reports_file_line_and_column();
            build_output_and_vcs_directories_are_never_searched();
            binary_files_are_skipped();
            an_empty_query_finishes_immediately_without_walking();
            a_long_line_is_clipped_around_the_match();
        }

        phase search_walk_stops_on_cancel_or_closed_receiver_and_streams_in_background;
        {
            a_cancelled_walk_stops_early();
            a_dropped_receiver_ends_the_walk();
            the_background_job_streams_results_and_finishes();
        }
    }

    fn finds_every_occurrence_in_a_line() {
        assert_eq!(line_matches("foo bar foo", &q("foo")), vec![(0, 3), (8, 3)]);
    }

    fn overlapping_matches_are_not_double_counted() {
        assert_eq!(line_matches("aaaa", &q("aa")), vec![(0, 2), (2, 2)]);
    }

    fn case_insensitive_by_default_and_exact_when_asked() {
        assert_eq!(line_matches("Foo foo FOO", &q("foo")).len(), 3);
        assert_eq!(
            line_matches("Foo foo FOO", &q("foo").case_sensitive(true)),
            vec![(4, 3)]
        );
    }

    fn columns_are_characters_not_bytes() {
        // Each `é` is two bytes. A byte-indexed matcher would report column 8
        // for `x`; the caret model counts characters, so it must be 4.
        let line = "ééé x";
        assert_eq!(line_matches(line, &q("x")), vec![(4, 1)]);
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(chars[4], 'x');
    }

    fn case_folding_that_changes_length_does_not_shift_columns() {
        let line = "straße x";
        let hits = line_matches(line, &q("x"));
        assert_eq!(hits, vec![(7, 1)]);
        let chars: Vec<char> = line.chars().collect();
        assert_eq!(chars[7], 'x', "the reported column indexes the real char");
    }

    fn whole_word_rejects_substrings() {
        let line = "fs offset refs fs_read fs";
        assert_eq!(line_matches(line, &q("fs")).len(), 5);
        let whole = line_matches(line, &q("fs").whole_word(true));
        assert_eq!(whole.len(), 2, "only the standalone `fs` occurrences");
        assert_eq!(whole[0].0, 0);
        assert_eq!(whole[1].0, 23);
    }

    fn an_empty_needle_matches_nothing() {
        assert!(line_matches("anything", &q("")).is_empty());
        assert!(q("").is_empty());
    }

    fn run(root: &Path, query: &Query) -> (Vec<Hit>, Option<(usize, bool)>) {
        let cancel = AtomicBool::new(false);
        let mut hits = Vec::new();
        let mut done = None;
        walk(root, query, &cancel, &mut |msg| {
            match msg {
                Msg::Hits(h) => hits.extend(h),
                Msg::Done { files, truncated } => done = Some((files, truncated)),
            }
            true
        });
        (hits, done)
    }

    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::create_dir_all(r.join("target/debug")).unwrap();
        std::fs::create_dir_all(r.join(".git")).unwrap();
        std::fs::write(
            r.join("src/main.rs"),
            "fn main() {\n    let needle = 1;\n}\n",
        )
        .unwrap();
        std::fs::write(r.join("src/lib.rs"), "// no match here\n").unwrap();
        std::fs::write(r.join("README.md"), "the needle and the haystack\n").unwrap();
        // Both of these contain the needle but must never be searched.
        std::fs::write(r.join("target/debug/out.txt"), "needle\n").unwrap();
        std::fs::write(r.join(".git/COMMIT_EDITMSG"), "needle\n").unwrap();
        d
    }

    fn searches_the_tree_and_reports_file_line_and_column() {
        let d = fixture();
        let (hits, done) = run(d.path(), &q("needle"));
        assert_eq!(hits.len(), 2, "one in src/main.rs, one in README.md");

        let main_hit = hits.iter().find(|h| h.rel.ends_with("main.rs")).unwrap();
        assert_eq!(main_hit.line, 2, "line numbers are 1-based");
        assert_eq!(
            main_hit.col, 8,
            "column is the character index of the match"
        );
        assert_eq!(main_hit.len, 6);
        assert_eq!(Path::new(&main_hit.rel), Path::new("src/main.rs"));
        assert_eq!(
            main_hit.preview, "let needle = 1;",
            "the preview drops indentation but keeps the code"
        );

        let (files, truncated) = done.expect("the walk reports completion");
        assert_eq!(files, 3, "only the three real source files were read");
        assert!(!truncated);
    }

    fn build_output_and_vcs_directories_are_never_searched() {
        let d = fixture();
        let (hits, _) = run(d.path(), &q("needle"));
        for h in &hits {
            assert!(
                !h.rel.starts_with("target") && !h.rel.starts_with(".git"),
                "{} was searched but must be skipped",
                h.rel
            );
        }
        assert!(
            std::fs::read_to_string(d.path().join("target/debug/out.txt"))
                .unwrap()
                .contains("needle")
        );
    }

    fn binary_files_are_skipped() {
        let d = fixture();
        std::fs::write(d.path().join("src/blob.bin"), b"needle\x00\x01\x02").unwrap();
        let (hits, _) = run(d.path(), &q("needle"));
        assert!(
            hits.iter().all(|h| !h.rel.ends_with("blob.bin")),
            "a NUL-bearing file is not text and must not produce hits"
        );
    }

    fn a_cancelled_walk_stops_early() {
        let d = fixture();
        let cancel = AtomicBool::new(true); // cancelled before it starts
        let mut saw_any = false;
        walk(d.path(), &q("needle"), &cancel, &mut |_| {
            saw_any = true;
            true
        });
        assert!(!saw_any, "a cancelled walk emits nothing at all");
    }

    fn a_dropped_receiver_ends_the_walk() {
        let d = fixture();
        let cancel = AtomicBool::new(false);
        let mut calls = 0;
        walk(d.path(), &q("needle"), &cancel, &mut |_| {
            calls += 1;
            false
        });
        assert_eq!(calls, 1, "the walk stops at the first failed send");
    }

    fn the_background_job_streams_results_and_finishes() {
        let d = fixture();
        let mut job = start(d.path(), q("needle"));
        let mut hits = Vec::new();
        let mut finished = false;
        tilo_test_env::wait_until("the worker to report Done", || {
            for msg in job.drain() {
                match msg {
                    Msg::Hits(h) => hits.extend(h),
                    Msg::Done { .. } => finished = true,
                }
            }
            finished
        });
        assert_eq!(hits.len(), 2);
    }

    fn an_empty_query_finishes_immediately_without_walking() {
        let d = fixture();
        let (hits, done) = run(d.path(), &q(""));
        assert!(hits.is_empty());
        assert_eq!(done, Some((0, false)), "no file was even opened");
    }

    fn a_long_line_is_clipped_around_the_match() {
        let filler = "x".repeat(400);
        let line = format!("{filler}needle{filler}");
        let (preview, offset) = clip_preview(&line, 400);
        assert!(preview.chars().count() <= PREVIEW_LIMIT);
        assert!(preview.contains("needle"), "the match stays visible");
        assert_eq!(offset, 400 - PREVIEW_LIMIT / 2);
    }
}
