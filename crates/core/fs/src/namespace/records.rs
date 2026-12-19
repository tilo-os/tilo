//! The namespace as the records the tree is kept in: what a device holding the tree reads
//! from them, takes in from them and writes to them, and what it keeps of itself on disk.

use std::collections::{BTreeMap, HashSet};

use automerge::{AutoCommit, ObjId, ReadDoc as _};
use fs_protocol::TreeChunk;
use tilo_automerge::ApplyIncoming as _;

use super::changes::ChangeTrackedDoc;
use super::chunks::Chunks;
use super::{Namespace, ROOT_DOCUMENT_ID_KEY, ROOT_ID, ROOT_INO, str_at_doc};

/// The target a record of the tree says its work on: `record.merge` and `record.write` say in
/// `ops` the operations of the tree's documents it decoded or handed out, under the span of the
/// hold of the namespace they were done in.
const RECORD_TARGET: &str = "tilo_fs::tree_record";

impl Namespace {
    /// A namespace as [`Self::save`] kept it.
    ///
    /// # Errors
    /// `data` is not what [`Self::save`] writes, or a record in it is no document.
    pub fn from_bytes(
        author: impl Into<super::MountAuthor>,
        data: &[u8],
    ) -> Result<Self, automerge::AutomergeError> {
        Self::from_records(author, unbundle(data)?)
    }

    /// A namespace holding the tree's documents, each the number of its chunk (0 for the
    /// tree's own) and the document saved whole: what a device that holds the tree's documents
    /// starts from.
    ///
    /// # Errors
    /// One of them does not load.
    pub fn from_records(
        author: impl Into<super::MountAuthor>,
        documents: impl IntoIterator<Item = (TreeChunk, Vec<u8>)>,
    ) -> Result<Self, automerge::AutomergeError> {
        Self::from_documents_read(author, documents).map(|(namespace, _)| namespace)
    }

    /// [`Self::from_records`], with the heads each document stood at as read: opening may
    /// change the documents (naming what it wrote), and what keeps them on disk keeps those
    /// changes too ([`crate::kept_documents`]). A record opening founds again on the founding
    /// its workspace derives, as one kept from before the workspace was part of that
    /// derivation, is not among them: nothing kept of it before is kept on.
    ///
    /// # Errors
    /// One of them does not load.
    pub fn from_documents_read(
        author: impl Into<super::MountAuthor>,
        documents: impl IntoIterator<Item = (TreeChunk, Vec<u8>)>,
    ) -> Result<(Self, BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>), automerge::AutomergeError>
    {
        let mut index = None;
        let mut chunks = Vec::new();
        for (chunk, bytes) in documents {
            let doc = AutoCommit::load(&bytes)?;
            if chunk == 0 {
                index = Some(doc);
            } else {
                chunks.push((chunk, doc));
            }
        }
        let mount: super::MountAuthor = author.into();
        let mut docs = Chunks::new(
            index.unwrap_or_default(),
            mount.person.clone(),
            mount.workspace.clone(),
        );
        for (chunk, doc) in chunks {
            docs.adopt_chunk(chunk, doc)?;
        }
        docs.locate_all();
        let read: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> = docs
            .each_mut()
            .map(|(chunk, doc)| (chunk, doc.get_heads()))
            .collect();
        let mut ns = Self::of_chunks(docs, mount);
        // A record founded again was not read as it is kept: what keeps it keeps it whole anew.
        let mut read = read;
        for chunk in ns.doc.found_again()? {
            read.remove(&chunk);
        }
        ns.rebuild_document_index();
        // Name what opening wrote as the mount's now: a merge made before the next save settles
        // a pending change without its name, and a device signs only the changes that name what
        // made them.
        for (_, doc) in ns.doc.each_mut() {
            doc.commit_named();
        }
        // A tree opened as a person's device holds its root's identity: one a build kept while
        // it named nobody has none, and takes it here rather than stay a tree no later build
        // can name either.
        ns.settle_root();
        Ok((ns, read))
    }

    /// A namespace over `docs`, every node located, as its records hold them.
    fn of_chunks(docs: Chunks, mount: super::MountAuthor) -> Self {
        // Resume the id counter past ids we authored before, so a restart can't reuse a node id.
        let prefix = format!("{}/", mount.author);
        let max_local = docs
            .node_ids()
            .filter_map(|id| id.strip_prefix(&prefix)?.parse::<u64>().ok())
            .map(|n| n.saturating_add(1))
            .max()
            .unwrap_or(0);
        Self::over(docs, mount, max_local)
    }

    /// Keep each file action written from now on, numbered on from `next` at least, for the
    /// journal to take ([`Self::take_intents`]): it writes the actions as they are answered, and
    /// the change they become once it is made.
    pub fn keep_intents(&mut self, next: u64) {
        self.doc.keep_intents(next);
    }

    /// The file actions written since they were last taken, record `chunk`'s alone when one is
    /// named, in the order they were written.
    pub fn take_intents(&mut self, chunk: Option<TreeChunk>) -> Vec<super::Intent> {
        self.doc.take_intents(chunk)
    }

    /// Let go of the file actions [`Self::take_intents`] would answer, once every closed file is
    /// written into its record: what a journal about to write the records' changes, which then
    /// hold them, does instead of writing the actions.
    pub fn let_go_of_intents(&mut self, chunk: Option<TreeChunk>) {
        self.doc.write_closed();
        drop(self.doc.take_intents(chunk));
    }

    /// Write up to `limit` files whose closes were answered into their records, in the order
    /// they were closed: answers whether more wait. A close is kept by the journal the moment it
    /// is answered; its record is written here, off the thread that closed it, or before
    /// anything else reaches the records.
    pub fn write_closed(&mut self, limit: usize) -> bool {
        self.doc.write_closed_up_to(limit)
    }

    /// Whether a file whose close was answered waits to be written into its record.
    #[cfg(test)]
    pub(crate) fn holds_closed(&self) -> bool {
        self.doc.holds_closed()
    }

    /// Whether a record holds an edit no file action taken since its journal last took it makes
    /// again: one the journal keeps by writing the record's change out.
    #[must_use]
    pub fn holds_unjournaled(&self) -> bool {
        self.doc.holds_unjournaled()
    }

    /// The number of the last file action the changes record `chunk` committed hold, and
    /// that the journal now holds every change of it: what its frame says it covers. Read after
    /// its heads, which commit what it holds.
    pub fn document_journaled(&mut self, chunk: TreeChunk) -> u64 {
        self.doc.doc_mut(chunk).map_or(0, |doc| {
            doc.journaled();
            doc.committed_action()
        })
    }

    /// Write `intents` again, in order: file actions the journal kept that no change on disk
    /// holds, because the process ended before one did. Each is written as it was, by whoever
    /// did it, and the namespace is read again from its records.
    pub fn replay(&mut self, intents: &[super::Intent]) {
        if intents.is_empty() {
            return;
        }
        let mount = self.mount();
        let placeholder = Chunks::new(AutoCommit::new(), None, String::new());
        let mut docs = std::mem::replace(&mut self.doc, placeholder);
        for intent in intents {
            if let Err(error) = docs.replay(intent) {
                tracing::warn!(
                    ?error,
                    number = intent.number,
                    "a kept file action does not apply again"
                );
            }
        }
        docs.locate_all();
        *self = Self::of_chunks(docs, mount);
        self.rebuild_document_index();
    }

    /// Every record of the tree, kept as one: what [`Self::from_bytes`] reads back.
    pub fn save(&mut self) -> Vec<u8> {
        bundle(
            self.doc
                .each_mut()
                .map(|(chunk, doc)| (chunk, doc.save()))
                .collect(),
        )
    }

    /// Record `chunk` of the tree (0 for the tree's own) saved whole, if this namespace holds it.
    pub fn save_document(&mut self, chunk: TreeChunk) -> Option<Vec<u8>> {
        Some(self.doc.doc_mut(chunk)?.save())
    }

    /// The records of the tree this namespace holds: the tree's own (0) and each chunk.
    #[must_use]
    pub fn records(&self) -> Vec<TreeChunk> {
        self.doc.records().collect()
    }

    /// Every record of the tree this namespace holds or the tree's own record names, the tree's
    /// own first: what a device publishing the tree keeps a channel for. A chunk the record lists
    /// but this namespace holds no nodes of is one a holder of the tree gives it whole.
    #[must_use]
    pub fn listed_records(&self) -> Vec<TreeChunk> {
        let mut records = self.records();
        for chunk in fs_protocol::tree::listed_chunks(&**self.doc.index()) {
            if !records.contains(&chunk) {
                records.push(chunk);
            }
        }
        records.sort_unstable();
        records
    }

    /// Changes since the last `save_incremental`/load/merge, advancing the shared
    /// automerge watermark.
    ///
    /// INVARIANT: pair every mutation with its `save_incremental` inside the same
    /// `Namespace` lock scope: the watermark is one shared cursor, so a mutation saved
    /// outside that scope can have its delta swallowed by a concurrent remote apply.
    pub fn save_incremental(&mut self) -> Vec<u8> {
        bundle(
            self.doc
                .each_mut()
                .map(|(chunk, doc)| (chunk, doc.save_incremental()))
                .collect(),
        )
    }

    pub fn apply_incremental(&mut self, data: &[u8]) -> Result<(), automerge::AutomergeError> {
        let touched = self.load_records(unbundle(data)?)?;
        self.index_after_apply(&touched);
        Ok(())
    }

    pub fn prime_baseline(&mut self) {
        for (_, doc) in self.doc.each_mut() {
            let _ = doc.save_incremental();
        }
    }

    pub fn merge_doc(&mut self, other: &mut Namespace) -> Result<(), automerge::AutomergeError> {
        let records: Vec<(TreeChunk, Vec<u8>)> = other
            .doc
            .each_mut()
            .map(|(chunk, doc)| (chunk, doc.save()))
            .collect();
        let touched = self.load_records(records)?;
        self.index_after_apply(&touched);
        Ok(())
    }

    /// Apply a remote delta: advance the watermark, resolve, and return the resolution
    /// delta to broadcast (empty if none).
    pub fn apply_remote_and_resolve(
        &mut self,
        data: &[u8],
    ) -> Result<Vec<u8>, automerge::AutomergeError> {
        let touched = self.load_records(unbundle(data)?)?;
        for (_, doc) in self.doc.each_mut() {
            let _ = doc.save_incremental();
        }
        self.index_after_apply(&touched);
        self.resolve_pending();
        Ok(self.save_incremental())
    }

    pub fn merge_remote_and_resolve(
        &mut self,
        data: &[u8],
    ) -> Result<Vec<u8>, automerge::AutomergeError> {
        self.apply_remote_and_resolve(data)
    }

    /// Take in the tree's records as [`Self::save`] keeps them, as a mount joins the tree its
    /// workspace keeps ([`Self::take_documents`]), and return what resolving them changed.
    pub fn adopt_or_merge_remote_and_resolve(
        &mut self,
        data: &[u8],
    ) -> Result<Vec<u8>, automerge::AutomergeError> {
        let records = unbundle(data)?;
        for (_, doc) in self.doc.each_mut() {
            let _ = doc.save_incremental();
        }
        self.take_documents(records)?;
        Ok(self.save_incremental())
    }

    /// Take in what the tree's records hold, each the number of its chunk (0 for the tree's own
    /// record) and a document saved whole or the changes of one: a device holding the tree
    /// merges what its workspace's records hold. The changes resolving what they brought
    /// (a cycle two moves made) are this namespace's own, and go out with its next
    /// [`Self::document_writes`].
    ///
    /// A namespace that holds no node yet takes the tree's own record as it is, under the
    /// tree's root identity, rather than merging a second root into it.
    ///
    /// # Errors
    /// A record does not load; what loaded before it is kept.
    pub fn take_documents(
        &mut self,
        records: Vec<(TreeChunk, Vec<u8>)>,
    ) -> Result<(), automerge::AutomergeError> {
        self.take_documents_touching(records).map(drop)
    }

    /// [`Self::take_documents`], answering the nodes the records touched: what a follower of the
    /// tree reads again, rather than every node. A namespace that adopted the tree's own record
    /// answers every node.
    ///
    /// # Errors
    /// A record does not load; what loaded before it is kept.
    pub fn take_documents_touching(
        &mut self,
        records: Vec<(TreeChunk, Vec<u8>)>,
    ) -> Result<HashSet<String>, automerge::AutomergeError> {
        let mut records = records;
        if !self.holds_tree()
            && let Some(at) = records.iter().position(|(chunk, _)| *chunk == 0)
        {
            let mut adopted = AutoCommit::new();
            let span = tracing::trace_span!(
                target: RECORD_TARGET,
                "record.merge",
                chunk = 0,
                ops = tracing::field::Empty
            );
            let _merging = span.enter();
            let ops = adopted
                .load_incoming(&records.get(at).map(|(_, b)| b.clone()).unwrap_or_default())?;
            span.record("ops", ops);
            // A record whose own document carries no root yet adopts nothing: this namespace's
            // root founds it.
            if str_at_doc(&adopted, ROOT_DOCUMENT_ID_KEY).is_some() {
                records.swap_remove(at);
                // A closed file waiting for its record may list a chunk: it is listed again too.
                self.doc.write_closed();
                let listed = fs_protocol::tree::listed_chunks(&**self.doc.index());
                self.doc.adopt_chunk(0, adopted)?;
                for chunk in listed {
                    fs_protocol::tree::list_chunk(self.doc.index_mut(), chunk)?;
                }
                self.ino_to_id.retain(|ino, _| *ino == ROOT_INO);
                self.id_to_ino.retain(|id, _| &**id == ROOT_ID);
                self.cycle_scan_pending = true;
                self.placed_since_resolve.clear();
                let touched = self.load_records(records)?;
                drop(touched);
                self.rebuild_document_index();
                self.resolve_pending();
                return Ok(self.doc.node_ids().cloned().collect());
            }
        }
        let touched = self.load_records(records)?;
        self.index_after_apply(&touched);
        self.resolve_pending();
        Ok(touched)
    }

    /// The chunks the tree's own record lists: every chunk of the tree, held here or not.
    #[must_use]
    pub fn listed_chunks(&self) -> Vec<TreeChunk> {
        fs_protocol::tree::listed_chunks(&**self.doc.index())
    }

    /// [`Self::listed_chunks`] that the person of root key `person` reads: a chunk sealed to a
    /// set they are not in is never opened here, and one sealed to any set is not opened before
    /// the workspace says whose device this is.
    #[must_use]
    pub fn readable_chunks(&self, person: Option<&[u8; 32]>) -> Vec<TreeChunk> {
        use collab_types::tree_placement::{self, ChunkReaders};
        let index = &**self.doc.index();
        fs_protocol::tree::listed_chunks(index)
            .into_iter()
            .filter(|chunk| match tree_placement::chunk_readers(index, *chunk) {
                ChunkReaders::Every | ChunkReaders::Unlisted => true,
                ChunkReaders::Set(text) => person.is_some_and(|person| {
                    tree_placement::tree_readers(&text).is_some_and(|readers| {
                        tree_placement::tree_readers_include(&readers, person)
                    })
                }),
                ChunkReaders::Unreadable => false,
            })
            .collect()
    }

    /// The record chunk `chunk` travels as: its own for a chunk every member reads, else the
    /// record of the reader set the tree's own record lists it for.
    #[must_use]
    pub fn record_of(&self, chunk: TreeChunk) -> String {
        self.doc.record_of(chunk)
    }

    /// Move the node `id` to a chunk sealed to `readers` (`None`: every member), keeping its id,
    /// name and content: what changing who reads a file after it is made does. Answers the
    /// chunk it lives in now; `None` for a node the tree does not hold.
    ///
    /// # Errors
    /// A record of the tree refused the change.
    pub fn place_readers(
        &mut self,
        id: &str,
        readers: Option<&str>,
    ) -> Result<Option<TreeChunk>, String> {
        let placed = self
            .doc
            .place(id, readers)
            .map_err(|error| error.to_string())?;
        self.doc.index().announce();
        Ok(placed)
    }

    /// Each record's heads: the tree's own (0) and every chunk's.
    pub fn document_heads(&mut self) -> BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> {
        self.doc.heads()
    }

    /// Heads to publish. Opening a new tree journals its root identity locally, even
    /// across restarts. Only the canonical founding and its optional single root
    /// identity operation are provisional. The first edit sends both changes along with it.
    pub(crate) fn publishable_heads(&mut self) -> BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> {
        let mut heads = self.document_heads();
        if heads.len() == 1
            && let Some([head]) = heads.get(&0).map(Vec::as_slice)
            && let Ok(founding) =
                fs_protocol::tree::founding(self.workspace(), &fs_protocol::tree::document_id())
            && (*head == founding.hash()
                || (self.root_document_id().is_some()
                    && self
                        .doc
                        .index()
                        .get_change_by_hash(head)
                        .is_some_and(|change| {
                            change.len() == 1 && change.deps() == [founding.hash()]
                        })))
        {
            heads.clear();
        }
        heads
    }

    /// The heads of record `chunk` (0 for the tree's own), if this namespace holds it: one entry
    /// of [`Self::document_heads`], committing that record's pending edits alone.
    pub fn document_heads_of(&mut self, chunk: TreeChunk) -> Option<Vec<automerge::ChangeHash>> {
        Some(self.doc.doc_mut(chunk)?.get_heads())
    }

    /// Which state record `chunk` is in, if this namespace holds it: the same number read again
    /// means the record's heads are the same, without reading them. Unique in the process, so a
    /// record made anew or taken whole from elsewhere never answers a number an earlier one did.
    #[must_use]
    pub fn document_revision(&self, chunk: TreeChunk) -> Option<u64> {
        self.doc.revision_of(chunk)
    }

    /// Whether record `chunk` holds the change `hash`: what a change delivered before the record it
    /// builds on finds missing.
    pub fn holds_change(&mut self, chunk: TreeChunk, hash: &automerge::ChangeHash) -> bool {
        self.doc
            .doc_mut(chunk)
            .is_some_and(|doc| doc.has_change(hash))
    }

    /// Take in what another device published of the tree ([`Self::take_documents`]), and answer
    /// the heads the tree's holders have of each of its documents now: what they had
    /// (`published`, as this device published it) and the changes that arrived.
    ///
    /// This device's own changes are not among them: neither the ones it wrote since it last
    /// published nor the ones settling what arrived. They stand past the answered heads, so the
    /// next [`Self::document_writes`] carries them; a change built on one its writer never sent
    /// is one no holder can merge.
    ///
    /// # Errors
    /// What arrived does not load; what loaded before it is kept.
    pub fn take_published_documents(
        &mut self,
        arrived: Vec<(TreeChunk, Vec<u8>)>,
        published: &BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    ) -> Result<BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>, automerge::AutomergeError> {
        let before = self.doc.heads();
        self.take_documents(arrived)?;
        let actor = self.doc.index().get_actor().clone();
        let mut holders = BTreeMap::new();
        for (chunk, doc) in self.doc.each_mut() {
            let mut held = |hashes: Option<&Vec<automerge::ChangeHash>>| {
                hashes
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|hash| doc.has_change(hash))
                    .collect::<Vec<_>>()
            };
            let (before, mut heads) = (held(before.get(&chunk)), held(published.get(&chunk)));
            let mut built_on = HashSet::new();
            for change in doc.get_changes(&before) {
                if change.actor_id() == &actor {
                    continue;
                }
                built_on.extend(change.deps().iter().copied());
                heads.push(change.hash());
            }
            heads.retain(|hash| !built_on.contains(hash));
            heads.sort_unstable();
            heads.dedup();
            holders.insert(chunk, heads);
        }
        Ok(holders)
    }

    /// Where each record of the tree stands before a change: what [`Self::document_writes`]
    /// answers the change against.
    pub fn before_change(&mut self) -> BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> {
        self.document_heads()
    }

    /// What each record holds beyond `known`, the heads its holder has of each record (none of
    /// a record it holds nothing of): one write per record that changed, with the heads it
    /// carries the record to.
    pub fn document_writes(
        &mut self,
        known: &BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    ) -> Vec<ResourceWrite> {
        let mut writes = Vec::new();
        for (chunk, doc) in self.doc.each_mut() {
            let held = known.get(&chunk).map_or(&[][..], Vec::as_slice);
            writes.extend(write_after(chunk, doc, held));
        }
        writes
    }

    /// What record `chunk` holds beyond `held`, the heads its holder has of it, at most about
    /// `budget` bytes of it: the changes after `held` in causal order, as many as fit (one at
    /// least), with the heads the record stands at with them. `None` when it holds nothing
    /// more, or this namespace holds nothing of the record. A record that changed more than
    /// one write carries goes out over several, each building on the last. Reading changes
    /// walks the record's document, so a caller asks only for a record it can send now.
    ///
    /// `held` may name changes this record builds on (heads the holder had before others came
    /// after them): once every change after `held` goes out, the heads are this record's own,
    /// so the holder counts as having all of it rather than heads it can never match.
    pub fn document_write(
        &mut self,
        chunk: TreeChunk,
        held: &[automerge::ChangeHash],
        budget: usize,
    ) -> Option<ResourceWrite> {
        let doc = self.doc.doc_mut(chunk)?;
        if doc.get_heads().as_slice() == held {
            return None;
        }
        let span = tracing::trace_span!(
            target: RECORD_TARGET,
            "record.write",
            chunk,
            ops = tracing::field::Empty
        );
        let _writing = span.enter();
        let known: Vec<automerge::ChangeHash> = held
            .iter()
            .copied()
            .filter(|hash| doc.has_change(hash))
            .collect();
        let mut changes = Vec::new();
        let mut ops = 0_usize;
        let mut reached: std::collections::BTreeSet<automerge::ChangeHash> =
            known.iter().copied().collect();
        let mut whole = true;
        for change in doc.get_changes(&known) {
            let raw = change.raw_bytes();
            if !changes.is_empty() && changes.len().saturating_add(raw.len()) > budget {
                whole = false;
                break;
            }
            ops = ops.saturating_add(change.len());
            changes.extend_from_slice(raw);
            for dep in change.deps() {
                reached.remove(dep);
            }
            reached.insert(change.hash());
        }
        span.record("ops", ops);
        let heads = if whole {
            doc.get_heads()
        } else {
            reached.into_iter().collect()
        };
        Some(ResourceWrite {
            chunk,
            changes,
            heads,
        })
    }

    /// Load each of `records` into its document, making a chunk this namespace held nothing
    /// of; answers the nodes they touched, each located in its chunk.
    fn load_records(
        &mut self,
        records: Vec<(TreeChunk, Vec<u8>)>,
    ) -> Result<HashSet<String>, automerge::AutomergeError> {
        self.merge_records(records).inspect_err(|_| {
            // A failed batch keeps the edits already accepted, but returns no set of touched
            // nodes. Recover their locations and names as on reopen before returning the error.
            self.doc.locate_all();
            self.rebuild_document_index();
        })
    }

    fn merge_records(
        &mut self,
        records: Vec<(TreeChunk, Vec<u8>)>,
    ) -> Result<HashSet<String>, automerge::AutomergeError> {
        let mut touched = HashSet::new();
        for (chunk, bytes) in records {
            if bytes.is_empty() {
                continue;
            }
            let span = tracing::trace_span!(
                target: RECORD_TARGET,
                "record.merge",
                chunk,
                ops = tracing::field::Empty
            );
            let _merging = span.enter();
            if chunk == 0 {
                let doc = self.doc.index_mut();
                // What this device changed and has not named yet is named before a merge settles
                // it: a device signs only the changes that name what made them.
                doc.commit_named();
                let before = doc.get_heads();
                let ops = doc.load_incoming(&bytes)?;
                span.record("ops", ops);
                if doc.get_heads() != before {
                    // The reserved root id answers to the tree's own record.
                    touched.insert(ROOT_ID.to_string());
                }
                continue;
            }
            let held = self.doc.chunk_or_new(chunk, false)?;
            let nodes = held.nodes.clone();
            held.doc.commit_named();
            // When the chunk arrives for the first time every node in it is
            // new here. Enumerate those keys once instead of building a patch
            // and its path for every field of every version of each file.
            let ids = if held.doc.keys(&nodes).next().is_none() {
                let ops = held.doc.load_incoming(&bytes)?;
                span.record("ops", ops);
                held.doc.keys(&nodes).collect()
            } else {
                held.doc.arm_patches();
                let ops = match held.doc.load_incoming(&bytes) {
                    Ok(ops) => ops,
                    Err(error) => {
                        held.doc.disarm_patches();
                        return Err(error);
                    }
                };
                span.record("ops", ops);
                let patches = held.doc.take_patches();
                held.doc.disarm_patches();
                let ids = patched_nodes(&nodes, &patches);
                drop(patches);
                ids
            };
            for id in ids {
                self.doc.locate(chunk, &id);
                touched.insert(id);
            }
        }
        Ok(touched)
    }

    /// The changes the call `invocation` made to the tree, each with the chunk it is in, oldest
    /// first: one step of whoever made it, which an undo takes back in every document of the
    /// tree it wrote, as the step of a chunked app document is.
    pub fn changes_of_invocation(
        &mut self,
        invocation: tilo_actions::InvocationId,
    ) -> Vec<(TreeChunk, automerge::ChangeHash)> {
        let mut changes: Vec<(i64, TreeChunk, automerge::ChangeHash)> = Vec::new();
        for (chunk, doc) in self.doc.each_mut() {
            doc.commit_named();
            for change in doc.committed_document().get_changes_meta(&[]) {
                if change
                    .message
                    .as_deref()
                    .and_then(tilo_actions::ActionContext::from_change_message)
                    .is_some_and(|context| context.source_invocation == Some(invocation))
                {
                    changes.push((change.timestamp, chunk, change.hash));
                }
            }
        }
        changes.sort_unstable_by_key(|(time, chunk, _)| (*time, *chunk));
        changes
            .into_iter()
            .map(|(_, chunk, hash)| (chunk, hash))
            .collect()
    }

    /// The content each node `changes` took out of the tree named just before it went: what
    /// taking those changes back names again.
    pub fn content_removed_by(
        &mut self,
        changes: &[(TreeChunk, automerge::ChangeHash)],
    ) -> Vec<String> {
        use automerge::ReadDoc as _;
        let mut named = Vec::new();
        for &(chunk, hash) in changes {
            let Some(nodes) = self.doc.chunk(chunk).map(|held| held.nodes.clone()) else {
                continue;
            };
            let Some(doc) = self.doc.doc_mut(chunk) else {
                continue;
            };
            doc.commit_named();
            let doc = doc.committed_document();
            let Some(before) = doc.get_change_by_hash(&hash).map(|c| c.deps().to_vec()) else {
                continue;
            };
            let after: HashSet<String> = doc.keys_at(&nodes, &[hash]).collect();
            for node in doc
                .keys_at(&nodes, &before)
                .filter(|node| !after.contains(node))
            {
                if let Ok(Some((_, obj))) = doc.get_at(&nodes, node.as_str(), &before)
                    && let Ok(Some((value, _))) =
                        doc.get_at(&obj, fs_protocol::tree::HASH_KEY, &before)
                    && let Some(content) = value.as_str()
                {
                    named.push(content.to_owned());
                }
            }
        }
        named
    }

    /// Apply `action` (a history verb: undo, redo, restore) to the document of chunk `chunk` as
    /// one change written with `context`, through the executor every resource's actions go
    /// through, and bring what the namespace reads of the tree up to date with what it moved.
    ///
    /// # Errors
    /// The namespace holds no such chunk, or the action refused.
    pub fn apply_history(
        &mut self,
        chunk: TreeChunk,
        (action, encoded): (&dyn tilo_actions::Action, tilo_actions::EncodedAction),
        context: tilo_actions::ActionContext,
    ) -> Result<(), tilo_actions::ActionError> {
        let nodes = self.doc.chunk(chunk).map(|held| held.nodes.clone());
        let doc = self
            .doc
            .doc_mut(chunk)
            .ok_or_else(|| tilo_actions::ActionError::Refused(format!("no chunk {chunk}")))?;
        doc.commit_named();
        let actor = doc.get_actor().to_bytes().to_vec();
        doc.arm_patches();
        let applied =
            tilo_actions::apply_local_with_context(doc, action, encoded, Some(&actor), context);
        let patches = doc.take_patches();
        doc.disarm_patches();
        applied?;
        let touched = match &nodes {
            Some(nodes) => patched_nodes(nodes, &patches),
            None => HashSet::from([ROOT_ID.to_string()]),
        };
        for id in &touched {
            self.doc.locate(chunk, id);
        }
        self.index_after_apply(&touched);
        Ok(())
    }

    /// Whether this namespace holds a tree of its own, rather than only the empty maps a
    /// fresh document starts with.
    #[must_use]
    pub fn holds_tree(&self) -> bool {
        self.doc.node_ids().next().is_some()
    }
}

/// The document that founds `chunk` of the tree: the change every copy of the record derives
/// alike, so a mount and a page that start the same record make one document.
pub(super) fn founding_document(workspace: &str, chunk: TreeChunk) -> Option<AutoCommit> {
    use tilo_automerge::ApplyIncoming as _;
    let record = fs_protocol::tree::chunk_document_id(chunk);
    let founding = fs_protocol::tree::founding(workspace, &record).ok()?;
    let mut doc = AutoCommit::new();
    doc.apply_incoming([founding]).ok()?;
    Some(doc)
}

/// The nodes of the map `nodes` that `patches` touched: those put or deleted in it, and those
/// any object below them changed in.
fn patched_nodes(nodes: &ObjId, patches: &[automerge::Patch]) -> HashSet<String> {
    let mut ids = HashSet::new();
    for patch in patches {
        let key = if patch.obj == *nodes {
            match &patch.action {
                automerge::PatchAction::PutMap { key, .. }
                | automerge::PatchAction::DeleteMap { key } => Some(key),
                _ => None,
            }
        } else {
            patch.path.iter().find_map(|(parent, prop)| match prop {
                automerge::Prop::Map(key) if parent == nodes => Some(key),
                _ => None,
            })
        };
        if let Some(key) = key {
            ids.insert(key.clone());
        }
    }
    ids
}

/// What `doc`, record `chunk`, holds beyond `held`: `None` when nothing.
fn write_after(
    chunk: TreeChunk,
    doc: &mut ChangeTrackedDoc,
    held: &[automerge::ChangeHash],
) -> Option<ResourceWrite> {
    let heads = doc.get_heads();
    if heads.as_slice() == held {
        return None;
    }
    let held: Vec<automerge::ChangeHash> = held
        .iter()
        .copied()
        .filter(|hash| doc.has_change(hash))
        .collect();
    let changes = doc.save_after(&held);
    Some(ResourceWrite {
        chunk,
        changes,
        heads,
    })
}

/// One record's write: what record `chunk` of the tree (0 for the tree's own) holds beyond
/// what its holder had, and the heads it carries the record to ([`Namespace::document_writes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceWrite {
    pub chunk: TreeChunk,
    /// The changes, as one incremental save; empty when the holder already has them all.
    pub changes: Vec<u8>,
    pub heads: Vec<automerge::ChangeHash>,
}

/// What a namespace's records are kept or sent as together ([`Namespace::save`],
/// [`Namespace::save_incremental`]): this tag, then each record's number and length (each
/// four bytes, little-endian) and its bytes.
const BUNDLE_TAG: &[u8; 8] = b"tilotree";

/// `records` kept as one; empty when every record is.
pub(super) fn bundle(records: Vec<(TreeChunk, Vec<u8>)>) -> Vec<u8> {
    if records.iter().all(|(_, bytes)| bytes.is_empty()) {
        return Vec::new();
    }
    let mut out = BUNDLE_TAG.to_vec();
    for (chunk, bytes) in records {
        if bytes.is_empty() {
            continue;
        }
        out.extend_from_slice(&chunk.to_le_bytes());
        out.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

/// The records [`bundle`] kept: none for nothing.
fn unbundle(bytes: &[u8]) -> Result<Vec<(TreeChunk, Vec<u8>)>, automerge::AutomergeError> {
    let malformed = || automerge::AutomergeError::InvalidObjId("not a namespace's records".into());
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut rest = bytes
        .strip_prefix(BUNDLE_TAG.as_slice())
        .ok_or_else(malformed)?;
    let mut records = Vec::new();
    while !rest.is_empty() {
        let (head, tail) = rest.split_at_checked(8).ok_or_else(malformed)?;
        let (chunk, len) = head.split_at(4);
        let chunk = TreeChunk::from_le_bytes(chunk.try_into().map_err(|_| malformed())?);
        let len = u32::from_le_bytes(len.try_into().map_err(|_| malformed())?) as usize;
        let (record, tail) = tail.split_at_checked(len).ok_or_else(malformed)?;
        records.push((chunk, record.to_vec()));
        rest = tail;
    }
    Ok(records)
}
