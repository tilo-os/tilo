//! The files the tree holds where its root reaches them, each with its content and size, kept as
//! the tree changes: what `tilo status` counts is read rather than walked.
//!
//! Every way a node can change what [`Namespace::file_for_node`] answers counts it again: a file
//! made or written here counts what it wrote ([`Namespace::count_written`]), without reading the
//! node back; a node a peer's change touched, and every node of a subtree a placement moved (into
//! the trash and back too), is read again ([`Namespace::count_file`]). Opening a tree, and taking
//! in a whole one, count every node once ([`Namespace::count_every_file`]); so does a change of
//! which content a version was carried into, which every file's hash may name.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use automerge::ReadDoc as _;
use iroh_blobs::Hash;

use super::{Namespace, NodeId};

/// A file's content (none for a text document the tree holds itself) and its size.
pub type FileBytes = (Option<Hash>, u64);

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

    /// Count node `id` again as [`Self::file_for_node`] reads it now.
    pub(super) fn count_file(&mut self, id: &str) {
        let file = self.file_for_node(id);
        let id = self.tree.node_id(id);
        self.files.set(id, file);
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
            self.files.set(id, Some((hash, size)));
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
    use std::collections::BTreeMap;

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
}
