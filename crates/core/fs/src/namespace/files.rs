//! The files the tree holds where its root reaches them, each with its content and size, kept as
//! the tree changes: what `tilo status` counts is read rather than walked. The bytes this
//! computer holds of them are kept the same way, against the content store's word of content
//! arriving and going, so neither is walked on a clock.
//!
//! Every way a node can change what [`Namespace::file_for_node`] answers counts it again: a file
//! made or written here counts what it wrote ([`Namespace::count_written`]), without reading the
//! node back; a node a peer's change touched, and every node of a subtree a placement moved (into
//! the trash and back too), is read again ([`Namespace::count_file`]). Opening a tree, and taking
//! in a whole one, count every node once ([`Namespace::count_every_file`]); so does a change of
//! which content a version was carried into, which every file's hash may name.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use automerge::ReadDoc as _;
use iroh_blobs::Hash;

use super::{Namespace, NodeId};

/// A file's content (none for a text document the tree holds itself) and its size.
pub type FileBytes = (Option<Hash>, u64);

/// The bytes of the tree's files that this computer holds: the files whose content the content
/// store holds, and the text documents the tree holds itself.
///
/// Counted as the tree and the content change, never walked: a file's bytes are added when a
/// node names content that is held, and taken back when its node goes or names another content;
/// content arriving or leaving is the content store's word, which changes the bytes of every
/// file naming it. [`Namespace::local_bytes`] reads the total in O(1).
#[derive(Clone, Default)]
pub(super) struct LocalContent {
    /// The bytes of the files naming each content.
    by_content: HashMap<Hash, u64>,
    /// The content the tree names that this computer holds. A content no file names is not
    /// kept: a file naming it is counted against the store's answer, which is then current.
    held: HashSet<Hash>,
    /// The bytes of the files whose content is held, and of the text documents.
    bytes: u64,
    /// The bytes of the text documents, which the tree holds itself and every count includes.
    documents: u64,
    /// What says whether content is held, once the content store is known: the store's own
    /// answer, so content that arrived before a file named it is counted when the file comes.
    holds: Option<Arc<dyn Fn(Hash) -> bool + Send + Sync>>,
    /// Whether the first count waits for the store's answer to be read off the pass that opens
    /// the folder: until it has, nothing is counted and the folder says it is counting.
    counting: bool,
    /// The content whose held answer the running count has still to ask, in no order: what the
    /// count asks of the store outside the namespace's lock, a batch at a time.
    queue: Vec<Hash>,
    /// Whether the count still has to take every content the tree names into `queue`: the sweep
    /// happens in the count, not in the open that starts it.
    sweep_pending: bool,
}

impl LocalContent {
    fn holds(&self, hash: Hash) -> bool {
        self.holds.as_ref().is_some_and(|holds| holds(hash))
    }

    /// File `id` named `before` and names `after` now.
    fn file(&mut self, before: Option<FileBytes>, after: Option<FileBytes>) {
        if let Some((hash, size)) = before {
            self.take(hash, size);
        }
        if let Some((hash, size)) = after {
            self.add(hash, size);
        }
    }

    fn add(&mut self, hash: Option<Hash>, size: u64) {
        let Some(hash) = hash else {
            self.bytes = self.bytes.saturating_add(size);
            self.documents = self.documents.saturating_add(size);
            return;
        };
        let total = self.by_content.entry(hash).or_insert(0);
        *total = total.saturating_add(size);
        if self.counting {
            self.queue.push(hash);
            return;
        }
        if self.held.contains(&hash) || self.holds(hash) {
            self.held.insert(hash);
            self.bytes = self.bytes.saturating_add(size);
        }
    }

    fn take(&mut self, hash: Option<Hash>, size: u64) {
        let Some(hash) = hash else {
            self.bytes = self.bytes.saturating_sub(size);
            self.documents = self.documents.saturating_sub(size);
            return;
        };
        let Some(total) = self.by_content.get_mut(&hash) else {
            return;
        };
        *total = total.saturating_sub(size);
        let gone = *total == 0;
        if gone {
            self.by_content.remove(&hash);
        }
        if self.held.contains(&hash) {
            self.bytes = self.bytes.saturating_sub(size);
            if gone {
                self.held.remove(&hash);
            }
        }
    }

    /// Content `hash` started being held here, or stopped.
    fn held_changed(&mut self, hash: Hash, held: bool) {
        // The store's answer while the count reads is not the answer to keep: the count asks
        // every content it still has to, and this one joins them.
        if self.counting {
            self.queue.push(hash);
            return;
        }
        let Some(bytes) = self.by_content.get(&hash).copied() else {
            return;
        };
        if held {
            if self.held.insert(hash) {
                self.bytes = self.bytes.saturating_add(bytes);
            }
        } else if self.held.remove(&hash) {
            self.bytes = self.bytes.saturating_sub(bytes);
        }
    }

    /// Count nothing until a count asks the store again: the files by content stay counted, and
    /// only the bytes held wait for the store's answer ([`Self::next_batch`]).
    fn defer(&mut self) {
        self.counting = true;
        self.bytes = self.documents;
        self.held.clear();
        self.queue.clear();
        self.sweep_pending = true;
    }

    /// The names a count still has to ask of the store, at most `most`, with their bytes.
    fn next_batch(&mut self, most: usize) -> Vec<(Hash, u64)> {
        if self.sweep_pending {
            self.queue.extend(self.by_content.keys().copied());
            self.sweep_pending = false;
        }
        let take = most.min(self.queue.len());
        let start = self.queue.len().saturating_sub(take);
        let hashes = self.queue.split_off(start);
        hashes
            .into_iter()
            .filter_map(|hash| self.by_content.get(&hash).map(|bytes| (hash, *bytes)))
            .collect()
    }

    /// What the store answered of a batch: the bytes of the files naming each held content.
    fn apply(&mut self, answers: &[(Hash, bool)]) {
        for &(hash, held) in answers {
            let Some(bytes) = self.by_content.get(&hash).copied() else {
                continue;
            };
            if held {
                if self.held.insert(hash) {
                    self.bytes = self.bytes.saturating_add(bytes);
                }
            } else if self.held.remove(&hash) {
                self.bytes = self.bytes.saturating_sub(bytes);
            }
        }
    }

    fn rebuild(&mut self, files: &TreeFiles) {
        self.by_content.clear();
        self.held.clear();
        self.bytes = 0;
        self.documents = 0;
        for &(hash, size) in files.contents() {
            match hash {
                None => {
                    self.bytes = self.bytes.saturating_add(size);
                    self.documents = self.documents.saturating_add(size);
                }
                Some(hash) => {
                    let total = self.by_content.entry(hash).or_insert(0);
                    *total = total.saturating_add(size);
                }
            }
        }
    }

    /// Count every file of `files` again against what this computer holds now, asking the store:
    /// what a store that became known costs, once.
    fn recount(&mut self, files: &TreeFiles) {
        self.rebuild(files);
        if self.counting {
            return;
        }
        let named: Vec<Hash> = self.by_content.keys().copied().collect();
        for hash in named {
            if self.holds(hash) {
                self.held.insert(hash);
                let bytes = self.by_content.get(&hash).copied().unwrap_or(0);
                self.bytes = self.bytes.saturating_add(bytes);
            }
        }
    }
}

/// The files the tree holds where its root reaches them. Cloning it is O(1): a reader holds what
/// it read while the tree goes on changing.
#[derive(Clone, Debug, Default)]
pub struct TreeFiles {
    by_node: Arc<HashMap<NodeId, FileBytes>>,
    bytes: u64,
}

impl TreeFiles {
    /// How many files the tree holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_node.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_node.is_empty()
    }

    /// The bytes of every file together.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Each file's content and size, in no order.
    pub fn contents(&self) -> impl Iterator<Item = &FileBytes> + '_ {
        self.by_node.values()
    }

    fn counts(&self, id: &str) -> bool {
        self.by_node.contains_key(id)
    }

    /// File `id` names `file` now; answers what it named before.
    fn replace(&mut self, id: NodeId, file: Option<FileBytes>) -> Option<FileBytes> {
        let before = self.by_node.get(&id).copied();
        if before != file {
            self.set(id, file);
        }
        before
    }

    fn set(&mut self, id: NodeId, file: Option<FileBytes>) {
        if self.by_node.get(&id) == file.as_ref() {
            return;
        }
        let by_node = Arc::make_mut(&mut self.by_node);
        let before = match file {
            Some(file) => {
                self.bytes = self.bytes.saturating_add(file.1);
                by_node.insert(id, file)
            }
            None => by_node.remove(&id),
        };
        if let Some((_, size)) = before {
            self.bytes = self.bytes.saturating_sub(size);
        }
    }
}

/// The versions the tree's own record says were carried into others, as last read, and the
/// revision of that record they were read at.
#[derive(Clone, Debug, Default)]
pub(super) struct AliasesRead {
    revision: Option<u64>,
    aliases: BTreeMap<String, String>,
}

impl Namespace {
    /// The files the tree holds, as kept: O(1).
    #[must_use]
    pub fn tree_files(&self) -> TreeFiles {
        self.files.clone()
    }

    /// The bytes of the tree's files this computer holds: O(1). What `tilo status` reports as
    /// the bytes this computer holds, kept as the tree and the content store's content change
    /// rather than walked ([`LocalContent`]).
    #[must_use]
    pub const fn local_bytes(&self) -> u64 {
        self.content.bytes
    }

    /// Take what says whether the content a file names is held here, and count the bytes this
    /// computer holds of the files the tree already names: the content store, once one is known.
    /// Content that arrived before a file named it is counted as a file names it, through this.
    pub fn hold_content(&mut self, holds: Arc<dyn Fn(Hash) -> bool + Send + Sync>) {
        self.content.holds = Some(holds);
        if !self.content.counting {
            self.content.recount(&self.files);
        }
    }

    /// The count waits for the pass that publishes the folder: nothing is counted until it
    /// ends, and the folder says it is counting ([`Self::next_batch`]).
    pub fn begin_counting(&mut self) {
        self.content.defer();
    }

    /// The names the running count still has to ask of the store, at most `most`, with the bytes
    /// of the files naming each. Asked outside the namespace's lock, a batch at a time.
    pub fn next_batch(&mut self, most: usize) -> Vec<(Hash, u64)> {
        self.content.next_batch(most)
    }

    /// What the store answered of a batch: the bytes of the files naming each held content.
    pub fn apply_count(&mut self, answers: &[(Hash, bool)]) {
        self.content.apply(answers);
    }

    /// The count asked everything it had to: it ends, and events count from here. `false` while
    /// a file or a content added meanwhile still has to be asked.
    pub fn finish_count(&mut self) -> bool {
        if self.content.sweep_pending || !self.content.queue.is_empty() {
            return false;
        }
        self.content.counting = false;
        true
    }

    /// Whether the count still waits for the store's answers.
    #[must_use]
    pub const fn counting(&self) -> bool {
        self.content.counting
    }

    /// Content the tree's files name started or stopped being held here, as the content store
    /// says: the bytes this computer holds change by the bytes of every file naming it.
    pub fn content_held(&mut self, hash: Hash, held: bool) {
        self.content.held_changed(hash, held);
    }

    /// Count the bytes this computer holds of the tree's files again, against the store's word
    /// of what it holds now: what a reader that fell behind the content store's notes does.
    pub fn count_content_again(&mut self) {
        self.content.defer();
    }

    /// What says whether content is held here, once a store answered: what a tree made again
    /// from this one ([`Namespace::reauthored_as`]) keeps counting by.
    pub(super) fn content_holds(&self) -> Option<Arc<dyn Fn(Hash) -> bool + Send + Sync>> {
        self.content.holds.clone()
    }

    /// Count node `id` again as [`Self::file_for_node`] reads it now.
    pub(super) fn count_file(&mut self, id: &str) {
        let file = self.file_for_node(id);
        let id = self.tree.node_id(id);
        self.set_file(id, file);
    }

    /// File `id` names `file` now: its bytes are counted against what this computer holds.
    fn set_file(&mut self, id: NodeId, file: Option<FileBytes>) {
        let before = self.files.replace(id, file);
        self.content.file(before, file);
    }

    /// Count the file `id` as holding `hash` (hex; none for a text document the tree holds
    /// itself) of `size` bytes, as written here, without reading the node back: a file made
    /// where the root reaches it, or a file counted already whose content was written. A write
    /// of a file in the trash counts nothing.
    pub(super) fn count_written(&mut self, id: &str, hash: Option<&str>, size: u64) {
        let hash = hash.and_then(|hash| {
            super::hash_from_hex(
                self.aliases_read
                    .aliases
                    .get(hash)
                    .map_or(hash, String::as_str),
            )
        });
        let id = self.tree.node_id(id);
        if self.files.counts(&id) || self.reaches_root(&id) {
            self.set_file(id, Some((hash, size)));
        }
    }

    /// Count every node of the tree again: what opening one costs.
    pub(super) fn count_every_file(&mut self) {
        let mut files = HashMap::new();
        let mut bytes = 0_u64;
        for id in self.doc.node_ids() {
            if let Some(file) = self.file_for_node(id) {
                bytes = bytes.saturating_add(file.1);
                files.insert(self.tree.node_id(id), file);
            }
        }
        self.files = TreeFiles {
            by_node: Arc::new(files),
            bytes,
        };
        self.content.recount(&self.files);
        self.aliases_read = AliasesRead {
            revision: Some(self.doc.index().revision()),
            aliases: self.aliases_now(),
        };
    }

    /// Count every node again when the versions the tree's own record carried into others
    /// changed since they were read: a file's hash is the version its own is carried into.
    pub(super) fn count_when_aliases_changed(&mut self) {
        let revision = self.doc.index().revision();
        if self.aliases_read.revision == Some(revision) {
            return;
        }
        let aliases = self.aliases_now();
        if aliases == self.aliases_read.aliases {
            self.aliases_read.revision = Some(revision);
            return;
        }
        self.count_every_file();
    }

    fn aliases_now(&self) -> BTreeMap<String, String> {
        let index = &**self.doc.index();
        let Ok(Some((automerge::Value::Object(automerge::ObjType::Map), aliases))) =
            index.get(automerge::ROOT, fs_protocol::tree::FILE_VERSION_ALIASES_KEY)
        else {
            return BTreeMap::new();
        };
        index
            .keys(&aliases)
            .filter_map(|hash| {
                let replacement = fs_protocol::tree::file_version_alias(index, &hash)?;
                Some((hash, replacement))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::sync::Arc;

    use automerge::ReadDoc as _;
    use automerge::transaction::Transactable as _;
    use iroh_blobs::Hash;

    use super::super::{Namespace, ROOT_ID, ROOT_INO};
    use super::FileBytes;

    /// A small deterministic stream of choices, so a failing mix can be run again.
    struct Choices(u64);

    impl Choices {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            let n = u64::try_from(n.max(1)).unwrap();
            usize::try_from(self.next().checked_rem(n).unwrap()).unwrap()
        }

        fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
            (!items.is_empty()).then(|| items[self.below(items.len())].clone())
        }
    }

    fn sorted(mut files: Vec<FileBytes>) -> Vec<FileBytes> {
        files.sort_unstable_by_key(|(hash, size)| (hash.map(|hash| *hash.as_bytes()), *size));
        files
    }

    fn walked(namespace: &Namespace) -> (usize, u64, Vec<FileBytes>) {
        let files = sorted(
            namespace
                .node_ids()
                .iter()
                .filter_map(|id| namespace.file_for_node(id))
                .collect(),
        );
        let bytes = files.iter().map(|(_, size)| size).sum();
        (files.len(), bytes, files)
    }

    fn kept(namespace: &Namespace) -> (usize, u64, Vec<FileBytes>) {
        let files = namespace.tree_files();
        (
            files.len(),
            files.bytes(),
            sorted(files.contents().copied().collect()),
        )
    }

    fn ino_of(namespace: &mut Namespace, id: &str) -> u64 {
        if id == ROOT_ID {
            return ROOT_INO;
        }
        namespace.inode_for_node(id).unwrap()
    }

    fn live(namespace: &Namespace, dir: Option<bool>) -> Vec<String> {
        let mut found = Vec::new();
        if dir != Some(false) {
            found.push(ROOT_ID.to_owned());
        }
        found.extend(
            namespace
                .live_node_ids()
                .into_iter()
                .filter(|id| dir.is_none() || namespace.node_is_dir(id) == dir),
        );
        found
    }

    fn content(choices: &mut Choices) -> (Option<Hash>, u64) {
        let byte = u8::try_from(choices.below(6)).unwrap();
        let size = u64::try_from(choices.below(10_000)).unwrap();
        ((byte != 0).then(|| Hash::from([byte; 32])), size)
    }

    /// One edit a person or a program makes through the mount, in a folder, a file or the
    /// trash `choices` picks.
    fn edit(namespace: &mut Namespace, choices: &mut Choices, step: u64) {
        let name = format!("n{}", choices.next() % 1_000);
        let folder = choices.pick(&live(namespace, Some(true))).unwrap();
        let folder = ino_of(namespace, &folder);
        match choices.below(9) {
            0 | 1 => {
                let (hash, size) = content(choices);
                let _ = namespace.create_file(folder, &name, hash.as_ref(), size, step);
            }
            2 => {
                let _ = namespace.create_dir(folder, &name, step);
            }
            3 => {
                // A file opened as it is made, written while open and closed.
                if let Some((ino, _)) = namespace.create_file_with_mode(folder, &name, 0o644, step)
                {
                    let (hash, size) = content(choices);
                    namespace.set_content(ino, hash.as_ref(), size, step);
                    namespace.write_opened(ino);
                }
            }
            4 => {
                if let Some(file) = choices.pick(&live(namespace, Some(false))) {
                    let ino = ino_of(namespace, &file);
                    let (hash, size) = content(choices);
                    namespace.set_content(ino, hash.as_ref(), size, step);
                }
            }
            5 => {
                if let Some(entry) = choices.pick(&namespace.live_node_ids())
                    && let Some((parent, old)) = namespace.node_parent_name(&entry)
                {
                    let from = ino_of(namespace, &parent);
                    namespace.rename(from, old.as_bytes(), folder, &name, step);
                }
            }
            6 => {
                if let Some(entry) = choices.pick(&namespace.live_node_ids()) {
                    let ino = ino_of(namespace, &entry);
                    namespace.remove(ino);
                }
            }
            7 => {
                if let Some(entry) = choices.pick(&namespace.directly_trashed()) {
                    namespace.restore(&entry);
                }
            }
            _ => {
                if let Some(entry) = choices.pick(&namespace.directly_trashed()) {
                    let _ = namespace.purge_entries(&[entry], false);
                }
            }
        }
    }

    /// Every write the namespace has for `into` from what `from` wrote, as records.
    fn take(into: &mut Namespace, from: &mut Namespace) {
        let writes = from.document_writes(&BTreeMap::new());
        into.take_documents(
            writes
                .into_iter()
                .map(|write| (write.chunk, write.changes))
                .collect(),
        )
        .unwrap();
    }

    /// Say in the tree's own record that version `from` was carried into `to`, as a branch
    /// does.
    fn carry(namespace: &mut Namespace, from: u8, to: u8) {
        let index = &mut **namespace.doc.index_mut();
        let key = fs_protocol::tree::FILE_VERSION_ALIASES_KEY;
        let aliases = match index.get(automerge::ROOT, key).unwrap() {
            Some((automerge::Value::Object(automerge::ObjType::Map), aliases)) => aliases,
            _ => index
                .put_object(automerge::ROOT, key, automerge::ObjType::Map)
                .unwrap(),
        };
        index
            .put(&aliases, hex::encode([from; 32]), hex::encode([to; 32]))
            .unwrap();
        namespace.doc.index_mut().commit_named();
    }

    /// The files a namespace keeps counted are the files a walk of every node finds, through
    /// every way the tree changes: writes here, a peer's changes merged in, a version carried
    /// into another, the trash, and a restart that writes the journal's file actions again.
    #[test]
    fn the_files_kept_counted_are_the_files_a_walk_finds() {
        for seed in 1..=6_u64 {
            let mut choices = Choices(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut here = Namespace::new("here").unwrap();
            here.keep_intents(1);
            let mut peer = Namespace::from_bytes("peer", &here.save()).unwrap();
            // What is kept on disk: the tree as last saved, and the journal's file actions since.
            let mut saved = here.save();
            for step in 1..=120_u64 {
                let merged = match choices.below(12) {
                    0 => {
                        for _ in 0..choices.below(6) {
                            edit(&mut peer, &mut choices, step);
                        }
                        take(&mut here, &mut peer);
                        true
                    }
                    1 => {
                        let heads = peer.heads();
                        for _ in 0..choices.below(6) {
                            edit(&mut peer, &mut choices, step);
                        }
                        let delta = peer.changes_since(&heads);
                        here.apply_remote_and_resolve(&delta).unwrap();
                        true
                    }
                    2 => {
                        take(&mut peer, &mut here);
                        false
                    }
                    3 => {
                        // A branch carries a version into another, and its record comes back.
                        let mut branch = Namespace::from_bytes("branch", &peer.save()).unwrap();
                        carry(&mut branch, u8::try_from(choices.below(6)).unwrap(), 7);
                        take(&mut peer, &mut branch);
                        take(&mut here, &mut peer);
                        true
                    }
                    4 => {
                        let intents = here.take_intents(None);
                        let mut again = Namespace::from_bytes("here", &saved).unwrap();
                        again.replay(&intents);
                        assert_eq!(kept(&again), walked(&again), "seed {seed}, step {step}");
                        assert_eq!(
                            kept(&again),
                            kept(&here),
                            "seed {seed}, step {step}: a restart counts what was written"
                        );
                        here = again;
                        here.keep_intents(1);
                        true
                    }
                    _ => {
                        edit(&mut here, &mut choices, step);
                        false
                    }
                };
                if merged {
                    saved = here.save();
                    drop(here.take_intents(None));
                }
                assert_eq!(kept(&here), walked(&here), "seed {seed}, step {step}");
                assert_eq!(kept(&peer), walked(&peer), "seed {seed}, step {step}");
            }
            assert!(!kept(&here).2.is_empty(), "seed {seed}: the mix made files");
        }
    }

    /// A content store's word: what it holds, told to the namespace as content arrives and is
    /// evicted, and asked as its answer when a file starts naming content.
    #[derive(Clone, Default)]
    struct Holds(Arc<std::sync::Mutex<HashSet<Hash>>>);

    impl Holds {
        fn oracle(&self) -> Arc<dyn Fn(Hash) -> bool + Send + Sync> {
            let held = Arc::clone(&self.0);
            Arc::new(move |hash| held.lock().unwrap().contains(&hash))
        }

        fn holds(&self, hash: Hash) -> bool {
            self.0.lock().unwrap().contains(&hash)
        }

        fn hashes(&self) -> Vec<Hash> {
            self.0.lock().unwrap().iter().copied().collect()
        }

        fn arrive(&self, hash: Hash, namespace: &mut Namespace) {
            self.0.lock().unwrap().insert(hash);
            namespace.content_held(hash, true);
        }

        fn evict(&self, hash: Hash, namespace: &mut Namespace) {
            self.0.lock().unwrap().remove(&hash);
            namespace.content_held(hash, false);
        }
    }

    /// The bytes a walk with the store's answer finds: every file whose content the store holds,
    /// and every text document the tree holds itself.
    fn walked_local(namespace: &Namespace, held: &Holds) -> u64 {
        namespace
            .node_ids()
            .iter()
            .filter_map(|id| namespace.file_for_node(id))
            .filter(|(hash, _)| hash.is_none_or(|hash| held.holds(hash)))
            .map(|(_, size)| size)
            .sum()
    }

    /// The bytes this computer holds are kept counted through every way the tree and the content
    /// change: writes here, a peer's merges, content arriving after the file that names it,
    /// evictions, and a restart that writes the journal's file actions again. Each step is held
    /// to what a walk of every file with the store's answer finds.
    #[test]
    fn the_bytes_kept_counted_are_the_bytes_a_walk_finds() {
        for seed in 1..=6_u64 {
            let mut choices = Choices(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let held = Holds::default();
            // Content some file the mix makes may name before it is made: the store's answer
            // counts it when the file names it, not only when content arrives after.
            for byte in 1..=5_u8 {
                held.0.lock().unwrap().insert(Hash::from([byte; 32]));
            }
            let mut here = Namespace::new("here").unwrap();
            here.keep_intents(1);
            here.hold_content(held.oracle());
            let mut peer = Namespace::from_bytes("peer", &here.save()).unwrap();
            let mut saved = here.save();
            for step in 1..=160_u64 {
                let merged = match choices.below(14) {
                    0 => {
                        for _ in 0..choices.below(6) {
                            edit(&mut peer, &mut choices, step);
                        }
                        take(&mut here, &mut peer);
                        true
                    }
                    1 => {
                        let heads = peer.heads();
                        for _ in 0..choices.below(6) {
                            edit(&mut peer, &mut choices, step);
                        }
                        let delta = peer.changes_since(&heads);
                        here.apply_remote_and_resolve(&delta).unwrap();
                        true
                    }
                    2 => {
                        take(&mut peer, &mut here);
                        false
                    }
                    3 => {
                        // A branch carries a version into another, and its record comes back.
                        let mut branch = Namespace::from_bytes("branch", &peer.save()).unwrap();
                        carry(&mut branch, u8::try_from(choices.below(6)).unwrap(), 7);
                        take(&mut peer, &mut branch);
                        take(&mut here, &mut peer);
                        true
                    }
                    4 => {
                        // A restart: the tree as saved, the journal's file actions written
                        // again, and the store's answer taken as it is now.
                        let intents = here.take_intents(None);
                        let mut again = Namespace::from_bytes("here", &saved).unwrap();
                        again.replay(&intents);
                        again.hold_content(held.oracle());
                        assert_eq!(
                            again.local_bytes(),
                            walked_local(&again, &held),
                            "seed {seed}, step {step}: a restart counts what is here"
                        );
                        here = again;
                        here.keep_intents(1);
                        true
                    }
                    5 | 6 => {
                        // Content of a file the tree already names arrives.
                        let files = here.tree_files();
                        let arriving = files
                            .contents()
                            .filter_map(|&(hash, _)| hash)
                            .find(|hash| !held.holds(*hash));
                        if let Some(hash) = arriving {
                            held.arrive(hash, &mut here);
                        }
                        false
                    }
                    _ => {
                        edit(&mut here, &mut choices, step);
                        false
                    }
                };
                if merged {
                    saved = here.save();
                    drop(here.take_intents(None));
                }
                assert_eq!(
                    here.local_bytes(),
                    walked_local(&here, &held),
                    "seed {seed}, step {step}: the bytes kept counted are the bytes here"
                );
                // Content evicted, now and then: the files naming it are no longer here.
                if choices.below(8) == 0 {
                    if let Some(hash) = choices.pick(&held.hashes()) {
                        held.evict(hash, &mut here);
                    }
                    assert_eq!(
                        here.local_bytes(),
                        walked_local(&here, &held),
                        "seed {seed}, step {step}: an eviction is counted"
                    );
                }
            }
            assert!(here.local_bytes() > 0, "seed {seed}: the mix counted bytes");
        }
    }

    /// A file's bytes are counted the moment it is made: reading what this computer holds right
    /// after a write already includes that write, with no count to run later.
    /// No count is taken while the first one waits for the pass that publishes the folder: a
    /// file naming content waits for that count to end, and the folder says it is counting
    /// rather than show a partial number.
    #[test]
    fn a_file_naming_held_content_is_not_counted_while_the_first_count_waits() {
        let hash = Hash::from([3; 32]);
        let mut namespace = Namespace::new("here").unwrap();
        namespace.begin_counting();
        namespace.hold_content(Arc::new(move |hash| hash == Hash::from([3; 32])));
        namespace
            .create_file(ROOT_INO, "named.bin", Some(&hash), 4096, 1)
            .unwrap();
        assert!(
            namespace.counting(),
            "the count waits for the folder to show"
        );
        assert_eq!(
            namespace.local_bytes(),
            0,
            "no count is taken while the folder is published"
        );
        let batch = namespace.next_batch(usize::MAX);
        let named = Hash::from([3; 32]);
        let answers: Vec<(Hash, bool)> = batch
            .iter()
            .map(|(hash, _)| (*hash, *hash == named))
            .collect();
        namespace.apply_count(&answers);
        assert!(namespace.finish_count(), "the count asked everything");
        assert!(!namespace.counting());
        assert_eq!(
            namespace.local_bytes(),
            4096,
            "the count is complete once the pass that publishes the folder ended"
        );
    }

    #[test]
    fn a_written_file_is_counted_at_once() {
        let held = Holds::default();
        let hash = Hash::from([7; 32]);
        held.0.lock().unwrap().insert(hash);
        let mut namespace = Namespace::new("here").unwrap();
        namespace.hold_content(held.oracle());
        let before = namespace.local_bytes();
        namespace
            .create_file(ROOT_INO, "written.txt", Some(&hash), 4096, 1)
            .unwrap();
        assert_eq!(
            namespace.local_bytes(),
            before.saturating_add(4096),
            "the bytes of a file made now are counted now"
        );
    }
}
