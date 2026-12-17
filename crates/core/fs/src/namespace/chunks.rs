//! The namespace's documents: the tree's own record and its chunks.
//!
//! A workspace's tree is kept as several records ([`fs_protocol::tree::CHUNK_NODES`]): the
//! tree's own record, chunk 0, holds the root's identity, the chunks it has and each device's
//! changeset marks; every other chunk holds the nodes made in it, with their histories,
//! attributes and leases. A node lives in the chunk its record id names and never moves, so
//! every change of a node is a change of one chunk, and a holder of the tree stores, seals and
//! sends what that chunk changed. A namespace holds every chunk of its tree.
//!
//! [`Chunks`] routes a read or a write to the document of the chunk it names: an object of the
//! tree is an [`Obj`], a chunk and an object of that chunk's document.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use automerge::hydrate::Value as Hydrated;
use automerge::transaction::Transactable as _;
use automerge::{AutoCommit, AutomergeError, ObjId, ObjType, Prop, ROOT, ReadDoc as _, Value};
use fs_protocol::TreeChunk;

use super::changes::ChangeTrackedDoc;

/// An object of the tree: which chunk's document, and the object there. Chunk 0 is the
/// tree's own record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Obj {
    pub chunk: TreeChunk,
    pub id: ObjId,
}

impl Obj {
    /// The root of chunk `chunk`'s document.
    pub(crate) const fn root(chunk: TreeChunk) -> Self {
        Self { chunk, id: ROOT }
    }

    /// The root of the tree's own record.
    pub(crate) const fn index() -> Self {
        Self::root(0)
    }
}

impl std::fmt::Display for Obj {
    /// The object's id within its document: what an operation's id reads as.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.id.fmt(f)
    }
}

/// One chunk's document and its map of nodes.
#[derive(Clone)]
pub(super) struct Chunk {
    pub(super) doc: ChangeTrackedDoc,
    pub(super) nodes: ObjId,
}

/// Where the nodes of files a create made and no close wrote yet are read from: no record's
/// chunk ([`Chunks::open_create`]).
pub(crate) const OPENED: TreeChunk = TreeChunk::MAX;

/// Who the objects of open files are numbered by: no actor of any document.
const OPENED_ACTOR: &[u8] = b"opened";

/// The files a create made that no close wrote yet, each read as any node is, from the fields
/// its create gives it: no record holds it, no journal keeps it and nobody is sent it until its
/// close writes it into its record, made with its content, as one file action.
///
/// A close where a journal keeps the file actions is answered before that write: the create
/// with its content is numbered and kept for the journal at once, and the file stays here,
/// read from that create's fields, until it is written into its record later, off the closing
/// thread ([`Chunks::write_closed`]). A change of a record saved after a file action says it
/// covers every number up to that action's, so every closed file is written into its record,
/// in the order of its number, before any other edit of a record and before anything reads a
/// record to save, send or journal it: whatever reaches a record mutably here does that first.
#[derive(Clone, Default)]
struct Opened {
    nodes: HashMap<String, OpenedNode>,
    /// The closed files, by the number of the file action that makes them: written into their
    /// records in this order.
    closed: BTreeMap<u64, String>,
    /// Each file by the number its object is read by, and how many are made in each chunk: a
    /// copy's window of closed files waits here, and a read of one, or a create asking how full
    /// its chunk is, must not cost them all.
    by_number: HashMap<u64, String>,
    in_chunk: HashMap<TreeChunk, usize>,
    /// The number the next file opened is read as an object by.
    next: u64,
    /// Moves on as a file is opened or written: what a read of one is kept by
    /// ([`Chunks::node_state`]).
    revision: u64,
}

/// An open file's create, who made it, and what it reads as.
#[derive(Clone)]
struct OpenedNode {
    /// The create that makes it: once closed, with its content.
    create: fs_protocol::FileAction,
    /// The number of that create among the file actions, once closed.
    closed: Option<u64>,
    ambient: Option<tilo_actions::ActionContext>,
    process: Option<u32>,
    /// The object its fields are read from.
    obj: ObjId,
    fields: Vec<(&'static str, automerge::ScalarValue)>,
}

impl Opened {
    fn by_obj(&self, obj: &ObjId) -> Option<(&String, &OpenedNode)> {
        let ObjId::Id(number, ..) = obj else {
            return None;
        };
        self.nodes
            .get_key_value(self.by_number.get(number)?)
            .filter(|(_, node)| node.obj == *obj)
    }

    fn insert(&mut self, id: String, node: OpenedNode) {
        if let ObjId::Id(number, ..) = &node.obj {
            self.by_number.insert(*number, id.clone());
        }
        let count = self.in_chunk.entry(node.chunk()).or_default();
        *count = count.saturating_add(1);
        if let Some(before) = self.nodes.insert(id, node) {
            self.forget(&before);
        }
    }

    fn remove(&mut self, id: &str) -> Option<OpenedNode> {
        let node = self.nodes.remove(id)?;
        self.forget(&node);
        Some(node)
    }

    fn forget(&mut self, node: &OpenedNode) {
        if let ObjId::Id(number, ..) = &node.obj {
            self.by_number.remove(number);
        }
        if let Some(closed) = node.closed {
            self.closed.remove(&closed);
        }
        if let Some(count) = self.in_chunk.get_mut(&node.chunk()) {
            *count = count.saturating_sub(1);
        }
    }
}

impl OpenedNode {
    /// The chunk its create makes it in.
    fn chunk(&self) -> TreeChunk {
        match &self.create {
            fs_protocol::FileAction::Create { document_id, .. } => document_id.chunk(),
            _ => 0,
        }
    }
}

/// The tree's own record and its chunks, each a document of its own.
pub(crate) struct Chunks {
    index: ChangeTrackedDoc,
    held: BTreeMap<TreeChunk, Chunk>,
    /// The nodes of the files open since their create, read from no record yet.
    opened: Opened,
    /// The chunk each node lives in, as the chunks hold them.
    located: HashMap<String, TreeChunk>,
    /// The last chunk whose node count was asked for, and the count, packed in one word: making
    /// a node asks the newest chunk how full it is, and counting it in the document walks every
    /// node it holds, so a create that asked again would cost the chunk per file. One word
    /// written atomically, because a namespace is shared by reference across the mount's threads
    /// and the answer is only a cache of what the document already holds.
    counted: AtomicU64,
    /// The chunk the tree's own record was last read to list, and that record's revision then:
    /// a chunk is never unlisted, so while the record is unchanged a node made in the same chunk
    /// reads nothing of it.
    listed: Option<(TreeChunk, u64)>,
    /// The workspace whose tree these are: a chunk made here is founded within it.
    workspace: String,
    /// The number the next file action written here takes: what the journal orders the file
    /// actions it keeps by, and what a change it keeps says it covers.
    next_action: u64,
    /// The file actions written since the journal last took them, when a journal keeps them
    /// ([`Chunks::keep_intents`]).
    intents: Option<Vec<super::Intent>>,
}

/// What [`Chunks::counted`] holds when no chunk's count is kept.
const NOT_COUNTED: u64 = u64::MAX;

/// The count of `chunk` as the one word [`Chunks::counted`] holds.
fn counted_word(chunk: TreeChunk, count: usize) -> u64 {
    (u64::from(chunk) << 32) | u64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

/// The chunk and count [`Chunks::counted`] holds, `None` when it holds none.
fn counted_value(word: u64) -> Option<(TreeChunk, usize)> {
    if word == NOT_COUNTED {
        return None;
    }
    let chunk = TreeChunk::try_from(word >> 32).ok()?;
    let count = usize::try_from(word & u64::from(u32::MAX)).ok()?;
    Some((chunk, count))
}

impl Clone for Chunks {
    fn clone(&self) -> Self {
        Self {
            index: self.index.clone(),
            held: self.held.clone(),
            opened: self.opened.clone(),
            located: self.located.clone(),
            counted: AtomicU64::new(self.counted.load(Ordering::Relaxed)),
            listed: self.listed,
            workspace: self.workspace.clone(),
            next_action: self.next_action,
            intents: self.intents.clone(),
        }
    }
}

/// Make `doc` a chunk of the tree: its map of nodes, which the record's founding stood up.
fn chunk_maps(doc: &mut AutoCommit) -> Result<ObjId, AutomergeError> {
    fs_protocol::tree::tree_nodes(doc)
}

impl Chunks {
    /// The workspace whose tree these are.
    pub(crate) fn workspace(&self) -> &str {
        &self.workspace
    }

    pub(super) fn new(
        index: AutoCommit,
        person: Option<tilo_actions::MemberId>,
        workspace: String,
    ) -> Self {
        Self {
            index: ChangeTrackedDoc::new(index, person),
            held: BTreeMap::new(),
            opened: Opened::default(),
            located: HashMap::new(),
            counted: AtomicU64::new(NOT_COUNTED),
            listed: None,
            workspace,
            next_action: 1,
            intents: None,
        }
    }

    /// Keep each file action written from now on until [`Self::take_intents`] takes it, numbered
    /// on from `next` at least: what the journal writes in place of the change it is part of.
    pub(super) fn keep_intents(&mut self, next: u64) {
        self.next_action = self.next_action.max(next);
        self.intents.get_or_insert_with(Vec::new);
    }

    /// The file actions kept since they were last taken, of chunk `chunk` alone when one is
    /// named, in the order they were written.
    pub(super) fn take_intents(&mut self, chunk: Option<TreeChunk>) -> Vec<super::Intent> {
        let Some(intents) = self.intents.as_mut() else {
            return Vec::new();
        };
        match chunk {
            None => std::mem::take(intents),
            Some(chunk) => {
                let (taken, kept) = std::mem::take(intents)
                    .into_iter()
                    .partition(|intent| intent.chunk == chunk);
                *intents = kept;
                taken
            }
        }
    }

    /// Whether a document holds an edit no file action kept since its journal last took it
    /// makes again ([`ChangeTrackedDoc::holds_unjournaled`]).
    pub(super) fn holds_unjournaled(&self) -> bool {
        self.index.holds_unjournaled()
            || self.held.values().any(|held| held.doc.holds_unjournaled())
    }

    /// The document of chunk `chunk`: the tree's own record for 0.
    pub(super) fn doc(&self, chunk: TreeChunk) -> Option<&ChangeTrackedDoc> {
        if chunk == 0 {
            return Some(&self.index);
        }
        self.held.get(&chunk).map(|chunk| &chunk.doc)
    }

    /// [`Self::doc`], to change, or to read what it holds to save, send or journal it: every
    /// closed file is written into its record first ([`Self::write_closed`]).
    pub(super) fn doc_mut(&mut self, chunk: TreeChunk) -> Option<&mut ChangeTrackedDoc> {
        self.write_closed();
        if chunk == 0 {
            return Some(&mut self.index);
        }
        self.held.get_mut(&chunk).map(|chunk| &mut chunk.doc)
    }

    /// Which state record `chunk` is in ([`ChangeTrackedDoc::revision`]), if this namespace
    /// holds it.
    pub(super) fn revision_of(&self, chunk: TreeChunk) -> Option<u64> {
        if chunk == 0 {
            return Some(self.index.revision());
        }
        if chunk == OPENED {
            return Some(self.opened.revision);
        }
        self.held.get(&chunk).map(|held| held.doc.revision())
    }

    pub(super) fn index(&self) -> &ChangeTrackedDoc {
        &self.index
    }

    /// The tree's own record, to change or to read whole: every closed file is written into its
    /// record first ([`Self::write_closed`]).
    pub(super) fn index_mut(&mut self) -> &mut ChangeTrackedDoc {
        self.write_closed();
        &mut self.index
    }

    /// The chunks that hold nodes, in order.
    pub(super) fn chunk_numbers(&self) -> Vec<TreeChunk> {
        self.held.keys().copied().collect()
    }

    /// Every record of the tree: the tree's own, then each chunk.
    pub(super) fn records(&self) -> impl Iterator<Item = TreeChunk> + '_ {
        std::iter::once(0).chain(self.held.keys().copied())
    }

    pub(super) fn chunk(&self, chunk: TreeChunk) -> Option<&Chunk> {
        self.held.get(&chunk)
    }

    /// The chunk `chunk`, made when this namespace holds none of it yet; listed in the tree's
    /// own record when `list`, as a chunk this device puts nodes in is. Every closed file is
    /// written into its record first ([`Self::write_closed`]).
    pub(super) fn chunk_or_new(
        &mut self,
        chunk: TreeChunk,
        list: bool,
    ) -> Result<&mut Chunk, AutomergeError> {
        self.write_closed();
        self.chunk_or_made(chunk, list)
    }

    /// [`Self::chunk_or_new`] as a file action is written: what writing a closed file uses.
    fn chunk_or_made(
        &mut self,
        chunk: TreeChunk,
        list: bool,
    ) -> Result<&mut Chunk, AutomergeError> {
        if chunk == 0 {
            return Err(AutomergeError::InvalidObjId(
                "the tree's own record holds no nodes".into(),
            ));
        }
        if !self.held.contains_key(&chunk) {
            let mut doc = super::started_from(super::founding_document(&self.workspace, chunk));
            doc.set_actor(self.index.get_actor().clone());
            let nodes = chunk_maps(&mut doc)?;
            self.held.insert(
                chunk,
                Chunk {
                    doc: ChangeTrackedDoc::sharing(doc, &self.index),
                    nodes,
                },
            );
        }
        // Looked up as the record holds it now, merges of other devices' listings included: a
        // node is made in the chunk on every create, and reading every chunk the tree lists for
        // each would cost the tree's size per file.
        if list && self.listed != Some((chunk, self.index.revision())) {
            if !fs_protocol::tree::lists_chunk(&*self.index, chunk) {
                // Listing a chunk writes the tree's own record's `chunks` map, which its
                // founding stood up: this device's pending edits are named as the mount's
                // first, so the listing is the one change it is.
                self.index.commit_named();
                fs_protocol::tree::list_chunk(&mut self.index, chunk)?;
            }
            self.listed = Some((chunk, self.index.revision()));
        }
        self.held
            .get_mut(&chunk)
            .ok_or_else(|| AutomergeError::InvalidObjId("chunk".into()))
    }

    /// Take `doc` in as chunk `chunk`'s document whole, in place of what this namespace held of
    /// it: the nodes it holds are located there.
    pub(super) fn adopt_chunk(
        &mut self,
        chunk: TreeChunk,
        mut doc: AutoCommit,
    ) -> Result<(), AutomergeError> {
        self.write_closed();
        doc.set_actor(self.index.get_actor().clone());
        self.forget_node_count();
        if chunk == 0 {
            self.index.replace_document(doc);
            return Ok(());
        }
        let nodes = chunk_maps(&mut doc)?;
        if let Some(old) = self.held.remove(&chunk) {
            for id in old.doc.keys(&old.nodes) {
                self.located.remove(&id);
            }
        }
        let placed = collab_types::tree_placement::placements(&*self.index);
        for id in doc.keys(&nodes) {
            if placed.get(&id).is_none_or(|placed| *placed == chunk) {
                self.located.insert(id, chunk);
            }
        }
        self.held.insert(
            chunk,
            Chunk {
                doc: ChangeTrackedDoc::sharing(doc, &self.index),
                nodes,
            },
        );
        Ok(())
    }

    /// Found each record held here again on the founding the workspace derives for it alone, when
    /// it stands on another as well: one kept from before the workspace was part of every
    /// record's derivation, which the workspace refuses as a founding not its own, with every
    /// change built on it, and one that took the derived founding in beside such a founding, and
    /// one whose mount named its root as a founding of its own before the workspace said whose
    /// device it was, which no workspace admits either. What stands on the derived founding
    /// alone stays — the workspace's own history among it — and what the record reads as is
    /// written as the mount's edit over it; only the refused founding and what builds on it go.
    /// Answers the records founded again.
    ///
    /// # Errors
    /// What a record reads as cannot be written over its founding.
    pub(super) fn found_again(&mut self) -> Result<Vec<TreeChunk>, AutomergeError> {
        self.write_closed();
        let named = self.index.named();
        let mut again = Vec::new();
        for chunk in std::iter::once(0).chain(self.chunk_numbers()) {
            let Some(derived) = super::founding_document(&self.workspace, chunk) else {
                continue;
            };
            // The founding's containers, holding what the record holds in each.
            let Hydrated::Map(containers) = derived.hydrate(&ROOT, None)? else {
                continue;
            };
            let Some(doc) = self.doc_mut(chunk) else {
                continue;
            };
            let Some(mut founded) = doc.founded_apart(derived, named)? else {
                continue;
            };
            let Hydrated::Map(mut content) = doc.hydrate(&ROOT, None)? else {
                continue;
            };
            // Each container holds what every founding's container of its name holds: the
            // record reads the one its merge settled on, and the items of the others were made
            // in them, never lost.
            for (key, container) in containers.iter() {
                let mut held = match &container.value {
                    Hydrated::Map(_) => automerge::hydrate::Map::default(),
                    _ => continue,
                };
                for (value, id) in doc.get_all(&ROOT, key.as_str())? {
                    if let (Value::Object(ObjType::Map), Hydrated::Map(items)) =
                        (value, doc.hydrate(&id, None)?)
                    {
                        // The one the merge settled on comes last, and keeps its items.
                        held.extend(
                            items
                                .iter()
                                .map(|(item, value)| (item.clone(), value.clone())),
                        );
                    }
                }
                let entry = content
                    .entry(key.clone())
                    .or_insert_with(|| container.clone());
                entry.value = Hydrated::Map(held);
            }
            founded.set_actor(doc.get_actor().clone());
            founded
                .update_object(&ROOT, &Hydrated::Map(content))
                .map_err(|error| match error {
                    automerge::error::UpdateObjectError::Automerge(error) => error,
                    // A container the record keeps under another type than its founding's.
                    automerge::error::UpdateObjectError::ChangeType => {
                        AutomergeError::InvalidObjId(error.to_string())
                    }
                })?;
            doc.found_again(founded);
            if let Some(held) = self.held.get_mut(&chunk) {
                held.nodes = chunk_maps(&mut held.doc)?;
            }
            again.push(chunk);
        }
        if !again.is_empty() {
            self.locate_all();
        }
        Ok(again)
    }

    /// Where the node `id` lives now, as the chunk `chunk` reads: what a change to that chunk
    /// moves.
    pub(super) fn locate(&mut self, chunk: TreeChunk, id: &str) {
        self.forget_node_count();
        let held = self
            .held
            .get(&chunk)
            .is_some_and(|held| map_object(&held.doc, &held.nodes, id).is_some())
            && self.lives_in(id, chunk);
        if held {
            self.located.insert(id.to_owned(), chunk);
        } else if self.located.get(id) == Some(&chunk) {
            self.located.remove(id);
        }
    }

    /// Locate every node every chunk holds: what opening a namespace does.
    pub(super) fn locate_all(&mut self) {
        self.forget_node_count();
        self.located.clear();
        let placed = collab_types::tree_placement::placements(&*self.index);
        for (&chunk, held) in &self.held {
            for id in held.doc.keys(&held.nodes) {
                if placed.get(&id).is_none_or(|placed| *placed == chunk) {
                    self.located.insert(id, chunk);
                }
            }
        }
        for id in self.opened.nodes.keys() {
            self.located.insert(id.clone(), OPENED);
        }
    }

    /// The node `id`'s object.
    /// The state what is read of node `id` comes from: the chunk it lives in, that chunk's
    /// document's revision, and the tree's own record's, which names what a version was carried
    /// into. Two reads at the same state read the same node.
    pub(super) fn node_state(&self, id: &str) -> Option<(TreeChunk, u64, u64)> {
        let chunk = *self.located.get(id)?;
        let revision = self.revision_of(chunk)?;
        Some((chunk, revision, self.index.revision()))
    }

    pub(super) fn node(&self, id: &str) -> Option<Obj> {
        let chunk = *self.located.get(id)?;
        if chunk == OPENED {
            let id = self.opened.nodes.get(id)?.obj.clone();
            return Some(Obj { chunk, id });
        }
        let held = self.held.get(&chunk)?;
        map_object(&held.doc, &held.nodes, id).map(|id| Obj { chunk, id })
    }

    /// Make the node `create` makes, a file opened as it is made, done in `ambient` by
    /// `process`, to be written with its content at its close: read as any node is until then,
    /// but held by no record, kept by no journal and sent to nobody. A file that is never closed,
    /// because the process ends while it is open, is lost with the bytes written to it.
    pub(super) fn open_create(
        &mut self,
        create: &fs_protocol::FileAction,
        (ambient, process): (Option<&tilo_actions::ActionContext>, Option<u32>),
    ) -> Result<(), tilo_actions::ActionError> {
        let fields = create.created_fields()?;
        let node = create.node();
        let number = self.opened.next;
        self.opened.next = number.saturating_add(1);
        self.opened.revision = super::changes::next_revision();
        self.opened.insert(
            node.to_owned(),
            OpenedNode {
                create: create.clone(),
                closed: None,
                ambient: ambient.cloned(),
                process,
                obj: ObjId::Id(number, automerge::ActorId::from(OPENED_ACTOR), 0),
                fields,
            },
        );
        self.located.insert(node.to_owned(), OPENED);
        Ok(())
    }

    /// Whether `id` is a file open since its create and not closed, which no record holds and
    /// no journal keeps yet.
    pub(super) fn is_opened(&self, id: &str) -> bool {
        self.located.get(id) == Some(&OPENED)
            && self
                .opened
                .nodes
                .get(id)
                .is_some_and(|node| node.closed.is_none())
    }

    /// How many of the open files are made in chunk `chunk`.
    fn opened_in(&self, chunk: TreeChunk) -> usize {
        self.opened.in_chunk.get(&chunk).copied().unwrap_or(0)
    }

    /// Take the open file `id` out of the open files: what writing it into its record starts
    /// with.
    fn take_opened(&mut self, id: &str) -> Option<OpenedNode> {
        let node = self.opened.remove(id)?;
        self.opened.revision = super::changes::next_revision();
        if self.located.get(id) == Some(&OPENED) {
            self.located.remove(id);
        }
        Some(node)
    }

    /// Write the create of the open file `id` into its record, as it was made: the file is then a
    /// node as any other, which every change after it changes. A closed file is written with
    /// every closed file before it.
    pub(super) fn write_opened(&mut self, id: &str) -> Result<(), tilo_actions::ActionError> {
        self.write_closed();
        if !self.is_opened(id) {
            return Ok(());
        }
        let Some(node) = self.take_opened(id) else {
            return Ok(());
        };
        self.write_action(&node.create, (node.ambient.as_ref(), node.process))
    }

    /// [`Self::write_opened`] of every open file.
    pub(super) fn write_every_opened(&mut self) -> Result<(), tilo_actions::ActionError> {
        self.write_closed();
        let ids: Vec<String> = self.opened.nodes.keys().cloned().collect();
        for id in ids {
            self.write_opened(&id)?;
        }
        Ok(())
    }

    /// Whether a closed file waits to be written into its record.
    pub(super) fn holds_closed(&self) -> bool {
        !self.opened.closed.is_empty()
    }

    /// Write every closed file into its record, in the order of its number
    /// ([`Self::write_closed_up_to`]).
    pub(super) fn write_closed(&mut self) {
        while self.write_closed_up_to(usize::MAX) {}
    }

    /// Write up to `limit` closed files into their records, the lowest numbers first, as the
    /// file actions they were numbered as when their closes were answered: answers whether more
    /// wait.
    ///
    /// # Panics
    /// A closed file's create does not write into its record. Its name was checked as its close
    /// was answered, and the write touches nothing but the documents in memory, so this is a
    /// broken namespace: carrying on would drop a file whose close was answered.
    #[allow(
        clippy::expect_used,
        reason = "a close already answered cannot be refused; only a broken namespace fails here"
    )]
    pub(super) fn write_closed_up_to(&mut self, limit: usize) -> bool {
        for _ in 0..limit {
            let Some((&number, id)) = self.opened.closed.first_key_value() else {
                return false;
            };
            let id = id.clone();
            let Some(node) = self.take_opened(&id) else {
                self.opened.closed.remove(&number);
                continue;
            };
            let _writes = tracing::trace_span!("namespace.write_closed").entered();
            self.write_numbered(&node.create, (node.ambient.as_ref(), node.process), number)
                .expect(
                    "a closed file's create, its name checked at its close, writes into its record",
                );
        }
        self.holds_closed()
    }

    /// Answer the close of the open file `action` writes, when a journal keeps the file actions
    /// and the write is its first, by whoever made it: its create with that content is numbered
    /// and kept for the journal, and the file is written into its record later
    /// ([`Self::write_closed`]). Whether the close was answered so.
    fn close_opened(
        &mut self,
        action: &fs_protocol::FileAction,
        (ambient, process): (Option<&tilo_actions::ActionContext>, Option<u32>),
    ) -> Result<bool, tilo_actions::ActionError> {
        let node = action.node();
        if self.intents.is_none() || !self.is_opened(node) {
            return Ok(false);
        }
        let Some(opened) = self.opened.nodes.get(node) else {
            return Ok(false);
        };
        if opened.ambient.as_ref() != ambient || opened.process != process {
            return Ok(false);
        }
        let Some(create) = with_content(&opened.create, action) else {
            return Ok(false);
        };
        let fs_protocol::FileAction::Create { document_id, .. } = &create else {
            return Ok(false);
        };
        let chunk = document_id.chunk();
        let fields = create.created_fields()?;
        let number = self.next_action;
        self.next_action = number.saturating_add(1);
        if let Some(intents) = self.intents.as_mut() {
            intents.push(super::Intent {
                chunk,
                number,
                action: create.clone(),
                ambient: ambient.cloned(),
            });
        }
        if let Some(opened) = self.opened.nodes.get_mut(node) {
            opened.create = create;
            opened.fields = fields;
            opened.closed = Some(number);
        }
        self.opened.closed.insert(number, node.to_owned());
        self.opened.revision = super::changes::next_revision();
        // What keeps the journal hears of the action as of any other.
        self.index.announce();
        Ok(true)
    }

    /// Make the node `id` in chunk `chunk`, an empty map: what a test that builds a tree by
    /// hand writes.
    #[cfg(test)]
    pub(super) fn put_node(&mut self, chunk: TreeChunk, id: &str) -> Result<Obj, AutomergeError> {
        let held = self.chunk_or_new(chunk, true)?;
        let nodes = held.nodes.clone();
        let made = held.doc.put_object(&nodes, id, ObjType::Map)?;
        self.forget_node_count();
        self.located.insert(id.to_owned(), chunk);
        Ok(Obj { chunk, id: made })
    }

    /// Write the file action `action` done by `invoker` into the document of the chunk its
    /// node lives in: for a node it makes, the chunk its document id names, made and listed
    /// when this namespace holds none of it yet.
    pub(super) fn write_action(
        &mut self,
        action: &fs_protocol::FileAction,
        (ambient, process): (Option<&tilo_actions::ActionContext>, Option<u32>),
    ) -> Result<(), tilo_actions::ActionError> {
        if self.close_opened(action, (ambient, process))? {
            return Ok(());
        }
        // A create makes a node of its own and builds on none, so the closes waiting to be
        // written into their records need not reach them first: every read of a record to save,
        // journal or send it writes them before it does ([`Self::doc_mut`]), and the change it
        // writes then covers them. Writing them here made a folder made during a copy pay every
        // file the copy had closed since the last such read, so a create cost the copy's window
        // of closes rather than its one node.
        if !matches!(action, fs_protocol::FileAction::Create { .. }) {
            self.write_closed();
        }
        let merged;
        let action = match self.settle_opened(action, (ambient, process))? {
            Some(create) => {
                merged = create;
                &merged
            }
            None => action,
        };
        let number = self.next_action;
        let chunk = self.write_numbered(action, (ambient, process), number)?;
        self.next_action = number.saturating_add(1);
        if let Some(intents) = self.intents.as_mut() {
            let _intends = tracing::trace_span!("namespace.intent").entered();
            intents.push(super::Intent {
                chunk,
                number,
                action: action.clone(),
                ambient: ambient.cloned(),
            });
        }
        Ok(())
    }

    /// Before `action` is written on a file open since its create: its first write, by whoever
    /// made it, is its create with that content, answered to be written in its place; anything
    /// else is written after the create as it was made.
    fn settle_opened(
        &mut self,
        action: &fs_protocol::FileAction,
        (ambient, process): (Option<&tilo_actions::ActionContext>, Option<u32>),
    ) -> Result<Option<fs_protocol::FileAction>, tilo_actions::ActionError> {
        let node = action.node();
        if matches!(action, fs_protocol::FileAction::Create { .. }) || !self.is_opened(node) {
            return Ok(None);
        }
        let Some(opened) = self.take_opened(node) else {
            return Ok(None);
        };
        if opened.ambient.as_ref() == ambient
            && opened.process == process
            && let Some(create) = with_content(&opened.create, action)
        {
            return Ok(Some(create));
        }
        self.write_action(&opened.create, (opened.ambient.as_ref(), opened.process))?;
        Ok(None)
    }

    /// Write `intent` again, as the journal kept it: a file action written before the process
    /// ended, which no change on disk holds.
    pub(super) fn replay(
        &mut self,
        intent: &super::Intent,
    ) -> Result<(), tilo_actions::ActionError> {
        self.write_closed();
        self.write_numbered(
            &intent.action,
            (intent.ambient.as_ref(), None),
            intent.number,
        )?;
        self.next_action = self.next_action.max(intent.number.saturating_add(1));
        Ok(())
    }

    /// [`Self::write_action`] of file action number `number`: answers the chunk it wrote.
    fn write_numbered(
        &mut self,
        action: &fs_protocol::FileAction,
        (ambient, process): (Option<&tilo_actions::ActionContext>, Option<u32>),
        number: u64,
    ) -> Result<TreeChunk, tilo_actions::ActionError> {
        let node = action.node();
        let locates = tracing::trace_span!("namespace.action.locate").entered();
        let chunk = match action {
            fs_protocol::FileAction::Create { document_id, .. } => {
                let chunk = document_id.chunk();
                let listed = self.index.revision();
                self.chunk_or_made(chunk, true)?;
                if self.index.revision() != listed && self.index.pending_ops() > 0 {
                    // The chunk was listed for this node: that is part of making it.
                    let described = action.described();
                    self.index.name_as(
                        &fs_protocol::tree::document_id(),
                        described.what,
                        node,
                        ambient,
                    );
                }
                chunk
            }
            _ => *self.located.get(node).ok_or_else(|| {
                tilo_actions::ActionError::Refused(format!("the tree holds no node {node}"))
            })?,
        };
        let document = self.record_of(chunk);
        // A chunk's map of nodes is where the chunk says it is, not looked up for every action.
        let (doc, nodes) = if chunk == 0 {
            (&mut self.index, None)
        } else {
            let held = self
                .held
                .get_mut(&chunk)
                .ok_or_else(|| tilo_actions::ActionError::Refused(format!("no chunk {chunk}")))?;
            (&mut held.doc, Some(&held.nodes))
        };
        drop(locates);
        doc.write_action(&document, action, (ambient, process), (number, nodes))?;
        let _locates = tracing::trace_span!("namespace.action.locate").entered();
        if matches!(action, fs_protocol::FileAction::Purge { .. }) {
            self.located.remove(node);
        } else {
            self.located.insert(node.to_owned(), chunk);
        }
        // A create is the one action that adds a node to the chunk's map, and the count the
        // next create asks for is this one's plus it.
        if matches!(action, fs_protocol::FileAction::Create { .. })
            && let Some((counted, count)) = counted_value(self.counted.load(Ordering::Relaxed))
            && counted == chunk
        {
            self.counted.store(
                counted_word(chunk, count.saturating_add(1)),
                Ordering::Relaxed,
            );
        }
        Ok(chunk)
    }

    /// Every node id, in order.
    pub(super) fn sorted_node_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.located.keys().cloned().collect();
        ids.sort_unstable();
        ids
    }

    /// Every node id, in no order.
    pub(super) fn node_ids(&self) -> impl Iterator<Item = &String> + '_ {
        self.located.keys()
    }

    /// List chunk `to` for `wanted` in the tree's own record, when it is not listed yet, and
    /// place node `id` there: one change of the record, named as listing the node's chunk.
    fn place_in_index(
        &mut self,
        id: &str,
        to: TreeChunk,
        wanted: &collab_types::tree_placement::ChunkReaders,
    ) -> Result<(), AutomergeError> {
        self.index.commit_named();
        let listing = match wanted {
            collab_types::tree_placement::ChunkReaders::Set(readers) => {
                automerge::ScalarValue::Str(readers.as_str().into())
            }
            _ => automerge::ScalarValue::Boolean(true),
        };
        let chunks = fs_protocol::tree::root_map(&mut self.index, fs_protocol::tree::CHUNKS_KEY)?;
        if self.index.get(&chunks, to.to_string())?.is_none() {
            self.index.put(&chunks, to.to_string(), listing)?;
        }
        let placements = fs_protocol::tree::root_map(
            &mut self.index,
            collab_types::tree_placement::FILES_TREE_PLACEMENTS,
        )?;
        self.index.put(&placements, id, u64::from(to))?;
        let list_chunk = tilo_actions::Did::Verb(tilo_actions::VerbCall::new(
            tilo_actions::ActionKey::new(
                fs_protocol::tree::FILES_APP,
                fs_protocol::tree::TREE_KIND,
                fs_protocol::file_action::verbs::LIST_CHUNK,
            ),
            [],
        ));
        self.index
            .name_as(&fs_protocol::tree::document_id(), list_chunk, id, None);
        self.index.commit_named();
        Ok(())
    }

    /// How many nodes chunk `chunk` holds. Counting it in the document walks every node, so the
    /// answer is kept: placing a node asks the newest chunk's count before every create.
    pub(super) fn nodes_in(&self, chunk: TreeChunk) -> usize {
        self.nodes_held_in(chunk)
            .saturating_add(self.opened_in(chunk))
    }

    /// [`Self::nodes_in`] that the chunk's document holds.
    fn nodes_held_in(&self, chunk: TreeChunk) -> usize {
        if let Some((counted, count)) = counted_value(self.counted.load(Ordering::Relaxed))
            && counted == chunk
        {
            return count;
        }
        let count = self
            .held
            .get(&chunk)
            .map_or(0, |held| held.doc.length(&held.nodes));
        self.counted
            .store(counted_word(chunk, count), Ordering::Relaxed);
        count
    }

    /// The chunk a new node goes in: the newest one this tree holds that every member reads.
    pub(super) fn newest_chunk(&self) -> Option<TreeChunk> {
        self.held
            .keys()
            .rev()
            .find(|chunk| !self.sealed(**chunk))
            .copied()
    }

    /// The newest chunk this tree holds or lists, whoever reads it: a chunk made next is
    /// numbered after it.
    pub(super) fn last_chunk(&self) -> Option<TreeChunk> {
        let listed = fs_protocol::tree::listed_chunks(&*self.index)
            .last()
            .copied();
        self.held.keys().next_back().copied().max(listed)
    }

    /// Whether the tree's own record lists chunk `chunk` as sealed to a reader set.
    fn sealed(&self, chunk: TreeChunk) -> bool {
        !matches!(
            collab_types::tree_placement::chunk_readers(&*self.index, chunk),
            collab_types::tree_placement::ChunkReaders::Every
                | collab_types::tree_placement::ChunkReaders::Unlisted
        )
    }

    /// Whether node `id` lives in chunk `chunk`, as the tree's own record places it: where its
    /// placement says, or anywhere a node with none is held.
    fn lives_in(&self, id: &str, chunk: TreeChunk) -> bool {
        collab_types::tree_placement::placed_chunk(&*self.index, id)
            .is_none_or(|placed| placed == chunk)
    }

    /// The record chunk `chunk` travels as, as the tree's own record lists who reads it.
    pub(super) fn record_of(&self, chunk: TreeChunk) -> String {
        fs_protocol::tree::chunk_record(&*self.index, chunk)
    }

    /// Move node `id` to a chunk `readers` read (`None`: every member), keeping its id and
    /// everything it holds: the tree's own record lists the chunk for them and places the node
    /// there, and the chunk it leaves deletes its entry, so its readers there are sent none of
    /// what it is from now on. Answers the chunk it lives in now, `None` when the tree holds no
    /// such node; a node already in a chunk of `readers` stays.
    ///
    /// # Errors
    /// A document refused the change.
    pub(super) fn place(
        &mut self,
        id: &str,
        readers: Option<&str>,
    ) -> Result<Option<TreeChunk>, tilo_actions::ActionError> {
        use collab_types::tree_placement::ChunkReaders;
        let refused = |error: AutomergeError| tilo_actions::ActionError::Refused(error.to_string());
        if self.is_opened(id) {
            self.write_opened(id)?;
        }
        self.write_closed();
        let Some(from) = self.located.get(id).copied() else {
            return Ok(None);
        };
        let wanted = readers.map_or(ChunkReaders::Every, |readers| {
            ChunkReaders::Set(readers.to_owned())
        });
        let readers_of =
            |chunk| match collab_types::tree_placement::chunk_readers(&*self.index, chunk) {
                ChunkReaders::Unlisted => ChunkReaders::Every,
                readers => readers,
            };
        if readers_of(from) == wanted {
            return Ok(Some(from));
        }
        // A chunk of these readers with room, else a new one after every chunk there is.
        let to = self
            .held
            .keys()
            .rev()
            .copied()
            .find(|chunk| {
                readers_of(*chunk) == wanted
                    && self.nodes_held_in(*chunk) < fs_protocol::tree::CHUNK_NODES
            })
            .unwrap_or_else(|| {
                self.last_chunk()
                    .map_or(fs_protocol::FIRST_TREE_CHUNK, |last| last.saturating_add(1))
            });
        let Some(left) = self.held.get(&from) else {
            return Ok(None);
        };
        let node = map_object(&left.doc, &left.nodes, id)
            .ok_or_else(|| tilo_actions::ActionError::Refused(format!("no node {id}")))?;
        let fields = left.doc.hydrate(&node, None).map_err(refused)?;
        let moved = tilo_actions::Did::Verb(tilo_actions::VerbCall::new(
            tilo_actions::ActionKey::new(
                fs_protocol::tree::FILES_APP,
                fs_protocol::tree::TREE_KIND,
                fs_protocol::file_action::verbs::MOVE,
            ),
            [],
        ));
        // The chunk it goes to holds it first, then the tree's own record names it there, then
        // the chunk it left lets it go: each goes out after what it names.
        let record = self.record_of(to);
        let target = self.chunk_or_made(to, false).map_err(refused)?;
        let nodes = target.nodes.clone();
        let made = target
            .doc
            .put_object(&nodes, id, ObjType::Map)
            .map_err(refused)?;
        target
            .doc
            .update_object(&made, &fields)
            .map_err(|error| tilo_actions::ActionError::Refused(error.to_string()))?;
        target.doc.name_as(&record, moved.clone(), id, None);
        target.doc.commit_named();
        self.place_in_index(id, to, &wanted).map_err(refused)?;
        let from_record = self.record_of(from);
        if let Some(left) = self.held.get_mut(&from) {
            let nodes = left.nodes.clone();
            left.doc.delete(&nodes, id).map_err(refused)?;
            left.doc.name_as(&from_record, moved, id, None);
            left.doc.commit_named();
        }
        self.forget_node_count();
        self.located.insert(id.to_owned(), to);
        Ok(Some(to))
    }

    /// Forget the kept node count: nodes arrived from somewhere other than a create here.
    fn forget_node_count(&self) {
        self.counted.store(NOT_COUNTED, Ordering::Relaxed);
    }

    /// Up to `limit` node ids in key order after `after`, over every chunk.
    pub(super) fn node_ids_after(&self, after: Option<&str>, limit: usize) -> Vec<String> {
        let start = after.map_or(std::ops::Bound::Unbounded, |id| {
            std::ops::Bound::Excluded(id.to_string())
        });
        let mut ids: Vec<String> = self
            .held
            .values()
            .flat_map(|held| {
                held.doc
                    .map_range(&held.nodes, (start.clone(), std::ops::Bound::Unbounded))
                    .take(limit)
                    .map(|item| item.key.into_owned())
                    .collect::<Vec<_>>()
            })
            .collect();
        ids.sort_unstable();
        ids.truncate(limit);
        ids
    }

    pub(super) fn get(
        &self,
        obj: &Obj,
        prop: impl Into<Prop>,
    ) -> Result<Option<(Value<'_>, Obj)>, AutomergeError> {
        if obj.chunk == OPENED {
            return Ok(self
                .opened_field(obj, prop.into())
                .map(|value| (value, obj.clone())));
        }
        let doc = self.doc_of(obj)?;
        Ok(doc.get(&obj.id, prop)?.map(|(value, id)| {
            (
                value,
                Obj {
                    chunk: obj.chunk,
                    id,
                },
            )
        }))
    }

    pub(super) fn get_all(
        &self,
        obj: &Obj,
        prop: impl Into<Prop>,
    ) -> Result<Vec<(Value<'_>, Obj)>, AutomergeError> {
        if obj.chunk == OPENED {
            return Ok(self
                .opened_field(obj, prop.into())
                .map(|value| (value, obj.clone()))
                .into_iter()
                .collect());
        }
        let doc = self.doc_of(obj)?;
        Ok(doc
            .get_all(&obj.id, prop)?
            .into_iter()
            .map(|(value, id)| {
                (
                    value,
                    Obj {
                        chunk: obj.chunk,
                        id,
                    },
                )
            })
            .collect())
    }

    pub(super) fn keys(&self, obj: &Obj) -> Vec<String> {
        if obj.chunk == OPENED {
            return self
                .opened
                .by_obj(&obj.id)
                .map(|(_, node)| {
                    node.fields
                        .iter()
                        .map(|(key, _)| (*key).to_owned())
                        .collect()
                })
                .unwrap_or_default();
        }
        self.doc(obj.chunk)
            .map(|doc| doc.keys(&obj.id).collect())
            .unwrap_or_default()
    }

    pub(super) fn put(
        &mut self,
        obj: &Obj,
        prop: impl Into<Prop>,
        value: impl Into<automerge::ScalarValue>,
    ) -> Result<(), AutomergeError> {
        let obj = self.written(obj)?;
        self.doc_of_mut(&obj)?.put(&obj.id, prop, value)
    }

    pub(super) fn delete(
        &mut self,
        obj: &Obj,
        prop: impl Into<Prop>,
    ) -> Result<(), AutomergeError> {
        let obj = self.written(obj)?;
        self.doc_of_mut(&obj)?.delete(&obj.id, prop)
    }

    /// The field `prop` of the open file whose node is `obj`, as its create gives it.
    fn opened_field(&self, obj: &Obj, prop: Prop) -> Option<Value<'_>> {
        let Prop::Map(key) = prop else {
            return None;
        };
        let (_, node) = self.opened.by_obj(&obj.id)?;
        node.fields
            .iter()
            .find(|(field, _)| *field == key)
            .map(|(_, value)| Value::Scalar(std::borrow::Cow::Borrowed(value)))
    }

    /// `obj` as its record holds it: an open file's node is written into its record first, so
    /// an edit of it is never made where nothing keeps it.
    fn written(&mut self, obj: &Obj) -> Result<Obj, AutomergeError> {
        if obj.chunk != OPENED {
            return Ok(obj.clone());
        }
        let node = self
            .opened
            .by_obj(&obj.id)
            .map(|(id, _)| id.clone())
            .ok_or_else(|| AutomergeError::InvalidObjId(obj.to_string()))?;
        self.write_opened(&node)
            .map_err(|error| AutomergeError::InvalidObjId(error.to_string()))?;
        self.node(&node)
            .ok_or_else(|| AutomergeError::InvalidObjId(node))
    }

    fn doc_of(&self, obj: &Obj) -> Result<&ChangeTrackedDoc, AutomergeError> {
        self.doc(obj.chunk)
            .ok_or_else(|| AutomergeError::InvalidObjId(format!("chunk {}", obj.chunk)))
    }

    fn doc_of_mut(&mut self, obj: &Obj) -> Result<&mut ChangeTrackedDoc, AutomergeError> {
        self.doc_mut(obj.chunk)
            .ok_or_else(|| AutomergeError::InvalidObjId(format!("chunk {}", obj.chunk)))
    }

    /// Each record's heads, the tree's own first.
    pub(super) fn heads(&mut self) -> BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> {
        self.write_closed();
        let mut heads = BTreeMap::from([(0, self.index.get_heads())]);
        for (&chunk, held) in &mut self.held {
            heads.insert(chunk, held.doc.get_heads());
        }
        heads
    }

    /// Every record, mutably: the tree's own first.
    pub(super) fn each_mut(&mut self) -> impl Iterator<Item = (TreeChunk, &mut ChangeTrackedDoc)> {
        self.write_closed();
        std::iter::once((0, &mut self.index)).chain(
            self.held
                .iter_mut()
                .map(|(&chunk, held)| (chunk, &mut held.doc)),
        )
    }

    pub(super) fn subscribe(&self) -> tokio::sync::watch::Receiver<()> {
        self.index.subscribe()
    }
}

/// `create` made with the content `write` gives it: what a file's first write after its create
/// is written as. `None` when `write` is not a write.
fn with_content(
    create: &fs_protocol::FileAction,
    write: &fs_protocol::FileAction,
) -> Option<fs_protocol::FileAction> {
    let (
        fs_protocol::FileAction::Write {
            hash,
            size,
            mtime,
            author,
            ..
        },
        fs_protocol::FileAction::Create {
            node,
            document_id,
            parent,
            name,
            kind,
            ..
        },
    ) = (write, create)
    else {
        return None;
    };
    Some(fs_protocol::FileAction::Create {
        node: node.clone(),
        document_id: *document_id,
        parent: parent.clone(),
        name: name.clone(),
        kind: *kind,
        hash: hash.clone(),
        size: *size,
        mtime: *mtime,
        author: author.clone(),
    })
}

/// The map object at `key` of `parent` in `doc`.
fn map_object(doc: &AutoCommit, parent: &ObjId, key: &str) -> Option<ObjId> {
    match doc.get(parent, key) {
        Ok(Some((Value::Object(ObjType::Map), id))) => Some(id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "a test failing is its assertion failing"
    )]

    use super::*;
    use crate::namespace::MountAuthor;

    /// The tree's own record as a fresh mount founds it, with no chunks yet.
    fn founded() -> Chunks {
        let index =
            super::super::started_from(super::super::founding_document(MountAuthor::UNSHARED, 0));
        Chunks::new(index, None, MountAuthor::UNSHARED.to_owned())
    }

    /// A chunk is listed once, by whoever lists it first: a node made in a chunk this mount
    /// listed, or another device listed and this one merged, writes no listing of it again,
    /// and a chunk nobody listed yet is listed by the node made in it.
    #[test]
    fn a_chunk_is_listed_once_whoever_listed_it() {
        let mut here = founded();
        let mut there = here.clone();
        there
            .index_mut()
            .set_actor(automerge::ActorId::from(b"there".as_slice()));

        here.chunk_or_new(1, true).unwrap();
        here.index_mut().commit();
        here.chunk_or_new(1, true).unwrap();
        assert_eq!(here.index().pending_ops(), 0, "its own listing is read");

        // Another device lists chunk 2 meanwhile, and this one takes its change in.
        there.chunk_or_new(2, true).unwrap();
        there.index_mut().commit();
        tilo_automerge::ApplyIncoming::merge_incoming(&mut **here.index_mut(), there.index_mut())
            .unwrap();
        here.chunk_or_new(2, true).unwrap();
        assert_eq!(
            here.index().pending_ops(),
            0,
            "a listing merged from another device is read"
        );

        here.chunk_or_new(3, true).unwrap();
        assert!(here.index().pending_ops() > 0, "a new chunk is listed");
        assert!(fs_protocol::tree::lists_chunk(&**here.index(), 3));
        assert_eq!(
            fs_protocol::tree::listed_chunks(&**here.index()),
            vec![1, 2, 3]
        );
    }
}
