//! A workspace's files, found by their names and by what their text holds.
//!
//! A computer's Files are found by a walk of its disk ([`super::files`]). A
//! page has no disk to walk: a workspace's files are its Files record, the
//! tree every member holds, and their content is what the page asked the
//! workspace for. The host hands this source the tree as it last read it, and
//! the words of each file whose content it holds; a file whose content has not
//! arrived is still found by its name.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use tilo_ui_base::text_match::{FieldWeight, ListIndex, fold_search_text};
use ui::search::system::{MAX_PROVIDER_SCORE, ResourceKind, provider_score};

use crate::model::{Hit, Source, Target};

/// One file of a workspace's tree, as a row names and opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeFile {
    /// The node of the tree it is, so a row stands for the file it names.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// Where it is in the workspace, as the window lists it (`docs/plan.md`).
    pub path: String,
    /// The content its bytes are, by hash; none for a folder.
    pub hash: Option<String>,
    pub folder: bool,
    /// How large it is, in bytes.
    pub size: u64,
}

/// The app that keeps a workspace's tree: the folder a row opens it at.
use ui::apps::FILE_EXPLORER as FILES_APP;

/// The most rows one query offers.
const MAX_ROWS: usize = 64;
/// A file found by what its text holds, not by its name: still a match, below
/// any named one.
const TEXT_SCORE: i32 = 12;

#[derive(Default)]
struct TreeSnapshot {
    files: Vec<TreeFile>,
    by_hash: HashMap<String, Vec<usize>>,
    ranker: ListIndex,
}

impl TreeSnapshot {
    fn new(files: Vec<TreeFile>) -> Self {
        let mut by_hash: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, file) in files.iter().enumerate() {
            if let Some(hash) = &file.hash {
                by_hash.entry(hash.clone()).or_default().push(idx);
            }
        }
        Self {
            files,
            by_hash,
            ranker: ListIndex::default(),
        }
    }
}

fn gram_key(bytes: &[u8]) -> u32 {
    bytes.iter().enumerate().fold(
        u32::try_from(bytes.len()).unwrap_or(0) << 24,
        |k, (i, &b)| k | (u32::from(b) << i.saturating_mul(8)),
    )
}

#[derive(Default)]
struct TextBodies {
    by_hash: HashMap<String, (usize, Arc<str>)>,
    hashes: Vec<Option<String>>,
    dead: usize,
    grams: HashMap<u32, Vec<usize>>,
}

impl TextBodies {
    fn index_grams(grams: &mut HashMap<u32, Vec<usize>>, id: usize, bytes: &[u8]) {
        let mut seen = HashSet::new();
        for n in 1..=3 {
            for w in bytes.windows(n) {
                let key = gram_key(w);
                if seen.insert(key) {
                    grams.entry(key).or_default().push(id);
                }
            }
        }
    }

    fn rebuild(&mut self) {
        self.grams.clear();
        self.hashes.clear();
        self.dead = 0;
        for (hash, (id, text)) in &mut self.by_hash {
            *id = self.hashes.len();
            self.hashes.push(Some(hash.clone()));
            Self::index_grams(&mut self.grams, *id, text.as_bytes());
        }
    }

    fn insert(&mut self, hash: String, folded: Arc<str>) {
        if let Some((prev_id, prev_text)) = self.by_hash.get(&hash) {
            if *prev_text == folded {
                return;
            }
            if let Some(cell) = self.hashes.get_mut(*prev_id) {
                *cell = None;
            }
            self.dead = self.dead.saturating_add(1);
        }
        let id = self.hashes.len();
        self.hashes.push(Some(hash.clone()));
        Self::index_grams(&mut self.grams, id, folded.as_bytes());
        self.by_hash.insert(hash, (id, folded));
        if self.dead > 1024 && self.dead > self.by_hash.len() {
            self.rebuild();
        }
    }

    fn candidate_ids(&self, needle: &str) -> Option<&[usize]> {
        let bytes = needle.as_bytes();
        let mut best: Option<&[usize]> = None;
        for w in bytes.windows(bytes.len().clamp(1, 3)) {
            let list = self.grams.get(&gram_key(w))?.as_slice();
            if best.is_none_or(|cur| list.len() < cur.len()) {
                best = Some(list);
            }
        }
        best
    }
}

/// The files of one workspace's tree, and the words of those whose content
/// the host holds.
pub struct TreeFiles {
    /// What a row says its file is of: the workspace's name as the shell shows
    /// it, never the id its records are kept by.
    workspace: RwLock<String>,
    files: RwLock<Arc<TreeSnapshot>>,
    /// The words of each file, by content hash.
    texts: RwLock<TextBodies>,
}

impl TreeFiles {
    /// The files of `workspace`'s tree, as the host last read them: `workspace`
    /// the workspace's name, which its rows say the files are of.
    #[must_use]
    pub fn new(workspace: impl Into<String>) -> Self {
        Self {
            workspace: RwLock::new(workspace.into()),
            files: RwLock::default(),
            texts: RwLock::default(),
        }
    }

    /// Name the workspace whose tree this reads, as the shell shows it now: a
    /// row says "in <the workspace's name>", never the id its records are kept
    /// by. Whether it moved.
    pub fn set_workspace_name(&self, name: impl Into<String>) -> bool {
        let mut held = self
            .workspace
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let name = name.into();
        if *held == name {
            return false;
        }
        *held = name;
        true
    }

    /// The tree as the host reads it now; whether it moved.
    pub fn set_files(&self, files: Vec<TreeFile>) -> bool {
        {
            let held = self.files.read().unwrap_or_else(PoisonError::into_inner);
            if held.files == files {
                return false;
            }
        }
        let next = Arc::new(TreeSnapshot::new(files));
        let mut held = self.files.write().unwrap_or_else(PoisonError::into_inner);
        if held.files == next.files {
            return false;
        }
        *held = next;
        true
    }

    /// What the file whose content is `hash` says, as the host read it.
    #[allow(clippy::needless_pass_by_value, reason = "public API takes owned text")]
    pub fn note_text(&self, hash: &str, text: String) {
        let folded = Arc::from(fold_search_text(&text));
        self.texts
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hash.to_owned(), folded);
    }

    /// Whether the words of the file whose content is `hash` are here.
    #[must_use]
    pub fn has_text(&self, hash: &str) -> bool {
        self.texts
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .by_hash
            .contains_key(hash)
    }

    /// The row for `file`, found by `score`.
    fn hit(&self, file: &TreeFile, workspace: &str, score: i32) -> Hit {
        let (kind, target) = match file.hash.as_ref().filter(|_| !file.folder) {
            None => (
                if file.folder {
                    ResourceKind::Folder
                } else {
                    ResourceKind::File
                },
                Target::Launch {
                    app: FILES_APP.to_owned(),
                    place: crate::LaunchPlace::Focus,
                },
            ),
            Some(hash) => (
                ResourceKind::File,
                Target::Content {
                    hash: hash.clone(),
                    name: file.name.clone(),
                },
            ),
        };
        Hit {
            kind,
            provider: self.id().to_owned(),
            id: file.id.clone(),
            title: file.name.clone(),
            subtitle: None,
            facts: vec![workspace.to_owned(), file.path.clone()],
            score,
            icon: None,
            faces: Vec::new(),
            outcome: None,
            row: None,
            preview: None,
            target,
        }
    }

    /// What the workspace's own rows say the files are of: its name, as the
    /// shell showed it after the last [`Self::set_workspace_name`].
    fn workspace_named(&self) -> String {
        self.workspace
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Source for TreeFiles {
    fn id(&self) -> &'static str {
        "workspace-files"
    }

    fn name(&self) -> String {
        crate::i18n::t("search-source-workspace-files")
    }

    fn query(&self, needle: &str) -> Vec<Hit> {
        if needle.trim().is_empty() {
            return Vec::new();
        }
        let snapshot = Arc::clone(&self.files.read().unwrap_or_else(PoisonError::into_inner));
        let workspace = self.workspace_named();
        // One cached index over every file's name: a keystroke over a workspace of
        // many files ranks them at once, without rebuilding the index per keystroke.
        let ranks = snapshot.ranker.ranks(
            needle,
            snapshot
                .files
                .iter()
                .map(|file| [(file.name.as_str(), FieldWeight::TITLE)]),
        );
        let mut hits: Vec<Hit> = snapshot
            .files
            .iter()
            .zip(ranks)
            .filter_map(|(file, rank)| {
                rank.map(|rank| self.hit(file, &workspace, provider_score(rank)))
            })
            .collect();
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.score));
        hits.truncate(MAX_ROWS);
        if hits.len() >= MAX_ROWS {
            return hits;
        }
        // What the words of a file say, for the files not already named: a
        // note's body, a report's page, found as its app finds it.
        let folded = fold_search_text(needle);
        let needle = folded.trim();
        if needle.is_empty() {
            return hits;
        }
        let mut file_indices = Vec::new();
        let texts = self.texts.read().unwrap_or_else(PoisonError::into_inner);
        for &body_id in texts.candidate_ids(needle).into_iter().flatten() {
            if let Some(Some(hash)) = texts.hashes.get(body_id)
                && let Some(indices) = snapshot.by_hash.get(hash)
                && texts
                    .by_hash
                    .get(hash)
                    .is_some_and(|(id, text)| *id == body_id && text.contains(needle))
            {
                file_indices.extend_from_slice(indices);
            }
        }
        drop(texts);
        file_indices.sort_unstable();
        file_indices.dedup();
        let mut seen: HashSet<String> = hits.iter().map(|hit| hit.id.clone()).collect();
        let text_score = TEXT_SCORE.min(MAX_PROVIDER_SCORE);
        for idx in file_indices {
            if hits.len() >= MAX_ROWS {
                break;
            }
            if let Some(file) = snapshot.files.get(idx)
                && seen.insert(file.id.clone())
            {
                hits.push(self.hit(file, &workspace, text_score));
            }
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(id: &str, name: &str, hash: Option<&str>) -> TreeFile {
        TreeFile {
            id: id.to_owned(),
            name: name.to_owned(),
            path: format!("docs/{name}"),
            hash: hash.map(str::to_owned),
            folder: hash.is_none(),
            size: 12,
        }
    }

    #[test]
    fn a_file_is_found_by_its_name_and_by_the_words_its_text_holds() {
        let files = TreeFiles::new("Lounge");
        let tree = || {
            vec![
                file("plan", "plan.md", Some(&"ab".repeat(32))),
                file("scan", "scan.pdf", Some(&"cd".repeat(32))),
                file("notes", "notes.txt", Some(&"ef".repeat(32))),
            ]
        };
        assert!(files.set_files(tree()));
        assert!(!files.set_files(tree()), "the same tree is not a new one");
        let (plan, scan) = ("ab".repeat(32), "cd".repeat(32));
        files.note_text(&plan, "# Plan\n\nThe boat leaves on Friday.\n".to_owned());
        files.note_text(&scan, "Quarterly report: revenue rose.".to_owned());

        let by_name = files.query("scan");
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].title, "scan.pdf");
        assert!(matches!(by_name[0].target, Target::Content { .. }));

        let by_words = files.query("boat");
        assert_eq!(by_words.len(), 1, "the words inside a markdown file");
        assert_eq!(by_words[0].title, "plan.md");

        let in_pdf = files.query("revenue");
        assert_eq!(in_pdf.len(), 1, "the words inside a PDF");
        assert_eq!(in_pdf[0].title, "scan.pdf");

        assert!(files.query("harbour").is_empty());
    }

    #[test]
    fn a_file_whose_content_is_not_named_yet_is_still_a_file() {
        let files = TreeFiles::new("Lounge");
        files.set_files(vec![TreeFile {
            folder: false,
            ..file("handbook", "handbook.md", None)
        }]);
        let found = files.query("handbook");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ResourceKind::File, "never a folder");
    }

    /// A file's row says which workspace it is of by the workspace's name, as
    /// the shell shows it: the store the tree is kept by names it by its id, and
    /// that id is nothing a person knows.
    #[test]
    fn a_files_row_names_its_workspace_by_its_name_never_its_id() {
        let files = TreeFiles::new("");
        files.set_files(vec![file("plan", "plan.md", Some(&"ab".repeat(32)))]);
        assert_eq!(
            files.query("plan")[0].facts[0],
            "",
            "a page that landed before the workspace was named says nothing of it"
        );
        assert!(files.set_workspace_name("Tilo"));
        assert_eq!(files.query("plan")[0].facts[0], "Tilo");
        assert!(
            !files.set_workspace_name("Tilo"),
            "the name it already says is no change"
        );
        assert!(files.set_workspace_name("Tilo Coffee"));
        assert_eq!(files.query("plan")[0].facts[0], "Tilo Coffee");
    }

    #[test]
    fn a_folder_is_found_by_its_name_and_opens_files() {
        let files = TreeFiles::new("Lounge");
        files.set_files(vec![file("docs", "docs", None)]);
        let found = files.query("docs");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, ResourceKind::Folder);
        assert!(matches!(found[0].target, Target::Launch { .. }));
    }

    #[test]
    fn cached_index_and_folded_bodies_update_in_place() {
        let files = TreeFiles::new("Lounge");
        files.set_files(vec![
            file("a", "budget.ods", Some("ha")),
            file("b", "notes.md", Some("hb")),
        ]);
        files.note_text("hb", "Café on Straße".to_owned());
        assert_eq!(files.query("budget").len(), 1);
        assert_eq!(files.query("strasse").len(), 1);
        files.note_text("hb", "lighthouse".to_owned());
        assert!(files.query("strasse").is_empty());
        assert_eq!(files.query("lighthouse").len(), 1);
    }
}
