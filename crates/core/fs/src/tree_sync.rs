//! One workspace's file tree kept converged between a [`Namespace`] on this computer and the
//! workspace's records: the tree's own record and its chunks, each a record of its own.
//!
//! A workspace's file truth is its tree ([`fs_protocol::tree`]): the tree's own record and its
//! chunks, each a record of its own, whose nodes name each file's content by hash. This module
//! holds one such tree on this computer and keeps it in step with the peer the workspace is
//! reached through: a change a record brings merges into the namespace (and what resolving it
//! wrote goes back), and a change the namespace makes (a file copied into the mount) goes out as
//! the next change of the record that holds the file. A write costs what its chunk costs,
//! whatever the tree holds: one change of one record, kept on disk as that record alone.
//!
//! A document reaches the workspace before anything names it: a chunk this device starts goes
//! out, and the workspace's server says it holds it, before any other document of the tree goes
//! out again (the tree's own document lists the chunk, and another chunk's node may sit in a
//! folder of it). A tree whose own document names a chunk the workspace never got reads as
//! missing what that chunk holds, on every device; this order never makes one, whenever this
//! process ends.
//!
//! Every change the mount makes is on disk before the mount answers for it
//! ([`crate::kept_documents`]): a process killed in the middle of a burst starts again with every
//! file it answered for, and sends what the workspace does not hold yet. The heads each record
//! was last merged at are kept beside it, so a restart asks each record only what changed since.
//!
//! Writes that come in a burst (a checkout writing thousands of files) go out together: the
//! changes the namespace made within [`BATCH`] of the first one leave as one write per record
//! they changed. A change made whole at once ([`TreeSync::change`]: a put, a file manager's verb)
//! is its own burst, and goes out without that wait.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fs_protocol::TreeChunk;
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::DocumentAnswer;
use tokio::sync::broadcast::error::RecvError;

use crate::kept_documents::KeptDocuments;
use crate::namespace::{MountAuthor, Namespace};

mod change;
pub mod remote;
pub use change::{FileToPut, PlacedFile};

/// The app whose record a workspace's tree is.
pub const FILES_APP: &str = fs_protocol::tree::FILES_APP;

/// The route a record of `workspace`'s tree is opened by.
#[must_use]
pub fn document_for(chunk: TreeChunk) -> String {
    fs_protocol::tree::chunk_document_id(chunk)
}

/// The target the event each turn a pass takes of the namespace is said on: a test reads it to
/// see the pass hand the namespace back between records.
const TURN_TARGET: &str = "tilo_fs::tree_turn";
/// The target each hold of the namespace is said on: its span names the step holding it
/// (`site`), and the `record.*` spans under it say what the hold did. A test weighs the holds.
pub(crate) const HOLD_TARGET: &str = "tilo_fs::namespace_hold";
/// How long changes made here may wait for a document of the tree that does not read here before
/// the folder says they wait, and why, rather than that they are going out.
const STUCK_AFTER: Duration = Duration::from_secs(120);
/// How long the changes after a first unsent one wait to go out with it: a
/// burst of writes becomes one write per record, and a single write waits no
/// longer than a person notices.
const BATCH: Duration = Duration::from_millis(200);

/// How many bytes of changes one write of a record carries at most: well under the most a
/// document write may carry, so changes made while a record could not go out go out over
/// several writes, each building on the last, instead of one no host takes.
const WRITE_BUDGET: usize = collab_types::document_transfer::MAX_DOCUMENT_TRANSFER_BYTES / 2;

/// What a record of the tree read as, for [`Records`]. The shape of a device's own
/// `DocumentPort` read, without what a folder sync does not use: its revision names a
/// document, and the heads here already do.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Reading {
    /// The record whole, saved, at the heads it stands at.
    Whole {
        /// The document's heads.
        heads: Vec<[u8; 32]>,
        /// The document, saved.
        bytes: Vec<u8>,
    },
    /// Only the changes since the heads the reader holds, which they complete to `heads`.
    Changes {
        /// The heads the changes complete to.
        heads: Vec<[u8; 32]>,
        /// The changes, as raw change chunks.
        bytes: Vec<u8>,
    },
    /// The record stands where the reader last read it.
    Unchanged,
    /// The peer holds nothing of it.
    Absent,
    /// It is not here yet: a checkpoint of it is arriving, or the keys that open it are on
    /// their way, and it reads once they are.
    Pending,
}

/// What a tree sync reads of a workspace's records: the tree's own and its chunks, as the
/// device's own service (or the engine of a device that holds no service) reads them for it.
/// A device's own `DocumentPort` answers it as it is.
pub trait Records: collab_types::signer::MaybeSendSync {
    /// `app`'s `document` of `workspace` whole, or, for `since` heads the peer holds, only
    /// what changed after them.
    ///
    /// # Errors
    /// The peer is not open, holds no such workspace, the device may not read it, or it cannot
    /// be read now.
    fn read(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<Reading, String>;
}

/// What a tree sync reads of the peer beyond the workspace's records: what the records' host
/// answered, whether this device's writes to one are there, and how much it still keeps of
/// them. A device's own service answers these without a network hop.
pub trait TreePeer: collab_types::signer::MaybeSendSync {
    /// Ask the peer for record `chunk` of the tree, and to take part in its channel.
    fn open(&self, chunk: TreeChunk);

    /// What the peer's host answered about `chunk`: `None` while it owes an answer; once it
    /// came, the frames it sent — none when the workspace has none of the record — or that it
    /// is another person's own.
    fn answer(&self, chunk: TreeChunk) -> Option<DocumentAnswer>;

    /// Whether the peer holds anything of `chunk`.
    fn holds(&self, chunk: TreeChunk) -> bool;

    /// Whether this device's writes to `chunk` are in the peer, not read yet.
    fn holding(&self, chunk: TreeChunk) -> bool;

    /// How many of this device's writes the peer still keeps of anything.
    fn pending(&self) -> usize;

    /// Ask again, now, for the file content no device the peer reached holds: a device that
    /// keeps some of it moved, or a link to one came up, and it may be there now.
    fn reask_content(&self);

    /// Whether some of the files' content waits for a device that holds it to be reached.
    fn content_waits(&self) -> bool {
        false
    }

    /// How many blobs of the workspace's content the holder that keeps the most of it still
    /// lacks, as the peer last heard: `None` while no holder said.
    fn host_lacks(&self) -> Option<u32> {
        None
    }

    /// Whether this device holds the workspace the tree is part of, as the peer knows it:
    /// `Some(false)` while it does not, so the folder says it waits for the workspace to
    /// arrive. `None` when the peer cannot say.
    fn holds_workspace(&self) -> Option<bool> {
        None
    }

    /// The person the workspace knows this device as, once it holds the workspace: what the
    /// tree's writes name. `None` while it cannot say.
    fn acting_as(&self) -> Option<[u8; 32]> {
        None
    }

    /// Why the record's own history is one the workspace does not admit, when its store said so
    /// for `chunk`: a founding that is not the one its kind and id derive, with what its change
    /// built on. No later write of that record passes until it is written again, so the change
    /// made here is answered at once rather than after a wait — but only when the word is about
    /// the tree as it stands, which the change it names says. Handed out once, for the write the
    /// store refused, and asked only when that write's refusal is the store's own: a wait or a
    /// full history is no such refusal. Never carried as part of the refusal: a peer that does
    /// not know says none, and the refusal is retried.
    fn refused_for_good(&self, _chunk: TreeChunk) -> Option<RefusedWrite> {
        None
    }

    /// The tree was written again: what `refused_for_good` said before belongs to a history
    /// that is gone.
    fn forgotten_refused_for_good(&self, _chunk: TreeChunk) {}
}

/// A write of one record under way, for the tree sync's own task.
pub type WriteFuture<'a> =
    Pin<Box<dyn std::future::Future<Output = Result<(), Refusal>> + Send + 'a>>;

/// The wait that a set of this device's writes is held by the serving side.
pub type Served = Pin<Box<dyn std::future::Future<Output = Result<(), Refusal>> + Send + 'static>>;

/// The records of a workspace's tree, written as this device itself: the tree's own record and
/// its chunks, one write per record.
pub trait TreeWriter {
    /// Write `changes` to record `chunk` of the tree: founding the record from them when the
    /// workspace holds none of it, a change of it otherwise. A record this device starts carries
    /// its canonical founding first, so every copy of it derives the one founding.
    fn write<'a>(&'a mut self, chunk: TreeChunk, changes: &'a [u8]) -> WriteFuture<'a>;

    /// Resolves once the serving side answered every earlier write of this device's to
    /// `chunks`, or with the refusal that prevents it; `None` when the peer cannot answer (it
    /// is gone), so nothing waits for a word that will not come. A writer whose writes are kept
    /// where they are made owes no wait, and answers at once.
    fn served(&self, _chunks: &[TreeChunk]) -> Option<Served> {
        Some(Box::pin(std::future::ready(Ok(()))))
    }
}

/// What woke the sync: something the peer did, or said.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Wake {
    /// The record `chunk` of the tree was written: read it.
    Wrote(TreeChunk),
    /// Something in the peer changed that names no record: read every record of the tree again.
    Moved,
    /// The workspace's host takes part again: every record of the tree is opened again.
    HostReady,
    /// The host refused a write of this device's to `chunk`, for `reason`.
    Refused { chunk: TreeChunk, reason: Refusal },
    /// The host answered for `chunk` what it holds of it.
    Opened {
        chunk: TreeChunk,
        answer: DocumentAnswer,
    },
    /// The workspace's devices said anew what they keep of its content, or a want of it moved:
    /// content no device had is asked for again, the folder's state is said again, and no record
    /// is read for it.
    Holders,
    /// The workspace's policy changed who reads these files, each named by its node: each moves
    /// to a chunk of the reader set named beside it (`None`: every member).
    Readers(Vec<(String, Option<String>)>),
}

/// Where the replica stands, as `tilo status` says it.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a fact `tilo status` reports on its own"
)]
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Status {
    /// The workspace's host answered for the tree: what it holds is merged.
    pub opened: bool,
    /// This device does not hold the workspace yet: the folder waits for it to arrive, and
    /// starts by itself when it does.
    pub waiting_for_workspace: bool,
    /// Every change made here was handed to the peer.
    pub sent: bool,
    /// The peer holds nothing of this device's that its host has not answered for.
    pub durable: bool,
    /// Files the tree names.
    pub files: usize,
    /// Where this folder stands on this computer: the mount a person opens, and a file manager
    /// shows as the workspace's place. Empty while the tree is kept for its records alone.
    pub path: String,
    /// Their bytes, all of them.
    pub bytes: u64,
    /// Of those bytes, the ones this computer holds, as last counted.
    #[serde(skip)]
    pub local_bytes: u64,
    /// Not syncing, as the person asked.
    pub paused: bool,
    /// Why changes made here have waited for longer than [`STUCK_AFTER`] without going out,
    /// while they do, the one a person most needs to hear first; empty while nothing waits.
    pub stuck: Vec<Waiting>,
    /// How many blobs of the workspace's content the holder that keeps the most of it still
    /// lacks, by the holders' own word: `None` while none said.
    pub host_lacks: Option<u32>,
    /// The words of the refusal no later write of a record can pass, while one stands: what a
    /// change made here is answered with at once instead of waiting its bound. Read by the
    /// sync's own callers, never carried to another build: a device that does not know it waits
    /// the bound out as before.
    #[serde(skip)]
    pub refused_for_good: Option<String>,
    /// What the folder is doing, from the facts above: the one thing a person is told of it.
    pub state: FolderState,
    /// Whether reading the index that says what this computer holds failed: the folder says it
    /// could not count rather than answer 0. Held after `state`, so a build that knows fewer
    /// fields still reads the ones it knows off the bytes it wrote.
    #[serde(default)]
    pub count_failed: bool,
    /// Whether the first count still waits to run: the folder says it is counting rather than
    /// show a number, and nothing decides on one. Held after the fields a build before this one
    /// reads, as [`Status::count_failed`] is.
    #[serde(default)]
    pub counting: bool,
}

/// Why changes made in a folder wait, which whoever tells a person words in the person's language.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Waiting {
    /// The workspace has not said which files it holds yet, so nothing changed here goes out.
    Unopened,
    /// The workspace has not answered for some of its files yet.
    Unanswered,
    /// Some of the workspace's file list has not arrived on this computer; it is read as soon as
    /// it does.
    Unarrived,
    /// Some changes wait for others to reach the workspace first.
    Ordered,
    /// The workspace refused some changes, for the reason it gave; they are sent again after a
    /// wait.
    Refused(Refusal),
    /// Some changes have not reached the workspace yet and are sent again.
    Unsent,
    /// The folder names files whose details neither this computer nor the workspace holds.
    Lacking,
    /// A sync of what this computer keeps for the folder failed, so its last changes may not be
    /// on the disk: it takes no more changes until it starts again, which checks what it kept.
    Unsaved,
}

/// Why the workspace did not take a write of this device's to a folder's tree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Refusal {
    /// The record's history at the workspace has no room for more changes until it is
    /// compacted.
    HistoryFull,
    /// The workspace's rules do not let this person make the change.
    NotPermitted,
    /// The workspace did not answer the write within the wait.
    Unanswered,
    /// Any other refusal, in the words of whoever refused it: for logs and `tilo folders`.
    Other(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HistoryFull => f.write_str("the record's history at the workspace is full"),
            Self::NotPermitted => f.write_str("the workspace's rules do not take the change"),
            Self::Unanswered => f.write_str("the workspace did not answer within the wait"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

/// A write a store refused for the record's own history, and the founding it carried of its
/// own when it carried one: a founding that is not the one every copy derives. A word about a
/// founding the tree does not stand on is the old tree's; one that names no other founding is
/// about the tree as it stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefusedWrite {
    /// Why the store refused it, in its words.
    pub why: String,
    /// The change of a founding that is not the record's derived one, when the write carried
    /// one: held only while the tree still stands on that history.
    pub founding: Option<[u8; 32]>,
}

/// What a folder is doing, as a person is told it: one state, the first that holds of these.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderState {
    /// Not syncing, as the person asked.
    Paused,
    /// The workspace has not arrived on this device; the folder starts by itself when it does.
    WaitingForWorkspace,
    /// The workspace has not said what its file list holds yet.
    #[default]
    Opening,
    /// Changes made here wait, for the reason [`Status::stuck`] gives.
    Stuck,
    /// Changes made here are going out to the workspace.
    Sending,
    /// Every change went out, and the workspace's holders still lack some of the content:
    /// files whose bytes may be on this device alone.
    ContentGoingOut,
    /// Every change went out, and a holder keeps all of the content.
    InSync,
    /// Every change went out, the devices keep all of this device's content, and some files'
    /// content waits for a device that holds it.
    WaitingForHolder,
    /// The folder's mount and this device's files service speak different folder protocols:
    /// neither reads the other's frames, and the two are brought together by one build. Said by
    /// the service that refused the mount, never computed from a sync's facts. Last, as a build
    /// that knows fewer states reads the ones it knows off the bytes it wrote.
    Unsupported,
}

impl Status {
    /// The state these facts say.
    #[must_use]
    pub fn folder_state(&self) -> FolderState {
        self.folder_state_with(false)
    }

    /// The state these facts say, with `content_waits`: some of the files' content waits for a
    /// device that holds it. Only a sync knows that of its peer, so it is not a fact of a
    /// [`Status`] a build hands another.
    #[must_use]
    pub fn folder_state_with(&self, content_waits: bool) -> FolderState {
        // Changes made here not being kept matters whatever else the folder is doing.
        if self.stuck.first() == Some(&Waiting::Unsaved) {
            FolderState::Stuck
        } else if self.paused {
            FolderState::Paused
        } else if self.waiting_for_workspace {
            FolderState::WaitingForWorkspace
        } else if !self.opened {
            FolderState::Opening
        } else if !self.stuck.is_empty() {
            FolderState::Stuck
        } else if !(self.sent && self.durable) {
            FolderState::Sending
        } else if self.host_lacks.is_some_and(|blobs| blobs > 0) {
            FolderState::ContentGoingOut
        } else if content_waits {
            FolderState::WaitingForHolder
        } else {
            FolderState::InSync
        }
    }
}

/// How a tree sync is started: the workspace it holds, the peer it reaches, where it keeps its
/// documents, and the channel its wakes come on.
pub struct Config {
    /// The workspace, by its id.
    pub workspace: String,
    /// The certified device the tree's documents name as their writer.
    pub device: [u8; 32],
    /// The person the workspace knows the device as, when it said: a tree whose workspace is
    /// not here yet names no one until its peer says ([`TreePeer::acting_as`]).
    pub person: Option<[u8; 32]>,
    /// Where the namespace's records are kept between runs, one file per record.
    pub kept_at: PathBuf,
    /// The workspace's records, as this device's peer reads them.
    pub documents: Arc<dyn Records>,
    /// The workspace's records, written as this device.
    pub writer: Box<dyn TreeWriter + Send>,
    /// What the peer says of the records beside their contents.
    pub peer: Arc<dyn TreePeer>,
    /// Where this workspace's file bytes are kept; `None` for a tree kept for its records
    /// alone, which counts none of them as here.
    pub content: Option<Arc<crate::ContentStore>>,
    /// The wakes the peer sends, from [`TreeSync::wake`]'s waits.
    pub wakes: tokio::sync::mpsc::UnboundedReceiver<Wake>,
    /// The documents already kept where this tree is kept: opened here instead of [`Self::kept_at`]
    /// when a mount keeps them and shares this tree's namespace.
    pub kept: Option<Arc<crate::kept_documents::KeptDocuments>>,
    /// The namespace to open this tree in: a mount whose root stands before the workspace it
    /// serves is known. The tree's documents replace what it holds, and the mount and the sync
    /// share it from then on.
    pub fill: Option<Arc<Mutex<Namespace>>>,
}

/// Where a tree's sync stands, and its changes: what a status reader follows instead of asking
/// again and again.
struct Shown {
    status: Mutex<Status>,
    changed: tokio::sync::watch::Sender<Status>,
}

impl Shown {
    fn new() -> Self {
        Self {
            status: Mutex::new(Status::default()),
            changed: tokio::sync::watch::channel(Status::default()).0,
        }
    }

    fn lock_recover(&self) -> std::sync::MutexGuard<'_, Status> {
        self.status.lock_recover()
    }

    /// Tell the followers where the sync stands now, when that changed.
    fn publish(&self) {
        let now = self.status.lock_recover().clone();
        self.changed.send_if_modified(|shown| {
            let changed = *shown != now;
            if changed {
                *shown = now;
            }
            changed
        });
    }
}

/// One workspace's tree, held while this value lives.
pub struct TreeSync {
    /// The tree, as the mount and the tests read it.
    pub namespace: Arc<Mutex<Namespace>>,
    kept: Arc<KeptDocuments>,
    status: Arc<Shown>,
    paused: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    /// Waited on by whatever notices the peer changed ([`Self::wake`]), and poked by
    /// [`Self::stop`] and [`Self::set_paused`].
    wake: Arc<tokio::sync::Notify>,
    /// How many passes the sync made, counted as each ends: what a read waits for a pass of.
    passes: Arc<std::sync::atomic::AtomicU64>,
    /// How many passes the sync began, counted as each begins.
    begun: Arc<std::sync::atomic::AtomicU64>,
    /// How many passes handed the peer what changed here, counted as each push ends: what a
    /// change waits for, rather than the rest of its pass.
    pushed: Arc<std::sync::atomic::AtomicU64>,
    /// Told as each pass's push ends and as each pass ends, once [`Self::pushed`] and
    /// [`Self::passes`] count it.
    pass_ended: Arc<tokio::sync::Notify>,
    /// Set by a read that needs the tree as the workspace has it now: the next pass reads every
    /// record again.
    refresh: Arc<AtomicBool>,
    /// Set by [`Self::change`] once its change is made: a change made whole at once goes out at
    /// the next pass rather than waiting [`BATCH`] for more of a burst.
    whole: Arc<AtomicBool>,
    /// The task syncing this tree, until a stop waits for it.
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for TreeSync {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// What the documents were read at when a namespace was opened
/// ([`Namespace::from_documents_read`]).
type ReadHeads = BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>;

/// Each record's heads, the chunks the tree lists, and the root's revision, as a pass reads them
/// together.
type HeadsAndListed = (
    BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
    Vec<TreeChunk>,
    Option<u64>,
);

/// The namespace `kept` holds for `author`, with each document's heads as read: its documents'
/// saves and journals, or the saves alone when a journal does not read (damaged on disk), or a
/// new one when nothing is kept.
fn open_namespace(
    mount: &MountAuthor,
    kept: &KeptDocuments,
    documents: Vec<(TreeChunk, Vec<u8>)>,
) -> std::io::Result<(Namespace, ReadHeads)> {
    let new = || {
        Namespace::new(mount.clone())
            .map(|namespace| (namespace, ReadHeads::new()))
            .map_err(std::io::Error::other)
    };
    if documents.is_empty() {
        return new();
    }
    match Namespace::from_documents_read(mount.clone(), documents) {
        Ok(opened) => Ok(opened),
        Err(error) => {
            tracing::warn!(%error, "the tree's journal does not read; it starts from the documents' last saves");
            let saved = kept.saved_only()?;
            if saved.is_empty() {
                return new();
            }
            Namespace::from_documents_read(mount.clone(), saved)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
        }
    }
}

/// Let go of the device's layout where the workspace's records still hold it: a copy written while
/// a device laid its folders out inside the tree (`.workspaces/<id>` under its root) has that
/// folder at the tree's root, which is no file of the workspace. A kept tree like that starts new
/// ([`TreeSync::start`]), and a record that brings the folder back, from any copy that still holds
/// it, has it put in the trash: a change of the tree like any other, which goes out to every copy,
/// so none of them brings it back again. Answers whether it was there.
fn drop_device_layout(namespace: &mut Namespace) -> bool {
    let Some(laid_out) =
        namespace.lookup(crate::namespace::ROOT_INO, tilo_paths::WORKSPACE_TREES_DIR)
    else {
        return false;
    };
    let ino: u64 = laid_out.ino.into();
    tracing::warn!("the workspace's tree holds the device's folders; they go to its trash");
    namespace.remove(ino)
}

/// Take the namespace without blocking a runtime worker behind a merge or a keep.
fn try_namespace(namespace: &Mutex<Namespace>) -> Option<std::sync::MutexGuard<'_, Namespace>> {
    match namespace.try_lock() {
        Ok(namespace) => Some(namespace),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

impl TreeSync {
    /// Hold `config.workspace`'s tree over its peer, kept in `config.kept_at` between runs, as
    /// the device whose key is `config.device`; its file bytes come and go through
    /// `config.content`.
    ///
    /// # Errors
    /// The kept namespace cannot be read.
    #[allow(
        clippy::too_many_lines,
        reason = "the kept namespace, its index and the sync that holds it open in one order"
    )]
    pub async fn start(config: Config) -> std::io::Result<Self> {
        let Config {
            workspace,
            device,
            person,
            kept_at,
            documents: read,
            writer,
            peer,
            content,
            wakes,
            kept: kept_before,
            fill,
        } = config;
        // The mount of the person's certified device holds this workspace's tree: every document
        // it publishes starts from the founding every copy of the record derives, and names the
        // person whose changes it carries.
        let mount = MountAuthor::in_workspace(
            workspace.clone(),
            hex::encode(device),
            person.map(|person| {
                tilo_actions::MemberId::person(tilo_actions::PersonId::from_root(person))
            }),
        );
        // Reading the kept chunks and indexing every node they name walks the whole tree. On
        // a runtime worker it would hold that worker — and the holder's clients, and the agents
        // it serves, wait for one — for as long as a repository's tree takes, so it goes to a
        // thread of the blocking pool instead.
        let counted = content.clone();
        // Taken before anything reads the tree: content that arrives while it opens is a note
        // this task reads, never a change it has to walk the tree to find.
        let presence = content.as_ref().map(|store| store.subscribe_presence());
        let (kept, namespace, records) = tokio::task::spawn_blocking(move || {
            let (kept, documents) = if let Some(kept) = kept_before {
                let documents = kept.documents()?;
                (kept, documents)
            } else {
                let (kept, documents) = KeptDocuments::open(&kept_at)?;
                (Arc::new(kept), documents)
            };
            let (opened, read) = open_namespace(&mount, &kept, documents)?;
            // A tree kept while the device's layout was a folder of the tree itself
            // (`.workspaces/<id>` under its root) holds no files at the workspace's root: it is
            // let go, and the workspace's tree starts new here.
            let (opened, read) = if opened.entry_at(tilo_paths::WORKSPACE_TREES_DIR).is_some() {
                tracing::warn!(
                    "the kept tree is laid out under the device's folders; it starts new"
                );
                kept.forget()?;
                open_namespace(&mount, &kept, Vec::new())?
            } else {
                (opened, read)
            };
            let namespace = match fill {
                Some(fill) => {
                    *fill.lock_recover() = opened;
                    fill
                }
                None => Arc::new(Mutex::new(opened)),
            };
            kept.opened(&mut namespace.lock_recover(), read)?;
            // Which content this computer holds is the content store's answer, taken once
            // here: the files already counted are counted against it, and from now on the
            // store's word of content arriving and going keeps them counted.
            if let Some(store) = counted {
                let mut namespace = namespace.lock_recover();
                // The folder shows at once: the count runs after the pass that publishes it
                // ([`Sync::count_after_publishing`]), and till then the folder says it counts.
                namespace.begin_counting();
                namespace.hold_content(Arc::new(move |hash| store.holds(hash)));
            }
            // Where each record stood at the workspace when this device last merged it. A
            // record file that does not read is no record: the pass reads the record whole
            // again, which is what every start did before it was kept.
            let records = kept.records().unwrap_or_else(|error| {
                tracing::warn!(%error, "where the tree's records stood does not read; each is read whole again");
                BTreeMap::new()
            });
            Ok::<_, std::io::Error>((kept, namespace, records))
        })
        .await
        .map_err(std::io::Error::other)??;
        let status = Arc::new(Shown::new());
        let paused = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(tokio::sync::Notify::new());
        let passes = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let pass_ended = Arc::new(tokio::sync::Notify::new());
        let begun = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let pushed = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let refresh = Arc::new(AtomicBool::new(false));
        let whole = Arc::new(AtomicBool::new(false));
        let sync = Sync {
            workspace,
            read,
            writer,
            peer,
            wakes,
            paused: Arc::clone(&paused),
            stopping: Arc::clone(&stopping),
            wake: Arc::clone(&wake),
            passes: Arc::clone(&passes),
            pass_ended: Arc::clone(&pass_ended),
            begun: Arc::clone(&begun),
            pushed: Arc::clone(&pushed),
            refresh: Arc::clone(&refresh),
            whole: Arc::clone(&whole),
            namespace: Arc::clone(&namespace),
            // Each record as the workspace held it when this device last merged it: the pass
            // asks only what changed since, and writes out only what the workspace lacks.
            // Heads the workspace does not know bring what it holds, never less.
            documents: records
                .into_iter()
                .map(|(chunk, heads)| {
                    let held = Held {
                        sent: heads.iter().copied().map(automerge::ChangeHash).collect(),
                        merged: Some(heads),
                        founded: true,
                        ..Held::default()
                    };
                    (chunk, held)
                })
                .collect(),
            records_changed: false,
            unread: BTreeSet::new(),
            unreadable: BTreeSet::new(),
            again: BTreeMap::new(),
            lacking: BTreeSet::new(),
            waiting: BTreeSet::new(),
            held_until: None,
            repair: false,
            reauthored: false,
            dirty_since: None,
            unsent: 0,
            kept: Arc::clone(&kept),
            store: content.clone(),
            ordered: BTreeSet::new(),
            ordered_for: BTreeSet::new(),
            holders_moved: 0,
            presence,
            count_in_flight: Arc::new(AtomicBool::new(false)),
            counted: Arc::new(AtomicBool::new(false)),
            status: Arc::clone(&status),
        };
        sync.wake_on_failed_sync();
        let task = tokio::spawn(sync.run());
        Ok(Self {
            namespace,
            kept,
            status,
            paused,
            stopping,
            wake,
            passes,
            pass_ended,
            begun,
            pushed,
            refresh,
            whole,
            task: Some(task),
        })
    }

    /// Stop syncing and keep the tree on disk, waiting at most `within` for it: a step still
    /// walking the tree cannot be interrupted, and a holder stopping must end inside the
    /// service's timeout whether or not one is.
    pub async fn stop(mut self, within: Duration) {
        self.stopping.store(true, Ordering::Relaxed);
        self.wake.notify_one();
        if let Some(task) = self.task.take()
            && tokio::time::timeout(within, task).await.is_err()
        {
            tracing::warn!("a workspace's tree did not keep in time; it is left as last kept");
        }
    }

    /// The wake wait: whatever notices the peer changed calls [`Notify::notify_one`] on it,
    /// which wakes the sync, or is kept for it while it is in a pass.
    #[must_use]
    pub fn wake(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.wake)
    }

    /// What the mount hands each change it makes to, before it answers the request that made
    /// it: the change goes into its document's journal on disk.
    pub fn journal(&self) -> crate::fs::ChangeJournal {
        let kept = Arc::clone(&self.kept);
        Arc::new(
            move |namespace: &Mutex<Namespace>,
                  held: Option<std::sync::MutexGuard<'_, Namespace>>| {
                kept.journal(namespace, held)
            },
        )
    }

    /// Where the tree's parts are kept on disk, for a mount that saves them on its own
    /// schedule as well (on unmount, say).
    #[must_use]
    pub fn kept(&self) -> Arc<KeptDocuments> {
        Arc::clone(&self.kept)
    }

    /// What makes the journals [`Self::journal`] adds to durable, for the mount's barrier: it
    /// is called after the content they name is synced.
    pub fn sync_journal(&self) -> crate::fs::DurabilityHook {
        let kept = Arc::clone(&self.kept);
        Arc::new(move || kept.sync())
    }

    #[must_use]
    pub fn status(&self) -> Status {
        self.status.lock_recover().clone()
    }

    /// Where the sync stands each time that changes.
    #[must_use]
    pub fn status_changes(&self) -> tokio::sync::watch::Receiver<Status> {
        self.status.changed.subscribe()
    }

    /// Wait until every change this tree holds was handed to the peer, at most `within`: what a
    /// put into the tree answers once the workspace's records carry it.
    ///
    /// What a pass that began after the change says of it is what counts: one under way as the
    /// change was made may have read the tree before it. The sync's task is woken for a pass
    /// that begins now, and the state is read as the push of each pass from that one on ends,
    /// until it says the change went out: the rest of the pass (what the folder says of itself)
    /// is not the change's to wait for. A refusal no later write of the record can change
    /// answers at once, in its words: `within` bounds the wait, it does not decide it.
    ///
    /// # Errors
    /// The changes did not all go out within `within`, or the workspace refused the record's
    /// own history.
    pub async fn wait_sent(&self, within: Duration) -> Result<(), String> {
        let mut status = self.status_changes();
        let started = Instant::now();
        // Passes push in the order they begin: once this many pushed, so did one that began
        // after the change. Woken with a permit, the task begins it even when a pass is under
        // way now.
        let after = self.begun.load(Ordering::Relaxed).saturating_add(1);
        self.wake.notify_one();
        loop {
            let passed = self.pass_ended.notified();
            tokio::pin!(passed);
            passed.as_mut().enable();
            if self.pushed.load(Ordering::Acquire) >= after && status.borrow().sent {
                return Ok(());
            }
            let refused = status.borrow().refused_for_good.clone();
            if let Some(why) = refused {
                return Err(why);
            }
            let left = within.saturating_sub(started.elapsed());
            let ended = tokio::time::timeout(left, async {
                tokio::select! {
                    () = passed => false,
                    // The sync ended before the change went out: no later pass comes.
                    changed = status.changed() => changed.is_err(),
                }
            })
            .await
            .unwrap_or(true);
            if ended {
                return Err(format!(
                    "the workspace's tree has not taken the change within {}s",
                    within.as_secs()
                ));
            }
        }
    }

    /// Stop syncing (changes made here wait to go out, and none come in), or start again.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
        // Said at once rather than at the next pass: the pass may wait for a step over the tree.
        let mut status = self.status.lock_recover();
        status.paused = paused;
        status.state = status.folder_state();
        drop(status);
        self.status.publish();
        // Kept for the task if it is in a pass now, which then passes again at once.
        self.wake.notify_one();
    }
}

/// Whether the host's `answer` about a record of the tree (the frames it sent of it, `None`
/// while it owes one) says the workspace has none of it.
fn holds_none(answer: Option<DocumentAnswer>) -> bool {
    answer == Some(DocumentAnswer::Sent { frames: 0 })
}

/// Whether the server's `answer` about a document of the tree says the workspace holds some of it.
fn holds_some(answer: Option<DocumentAnswer>) -> bool {
    matches!(answer, Some(DocumentAnswer::Sent { frames }) if frames > 0)
}

/// The chunks of `chunks` the workspace's server does not hold yet, as `documents` know them: the
/// tree's own document is never one, since every device opens it first.
fn unheld_chunks(
    documents: &BTreeMap<TreeChunk, Held>,
    chunks: impl IntoIterator<Item = TreeChunk>,
) -> BTreeSet<TreeChunk> {
    chunks
        .into_iter()
        .filter(|chunk| *chunk != 0 && !documents.get(chunk).is_some_and(|held| held.durable))
        .collect()
}

/// Whether a write of document `chunk` may go out while the workspace's server does not hold the
/// chunks `unheld`: those chunks go out first and alone, since any other document may name them.
fn may_go_out(chunk: TreeChunk, unheld: &BTreeSet<TreeChunk>) -> bool {
    unheld.is_empty() || unheld.contains(&chunk)
}

/// Read each document `due`: what the peer holds of it past the heads this namespace merged.
fn read_due(documents: &dyn Records, workspace: &str, due: Vec<DueRead>) -> Vec<DueReading> {
    due.into_iter()
        .map(|(chunk, record, merged)| {
            let reading = documents.read(workspace, FILES_APP, &record, merged.as_deref());
            (chunk, reading)
        })
        .collect()
}

/// Whether `heads` are the heads `since` in any order.
fn same_heads(since: &[[u8; 32]], heads: &[[u8; 32]]) -> bool {
    let mut heads = heads.to_vec();
    heads.sort_unstable();
    heads.dedup();
    let mut since = since.to_vec();
    since.sort_unstable();
    since.dedup();
    heads == since
}

/// A document of the tree read: its chunk, and the read.
type DueReading = (TreeChunk, Result<Reading, String>);

/// A document of the tree due a read: its chunk, the record it travels as, and the heads it is
/// asked past, which the peer and this namespace both hold.
type DueRead = (TreeChunk, String, Option<Vec<[u8; 32]>>);

/// What this device knows of one record of the tree at the workspace.
#[derive(Default)]
struct Held {
    /// The record's heads this namespace merged last; `None` before the first merge.
    merged: Option<Vec<[u8; 32]>>,
    /// The namespace's heads of this record the peer has: handed to it by this device, or
    /// merged from it, each head standing past every change it was built on. Every change after
    /// them is the next write.
    sent: Vec<automerge::ChangeHash>,
    /// The record exists at the workspace (merged from it, or founded here), so a write of it is
    /// a change.
    founded: bool,
    /// How many frames the host said it holds of the record when the session opened it; `None`
    /// until it answered. None at all: the workspace has no such record yet.
    answered: Option<DocumentAnswer>,
    /// The host refused a write of this record: none goes out before then, and the next one
    /// carries every change since what the host holds.
    refused: Refusals,
    /// The workspace's server holds the document: it said so when the document was opened, or
    /// every write of this device's to it is durable there. Until then nothing else of the tree
    /// goes out, since anything else may name it.
    durable: bool,
    /// Whether every write of this device's to the document is durable at the server, asked once
    /// this device wrote it while the server did not hold it.
    confirming: Option<Served>,
    /// The workspace's record read here: what it holds is in this namespace.
    read: bool,
}

/// Whether the namespace holds what the workspace holds of the tree: the workspace answered for
/// the tree's own record, and every record it said it holds some of read here.
fn reads_what_the_workspace_holds(documents: &BTreeMap<TreeChunk, Held>) -> bool {
    documents
        .get(&0)
        .is_some_and(|tree| tree.answered.is_some())
        && documents
            .values()
            .all(|held| held.read || !holds_some(held.answered))
}

/// How long writes of a record the host refused wait before the next goes out. A refusal says
/// the host does not take the changes as they were (the workspace is full, or a grant is
/// missing): waiting coalesces what is made meanwhile into one write, and each refusal in a row
/// doubles the wait, up to [`MOST_REFUSED_WAIT`]; a write that lands ends the run.
#[derive(Debug, Default)]
struct Refusals {
    /// The wait the last refusal set; zero when the last write landed.
    wait: Duration,
    /// When the next write may go out.
    until: Option<Instant>,
    /// When the last refusal came, and why the workspace refused.
    last: Option<(Instant, Refusal)>,
    /// The words of the refusal the record's own history cannot get past, once one came: no
    /// write of it goes out again until it is written again as the mount's own.
    final_: Option<Refusal>,
}

/// How long one write may take to reach the workspace before it counts as refused: a write
/// waits for the workspace's keys and for the device that serves it, and a link that stopped
/// answering would otherwise hold every pass, and with it every later write of the folder.
const WRITE_WITHIN: Duration = Duration::from_secs(60);

/// The first wait after a refusal.
const FIRST_REFUSED_WAIT: Duration = Duration::from_secs(1);
/// The longest wait after refusals in a row.
const MOST_REFUSED_WAIT: Duration = Duration::from_secs(30);

impl Refusals {
    /// A write was refused at `now`: the next waits twice as long as the last. Whether it is
    /// the first of a run.
    fn refused(&mut self, now: Instant) -> bool {
        let first = self.wait.is_zero();
        self.wait = if first {
            FIRST_REFUSED_WAIT
        } else {
            self.wait.saturating_mul(2).min(MOST_REFUSED_WAIT)
        };
        self.until = now.checked_add(self.wait);
        first
    }

    /// When a write may go out, while that is after `now`.
    fn held_until(&self, now: Instant) -> Option<Instant> {
        self.until.filter(|until| *until > now)
    }

    /// The words of the refusal no later write of the record can pass, once one came.
    fn final_reason(&self) -> Option<&Refusal> {
        self.final_.as_ref()
    }
}

/// The task that keeps one namespace and its records converged.
struct Sync {
    workspace: String,
    read: Arc<dyn Records>,
    writer: Box<dyn TreeWriter + Send>,
    peer: Arc<dyn TreePeer>,
    wakes: tokio::sync::mpsc::UnboundedReceiver<Wake>,
    paused: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
    passes: Arc<std::sync::atomic::AtomicU64>,
    begun: Arc<std::sync::atomic::AtomicU64>,
    pushed: Arc<std::sync::atomic::AtomicU64>,
    pass_ended: Arc<tokio::sync::Notify>,
    refresh: Arc<AtomicBool>,
    whole: Arc<AtomicBool>,
    namespace: Arc<Mutex<Namespace>>,
    /// Every record of the tree this device opened, by chunk: the tree's own (0) first.
    documents: BTreeMap<TreeChunk, Held>,
    /// The records a write landed on since they were read: what the next pull reads, rather
    /// than every record of the tree.
    unread: BTreeSet<TreeChunk>,
    /// The records whose read failed, said once each.
    unreadable: BTreeSet<TreeChunk>,
    /// The documents the workspace holds (or has not answered for) that do not read here, and
    /// what changes of this device's wait for, each since it first did: read again as the
    /// workspace's word of it comes ([`Self::take`]), never on a clock of its own.
    again: BTreeMap<TreeChunk, Instant>,
    /// The chunks the tree lists that neither this device nor the workspace holds, said once each.
    lacking: BTreeSet<TreeChunk>,
    /// The records whose changes waited to go out, said once each.
    waiting: BTreeSet<TreeChunk>,
    /// When the first record the host refused may write again, while one waits.
    held_until: Option<Instant>,
    /// Whether the host refused the tree's kept changes for naming a person it does not know the
    /// device as: the next pass writes them again under the person it does
    /// ([`Namespace::reauthored_as`]).
    repair: bool,
    /// Whether the tree was re-authored once already: a refused history is replaced once, never
    /// in a loop.
    reauthored: bool,
    /// When the oldest change not yet handed to the peer was made: what the next write waits
    /// [`BATCH`] after.
    dirty_since: Option<Instant>,
    /// The records the last pass wrote out without their changes reaching what this namespace
    /// holds: changes that did not go out, which [`Self::stuck`] names once they waited long.
    unsent: usize,
    /// Where each document is kept on disk, with its changes since.
    kept: Arc<KeptDocuments>,
    /// Where this workspace's file bytes are kept: what a record's write waits for on the disk,
    /// and whose failed read of its index is what the folder says it could not count.
    store: Option<Arc<crate::ContentStore>>,
    /// A record stood somewhere new at the workspace since its place was last kept on disk.
    records_changed: bool,
    /// The documents whose wait for another to reach the workspace was said, once each.
    ordered: BTreeSet<TreeChunk>,
    /// The chunks the documents of `ordered` wait for, as the last look found them.
    ordered_for: BTreeSet<TreeChunk>,
    /// How many holders' words came since the last pass: what the pass asks for again once,
    /// however many devices said it.
    holders_moved: u32,
    /// Each key the content store started or stopped holding, until this task reads it: what
    /// keeps the bytes this computer holds of the tree counted as content arrives and goes.
    presence: Option<tokio::sync::broadcast::Receiver<(iroh_blobs::Hash, bool)>>,
    /// Whether a count of the bytes this computer holds is under way: one at a time.
    count_in_flight: Arc<AtomicBool>,
    /// Whether a count has been published: until one has, the folder says it is counting.
    counted: Arc<AtomicBool>,
    status: Arc<Shown>,
}

/// What ended a pass's wait. Each is the one thing the wait answered with, so a pass knows
/// whether it trades, takes the notes content left, or ends.
enum Woke {
    /// A wake the sync was handed, or `None` when the peer is gone and nothing more will come.
    Wake(Option<Wake>),
    /// The changes this task follows ended: nothing more will be read of them.
    Ended,
    /// Content arrived here or went, with the note that said so: the bytes this computer holds
    /// of the tree changed.
    Content(Result<(iroh_blobs::Hash, bool), RecvError>),
    /// A deadline the task set is due, or a wake's own notification came: another pass, with
    /// nothing said.
    Waiting,
}

impl Sync {
    async fn run(mut self) {
        let mut changes = self.namespace.lock_recover().subscribe_changes();
        let mut presence = self.presence.take();
        let held = self.namespace.lock_recover().records();
        for chunk in held {
            self.open(chunk);
        }
        // What the peer brought: on the first pass, and after it woke this task.
        let mut session_moved = true;
        // Whether all that woke this task is the holders' word of what they keep: that changes
        // only what the folder says of itself, so the pass says it and trades nothing. A copy
        // into the folder moves its content with every push the holders keep, and a whole pass
        // for each read the tree's records and held the namespace the copy's requests wait on.
        let mut holders_alone = false;
        loop {
            self.take_wakes(&mut session_moved, &mut holders_alone);
            if self.stopping.load(Ordering::Relaxed) {
                // The holder is stopping: keep what this tree changed and end, rather than
                // carrying on into a peer that is going.
                break;
            }
            self.settle(&mut session_moved, &mut holders_alone);
            // Content the content store started or stopped holding changes the bytes this folder
            // says it holds. The notes are taken here, once a pass, before the folder says where
            // it stands. While a batch of this namespace's own changes gathers, the wait below
            // does not wake for them at all: a folder copied in writes content for every file,
            // and a wake for each kept the pass that sends the batch from ever running. With no
            // batch gathering, each note wakes the sync and is taken as it comes.
            take_presence(&self.namespace, &mut presence, None);
            if !holders_alone {
                // Counted as it begins, and only a pass that trades: a change waits for one that
                // began after it to push ([`TreeSync::wait_sent`]).
                self.begun.fetch_add(1, Ordering::Relaxed);
                self.exchange(session_moved).await;
            }
            // A record whose journal outgrew its save is kept at a pass with nothing left to
            // send: the idle moment is the event that keeps the tree, as it is for the
            // durability sync, so a copy never has a keep walk its journal. A journal that
            // holds the most a record's may is kept even while the folder sends, so a writer
            // that never pauses cannot grow it without limit; a record that reaches neither is
            // kept when the task ends.
            let idle = self.dirty_since.is_none();
            if self.kept.journal_over_bound() || (idle && self.kept.keep_due()) {
                self.keep().await;
                self.keep_records();
            }
            self.say_where_it_stands();
            // The count runs after the pass that publishes the folder, so a person sees it at
            // once: a batch of names is asked of the store outside the namespace's lock, applied,
            // and the next pass says the number. The folder says it is counting till then.
            self.count_if_needed();
            // A change of this namespace's own goes out once its batch is due; the peer's news
            // reads what the records hold. A record the host refused waits its turn on the
            // deadline the refusal set. A change whose batch is due but that waits for the
            // workspace (a chunk's word that it holds it) is retried on that word: nothing here
            // reads a record on a clock, and a write that changed one wakes this task with the
            // record it changed. A folder with nothing to do waits on an event alone.
            self.passes.fetch_add(1, Ordering::Release);
            self.pass_ended.notify_waiters();
            let wait = self.next_wait();
            session_moved = false;
            // While a batch of this namespace's changes gathers, a further change joins it: the
            // pass that sends the batch comes when it is due. A pass for each change in between
            // would read every record's heads for nothing, holding the namespace a mount's
            // requests wait on, and a copy into the folder makes a change with every file.
            let gathering = self.dirty_since.is_some();
            let ended = self
                .wait_to_be_woken(&mut changes, &mut presence, wait, gathering)
                .await;
            if self.take_what_woke_it(ended, &mut presence, &mut session_moved, &mut holders_alone)
            {
                break;
            }
        }
        // What changed here is on disk before this task ends: the holder is going, and the
        // module that made it goes with the process.
        self.keep().await;
        self.keep_records();
    }

    /// The wakes this task was handed since its last pass, in the order they came: each one
    /// applied, so what they say of the pass holds whether it trades or only says where the
    /// folder stands.
    fn take_wakes(&mut self, session_moved: &mut bool, holders_alone: &mut bool) {
        while let Ok(wake) = self.wakes.try_recv() {
            // The holders' word changes only what the folder says of itself.
            let holders = matches!(wake, Wake::Holders);
            *session_moved |= !holders;
            *holders_alone &= holders;
            self.take(wake);
        }
    }

    /// What the tree settles before it trades: write as the person the workspace knows this
    /// device as, once it says, write a kept history its workspace refused again once, and ask
    /// the workspace again for the records a reader asked for.
    fn settle(&mut self, session_moved: &mut bool, holders_alone: &mut bool) {
        // The tree writes as the person the workspace knows this device as, once it says.
        if let Some(person) = self.peer.acting_as() {
            self.namespace
                .lock_recover()
                .act_as(tilo_actions::MemberId::person(
                    tilo_actions::PersonId::from_root(person),
                ));
        }
        // A kept history its workspace refused for naming another person, or for a founding
        // it does not derive, is written again as the person it knows, once, and only from a
        // tree that holds what the workspace does: one whose records the workspace holds do
        // not read here yet holds none of the workspace's entries, and written again it
        // would found an empty tree over them.
        if self.repair && reads_what_the_workspace_holds(&self.documents) && self.repair_kept_tree()
        {
            self.repair = false;
        }
        // A device that keeps content moved since the last pass: what no device reached is
        // asked for once, never once for each word a burst of them said.
        if std::mem::take(&mut self.holders_moved) > 0 {
            self.peer.reask_content();
        }
        // A reader asked for the tree as the workspace has it now: every record the tree
        // lists is asked of the workspace again, which answers each that did not change in
        // a word.
        if self.refresh.swap(false, Ordering::Relaxed) {
            *session_moved = true;
            *holders_alone = false;
            let person = self.peer.acting_as();
            let listed = self
                .namespace_now()
                .map(|namespace| namespace.readable_chunks(person.as_ref()));
            for chunk in listed.unwrap_or_default() {
                self.unread.insert(chunk);
            }
        }
    }

    /// How long this pass waits before the one after it, while a deadline the task set is due:
    /// the batch a write gathers, a refused record's wait, and the moment a change that waited
    /// too long is said stuck. The first of them to fall due ends the wait. `None` when none is
    /// ahead: the task then waits on an event alone, and a folder with nothing to do has no
    /// timer at all.
    fn next_wait(&self) -> Option<Duration> {
        let since = self.dirty_since?;
        let batch = if self.whole.load(Ordering::Relaxed) {
            Duration::ZERO
        } else {
            BATCH.saturating_sub(since.elapsed())
        };
        let held = self.held_until.map_or(Duration::ZERO, |until| {
            until.saturating_duration_since(Instant::now())
        });
        let stuck = STUCK_AFTER.saturating_sub(since.elapsed());
        [batch, held, stuck]
            .into_iter()
            .filter(|wait| !wait.is_zero())
            .min()
    }

    /// The wait between passes, and what ended it: a wake the sync was handed, a change to the
    /// tree, content that arrived or went, or a deadline the task set. While a batch of this
    /// namespace's changes gathers, a change joins it rather than waking a pass: the pass that
    /// sends the batch comes when it is due, and a pass for each change in between would read
    /// every record's heads for nothing.
    async fn wait_to_be_woken(
        &mut self,
        changes: &mut tokio::sync::watch::Receiver<()>,
        presence: &mut Option<tokio::sync::broadcast::Receiver<(iroh_blobs::Hash, bool)>>,
        wait: Option<Duration>,
        gathering: bool,
    ) -> Woke {
        let wake = Arc::clone(&self.wake);
        tokio::select! {
            wake = self.wakes.recv() => Woke::Wake(wake),
            moved = changes.changed(), if !gathering => {
                if moved.is_err() { Woke::Ended } else { Woke::Waiting }
            }
            // Content arrived here or went: the bytes this computer holds change with every
            // file naming it, which the folder says without reading a record. A batch that
            // gathers takes the notes at its next pass instead ([`take_presence`]).
            note = async {
                match presence.as_mut() {
                    Some(presence) => presence.recv().await,
                    None => std::future::pending().await,
                }
            }, if !gathering => Woke::Content(note),
            () = wake.notified() => Woke::Waiting,
            // A deadline the task set, or no timer at all: an idle folder's wait is an event's
            // to end.
            () = async {
                match wait {
                    Some(wait) => tokio::time::sleep(wait).await,
                    None => std::future::pending().await,
                }
            } => Woke::Waiting,
        }
    }

    /// What a pass does with what woke it: the notes content left are taken so the folder says
    /// where it stands, and the wake is applied by this pass. Answers whether the peer is gone.
    /// Nothing here reads a record.
    fn take_what_woke_it(
        &mut self,
        ended: Woke,
        presence: &mut Option<tokio::sync::broadcast::Receiver<(iroh_blobs::Hash, bool)>>,
        session_moved: &mut bool,
        holders_alone: &mut bool,
    ) -> bool {
        let content_moved = matches!(ended, Woke::Content(_));
        if let Woke::Content(note) = &ended {
            take_presence(&self.namespace, presence, Some(note));
            // The bytes this folder holds changed: it says where it stands now, rather than
            // waiting for a wake that may not come.
            self.say_where_it_stands();
        }
        *holders_alone = matches!(ended, Woke::Wake(Some(Wake::Holders))) || content_moved;
        match ended {
            // The changes ended, or the peer is gone: nothing more will come.
            Woke::Ended | Woke::Wake(None) => true,
            Woke::Wake(Some(wake)) => {
                *session_moved = !matches!(wake, Wake::Holders);
                self.take(wake);
                false
            }
            Woke::Content(_) | Woke::Waiting => false,
        }
    }

    /// What a pass trades with the peer, unless the sync is paused: what the peer brought (all of
    /// it when `session_moved`) is merged, and what changed here goes out. A change waits for
    /// its write to go out, not for the rest of the pass ([`Self::say_sent`]).
    /// [`Self::push`] then [`Self::say_sent`] with the records' heads `push` read, which are the
    /// heads the folder's last word stands at: reading them again would walk every record twice
    /// for one pass.
    #[tracing::instrument(level = "trace", name = "tree.exchange", skip_all)]
    async fn exchange(&mut self, session_moved: bool) {
        let paused = self.paused.load(Ordering::Relaxed);
        let mut heads = None;
        if !paused {
            if session_moved || !self.unread.is_empty() {
                self.pull_all().await;
            }
            self.confirmations();
            heads = self.push().await;
        }
        self.say_sent(heads);
        if !paused {
            self.confirm();
        }
    }

    /// Keep where each record of the tree stood at the workspace when this device last merged
    /// it, beside the documents: a restarted holder asks each record only what changed since,
    /// rather than reading everything the workspace holds of it again.
    ///
    /// Not once a sync failed: the journals then keep no merge, and a record kept as standing
    /// past changes this disk never held would never ask for them again.
    fn keep_records(&mut self) {
        if !self.records_changed || self.unsaved() {
            return;
        }
        let records: BTreeMap<TreeChunk, Vec<[u8; 32]>> = self
            .documents
            .iter()
            .filter_map(|(chunk, held)| held.merged.as_ref().map(|heads| (*chunk, heads.clone())))
            .collect();
        match self.kept.keep_records(&records) {
            Ok(()) => self.records_changed = false,
            Err(error) => tracing::warn!(
                %error,
                "where the tree's records stand is not kept on disk; a restart reads them whole"
            ),
        }
    }

    /// Why changes made here wait, once they waited for longer than [`STUCK_AFTER`]: for the
    /// workspace's word of whether it holds a part of the tree, for a part that does not read
    /// here, or for the parts a part names to reach the workspace first; none while they go out
    /// or have not waited that long. A record its workspace will not take for a reason no later
    /// write can change is said at once: waiting says nothing a person can act on.
    fn stuck(&self, opened: bool) -> Vec<Waiting> {
        // The refusals the record's own history cannot get past, whatever else waits: said first.
        let refused_for_good: Vec<&Refusal> = self
            .documents
            .values()
            .filter_map(|held| held.refused.final_reason())
            .collect();
        let Some(since) = self.dirty_since else {
            return refused_for_good
                .first()
                .map(|reason| vec![Waiting::Refused((*reason).clone())])
                .unwrap_or_default();
        };
        let long = |since: Instant| since.elapsed() >= STUCK_AFTER;
        // A part waits long either for the workspace's first word of whether it holds it, or,
        // once it said it does, for the part itself to arrive here.
        let long_waits: Vec<&TreeChunk> = self
            .again
            .iter()
            .filter(|(_, since)| long(**since))
            .map(|(chunk, _)| chunk)
            .collect();
        let unanswered = long_waits
            .iter()
            .filter(|chunk| {
                self.documents
                    .get(**chunk)
                    .is_some_and(|held| held.answered.is_none())
            })
            .count();
        let waiting = long_waits.len().saturating_sub(unanswered);
        let lacking = self.lacking.len();
        let ordered = if long(since) { self.ordered.len() } else { 0 };
        // A change the workspace keeps refusing goes again after each wait, and says why.
        let refused: Vec<&Refusal> = if long(since) {
            self.documents
                .values()
                .filter_map(|held| held.refused.last.as_ref())
                .filter(|(at, _)| at.elapsed() <= MOST_REFUSED_WAIT.saturating_mul(2))
                .map(|(_, reason)| reason)
                .collect()
        } else {
            Vec::new()
        };
        let unsent = if long(since) { self.unsent } else { 0 };
        let mut why = Vec::new();
        if !opened {
            why.push(Waiting::Unopened);
        }
        if unanswered > 0 {
            why.push(Waiting::Unanswered);
        }
        if waiting > 0 {
            why.push(Waiting::Unarrived);
        }
        if ordered > 0 {
            why.push(Waiting::Ordered);
        }
        if let Some(reason) = refused_for_good.first().or_else(|| refused.first()) {
            why.push(Waiting::Refused((*reason).clone()));
        }
        if unsent > 0 {
            why.push(Waiting::Unsent);
        }
        if lacking > 0 {
            why.push(Waiting::Lacking);
        }
        why
    }

    /// Wake this task when a sync of the folder's content or its journals fails, so the folder
    /// says so at once rather than with the next change.
    fn wake_on_failed_sync(&self) {
        let failures = std::iter::once(self.kept.sync_failed())
            .chain(self.store.as_ref().map(|content| content.sync_failed()));
        for mut failed in failures {
            let wake = Arc::clone(&self.wake);
            tokio::spawn(async move {
                if failed.wait_for(|failed| *failed).await.is_ok() {
                    wake.notify_one();
                }
            });
        }
    }

    /// Whether a sync of the folder's content or its journals failed: nothing changed here is
    /// kept from then on, whatever else waits.
    fn unsaved(&self) -> bool {
        *self.kept.sync_failed().borrow()
            || self
                .store
                .as_ref()
                .is_some_and(|content| *content.sync_failed().borrow())
    }

    /// Ask the peer for record `chunk` of the tree, and to take part in its channel.
    fn open(&mut self, chunk: TreeChunk) {
        self.documents.entry(chunk).or_default();
        self.unread.insert(chunk);
        self.peer.open(chunk);
    }

    fn take(&mut self, wake: Wake) {
        match wake {
            // A write that named its record: that record alone may have changed.
            Wake::Wrote(chunk) => {
                if self.documents.contains_key(&chunk) {
                    self.unread.insert(chunk);
                } else {
                    // A record this device has not opened yet is one the tree now names: it is
                    // asked for, as the tree's own record naming a new chunk is.
                    self.open(chunk);
                }
            }
            // A change whose record was not named (the follower fell behind its writes): any
            // record may have changed, so each already opened is read.
            Wake::Moved => {
                self.unread.extend(self.documents.keys().copied());
            }
            Wake::HostReady => {
                let opened: Vec<TreeChunk> = self.documents.keys().copied().collect();
                for chunk in opened {
                    self.open(chunk);
                }
            }
            // The host did not take a write: its changes are still this namespace's, and go out
            // again, with all made since, once the record's wait is over. What the host holds
            // is what was last merged from it.
            Wake::Refused { chunk, reason } => self.refused(chunk, &reason),
            Wake::Readers(files) => {
                let mut namespace = self.namespace.lock_recover();
                for (node, readers) in files {
                    if let Err(error) = namespace.place_readers(&node, readers.as_deref()) {
                        tracing::warn!(%error, workspace = %self.workspace, "a file whose readers changed did not move to a chunk of its readers");
                    }
                }
            }
            // The host's answer to this session's open of a record of the tree: whether the
            // workspace holds any of it decides whether this device founds it, and one it holds
            // that has not read here is read again now: the checkpoint that completes a record
            // arrives as frames, each told as a write of it, and the answer is the word that it
            // is whole there.
            Wake::Opened { chunk, answer } => {
                let held = self.documents.entry(chunk).or_default();
                held.answered = Some(answer);
                held.durable |= holds_some(Some(answer));
                if holds_some(Some(answer)) && !held.read {
                    self.unread.insert(chunk);
                }
                // A host that sent some of the tree holds one, which this device reads
                // before it writes: a tree it founded beside that one would go out whole.
                if chunk == 0 && holds_none(Some(answer)) {
                    self.status.lock_recover().opened = true;
                }
            }
            // A device that keeps content moved: what no device reached may be there now, and
            // the pass asks once, however many devices said so since the last one.
            Wake::Holders => self.holders_moved = self.holders_moved.saturating_add(1),
        }
    }

    /// The host did not take this device's writes to `chunk`, for `reason`: their changes are
    /// still this namespace's, and go out again, with all made since, once the record's wait is
    /// over. What the host holds is what was last merged from it.
    fn refused(&mut self, chunk: TreeChunk, reason: &Refusal) {
        let held = self.documents.entry(chunk).or_default();
        held.sent = held
            .merged
            .iter()
            .flatten()
            .map(|hash| automerge::ChangeHash(*hash))
            .collect();
        let now = Instant::now();
        // The peer says whether the store refused the record's own history: a founding that is
        // not the one its kind and id derive. Only the store's own words can be that refusal,
        // and the change they name says which tree they are about: one the tree no longer holds
        // — a founding it does not stand on, or a change built on heads it left when it was
        // written again — is the old tree's word, retried like any other. The words are taken
        // so they cannot outlive the write.
        let word = matches!(reason, Refusal::Other(_))
            .then(|| self.peer.refused_for_good(chunk))
            .flatten();
        let refused_for_good = word.filter(|refused| {
            refused.founding.is_none_or(|founding| {
                self.namespace
                    .lock_recover()
                    .holds_changes(chunk, &[founding])
            })
        });
        let final_ = refused_for_good.is_some();
        let last =
            refused_for_good.map_or_else(|| reason.clone(), |refused| Refusal::Other(refused.why));
        held.refused.last = Some((now, last.clone()));
        if final_ {
            held.refused.final_ = Some(last);
        }
        if held.refused.refused(now) {
            tracing::warn!(%reason, workspace = %self.workspace, chunk, "the workspace refused a change to its files; it goes again after a wait");
        }
        // A write refused for naming a person the workspace does not know the device as is a
        // kept change of another person's, and one refused for the record's history itself is a
        // kept history no workspace admits: either is written again as this one, once. The
        // history one waits for the person, which arrives with the workspace.
        let made_for_a_caller = reason.to_string().contains("carries no invocation");
        if !self.reauthored && (made_for_a_caller || final_) {
            self.repair = true;
        }
    }

    /// Write the tree again as the person the workspace knows this device as, from the entries it
    /// holds: a kept change the host refused for naming another person, or a history standing on
    /// a founding no workspace admits, is dropped, every entry stays, and the records go out as
    /// this device's. Answers whether it ran: one that could not, because the person is not
    /// known yet or the tree could not be written again, waits for the next pass.
    fn repair_kept_tree(&mut self) -> bool {
        let Some(person) = self.peer.acting_as() else {
            return false;
        };
        let person = tilo_actions::MemberId::person(tilo_actions::PersonId::from_root(person));
        let mut namespace = self.namespace.lock_recover();
        let author = namespace.author().to_owned();
        let fresh = match namespace.reauthored_as(person, &author) {
            Ok(fresh) => fresh,
            Err(error) => {
                tracing::warn!(%error, workspace = %self.workspace, "the folder's kept history could not be written again");
                return false;
            }
        };
        *namespace = fresh;
        drop(namespace);
        self.reauthored = true;
        // What the store refused of the history just replaced is no longer its refusal: the
        // tree written again goes out, and a wait for it is retried like any other.
        for chunk in self.documents.keys().copied() {
            self.peer.forgotten_refused_for_good(chunk);
        }
        // Every record stands anew: what was sent is not this tree's, no refusal stands against
        // it any more, and what the workspace holds is read again into it. The records go out
        // again from the next pass: a record a store refused is no longer held back here.
        for held in self.documents.values_mut() {
            held.sent.clear();
            held.merged = None;
            held.founded = false;
            held.refused = Refusals::default();
        }
        self.status.lock_recover().refused_for_good = None;
        self.unread.extend(self.documents.keys().copied());
        self.dirty_since = Some(Instant::now());
        self.whole.store(true, Ordering::Relaxed);
        tracing::warn!(
            workspace = %self.workspace,
            "the folder's kept history is not one its workspace admits; its entries are written again as the person the workspace knows"
        );
        true
    }

    /// Write `changes` to record `chunk` through the writer. A write that did not end within
    /// [`WRITE_WITHIN`] is refused as one the workspace refused: it goes again after the
    /// record's wait, and the folder says why its changes wait.
    async fn write(&mut self, chunk: TreeChunk, changes: &[u8]) -> Result<(), Refusal> {
        let writing = self.writer.write(chunk, changes);
        if let Ok(written) = tokio::time::timeout(WRITE_WITHIN, writing).await {
            return written;
        }
        self.refused(chunk, &Refusal::Unanswered);
        Err(Refusal::Unanswered)
    }

    /// Merge what each opened record holds that this namespace has not merged yet, and open
    /// the chunks the tree's own record lists that this device has not opened.
    #[tracing::instrument(level = "trace", name = "tree.pull", skip_all)]
    async fn pull_all(&mut self) {
        // Opening a sealed history takes as long as it is: named while it runs, so a folder
        // that waits for it says so in a stall report.
        let _doing = tilo_rt::stall::doing("a folder's tree coming in");
        let documents = Arc::clone(&self.read);
        let workspace = self.workspace.clone();
        let due = self.due_reads();
        if due.is_empty() {
            return;
        }
        let asked: BTreeMap<TreeChunk, Option<Vec<[u8; 32]>>> = due
            .iter()
            .map(|(chunk, _, since)| (*chunk, since.clone()))
            .collect();
        // The reads happen away from the runtime's workers: opening a sealed history takes as long
        // as it is, and a worker inside it leaves the tasks it would take up next (the session's) waiting.
        let read =
            tokio::task::spawn_blocking(move || read_due(&*documents, &workspace, due)).await;
        let Ok(read) = read else {
            tracing::warn!(workspace = %self.workspace, "the workspace's tree could not be read");
            return;
        };
        let mut readings = Vec::new();
        for (chunk, reading) in read {
            let since = asked.get(&chunk).cloned().flatten();
            match reading {
                // Changes that bring the record to the heads it was asked past bring nothing new.
                Ok(Reading::Changes { heads, .. })
                    if since
                        .as_ref()
                        .is_some_and(|since| same_heads(since, &heads)) =>
                {
                    self.unchanged(chunk, since);
                }
                Ok(Reading::Whole { heads, bytes } | Reading::Changes { heads, bytes }) => {
                    if self.unreadable.remove(&chunk) {
                        tracing::info!(chunk, workspace = %self.workspace, "a document of the workspace's tree reads here now");
                    }
                    self.again.remove(&chunk);
                    self.documents.entry(chunk).or_default().read = true;
                    readings.push((chunk, heads, bytes));
                }
                Ok(Reading::Unchanged) => self.unchanged(chunk, since),
                Ok(Reading::Absent | Reading::Pending) => self.not_read(chunk, None),
                Err(error) => self.not_read(chunk, Some(&error)),
            }
        }
        if readings.is_empty() {
            self.open_when_whole();
            return;
        }
        let records: Vec<(TreeChunk, Vec<u8>)> = readings
            .iter()
            .map(|(chunk, _, bytes)| (*chunk, bytes.clone()))
            .collect();
        // The merge runs away from the runtime's workers, a record at a time: a tree's first
        // merge walks every node it brings, and a worker inside it stops answering agents,
        // mounts and stops for as long as a record of it takes.
        let merging = records.len();
        let merged = in_turns(
            &self.namespace,
            "merge",
            &self.workspace,
            records,
            1,
            merged_document,
        )
        .await;
        let listed = match merged {
            Ok(done) if done.len() == merging => {
                listed_after_merge(Arc::clone(&self.namespace), self.workspace.clone()).await
            }
            Ok(_) => Err("a record of the workspace's tree does not merge here".to_owned()),
            Err(error) => Err(error.to_string()),
        };
        let listed = match listed {
            Ok(listed) => listed,
            Err(error) => {
                tracing::warn!(%error, "the workspace's tree does not merge here");
                return;
            }
        };
        for (chunk, heads, _) in readings {
            let held = self.documents.entry(chunk).or_default();
            // What the record holds is not this device's to send again; what only this
            // namespace holds is. A namespace makes changes of its own before it ever merged the
            // record (the tree it starts as, a file copied in while the host had not answered):
            // counted as sent, those changes never reach the host, which then leaves out every
            // later write of this device as building on changes it never got.
            //
            // The heads the workspace's copy answered are what it holds of this record now, and
            // a head says it holds every change that head was built on. A head this device last
            // had from the copy, or kept from an earlier run, may be one of those changes now
            // rather than a head: it goes, or the folder says it is still sending changes the
            // copy has, forever, since a write has nothing to carry and so never answers new
            // heads.
            held.sent = heads.iter().copied().map(automerge::ChangeHash).collect();
            if held.merged.as_ref() != Some(&heads) {
                held.merged = Some(heads);
                self.records_changed = true;
            }
            held.founded = true;
        }
        for chunk in listed {
            if !self.documents.contains_key(&chunk) {
                self.open(chunk);
            }
        }
        self.open_when_whole();
    }

    /// Record `chunk` stands at the heads `since` it was asked past, which the namespace holds.
    ///
    /// The record stands at what this device holds of it, and the workspace holds it: nothing is
    /// merged, and it is open all the same. A tree that only ever reads unchanged (the one this
    /// computer wrote before it stopped) is open, and its changes go out — nothing else would
    /// ever mark it. The heads it stands at are what the namespace merged of it, kept for the
    /// next run.
    fn unchanged(&mut self, chunk: TreeChunk, since: Option<Vec<[u8; 32]>>) {
        let held = self.documents.entry(chunk).or_default();
        held.founded = true;
        held.read = true;
        if let Some(since) = since
            && held.merged.as_ref() != Some(&since)
        {
            held.merged = Some(since);
            self.records_changed = true;
        }
        self.again.remove(&chunk);
    }

    /// Mark the tree read here once its own record and every chunk that record lists are merged:
    /// a change made before a listed chunk came would place its files in a tree that lacks the
    /// nodes that chunk holds, and the folder it changes would go out without them.
    fn open_when_whole(&self) {
        let whole = self.documents.get(&0).is_some_and(|held| held.founded)
            && self
                .documents
                .values()
                .all(|held| held.founded || holds_none(held.answered));
        if whole {
            self.status.lock_recover().opened = true;
        }
    }

    /// The documents of the tree to read now, each with the heads the peer and this namespace
    /// both hold of it: those a write was told of since they were read.
    ///
    /// What this device sent is asked past rather than what it merged last: the heads it sent
    /// cover every change it merged (they are the namespace's heads at a write made after that
    /// merge, or those merged heads themselves), and asked past them the peer answers only what
    /// another device wrote. Asked past what it merged, it hands back this device's own writes,
    /// to be merged again for nothing.
    fn due_reads(&mut self) -> Vec<DueRead> {
        let unread = std::mem::take(&mut self.unread);
        let records: BTreeMap<TreeChunk, String> = {
            let namespace = self.namespace.lock_recover();
            unread
                .iter()
                .map(|chunk| (*chunk, namespace.record_of(*chunk)))
                .collect()
        };
        unread
            .into_iter()
            .map(|chunk| {
                let held = self.documents.get(&chunk);
                let since = held.and_then(|held| {
                    if held.sent.is_empty() {
                        return held.merged.clone();
                    }
                    let mut sent: Vec<[u8; 32]> = held.sent.iter().map(|head| head.0).collect();
                    sent.sort_unstable();
                    Some(sent)
                });
                let record = records.get(&chunk).cloned().unwrap_or_default();
                (chunk, record, since)
            })
            .collect()
    }

    /// Document `chunk` of the tree did not read here, with `error` when its read failed.
    fn not_read(&mut self, chunk: TreeChunk, error: Option<&str>) {
        // A document the workspace has not answered for yet is one still on its way (a device
        // starting reads before its keys and the documents arrive): only one the workspace said
        // it holds some of and that still does not read is said, once.
        let answered = self.documents.get(&chunk).and_then(|held| held.answered);
        if let Some(error) = error
            && holds_some(answered)
        {
            self.again.entry(chunk).or_insert_with(Instant::now);
            if self.unreadable.insert(chunk) {
                tracing::warn!(%error, chunk, workspace = %self.workspace, "a document of the workspace's tree cannot be read here; it is read again once the workspace's word of it comes");
            }
        }
        // Nothing here yet: once the host answered with none, the workspace has no such
        // document, and this device's first change founds it.
        if chunk == 0 && holds_none(self.peer.answer(chunk)) {
            self.status.lock_recover().opened = true;
        }
    }

    /// The namespace, only when it can be had now. A worker that waited on a step over the
    /// whole tree (a merge, a count, a keep) would answer no client meanwhile, and a step says
    /// when it is done through the change watch this task follows, so a pass that cannot read
    /// the tree now leaves it to the next one.
    fn namespace_now(&self) -> Option<std::sync::MutexGuard<'_, Namespace>> {
        try_namespace(&self.namespace)
    }

    fn ready_to_push(&mut self) -> bool {
        if !self.status.lock_recover().opened {
            // The host has not said what it holds: a tree written now could found a second
            // one beside it. What changed here waits for that answer, and [`Self::stuck`] says
            // so rather than the folder going quiet with its changes held.
            self.dirty_since.get_or_insert_with(Instant::now);
            return false;
        }
        // A batch still gathering goes out once it is due, and its records are not read before
        // then: a pass the holders' word woke would read every record's heads for nothing.
        self.dirty_since
            .is_none_or(|since| since.elapsed() >= BATCH)
            || self.whole.load(Ordering::Relaxed)
    }

    /// Hand the peer what the namespace changed since it last did, once the batch the first of
    /// those changes started is due: one write per record that changed. Answers the records'
    /// heads it read, for the pass to say where the folder stands without reading them again;
    /// `None` when it read none.
    #[tracing::instrument(level = "trace", name = "tree.push", skip_all)]
    async fn push(&mut self) -> Option<BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>> {
        // A write of a folder's tree that takes seconds names itself, with what else holds
        // the process, for as long as it takes.
        let _doing = tilo_rt::stall::doing("a folder's tree going out");
        if !self.ready_to_push() {
            return None;
        }
        let (heads, listed, checked_root) = match heads_and_listed(
            &self.namespace,
            &self.workspace,
            self.peer.acting_as(),
        )
        .await
        {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tracing::warn!(%error, workspace = %self.workspace, "could not read the tree for a pending workspace write");
                return None;
            }
        };
        let dirty: Vec<TreeChunk> = heads
            .iter()
            .filter(|(chunk, heads)| {
                self.documents.get(chunk).map(|held| &held.sent) != Some(*heads)
            })
            .map(|(chunk, _)| *chunk)
            .collect();
        // A change made whole at once ([`TreeSync::change`]) is the whole burst already.
        let whole = self.whole.swap(false, Ordering::Relaxed);
        if dirty.is_empty() {
            self.dirty_since = None;
            self.unsent = 0;
            return Some(heads);
        }
        let mut since = *self.dirty_since.get_or_insert_with(Instant::now);
        if whole && let Some(due) = Instant::now().checked_sub(BATCH) {
            // Its batch is due now, and stays due while its records wait for the workspace.
            since = since.min(due);
            self.dirty_since = Some(since);
        }
        if since.elapsed() < BATCH {
            return Some(heads);
        }
        // Every chunk the tree's own document lists, whether or not this namespace holds a
        // document of it: one listed but held nowhere here (its nodes were never journaled, or
        // it came from another device) is one the tree must not go out naming until the
        // workspace says it holds it.
        let held_here: BTreeSet<TreeChunk> = heads.keys().copied().collect();
        let mut held_now = held_here.clone();
        held_now.extend(listed);
        let (due, waiting) = self.due(dirty, &held_now, &held_here);
        let held_now = Arc::new(held_now);
        if due.is_empty() {
            self.dirty_since = waiting.then_some(since);
            self.unsent = 0;
            return Some(heads);
        }
        let due = going_out(
            due,
            &self.kept,
            &held_now,
            self.store.as_ref(),
            checked_root,
        );
        self.send_due(due, &heads, waiting, since).await;
        Some(heads)
    }

    /// Read out the changes each due record holds beyond what the peer has, wait for the disk
    /// to hold them, then send each record once: what a pass hands the peer. A record that
    /// cannot be read out, or is not on the disk yet, waits for the next pass, and the folder
    /// says so rather than counting it sent.
    async fn send_due(
        &mut self,
        due: Vec<DueWrite>,
        heads: &BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>,
        mut waiting: bool,
        since: Instant,
    ) {
        // Reading the changes a chunk holds beyond what the peer has walks that chunk's
        // document, and a folder written into in bulk has many chunks to walk: it goes to the
        // blocking pool, so the workers answering the holder's clients and the agents stay free.
        let encoding = Instant::now();
        let planned = due.len();
        let writes = in_turns(
            &self.namespace,
            "write",
            &self.workspace,
            due,
            1,
            journaled_write,
        )
        .await;
        let encoding = encoding.elapsed();
        let writes = match writes {
            Ok(writes) => writes,
            Err(error) => {
                tracing::warn!(%error, "the workspace's tree cannot be read out");
                return;
            }
        };
        // The records go out once the bytes they name and the frames that hold them are on the
        // disk: the workspace never names what a power loss here takes back.
        if let Err(error) = durable(self.store.as_ref(), &self.kept, &writes).await {
            tracing::warn!(%error, "the workspace's tree is not on the disk; it goes out once it is");
            return;
        }
        let chunks = writes.len();
        waiting |= chunks < planned;
        let carried: usize = writes.iter().map(|(write, _)| write.changes.len()).sum();
        let sending = Instant::now();
        let (mut more, mut unsent) = (false, 0_usize);
        for (write, _) in writes {
            // What the write carries, not what the namespace holds now: the mount keeps
            // changing it while the write goes out, and a change made meanwhile counted as
            // sent would never reach the host, which then leaves out every later write of
            // this device.
            if !write.changes.is_empty() && self.write(write.chunk, &write.changes).await.is_err() {
                waiting = true;
                continue;
            }
            // A record that changed more than one write carries goes on with the next pass; one
            // whose write carried nothing and still stands apart from the namespace did not go
            // out, and the folder says so rather than counting it sent.
            if heads.get(&write.chunk) != Some(&write.heads) {
                more = true;
                if write.changes.is_empty() {
                    unsent = unsent.saturating_add(1);
                }
            }
            if let Some(held) = self.documents.get_mut(&write.chunk) {
                // A write that carried changes founded the record where the workspace had none.
                held.founded |= !write.changes.is_empty();
                held.sent = write.heads;
                // What the workspace refused before, it took now.
                held.refused = Refusals::default();
            }
        }
        self.unsent = unsent;
        self.dirty_since = (waiting || more).then_some(since);
        if chunks > 0 {
            // What went out is what other records may have waited for: the end of a push is an
            // event of its own, so the pass after it looks again without waiting on a clock.
            self.wake.notify_one();
        }
        tracing::debug!(
            target: "tilo_fs::speed",
            chunks,
            bytes = carried,
            ?encoding,
            sending = ?sending.elapsed(),
            "a pass of the tree's sync sent what changed"
        );
    }

    /// The chunks of `dirty` that can go out now, with the heads each was last handed to the
    /// peer at, and whether any waits instead: whether it is founded here or waits for the
    /// workspace's answer.
    fn due(
        &mut self,
        dirty: Vec<TreeChunk>,
        held_now: &BTreeSet<TreeChunk>,
        held_here: &BTreeSet<TreeChunk>,
    ) -> (Vec<(TreeChunk, Vec<automerge::ChangeHash>)>, bool) {
        let mut waiting = false;
        let now = Instant::now();
        self.held_until = None;
        let mut due = Vec::new();
        // The chunks the workspace's server does not hold yet go out first, and alone: every
        // other document of the tree waits until the server holds them, since it may name them.
        let unheld = unheld_chunks(&self.documents, held_now.iter().copied());
        self.ask_after(&unheld, held_here);
        self.ordered_for.clone_from(&unheld);
        self.ordered.retain(|chunk| dirty.contains(chunk));
        for chunk in dirty {
            if !self.documents.contains_key(&chunk) {
                self.open(chunk);
            }
            if !may_go_out(chunk, &unheld) {
                if self.ordered.insert(chunk) {
                    tracing::info!(chunk, waits_for = ?unheld, workspace = %self.workspace, "a document of the workspace's tree waits for the chunks it may name to reach the workspace");
                }
                waiting = true;
                continue;
            }
            self.ordered.remove(&chunk);
            if let Some(until) = self
                .documents
                .get(&chunk)
                .and_then(|held| held.refused.held_until(now))
            {
                self.held_until = Some(self.held_until.map_or(until, |held| held.min(until)));
                waiting = true;
                continue;
            }
            // The record's own history is one the workspace does not admit: nothing this device
            // writes to it passes until the tree is written again ([`Self::repair_kept_tree`]).
            if self
                .documents
                .get(&chunk)
                .is_some_and(|held| held.refused.final_reason().is_some())
            {
                waiting = true;
                continue;
            }
            let founded = self.documents.get(&chunk).is_some_and(|held| held.founded);
            if !founded {
                // A record this device starts: the host says first whether the workspace has
                // it. One it has is merged before this device's changes of it go out; one it has
                // not is founded here, by the changes that carry its canonical founding first.
                // Its changes are saved only once they can go out: saving walks the record.
                let answered = self.documents.get(&chunk).and_then(|held| held.answered);
                if !holds_none(answered) || self.peer.holds(chunk) {
                    // Said once per record: a write that waits here for long is one the
                    // folder says it is still sending.
                    if self.waiting.insert(chunk) {
                        tracing::info!(chunk, ?answered, workspace = %self.workspace, "a record of the workspace's tree waits before this device's changes of it go out");
                    }
                    self.again.entry(chunk).or_insert(now);
                    waiting = true;
                    continue;
                }
            }
            let sent = self
                .documents
                .get(&chunk)
                .map(|held| held.sent.clone())
                .unwrap_or_default();
            due.push((chunk, sent));
        }
        (due, waiting)
    }

    /// Open each chunk of `unheld` that nothing asked the peer about yet, so its answer comes;
    /// and say once of each chunk the tree lists that neither this device (none of `held_here`)
    /// nor the workspace holds: the tree's changes wait for it rather than go out naming a chunk
    /// the workspace lacks.
    fn ask_after(&mut self, unheld: &BTreeSet<TreeChunk>, held_here: &BTreeSet<TreeChunk>) {
        for chunk in unheld {
            if !self.documents.contains_key(chunk) {
                self.open(*chunk);
            }
            let answered = self.documents.get(chunk).and_then(|held| held.answered);
            if holds_none(answered) && !held_here.contains(chunk) && self.lacking.insert(*chunk) {
                tracing::error!(
                    chunk,
                    workspace = %self.workspace,
                    "the workspace's tree lists a chunk that neither this device nor the \
                     workspace holds; its changes wait rather than go out naming it"
                );
            }
        }
    }

    /// Ask whether each document this device wrote that the server did not hold is durable there
    /// now: once it is, the documents that may name it go out.
    fn confirm(&mut self) {
        let asks: Vec<TreeChunk> = self
            .documents
            .iter()
            .filter(|(chunk, held)| {
                **chunk != 0
                    && !held.durable
                    && held.confirming.is_none()
                    && held.founded
                    && !held.sent.is_empty()
            })
            .map(|(chunk, _)| *chunk)
            .collect();
        for chunk in asks {
            if let Some(served) = self.writer.served(&[chunk])
                && let Some(held) = self.documents.get_mut(&chunk)
            {
                held.confirming = Some(served);
            }
        }
    }

    /// Take the server's answers to [`Self::confirm`]'s asks: a document all of whose writes are
    /// durable there is held by the workspace. One the server refused, or did not answer in
    /// time, is not: its changes go out again after the record's wait, as a refused write's do,
    /// and it is asked again once they went. Until then nothing that may name it goes out.
    fn confirmations(&mut self) {
        let mut refused = Vec::new();
        for (chunk, held) in &mut self.documents {
            let answer = held.confirming.as_mut().and_then(answered);
            match answer {
                Some(Ok(())) => {
                    held.durable = true;
                    held.confirming = None;
                }
                Some(Err(refusal)) => {
                    held.confirming = None;
                    refused.push((*chunk, refusal));
                }
                None => {}
            }
        }
        for (chunk, refusal) in refused {
            self.refused(chunk, &refusal);
        }
    }

    /// Say whether every record of the tree was handed to the peer as this pass leaves it, and
    /// count the pass as one whose push ended: what a change waits for
    /// ([`TreeSync::wait_sent`]). `heads` are the records' heads the pass's [`Self::push`] read,
    /// if it read them; a namespace the mount holds right now is not read: nothing counts as
    /// sent, since a change made meanwhile may not have gone, and the next pass comes at once to
    /// look again. A batch still gathering is not sent, which needs no record read.
    fn say_sent(&self, heads: Option<BTreeMap<TreeChunk, Vec<automerge::ChangeHash>>>) {
        let gathering = self.dirty_since.is_some();
        let records = if gathering {
            None
        } else if heads.is_some() {
            heads
        } else {
            self.namespace_now().map(|mut namespace| {
                let _holding = tracing::trace_span!(
                    target: HOLD_TARGET,
                    "namespace.hold",
                    site = "sent",
                    workspace = self.workspace.as_str()
                )
                .entered();
                namespace.publishable_heads()
            })
        };
        if records.is_none() && !gathering {
            self.wake.notify_one();
        }
        let sent = records.is_some_and(|records| {
            records.iter().all(|(chunk, heads)| {
                self.documents
                    .get(chunk)
                    .is_some_and(|held| held.sent == *heads)
            })
        });
        let mut status = self.status.lock_recover();
        let told = status.sent != sent;
        status.sent = sent;
        status.state = status.folder_state_with(self.peer.content_waits());
        drop(status);
        if told {
            self.status.publish();
        }
        self.pushed.fetch_add(1, Ordering::Release);
        self.pass_ended.notify_waiters();
    }

    #[tracing::instrument(level = "trace", name = "tree.stands", skip_all)]
    fn say_where_it_stands(&self) {
        // The namespace keeps its files and the bytes this computer holds of them counted as
        // they change: a file made, a peer's change merged, content arrived or evicted. Reading
        // them is O(1), so the folder can say where it stands on every pass.
        let failed = self
            .store
            .as_ref()
            .is_some_and(|store| store.held_read_failed());
        let in_flight = self.count_in_flight.load(Ordering::Acquire);
        let counted = self.namespace_now().map(|namespace| {
            let files = namespace.tree_files();
            let counting = (namespace.counting() || in_flight) && !failed;
            (
                files.len(),
                files.bytes(),
                if counting || failed {
                    0
                } else {
                    namespace.local_bytes()
                },
                counting,
                failed,
            )
        });
        let durable = !self.documents.keys().any(|chunk| self.peer.holding(*chunk))
            && self.peer.pending() == 0;
        let mut status = self.status.lock_recover();
        let opened = status.opened;
        if let Some((files, bytes, local, counting, failed)) = counted {
            status.files = files;
            status.bytes = bytes;
            status.local_bytes = local;
            status.counting = counting;
            status.count_failed = failed;
            if !counting && !failed {
                self.counted.store(true, Ordering::Release);
            }
        } else {
            // The count holds the namespace: the folder still says it is counting until a
            // count has been published, and whether the index failed, from the store.
            status.counting = (in_flight || !self.counted.load(Ordering::Acquire)) && !failed;
            status.count_failed = failed;
        }
        status.paused = self.paused.load(Ordering::Relaxed);
        status.durable = durable;
        status.waiting_for_workspace = self.peer.holds_workspace() == Some(false);
        status.stuck = self.stuck(opened);
        status.refused_for_good = self
            .documents
            .values()
            .find_map(|held| held.refused.final_reason())
            .map(ToString::to_string);
        if self.unsaved() {
            status.stuck.insert(0, Waiting::Unsaved);
        }
        status.host_lacks = self.peer.host_lacks();
        status.state = status.folder_state_with(self.peer.content_waits());
        drop(status);
        self.status.publish();
    }

    /// Count the bytes this computer holds, a batch of names at a time, the store asked outside
    /// the namespace's lock, one count at a time: what a pass starts once a folder is published.
    fn count_if_needed(&self) {
        let Some(store) = self.store.clone() else {
            return;
        };
        // The namespace's lock is held only for short steps now that a count asks the store in
        // batches, so this pass waits for it rather than leaving the count to a wake that may
        // never come.
        let waiting = {
            let namespace = self.namespace.lock_recover();
            let _holding = tracing::trace_span!(
                target: HOLD_TARGET,
                "namespace.hold",
                site = "count",
                workspace = self.workspace.as_str()
            )
            .entered();
            namespace.counting()
        };
        if !waiting || self.count_in_flight.swap(true, Ordering::AcqRel) {
            return;
        }
        let namespace = Arc::clone(&self.namespace);
        let wake = Arc::clone(&self.wake);
        let in_flight = Arc::clone(&self.count_in_flight);
        let counted = Arc::clone(&self.counted);
        let workspace = self.workspace.clone();
        tokio::spawn(async move {
            let count = || {
                tracing::trace_span!(
                    target: HOLD_TARGET,
                    "namespace.hold",
                    site = "count",
                    workspace = workspace.as_str()
                )
            };
            store.begin_count();
            loop {
                let batch = {
                    let mut namespace = namespace.lock_recover();
                    let hold = count();
                    let _holding = hold.enter();
                    namespace.next_batch(2048)
                };
                if batch.is_empty() {
                    let done = {
                        let mut namespace = namespace.lock_recover();
                        let hold = count();
                        let _holding = hold.enter();
                        namespace.finish_count()
                    };
                    if done {
                        break;
                    }
                    continue;
                }
                let asked = Arc::clone(&store);
                let unanswered: Vec<(iroh_blobs::Hash, bool)> =
                    batch.iter().map(|(hash, _)| (*hash, false)).collect();
                let answers = tokio::task::spawn_blocking(move || {
                    batch
                        .iter()
                        .map(|(hash, _)| (*hash, asked.holds(*hash)))
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or(unanswered);
                let mut namespace = namespace.lock_recover();
                let hold = count();
                let _holding = hold.enter();
                namespace.apply_count(&answers);
            }
            counted.store(true, Ordering::Release);
            in_flight.store(false, Ordering::Release);
            wake.notify_one();
        });
    }

    /// Save the documents that changed on disk, each in a file of its own, so a restart reads
    /// each document's save rather than a long journal of its changes: what a write costs on
    /// disk is its document, not the tree. Saving a document walks it, so it is done off the
    /// runtime's workers, as a merge is.
    fn keep(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let namespace = Arc::clone(&self.namespace);
        let kept = Arc::clone(&self.kept);
        async move {
            match tokio::task::spawn_blocking(move || kept.keep(&namespace)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    tracing::warn!(%error, "the workspace's tree is not saved on disk; its journal keeps its changes");
                }
                Err(error) => {
                    tracing::warn!(%error, "keeping the workspace's tree could not be done");
                }
            }
        }
    }
}

/// Take what the content store said of content arriving and going: the bytes this computer holds
/// of the tree change by every file naming it, which the next look at the folder says. A reader
/// that fell behind the store's notes counts what it holds again from the store itself. Nothing
/// else moves: content is no record's change, and no record is read for it.
///
/// `first` is the note a wait took to wake the sync. A receiver's `recv` takes the note it answers
/// with, so it is applied here with the rest: left out, the content that woke the pass is the one
/// that is never counted.
fn take_presence(
    namespace: &Mutex<Namespace>,
    presence: &mut Option<tokio::sync::broadcast::Receiver<(iroh_blobs::Hash, bool)>>,
    first: Option<&Result<(iroh_blobs::Hash, bool), RecvError>>,
) {
    let Some(presence) = presence else {
        return;
    };
    let mut notes = Vec::new();
    let mut lagged = false;
    match first {
        Some(Ok(note)) => notes.push(*note),
        Some(Err(RecvError::Lagged(_))) => lagged = true,
        Some(Err(RecvError::Closed)) | None => {}
    }
    loop {
        match presence.try_recv() {
            Ok(note) => notes.push(note),
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => lagged = true,
            Err(
                tokio::sync::broadcast::error::TryRecvError::Empty
                | tokio::sync::broadcast::error::TryRecvError::Closed,
            ) => break,
        }
    }
    if notes.is_empty() && !lagged {
        return;
    }
    let mut namespace = namespace.lock_recover();
    for (hash, held) in notes {
        namespace.content_held(hash, held);
    }
    if lagged {
        namespace.count_content_again();
    }
}

/// What a [`Served`] said when it answered, or nothing while it has not.
fn answered(served: &mut Served) -> Option<Result<(), Refusal>> {
    futures_util::FutureExt::now_or_never(served.as_mut())
}

/// A document ready to go out at the tree revision whose chunks [`Sync::due`] checked.
struct DueWrite {
    chunk: TreeChunk,
    sent: Vec<automerge::ChangeHash>,
    kept: Arc<KeptDocuments>,
    held: Arc<BTreeSet<TreeChunk>>,
    content: Option<Arc<crate::ContentStore>>,
    checked_root: Option<u64>,
}

/// Merge one record the workspace's tree brought, in the turn that holds the namespace for it:
/// a first tree of many records arrives a record at a time, so a mount's request waits for one
/// of them, never for the tree.
fn merged_document(namespace: &mut Namespace, record: (TreeChunk, Vec<u8>)) -> Option<()> {
    let chunk = record.0;
    match namespace.take_documents(vec![record]) {
        Ok(()) => Some(()),
        Err(error) => {
            tracing::warn!(%error, chunk, "a record of the workspace's tree does not merge here");
            None
        }
    }
}

/// The batch to go out: each record with where it is kept and the chunks the workspace held when
/// the batch was read, the tree's own record last. Its journal is every record's, and journaling
/// it once the chunks did their own leaves the turn carrying the chunk it names alone.
fn going_out(
    due: Vec<(TreeChunk, Vec<automerge::ChangeHash>)>,
    kept: &Arc<KeptDocuments>,
    held: &Arc<BTreeSet<TreeChunk>>,
    content: Option<&Arc<crate::ContentStore>>,
    checked_root: Option<u64>,
) -> Vec<DueWrite> {
    let mut due: Vec<DueWrite> = due
        .into_iter()
        .map(|(chunk, sent)| DueWrite {
            chunk,
            sent,
            kept: Arc::clone(kept),
            held: Arc::clone(held),
            content: content.cloned(),
            checked_root,
        })
        .collect();
    due.sort_by_key(|due| due.chunk == 0);
    due
}

/// Read the heads, listed chunks and root revision under the same lock.
/// A mount read can hold the lock without making a change that wakes us.
/// Once the batch is due, wait for that read off the runtime worker.
async fn heads_and_listed(
    namespace: &Arc<Mutex<Namespace>>,
    workspace: &str,
    person: Option<[u8; 32]>,
) -> Result<HeadsAndListed, tokio::task::JoinError> {
    let read = move |namespace: &mut Namespace, workspace: &str| {
        let _holding = tracing::trace_span!(
            target: HOLD_TARGET,
            "namespace.hold",
            site = "heads",
            workspace
        )
        .entered();
        (
            namespace.publishable_heads(),
            namespace.readable_chunks(person.as_ref()),
            namespace.document_revision(0),
        )
    };
    if let Some(mut namespace) = try_namespace(namespace) {
        return Ok(read(&mut namespace, workspace));
    }
    let namespace = Arc::clone(namespace);
    let workspace = workspace.to_owned();
    tokio::task::spawn_blocking(move || read(&mut namespace.lock_recover(), &workspace)).await
}

/// The tree's own layout and every record it lists, as the merge left them, read under a hold of
/// the namespace: what a device publishing the tree keeps a channel for.
async fn listed_after_merge(
    namespace: Arc<std::sync::Mutex<Namespace>>,
    workspace: String,
) -> Result<Vec<TreeChunk>, String> {
    tokio::task::spawn_blocking(move || {
        let mut namespace = namespace.lock_recover();
        let _holding = tracing::trace_span!(
            target: HOLD_TARGET,
            "namespace.hold",
            site = "merge",
            workspace = workspace.as_str()
        )
        .entered();
        drop_device_layout(&mut namespace);
        namespace.listed_records()
    })
    .await
    .map_err(|error| error.to_string())
}

/// What document `chunk` holds beyond `sent`, to go out, once its journal holds it.
///
/// What goes out is in the journal first: the file actions the mount answered for become changes
/// here, and a change that left before the journal held it would be made again, by another
/// actor, by the next start. Each document is journaled in its own turn, so a first tree of many
/// files never holds the namespace for all of them.
///
/// With the write come the numbers of the content writes and journal frames made so far, read
/// while the namespace is held: what it waits to be on the disk before it goes ([`durable`]).
fn journaled_write(
    namespace: &mut Namespace,
    due: DueWrite,
) -> Option<(crate::namespace::ResourceWrite, Written)> {
    let DueWrite {
        chunk,
        sent,
        kept,
        held,
        content,
        checked_root,
    } = due;
    if chunk == 0 {
        // The tree's own record names every chunk: it does not go out naming one the workspace
        // does not hold yet, not even one a mount listed while the batch's other records went.
        if let Some(unheld) = namespace
            .listed_chunks()
            .into_iter()
            .find(|chunk| !held.contains(chunk))
        {
            tracing::debug!(
                chunk = unheld,
                "the tree's own record waits for a chunk a mount listed meanwhile"
            );
            return None;
        }
    }
    if let Err(error) = kept.journal_document_locked(namespace, chunk) {
        tracing::warn!(%error, chunk, "the workspace's tree is not journaled; it goes out once it is");
        return None;
    }
    // Journaling flushes files closed since the durability check. If they added a
    // chunk, any document could now name it. Order the writes again on the next pass.
    if namespace.document_revision(0) != checked_root {
        return None;
    }
    let bytes = content.map_or(0, |content| content.files().generations.written());
    let written = [bytes, kept.generations.written()];
    let write = namespace.document_write(chunk, &sent, WRITE_BUDGET)?;
    Some((write, written))
}

/// The numbers of the content writes and the journal frames a record's write waits for.
type Written = [u64; 2];

/// Make the content writes and the journal frames `writes` wait for durable, as a mount's
/// barrier does: the content first, then the journals that name it. Each waits for a sync under
/// way and then syncs here what that one did not cover; a failed sync errors the wait, so the
/// push never waits for good.
async fn durable(
    content: Option<&Arc<crate::ContentStore>>,
    kept: &Arc<KeptDocuments>,
    writes: &[(crate::namespace::ResourceWrite, Written)],
) -> std::io::Result<()> {
    let bytes = writes.iter().map(|(_, [bytes, _])| *bytes).max();
    let frames = writes.iter().map(|(_, [_, frames])| *frames).max();
    let (content, kept) = (content.cloned(), Arc::clone(kept));
    tokio::task::spawn_blocking(move || {
        if let (Some(content), Some(bytes)) = (content, bytes) {
            content.sync_up_to(bytes)?;
        }
        kept.sync_up_to(frames.unwrap_or(0))
    })
    .await?
}

/// `step` over each of `items`, `per` of them in each turn: a task of the blocking pool that holds
/// the namespace for that turn alone. A walk over a whole tree takes a second; the lock is not
/// fair, so one thread taking it back at once would starve a mount's request for all of it,
/// while between two turns the namespace goes to whoever waits for it.
async fn in_turns<I: Send + 'static, T: Send + 'static>(
    namespace: &Arc<std::sync::Mutex<Namespace>>,
    site: &'static str,
    workspace: &str,
    items: Vec<I>,
    per: usize,
    step: fn(&mut Namespace, I) -> Option<T>,
) -> Result<Vec<T>, tokio::task::JoinError> {
    let mut done = Vec::new();
    let mut items = items.into_iter().peekable();
    let mut taken = 0_usize;
    let workspace = workspace.to_owned();
    while items.peek().is_some() {
        let turn: Vec<I> = items.by_ref().take(per).collect();
        // Said with the namespace free, before this turn takes it, and of how many of this
        // batch's items were taken before it: a test reads it to see the hand-back between
        // records, and being told costs a running sync only an event nobody listens to.
        tracing::trace!(
            target: TURN_TARGET,
            taken = u64::try_from(taken).unwrap_or(u64::MAX),
            "a pass takes its next turn of the namespace"
        );
        taken = taken.saturating_add(turn.len());
        let namespace = Arc::clone(namespace);
        let workspace = workspace.clone();
        done.extend(
            tokio::task::spawn_blocking(move || {
                let mut namespace = namespace.lock_recover();
                let _holding = tracing::trace_span!(
                    target: HOLD_TARGET,
                    "namespace.hold",
                    site,
                    workspace = workspace.as_str()
                )
                .entered();
                turn.into_iter()
                    .filter_map(|item| step(&mut namespace, item))
                    .collect::<Vec<_>>()
            })
            .await?,
        );
    }
    Ok(done)
}

impl Drop for Sync {
    /// The backstop for what the task cannot do itself: a tree whose task ended without
    /// keeping (or was let go of) still writes what changed on disk.
    fn drop(&mut self) {
        if let Err(error) = self.kept.keep(&self.namespace) {
            tracing::warn!(%error, "the workspace's tree is not saved on disk; its journal keeps its changes");
        }
    }
}

#[cfg(test)]
mod tests {

    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    use tilo_server_protocol::DocumentAnswer;

    use std::sync::atomic::AtomicUsize;

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;
    use crate::tree_sync::FileToPut;

    /// Each turn a pass takes of the namespace, and whether a person's request was served at it:
    /// the event the pass says is a mount taking the namespace to read the tree, and a request
    /// served after one record of a batch and before the next is the hand-back proven.
    #[derive(Default)]
    struct TurnsSeen {
        namespace: Option<Arc<std::sync::Mutex<Namespace>>>,
        turns: AtomicUsize,
        served: AtomicUsize,
        between: AtomicUsize,
    }

    /// Reads the `taken` field of a turn's event.
    struct Written<'a>(&'a mut u64);

    impl tracing::field::Visit for Written<'_> {
        fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
            if field.name() == "taken" {
                *self.0 = value;
            }
        }
        fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
    }

    struct TurnsLayer(Arc<TurnsSeen>);

    impl<S> tracing_subscriber::Layer<S> for TurnsLayer
    where
        S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            if event.metadata().target() != super::TURN_TARGET {
                return;
            }
            let seen = &self.0;
            seen.turns.fetch_add(1, Ordering::SeqCst);
            let Some(namespace) = &seen.namespace else {
                return;
            };
            let mut namespace = namespace.lock_recover();
            if namespace
                .lookup(crate::namespace::ROOT_INO, "object-0")
                .is_some()
            {
                seen.served.fetch_add(1, Ordering::SeqCst);
                let mut taken = 0_u64;
                event.record(&mut Written(&mut taken));
                seen.between.fetch_max(
                    usize::try_from(taken).unwrap_or(usize::MAX),
                    Ordering::SeqCst,
                );
            }
        }
    }

    /// A tree whose records the workspace holds but that do not read here holds none of the
    /// workspace's entries: written again from it, it would found an empty tree over them. It is
    /// written again only once every record the workspace holds some of read here.
    #[test]
    fn a_refused_tree_is_written_again_only_from_what_the_workspace_holds() {
        let held = |answered: Option<DocumentAnswer>, read: bool| Held {
            answered,
            read,
            ..Held::default()
        };
        let some = Some(DocumentAnswer::Sent { frames: 3 });
        let none = Some(DocumentAnswer::Sent { frames: 0 });
        let tree =
            |entries: Vec<(TreeChunk, Held)>| entries.into_iter().collect::<BTreeMap<_, _>>();
        assert!(
            !reads_what_the_workspace_holds(&tree(vec![])),
            "nothing is known of the workspace's tree yet"
        );
        assert!(
            !reads_what_the_workspace_holds(&tree(vec![(0, held(None, false))])),
            "the workspace has not answered for its tree"
        );
        assert!(
            !reads_what_the_workspace_holds(&tree(vec![(0, held(some, false))])),
            "the workspace holds a tree that does not read here"
        );
        assert!(
            !reads_what_the_workspace_holds(&tree(vec![
                (0, held(some, true)),
                (4, held(some, false))
            ])),
            "a record of the tree the workspace holds does not read here"
        );
        assert!(
            reads_what_the_workspace_holds(&tree(vec![(0, held(none, false))])),
            "the workspace holds no tree"
        );
        assert!(
            reads_what_the_workspace_holds(&tree(vec![
                (0, held(some, true)),
                (4, held(none, false))
            ])),
            "every record the workspace holds read here"
        );
    }

    /// A folder whose files are still going out to the server says that before it says a file
    /// waits for a device that holds it, and one whose changes all went out says the wait: the
    /// person hears what may be lost from this computer first, and both facts once the change
    /// is out.
    #[test]
    fn files_still_going_out_are_said_before_a_device_a_file_waits_for() {
        let out = Status {
            opened: true,
            sent: true,
            durable: true,
            host_lacks: Some(2),
            ..Status::default()
        };
        assert_eq!(out.folder_state_with(false), FolderState::ContentGoingOut);
        assert_eq!(
            out.folder_state_with(true),
            FolderState::ContentGoingOut,
            "files going out come first, and a device a file waits for is said beside them"
        );
        let all_out = Status {
            host_lacks: Some(0),
            ..out
        };
        assert_eq!(
            all_out.folder_state_with(true),
            FolderState::WaitingForHolder
        );
        assert_eq!(all_out.folder_state_with(false), FolderState::InSync);
        assert_eq!(
            all_out.folder_state(),
            FolderState::InSync,
            "a status carries no fact of what the peers keep"
        );
    }

    #[test]
    fn a_refused_record_waits_longer_each_time() {
        let start = Instant::now();
        let mut refusals = Refusals::default();
        assert_eq!(
            refusals.held_until(start),
            None,
            "nothing refused: writes go out"
        );
        assert!(
            refusals.refused(start),
            "the first refusal of a run is said"
        );
        assert_eq!(refusals.held_until(start), Some(start + FIRST_REFUSED_WAIT));
        assert!(
            !refusals.refused(start),
            "the rest of the run is not said again"
        );
        assert_eq!(
            refusals.held_until(start),
            Some(start + FIRST_REFUSED_WAIT * 2)
        );
        for _ in 0..10 {
            refusals.refused(start);
        }
        assert_eq!(refusals.held_until(start), Some(start + MOST_REFUSED_WAIT));
        assert_eq!(
            refusals.held_until(start + MOST_REFUSED_WAIT),
            None,
            "the wait ends"
        );
    }

    #[test]
    fn a_tree_the_host_sent_but_that_does_not_read_here_is_not_founded_again() {
        // The host owes its answer still: nothing is known.
        assert!(!holds_none(None));
        // It sent frames of the tree: the workspace holds one, though it may not read here
        // yet (a write still on its way), and a tree founded now would go out whole beside it.
        assert!(!holds_none(Some(DocumentAnswer::Sent { frames: 3 })));
        // It sent none: the workspace has no tree, and this device's first change founds it.
        assert!(holds_none(Some(DocumentAnswer::Sent { frames: 0 })));
        // It is another person's own: nothing of it is this device's to found.
        assert!(!holds_none(Some(DocumentAnswer::NotYours)));
    }

    /// A namespace that changed before it merged the records (its own start, a file copied in
    /// while the host had not answered) sends those changes with its next writes: each record
    /// then holds every change of it, with nothing a write of this device builds on missing.
    #[test]
    fn what_a_namespace_made_before_the_records_arrived_goes_out() {
        // The workspace's tree as another device wrote it: its own record and one chunk.
        let mut desktop = Namespace::new("desktop").unwrap();
        desktop
            .create_file(crate::namespace::ROOT_INO, "handbook.md.txt", None, 1, 1)
            .unwrap();
        let founded: BTreeMap<TreeChunk, (Vec<u8>, Vec<automerge::ChangeHash>)> = desktop
            .document_heads()
            .into_iter()
            .map(|(chunk, heads)| (chunk, (desktop.save_document(chunk).unwrap(), heads)))
            .collect();

        // This device copied a file in before the records arrived, then merged them.
        let mut laptop = Namespace::new("laptop").unwrap();
        let hash = iroh_blobs::Hash::new(b"net 30");
        laptop
            .create_file(
                crate::namespace::ROOT_INO,
                "contract.txt",
                Some(&hash),
                6,
                1,
            )
            .unwrap();
        laptop
            .take_documents(
                founded
                    .iter()
                    .map(|(chunk, (bytes, _))| (*chunk, bytes.clone()))
                    .collect(),
            )
            .unwrap();
        let known: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> = founded
            .iter()
            .map(|(chunk, (_, heads))| (*chunk, heads.clone()))
            .collect();

        // What the host keeps: each record as founded, then this device's writes of it.
        let mut host = Namespace::from_records(
            "host",
            founded
                .into_iter()
                .map(|(chunk, (bytes, _))| (chunk, bytes)),
        )
        .unwrap();
        let writes = laptop.document_writes(&known);
        assert!(!writes.is_empty());
        host.take_documents(writes.into_iter().map(|w| (w.chunk, w.changes)).collect())
            .unwrap();
        for name in ["contract.txt", "handbook.md.txt"] {
            assert!(
                host.lookup(crate::namespace::ROOT_INO, name).is_some(),
                "{name} reached the host"
            );
        }
        assert_eq!(host.document_heads(), laptop.document_heads());
    }

    #[test]
    fn each_record_is_kept_in_a_file_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut namespace = Namespace::new("laptop").unwrap();
        namespace
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        for chunk in namespace.records() {
            std::fs::write(
                dir.path().join(format!("{chunk}.automerge")),
                namespace.save_document(chunk).unwrap(),
            )
            .unwrap();
        }
        std::fs::write(dir.path().join("stray"), b"x").unwrap();
        let (kept, documents) = KeptDocuments::open(dir.path()).unwrap();
        let (mut read, _) =
            open_namespace(&MountAuthor::device("laptop"), &kept, documents).unwrap();
        assert!(read.lookup(crate::namespace::ROOT_INO, "a.txt").is_some());
        assert_eq!(read.document_heads(), namespace.document_heads());
    }

    /// What the server of the test below holds: each chunk's document.
    type Server = BTreeMap<TreeChunk, automerge::AutoCommit>;

    /// One pass of the sync as [`Sync::push`] orders it: every write that may go out does, the
    /// server takes each in turn, and its word that it holds a chunk comes a pass later. After
    /// each write the server takes (where a kill could end this device's process), the server's
    /// tree lists only chunks it holds. Answers whether anything went out.
    #[allow(
        clippy::disallowed_methods,
        reason = "the server here takes each write's changes as they come, as a server's store does"
    )]
    fn pass(
        laptop: &mut Namespace,
        documents: &mut BTreeMap<TreeChunk, Held>,
        server: &mut Server,
        confirmed_next: &mut Vec<TreeChunk>,
    ) -> bool {
        for chunk in confirmed_next.drain(..) {
            documents.entry(chunk).or_default().durable = true;
        }
        let heads = laptop.document_heads();
        let unheld = unheld_chunks(documents, heads.keys().copied());
        let mut going = Vec::new();
        for (chunk, now) in &heads {
            let held = documents.entry(*chunk).or_default();
            if held.sent == *now || !may_go_out(*chunk, &unheld) {
                continue;
            }
            let write = laptop
                .document_write(*chunk, &held.sent, usize::MAX)
                .unwrap();
            held.sent = write.heads;
            going.push((*chunk, write.changes));
            if unheld.contains(chunk) {
                confirmed_next.push(*chunk);
            }
        }
        let went = !going.is_empty() || !confirmed_next.is_empty();
        for (chunk, changes) in going {
            server
                .entry(chunk)
                .or_default()
                .load_incremental(&changes)
                .unwrap();
            let listed = server
                .get(&0)
                .map(fs_protocol::tree::listed_chunks)
                .unwrap_or_default();
            for listed in listed {
                assert!(
                    server
                        .get_mut(&listed)
                        .is_some_and(|doc| !doc.get_heads().is_empty()),
                    "the server's tree lists chunk {listed}, which it does not hold"
                );
            }
        }
        went
    }

    /// A workspace with nothing yet, which answers each record the sync opens as one it holds
    /// none of.
    struct Empty(tokio::sync::mpsc::UnboundedSender<Wake>);

    impl Records for Empty {
        fn read(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            Ok(Reading::Absent)
        }
    }

    impl TreePeer for Empty {
        fn open(&self, chunk: TreeChunk) {
            let answer = DocumentAnswer::Sent { frames: 0 };
            let _ = self.0.send(Wake::Opened { chunk, answer });
        }
        fn answer(&self, _: TreeChunk) -> Option<DocumentAnswer> {
            Some(DocumentAnswer::Sent { frames: 0 })
        }
        fn holds(&self, _: TreeChunk) -> bool {
            false
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {}
    }

    /// A writer whose writes are taken where they are made and that says nothing of them: what a
    /// test drives by its own events alone.
    struct Quiet;

    impl TreeWriter for Quiet {
        fn write<'a>(&'a mut self, _: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            Box::pin(std::future::ready(Ok(())))
        }
    }

    /// A writer whose first write never ends, as one over a link that stopped answering, and
    /// whose later writes are taken.
    struct Unanswered(Arc<std::sync::atomic::AtomicUsize>);

    impl TreeWriter for Unanswered {
        fn write<'a>(&'a mut self, _: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
                Box::pin(std::future::pending())
            } else {
                Box::pin(std::future::ready(Ok(())))
            }
        }
    }

    /// A writer whose workspace refuses the record's history, as a store refuses a founding that
    /// is not the one the record's kind and id derive.
    struct Refusing(tokio::sync::mpsc::UnboundedSender<Wake>);

    impl TreeWriter for Refusing {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            let reason = Refusal::Other(
                "the change was refused: a founding of `files.tree` that is not the one its kind \
                 derives"
                    .to_owned(),
            );
            let _ = self.0.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A workspace with nothing yet, whose store refuses a founding it does not derive: what it
    /// says the record's history is, for the folder to answer at once.
    struct RefusesHistory(tokio::sync::mpsc::UnboundedSender<Wake>, String);

    impl Records for RefusesHistory {
        fn read(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            Ok(Reading::Absent)
        }
    }

    impl TreePeer for RefusesHistory {
        fn open(&self, chunk: TreeChunk) {
            let answer = DocumentAnswer::Sent { frames: 0 };
            let _ = self.0.send(Wake::Opened { chunk, answer });
        }
        fn answer(&self, _: TreeChunk) -> Option<DocumentAnswer> {
            Some(DocumentAnswer::Sent { frames: 0 })
        }
        fn holds(&self, _: TreeChunk) -> bool {
            false
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {}
        fn refused_for_good(&self, _: TreeChunk) -> Option<RefusedWrite> {
            Some(RefusedWrite {
                why: self.1.clone(),
                founding: None,
            })
        }
    }

    /// A writer whose workspace refuses its first write for a kind it has not been told of, and
    /// takes the write once it is: what a folder waits on rather than holds.
    struct Retrying(
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::sync::mpsc::UnboundedSender<Wake>,
    );

    impl TreeWriter for Retrying {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            if self.0.fetch_add(1, Ordering::SeqCst) > 0 {
                return Box::pin(std::future::ready(Ok(())));
            }
            let reason = Refusal::Other(
                "the change was refused: a founding of `files.tree`, whose kind `files.tree` no \
                 type here declares"
                    .to_owned(),
            );
            let _ = self.1.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A workspace with nothing yet that keeps the store's note of a refused history, as a
    /// device's copy does: the words are handed out once, and a tree written again forgets
    /// them. `forgotten` counts the writes of the tree again it was told of.
    struct Noted {
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
        forgotten: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Records for Noted {
        fn read(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            Ok(Reading::Absent)
        }
    }

    impl TreePeer for Noted {
        fn open(&self, chunk: TreeChunk) {
            let answer = DocumentAnswer::Sent { frames: 0 };
            let _ = self.tell.send(Wake::Opened { chunk, answer });
        }
        fn answer(&self, _: TreeChunk) -> Option<DocumentAnswer> {
            Some(DocumentAnswer::Sent { frames: 0 })
        }
        fn holds(&self, _: TreeChunk) -> bool {
            false
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {}
        fn acting_as(&self) -> Option<[u8; 32]> {
            Some([2; 32])
        }
        fn refused_for_good(&self, _: TreeChunk) -> Option<RefusedWrite> {
            self.note
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        }
        fn forgotten_refused_for_good(&self, _: TreeChunk) {
            self.forgotten.fetch_add(1, Ordering::SeqCst);
            self.note
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
    }

    /// A writer whose first write the store refuses for the record's history (noting it as the
    /// copy does), whose next waits for the workspace, and whose later writes are taken.
    struct RefusedThenWaited {
        writes: Arc<std::sync::atomic::AtomicUsize>,
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
    }

    impl TreeWriter for RefusedThenWaited {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            let count = self.writes.fetch_add(1, Ordering::SeqCst);
            let reason = match count {
                0 => {
                    let why = "the change was refused: a founding of `files.tree` that is not \
                               the one its kind derives"
                        .to_owned();
                    *self
                        .note
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                        why: why.clone(),
                        founding: None,
                    });
                    Refusal::Other(why)
                }
                1 => Refusal::Unanswered,
                _ => return Box::pin(std::future::ready(Ok(()))),
            };
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A writer whose first write waits, whose second the store refuses for the record's
    /// history, whose third lands and then hears the store's late word of the first write — a
    /// word about the history the tree has already left.
    struct ResentThenOldWord {
        writes: Arc<std::sync::atomic::AtomicUsize>,
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
    }

    impl TreeWriter for ResentThenOldWord {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            let why = || {
                "the change was refused: a founding of `files.tree` that is not the one its \
                 kind derives"
                    .to_owned()
            };
            let reason = match self.writes.fetch_add(1, Ordering::SeqCst) {
                0 => Refusal::Unanswered,
                1 => {
                    *self
                        .note
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                        why: why(),
                        founding: None,
                    });
                    Refusal::Other(why())
                }
                2 => {
                    // The tree went again, and the store's word of the first write arrives now.
                    *self
                        .note
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                        why: why(),
                        founding: Some([9; 32]),
                    });
                    let _ = self.tell.send(Wake::Refused {
                        chunk,
                        reason: Refusal::Other(why()),
                    });
                    return Box::pin(std::future::ready(Ok(())));
                }
                _ => return Box::pin(std::future::ready(Ok(()))),
            };
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A writer the store keeps refusing for the record's history, noting it each time.
    struct AlwaysRefused {
        writes: Arc<std::sync::atomic::AtomicUsize>,
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
    }

    impl TreeWriter for AlwaysRefused {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            let why = "the change was refused: a founding of `files.tree` that is not the one \
                       its kind derives"
                .to_owned();
            *self
                .note
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                why: why.clone(),
                founding: None,
            });
            let reason = Refusal::Other(why);
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A workspace whose store's word of a refused history arrives late: the write it refused
    /// timed out before the tree was written again, and the word lands as that write of the
    /// tree again is made.
    struct LateWord {
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
        forgotten: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Records for LateWord {
        fn read(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            Ok(Reading::Absent)
        }
    }

    impl TreePeer for LateWord {
        fn open(&self, chunk: TreeChunk) {
            let answer = DocumentAnswer::Sent { frames: 0 };
            let _ = self.tell.send(Wake::Opened { chunk, answer });
        }
        fn answer(&self, _: TreeChunk) -> Option<DocumentAnswer> {
            Some(DocumentAnswer::Sent { frames: 0 })
        }
        fn holds(&self, _: TreeChunk) -> bool {
            false
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {}
        fn acting_as(&self) -> Option<[u8; 32]> {
            Some([2; 32])
        }
        fn refused_for_good(&self, _: TreeChunk) -> Option<RefusedWrite> {
            self.note
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        }
        fn forgotten_refused_for_good(&self, chunk: TreeChunk) {
            // The store's word of the write that timed out, said as the tree is written again.
            if self.forgotten.fetch_add(1, Ordering::SeqCst) > 0 {
                return;
            }
            let why = "the change was refused: a founding of `files.tree` that is not the one \
                       its kind derives"
                .to_owned();
            *self
                .note
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                why: why.clone(),
                founding: Some([9; 32]),
            });
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: Refusal::Other(why),
            });
        }
    }

    /// A writer whose first write waits for the workspace, whose second the store refuses for
    /// the record's history, whose third waits again, and whose later writes are taken.
    struct WaitedRefusedWaited {
        writes: Arc<std::sync::atomic::AtomicUsize>,
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
        note: Arc<std::sync::Mutex<Option<RefusedWrite>>>,
    }

    impl TreeWriter for WaitedRefusedWaited {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            let count = self.writes.fetch_add(1, Ordering::SeqCst);
            let reason = match count {
                0 | 2 => Refusal::Unanswered,
                1 => {
                    let why = "the change was refused: a founding of `files.tree` that is not \
                               the one its kind derives"
                        .to_owned();
                    *self
                        .note
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(RefusedWrite {
                        why: why.clone(),
                        founding: None,
                    });
                    Refusal::Other(why)
                }
                _ => return Box::pin(std::future::ready(Ok(()))),
            };
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: reason.clone(),
            });
            Box::pin(std::future::ready(Err(reason)))
        }
    }

    /// A writer whose first write waits for the workspace and whose later writes are taken: a
    /// folder meeting a wait, as one reopened beside a note an earlier folder left.
    struct WaitedThenLanded {
        writes: Arc<std::sync::atomic::AtomicUsize>,
        tell: tokio::sync::mpsc::UnboundedSender<Wake>,
    }

    impl TreeWriter for WaitedThenLanded {
        fn write<'a>(&'a mut self, chunk: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            if self.writes.fetch_add(1, Ordering::SeqCst) > 0 {
                return Box::pin(std::future::ready(Ok(())));
            }
            let _ = self.tell.send(Wake::Refused {
                chunk,
                reason: Refusal::Unanswered,
            });
            Box::pin(std::future::ready(Err(Refusal::Unanswered)))
        }
    }

    /// A workspace that takes every write and, as the first arrives, takes what a power cut then
    /// would leave of this device's content area.
    struct CutAtFirstWrite {
        area: std::path::PathBuf,
        image: std::path::PathBuf,
        tell: tokio::sync::mpsc::UnboundedSender<()>,
    }

    impl TreeWriter for CutAtFirstWrite {
        fn write<'a>(&'a mut self, _: TreeChunk, _: &'a [u8]) -> WriteFuture<'a> {
            if !self.image.exists() {
                crate::store::area::tests::left_by_a_power_cut(&self.area, &self.image);
                let _ = self.tell.send(());
            }
            Box::pin(std::future::ready(Ok(())))
        }
    }

    /// A record goes out only once the bytes it names are on the disk, with no mount syncing
    /// them: a power cut as the workspace takes the record leaves this device holding the
    /// file's bytes, never a workspace naming what the device lost.
    #[tokio::test]
    async fn a_record_goes_out_only_once_the_bytes_it_names_are_on_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let workspace = Arc::new(Empty(tell));
        let content = Arc::new(
            crate::ContentStore::open(dir.path().join("blobs"))
                .await
                .unwrap(),
        );
        content.set_sync_writes(false);
        let (noted, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let writer = CutAtFirstWrite {
            area: dir.path().join("blobs").join("files"),
            image: dir.path().join("cut"),
            tell: noted,
        };
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(writer),
            peer: workspace,
            content: Some(Arc::clone(&content)),
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        let bytes = crate::test_bytes::pseudo(4096, 7);
        let hash = content
            .write_new_content_inline(&crate::store::VersionBytes::Borrowed(&bytes))
            .unwrap()
            .unwrap();
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", Some(&hash), 4096, 1)
            .unwrap();
        tokio::time::timeout(tilo_test_env::hang_bound(), sent.recv())
            .await
            .expect("the record never went out");
        let area = crate::store::area::FileArea::open(&dir.path().join("cut"), u64::MAX);
        let left = area
            .ok()
            .and_then(|area| area.read_at(hash.as_bytes(), 0, 4096).ok());
        assert!(
            left.as_deref() == Some(bytes.as_slice()),
            "a power cut as a record went out left the workspace naming bytes this device lost"
        );
    }

    /// A workspace two devices share: it keeps each record of the tree as the writes made it,
    /// tells every device of each write as a copy does (the writer's own included), and answers
    /// a read past heads it holds with the changes after them. It counts each device's reads,
    /// and those that handed it something to merge, by record.
    #[derive(Default)]
    struct Shared {
        records: Mutex<BTreeMap<TreeChunk, automerge::Automerge>>,
        devices: Mutex<Vec<tokio::sync::mpsc::UnboundedSender<Wake>>>,
        merged: Mutex<BTreeMap<(usize, TreeChunk), usize>>,
        reads: Mutex<BTreeMap<usize, usize>>,
        delay_chunks: AtomicBool,
        /// How many times the sync asked for content no device reached.
        reask: std::sync::atomic::AtomicUsize,
    }

    impl Shared {
        fn answer(&self, chunk: TreeChunk) -> DocumentAnswer {
            let frames = u32::from(
                self.records
                    .lock_recover()
                    .get(&chunk)
                    .is_some_and(|record| !record.get_heads().is_empty()),
            );
            DocumentAnswer::Sent { frames }
        }

        fn merged_by(&self, device: usize) -> BTreeMap<TreeChunk, usize> {
            self.merged
                .lock_recover()
                .iter()
                .filter(|((by, _), _)| *by == device)
                .map(|((_, chunk), count)| (*chunk, *count))
                .collect()
        }

        fn reads_by(&self, device: usize) -> usize {
            self.reads.lock_recover().get(&device).copied().unwrap_or(0)
        }
    }

    /// One device's side of a [`Shared`] workspace, by its index there.
    struct Member(Arc<Shared>, usize);

    impl Records for Member {
        fn read(
            &self,
            _: &str,
            _: &str,
            document: &str,
            since: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            let chunk = fs_protocol::tree::chunk_of_record(document).expect("a record of the tree");
            let mut reads = self.0.reads.lock_recover();
            let read = reads.entry(self.1).or_default();
            *read = read.saturating_add(1);
            drop(reads);
            if chunk != 0 && self.0.delay_chunks.load(Ordering::Relaxed) {
                return Ok(Reading::Pending);
            }
            let Some(record) = self.0.records.lock_recover().get(&chunk).cloned() else {
                return Ok(Reading::Absent);
            };
            let mut heads: Vec<[u8; 32]> = record.get_heads().iter().map(|head| head.0).collect();
            heads.sort_unstable();
            let since: Vec<automerge::ChangeHash> = since
                .unwrap_or_default()
                .iter()
                .map(|head| automerge::ChangeHash(*head))
                .collect();
            let mut asked: Vec<[u8; 32]> = since.iter().map(|head| head.0).collect();
            asked.sort_unstable();
            if !since.is_empty() && asked == heads {
                return Ok(Reading::Unchanged);
            }
            let mut merged = self.0.merged.lock_recover();
            let times = merged.entry((self.1, chunk)).or_default();
            *times = times.saturating_add(1);
            drop(merged);
            if !since.is_empty() && since.iter().all(|head| record.has_change(head)) {
                return Ok(Reading::Changes {
                    heads,
                    bytes: record.save_after(&since),
                });
            }
            Ok(Reading::Whole {
                heads,
                bytes: record.save(),
            })
        }
    }

    impl TreePeer for Member {
        fn open(&self, chunk: TreeChunk) {
            let answer = self.0.answer(chunk);
            if let Some(device) = self.0.devices.lock_recover().get(self.1) {
                let _ = device.send(Wake::Opened { chunk, answer });
            }
        }
        fn answer(&self, chunk: TreeChunk) -> Option<DocumentAnswer> {
            Some(self.0.answer(chunk))
        }
        fn holds(&self, chunk: TreeChunk) -> bool {
            self.0.records.lock_recover().contains_key(&chunk)
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {
            self.0.reask.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl TreeWriter for Member {
        fn write<'a>(&'a mut self, chunk: TreeChunk, changes: &'a [u8]) -> WriteFuture<'a> {
            self.0
                .records
                .lock_recover()
                .entry(chunk)
                .or_default()
                .load_incremental(changes)
                .unwrap();
            for device in self.0.devices.lock_recover().iter() {
                let _ = device.send(Wake::Wrote(chunk));
            }
            Box::pin(std::future::ready(Ok(())))
        }
    }

    /// A device of `shared`, its tree kept under `dir`.
    async fn member(shared: &Arc<Shared>, dir: &std::path::Path, device: u8) -> TreeSync {
        member_holding(shared, dir, device, None).await
    }

    /// A device of `shared` holding `content`'s store, its tree kept under `dir`: what keeps the
    /// bytes this computer holds of the tree's files counted as the store's content comes and goes.
    async fn member_holding(
        shared: &Arc<Shared>,
        dir: &std::path::Path,
        device: u8,
        content: Option<Arc<crate::ContentStore>>,
    ) -> TreeSync {
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let index = {
            let mut devices = shared.devices.lock_recover();
            devices.push(tell);
            devices.len().saturating_sub(1)
        };
        let member = Arc::new(Member(Arc::clone(shared), index));
        TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [device; 32],
            person: Some([2; 32]),
            kept_at: dir.join(format!("tree-{device}")),
            documents: Arc::clone(&member) as Arc<dyn Records>,
            writer: Box::new(Member(Arc::clone(shared), index)),
            peer: member,
            content,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap()
    }

    /// A device that keeps content moving says so many times; the sync asks for what no device
    /// reached once for the pass that follows, never once for each word a burst of them said:
    /// a copy landing a piece at a time says so a thousand times.
    #[tokio::test(start_paused = true)]
    async fn a_burst_of_holders_words_asks_for_content_once() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::default();
        let _laptop = member(&shared, dir.path(), 1).await;
        let tell = {
            let devices = shared.devices.lock_recover();
            devices[0].clone()
        };
        let before = shared.reask.load(Ordering::SeqCst);
        for _ in 0..64 {
            tell.send(Wake::Holders).unwrap();
        }
        yielding("the sync asks for what no device reached", || {
            shared.reask.load(Ordering::SeqCst) > before
        })
        .await;
        let asked = shared.reask.load(Ordering::SeqCst).saturating_sub(before);
        assert_eq!(
            asked, 1,
            "64 words from the devices that keep content asked {asked} times"
        );
    }

    /// The last file copied on this device reaches another device even when
    /// the mount is reading the namespace as the batch comes due. No later
    /// edit, refresh or `wait_sent` call should be needed to wake the sender.
    #[tokio::test]
    async fn a_busy_mount_does_not_strand_the_last_file_of_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::default();
        let laptop = member(&shared, dir.path(), 1).await;
        laptop.wait_sent(Duration::from_secs(30)).await.unwrap();
        let desktop = member(&shared, dir.path(), 2).await;
        desktop.wait_sent(Duration::from_secs(30)).await.unwrap();

        laptop
            .namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "Plans.md", None, 1, 1)
            .unwrap();
        yielding("the copy is waiting for its batch", || {
            !laptop.status().sent
        })
        .await;

        let namespace = Arc::clone(&laptop.namespace);
        let (locked, reading) = tokio::sync::oneshot::channel();
        let (release, done) = std::sync::mpsc::channel();
        let mount = tokio::task::spawn_blocking(move || {
            let _reader = namespace.lock_recover();
            locked.send(()).unwrap();
            done.recv_timeout(Duration::from_secs(30)).unwrap();
        });
        reading.await.unwrap();
        let before = laptop.begun.load(Ordering::Acquire);
        laptop.whole.store(true, Ordering::Relaxed);
        laptop.wake.notify_one();
        yielding("the sender tried while the mount was reading", || {
            laptop.begun.load(Ordering::Acquire) > before
        })
        .await;
        release.send(()).unwrap();
        mount.await.unwrap();

        until("the other device never saw the copied file", || {
            desktop
                .namespace
                .lock_recover()
                .entry_at("Plans.md")
                .is_some()
        })
        .await;
    }

    /// A folder with nothing to do runs no pass as time passes: every wake it has is an event.
    /// The clock here is the runtime's paused one, moved by the test, so nothing waits on a wall
    /// clock; the folder is still parked and woken by a word from its devices.
    #[tokio::test(start_paused = true)]
    async fn a_folder_with_nothing_to_do_runs_no_pass_as_time_passes() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::default();
        let sync = member_holding(&shared, dir.path(), 1, None).await;
        let tell = {
            let devices = shared.devices.lock_recover();
            devices[0].clone()
        };
        // Paused, so the folder has nothing to trade: its start's keep is the last work it
        // has, and it waits with nothing to do, which is what the clock is asked not to wake.
        let worked = sync.passes.load(Ordering::Acquire);
        sync.set_paused(true);
        yielding("the start's keep ends", || !sync.kept().keep_due()).await;
        yielding("a pass follows the keep", || {
            sync.passes.load(Ordering::Acquire) > worked
        })
        .await;
        let mut passes = sync.passes.load(Ordering::Acquire);
        loop {
            let mut still = true;
            for _ in 0..64 {
                tokio::task::yield_now().await;
                let now = sync.passes.load(Ordering::Acquire);
                if now != passes {
                    passes = now;
                    still = false;
                    break;
                }
            }
            if still {
                break;
            }
        }
        // Ten looks' worth of time, with a task yielding so the clock moves only here.
        let running = tokio::spawn(async {
            for _ in 0..1_000_000 {
                tokio::task::yield_now().await;
            }
        });
        tokio::time::advance(Duration::from_secs(20)).await;
        running.abort();
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            sync.passes.load(Ordering::Acquire),
            passes,
            "a pass ran on a clock"
        );
        tell.send(Wake::Holders).unwrap();
        yielding("the folder wakes on a word from its devices", || {
            sync.passes.load(Ordering::Acquire) > passes
        })
        .await;
    }

    /// Wait until `condition` holds, failing with `what` did not happen if it never does.
    async fn until(what: &str, condition: impl Fn() -> bool) {
        let began = Instant::now();
        while !condition() {
            assert!(began.elapsed() < Duration::from_secs(30), "{what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn pristine_founding_waits_even_before_the_device_knows_its_person() {
        let mut tree = Namespace::new(MountAuthor::in_workspace(
            "studio".to_owned(),
            hex::encode([1; 32]),
            None,
        ))
        .unwrap();
        assert!(tree.publishable_heads().is_empty());
        tree.act_as(tilo_actions::MemberId::person(
            tilo_actions::PersonId::from_root([2; 32]),
        ));
        assert!(tree.publishable_heads().is_empty());
        tree.make_folder("", "drafts", 1).unwrap();
        tree.trash_entries("", &["drafts".to_owned()]).unwrap();
        tree.purge_entries(&[], true).unwrap();
        assert_eq!(tree.list_folder("", 0, 100).unwrap().total, 0);
        assert_eq!(tree.list_trash(0, 100).total, 0);
        assert!(tree.publishable_heads().contains_key(&0));
    }

    #[tokio::test]
    async fn concurrent_first_edits_reach_a_fresh_reader() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        let left = member(&shared, dir.path(), 1).await;
        let right = member(&shared, dir.path(), 3).await;
        let within = Duration::from_secs(10);
        left.wait_sent(within).await.unwrap();
        right.wait_sent(within).await.unwrap();
        // Neither sync can run between the two edits on this single-threaded runtime.
        left.namespace
            .lock_recover()
            .make_folder("", "notes", 1)
            .unwrap();
        right
            .namespace
            .lock_recover()
            .make_folder("", "plans", 1)
            .unwrap();
        let (a, b) = tokio::join!(left.wait_sent(within), right.wait_sent(within));
        a.unwrap();
        b.unwrap();
        let reader = member(&shared, dir.path(), 4).await;
        let listing = reader
            .read(|tree| tree.list_folder("", 0, 100))
            .await
            .unwrap();
        assert_eq!(listing.total, 2);
        for name in ["notes", "plans"] {
            assert!(listing.entries.iter().any(|entry| entry.name == name));
        }
    }

    #[tokio::test]
    async fn pristine_listing_does_not_found_a_tree() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        let within = Duration::from_secs(10);
        for _ in 0..2 {
            let sync = member(&shared, dir.path(), 1).await;
            let listing = sync
                .read(|tree| tree.list_folder("", 0, 100))
                .await
                .unwrap();
            assert_eq!(listing.total, 0);
            sync.wait_sent(within).await.unwrap();
            sync.stop(within).await;
            assert!(shared.records.lock_recover().is_empty());
        }

        // Another device founds the tree while the original reader is open.
        let reader = member(&shared, dir.path(), 1).await;
        reader.wait_sent(within).await.unwrap();
        let writer = member(&shared, dir.path(), 3).await;
        writer
            .change(None, |tree| tree.make_folder("", "plans", 1))
            .await
            .unwrap();
        until("the reader never received the new folder", || {
            reader.namespace.lock_recover().entry_at("plans").is_some()
        })
        .await;
        reader
            .change(None, |tree| tree.make_folder("plans", "drafts", 2))
            .await
            .unwrap();
        let reopened = member(&shared, dir.path(), 4).await;
        let listing = reopened
            .read(|tree| tree.list_folder("plans", 0, 100))
            .await
            .unwrap();
        assert_eq!(listing.total, 1);
        assert_eq!(listing.entries[0].name, "drafts");
    }

    #[tokio::test]
    async fn a_first_local_edit_kept_before_restart_founds_the_tree() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        let within = Duration::from_secs(10);
        let writer = member(&shared, dir.path(), 1).await;
        writer.wait_sent(within).await.unwrap();
        writer.set_paused(true);
        writer
            .namespace
            .lock_recover()
            .make_folder("", "drafts", 1)
            .unwrap();
        writer
            .namespace
            .lock_recover()
            .trash_entries("", &["drafts".to_owned()])
            .unwrap();
        writer.journal()(&writer.namespace, None).unwrap();
        writer.stop(within).await;
        assert!(shared.records.lock_recover().is_empty());

        let restarted = member(&shared, dir.path(), 1).await;
        restarted.wait_sent(within).await.unwrap();
        let reader = member(&shared, dir.path(), 3).await;
        let listing = reader
            .read(|tree| tree.list_folder("", 0, 100))
            .await
            .unwrap();
        assert_eq!(listing.total, 0);
        let trash = reader
            .read(|tree| Ok(tree.list_trash(0, 100)))
            .await
            .unwrap();
        assert_eq!(trash.total, 1);
        assert_eq!(trash.entries.first().unwrap().name, "drafts");
    }

    /// The root arrives before the records holding the folders it names. The first listing
    /// waits for those records and still distinguishes a folder that really is missing.
    #[tokio::test]
    async fn the_first_listing_waits_for_the_chunks_the_root_names() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        let writer = member(&shared, dir.path(), 1).await;
        let empty = writer
            .read(|tree| tree.list_folder("", 0, 100))
            .await
            .unwrap();
        assert_eq!(empty.total, 0);
        writer
            .change(None, |tree| {
                tree.make_folder("", "checkout", 1)?;
                tree.make_folder("checkout", "batch", 1)
            })
            .await
            .unwrap();
        shared.delay_chunks.store(true, Ordering::Relaxed);
        let reader = member(&shared, dir.path(), 3).await;
        let first = reader.read(|tree| tree.list_folder("checkout", 0, 100));
        tokio::pin!(first);
        tokio::select! {
            biased;
            listing = &mut first => panic!("answered before the folder arrived: {listing:?}"),
            () = until("the root never came", || {
                !reader.namespace.lock_recover().listed_chunks().is_empty()
            }) => {}
        }
        shared.delay_chunks.store(false, Ordering::Relaxed);
        shared.devices.lock_recover()[1].send(Wake::Moved).unwrap();
        let listing = first.await.unwrap();
        assert_eq!(listing.total, 1);
        assert_eq!(listing.entries[0].name, "batch");
        let missing = reader
            .read(|tree| tree.list_folder("missing", 0, 100))
            .await
            .unwrap_err();
        assert!(missing.contains("no folder \"missing\""), "{missing}");
    }

    /// [`until`] for a test with paused time: it gives the runtime's tasks their turns rather than
    /// waiting on a clock that does not move. Blocking work (`spawn_blocking`) runs on OS threads,
    /// so after each burst of yields it pauses briefly in real time without advancing paused tokio
    /// time.
    async fn yielding(what: &str, condition: impl Fn() -> bool) {
        let began = std::time::Instant::now();
        let mut step = 0_u32;
        while began.elapsed() < tilo_test_env::hang_bound() {
            if condition() {
                return;
            }
            tokio::task::yield_now().await;
            step = step.wrapping_add(1);
            if step.is_multiple_of(256) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        panic!("{what}");
    }

    /// A folder shows before its first count ends: opening returns with the count still to run,
    /// the folder says it is counting, and the count ends on the pass's own event rather than a
    /// clock. A person never waits for the bytes to see their folder.
    #[tokio::test]
    async fn the_folder_is_published_before_its_first_count_ends() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::ContentStore::open(dir.path().join("content"))
                .await
                .expect("a content store"),
        );
        let shared = Arc::new(Shared::default());
        let laptop = member_holding(&shared, dir.path(), 1, Some(store)).await;
        assert!(
            laptop.namespace.lock_recover().counting(),
            "opening returned before the first count ran"
        );
        let mut status = laptop.status_changes();
        loop {
            let shown = status.borrow().clone();
            if shown.opened && !shown.counting {
                break;
            }
            tokio::time::timeout(Duration::from_secs(30), status.changed())
                .await
                .expect("the count ends and the folder says where it stands")
                .expect("the folder keeps standing");
        }
    }

    /// During a folder copy, handle content notifications once per batch.
    /// With no batch gathering, a notification wakes the sync immediately.
    #[tokio::test]
    async fn content_notes_while_a_batch_gathers_are_taken_once_a_pass() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::ContentStore::open(dir.path().join("content"))
                .await
                .expect("a content store"),
        );
        let shared = Arc::new(Shared::default());
        let laptop = member_holding(&shared, dir.path(), 1, Some(Arc::clone(&store))).await;
        let (first, second) = (vec![0x11_u8; 4096], vec![0x22_u8; 8192]);
        let (first_hash, second_hash) = (
            iroh_blobs::Hash::new(&first),
            iroh_blobs::Hash::new(&second),
        );

        // A file naming content the store does not hold yet, as a change made whole at once.
        let made = laptop.namespace.lock_recover().create_file(
            crate::namespace::ROOT_INO,
            "first.bin",
            Some(&first_hash),
            u64::try_from(first.len()).unwrap(),
            1,
        );
        assert!(made.is_some(), "the first file was made");
        laptop
            .wait_sent(Duration::from_secs(30))
            .await
            .expect("the first file goes out");
        assert_eq!(
            laptop.status().local_bytes,
            0,
            "content the store does not hold is not counted here"
        );

        // Nothing gathers now: the store's note wakes the sync at once, and the file counts.
        store.ingest(first).await.unwrap();
        yielding(
            "the content arriving counts against the file naming it",
            || laptop.status().local_bytes == 4096,
        )
        .await;

        // Freeze only the batch window. Both wait_sent calls need real time because
        // the clock can skip to their timeout while filesystem work is still running.
        tokio::time::pause();
        let made = laptop.namespace.lock_recover().create_file(
            crate::namespace::ROOT_INO,
            "second.bin",
            Some(&second_hash),
            u64::try_from(second.len()).unwrap(),
            1,
        );
        assert!(made.is_some(), "the second file was made");
        yielding("the change waits for its batch", || !laptop.status().sent).await;
        let before = laptop.passes.load(Ordering::Acquire);

        // A copy's content: one note for each key the store starts holding, all while the batch
        // gathers. None of them wakes the loop. The task yielding throughout keeps the paused
        // clock from advancing to the batch's own due time while the notes arrive, so what runs
        // the loop is a wake, never a timer.
        let yielding_task = tokio::spawn(async {
            for _ in 0..1_000_000 {
                tokio::task::yield_now().await;
            }
        });
        for n in 0..200_u8 {
            store.ingest(vec![n; 4096]).await.unwrap();
        }
        yielding_task.abort();
        for _ in 0..16 {
            tokio::task::yield_now().await;
        }
        let woken = laptop.passes.load(Ordering::Acquire).saturating_sub(before);
        assert!(
            woken <= 3,
            "200 content notes woke the sync's loop {woken} times while a batch gathered"
        );

        // The batch still goes out, and the notes gathered while it waited are taken with it.
        tokio::time::resume();
        store.ingest(second).await.unwrap();
        laptop
            .wait_sent(Duration::from_secs(30))
            .await
            .expect("the second file goes out");
        yielding("the content gathered with the batch counts", || {
            laptop.status().local_bytes == 12_288
        })
        .await;
        assert_eq!(laptop.status().files, 2);
    }

    /// Content the store starts holding while a batch of this folder's own changes gathers is
    /// counted: the bytes this computer holds of the folder move to include it, which the
    /// person's progress reads from the folder's status. A note that arrives then is the one
    /// the sync must not drop, since the batch's own sends say nothing of content.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn content_arriving_while_a_batch_gathers_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::ContentStore::open(dir.path().join("content"))
                .await
                .expect("a content store"),
        );
        let shared = Arc::new(Shared::default());
        let laptop = member_holding(&shared, dir.path(), 1, Some(Arc::clone(&store))).await;
        yielding("the workspace's tree is read here", || {
            laptop.status().opened
        })
        .await;

        // A file naming content the store does not hold yet: its batch gathers, so nothing goes
        // out until the batch is due, and the store's note is not one the wait wakes for.
        let bytes = vec![0x33_u8; 4096];
        let hash = iroh_blobs::Hash::new(&bytes);
        let before = laptop.passes.load(Ordering::Acquire);
        let made = laptop.namespace.lock_recover().create_file(
            crate::namespace::ROOT_INO,
            "first.bin",
            Some(&hash),
            u64::try_from(bytes.len()).unwrap(),
            1,
        );
        assert!(made.is_some(), "the first file was made");
        yielding("the change's batch gathers", || {
            laptop.passes.load(Ordering::Acquire) > before && !laptop.status().sent
        })
        .await;

        // The content arrives while the batch gathers.
        store.ingest(bytes.clone()).await.unwrap();

        // A change made whole at once brings the pass the batch goes out with: the content the
        // batch gathered is taken by that pass, and the folder says it holds those bytes.
        laptop
            .change(None, |tree| {
                tree.create_file(crate::namespace::ROOT_INO, "second.md", None, 0, 1)
                    .map(|_| ())
                    .ok_or_else(|| "the second file was not made".to_owned())
            })
            .await
            .expect("the second change goes out");
        yielding(
            "the content that arrived while the batch gathered counts",
            || laptop.status().local_bytes == u64::try_from(bytes.len()).unwrap(),
        )
        .await;
    }

    /// A device's own writes are not read back from the workspace and merged again: it asks past
    /// what it sent, so a record only it wrote reads unchanged. What another device writes to
    /// that record still comes, and both trees name every file.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_device_never_merges_its_own_writes_back() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        let has =
            |sync: &TreeSync, name: &str| sync.namespace.lock_recover().entry_at(name).is_some();
        let laptop = member(&shared, dir.path(), 1).await;
        laptop
            .namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        laptop.wait_sent(Duration::from_secs(30)).await.unwrap();
        let desktop = member(&shared, dir.path(), 3).await;
        until("the desktop never read the tree", || has(&desktop, "a.txt")).await;

        // The laptop writes again, alone: the records it wrote read unchanged.
        let (merged, reads) = (shared.merged_by(0), shared.reads_by(0));
        laptop
            .namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "b.txt", None, 1, 1)
            .unwrap();
        laptop.wait_sent(Duration::from_secs(30)).await.unwrap();
        until("the laptop never read what its write told it of", || {
            shared.reads_by(0) > reads
        })
        .await;
        assert_eq!(
            shared.merged_by(0),
            merged,
            "the laptop merged its own write back from the workspace"
        );

        // The desktop writes to the same records: that comes to the laptop, and the laptop's
        // write to the desktop.
        desktop
            .namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "c.txt", None, 1, 1)
            .unwrap();
        desktop.wait_sent(Duration::from_secs(30)).await.unwrap();
        until("the desktop's write never reached the laptop", || {
            has(&laptop, "c.txt")
        })
        .await;
        assert_ne!(
            shared.merged_by(0),
            merged,
            "the laptop merged the desktop's write"
        );
        until("the laptop's write never reached the desktop", || {
            has(&desktop, "b.txt")
        })
        .await;
    }

    /// A peer that never answers an open: the workspace's tree never reads here.
    struct Silent;

    impl Records for Silent {
        fn read(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            Ok(Reading::Pending)
        }
    }

    impl TreePeer for Silent {
        fn open(&self, _: TreeChunk) {}
        fn answer(&self, _: TreeChunk) -> Option<DocumentAnswer> {
            None
        }
        fn holds(&self, _: TreeChunk) -> bool {
            false
        }
        fn holding(&self, _: TreeChunk) -> bool {
            false
        }
        fn pending(&self) -> usize {
            0
        }
        fn reask_content(&self) {}
    }

    /// A tree that never arrives cannot answer even a listing of its root. A put into it
    /// would land on a tree founded here beside the workspace's own.
    #[tokio::test(start_paused = true)]
    async fn reads_and_puts_wait_for_the_workspace_tree_and_change_nothing_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let (_tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let workspace = Arc::new(Silent);
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Unanswered(Arc::new(std::sync::atomic::AtomicUsize::new(0)))),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        let began = tokio::time::Instant::now();
        let said = sync
            .read(|_| -> Result<(), String> { panic!("read an unopened tree") })
            .await
            .unwrap_err();
        assert!((Duration::from_secs(5)..Duration::from_millis(5010)).contains(&began.elapsed()));
        assert_eq!(
            said,
            "the workspace's tree has not been read here within 5s"
        );
        let hash = hex::encode([3; 32]);
        let files = [FileToPut {
            to: "",
            name: "a.txt",
            hash: &hash,
            size: 1,
            mtime: 1,
        }];
        let Err(said) = sync.change(None, |tree| tree.put_files(&files)).await else {
            panic!("the put was made before the workspace's tree was read");
        };
        assert!(said.contains("has not been read here"), "{said}");
        assert!(
            sync.namespace.lock_recover().entry_at("a.txt").is_none(),
            "nothing was changed before the workspace's tree was read"
        );
    }

    /// A tree kept while the device's folders were part of the tree (`.workspaces/<id>` under its
    /// root) is let go when it opens, and the workspace's tree starts new; a tree rooted at the
    /// workspace's files opens as it was kept.
    #[tokio::test(start_paused = true)]
    async fn a_tree_kept_under_the_device_folders_starts_new() {
        async fn started(kept_at: std::path::PathBuf) -> TreeSync {
            let (_tell, wakes) = tokio::sync::mpsc::unbounded_channel();
            let workspace = Arc::new(Silent);
            TreeSync::start(Config {
                workspace: "studio".to_owned(),
                device: [1; 32],
                person: Some([2; 32]),
                kept_at,
                documents: Arc::clone(&workspace) as Arc<dyn Records>,
                writer: Box::new(Unanswered(Arc::new(std::sync::atomic::AtomicUsize::new(0)))),
                peer: workspace,
                content: None,
                wakes,
                kept: None,
                fill: None,
            })
            .await
            .unwrap()
        }
        let dir = tempfile::tempdir().unwrap();
        for (folders, kept_whole) in [(&[][..], true), (&[".workspaces", "studio"][..], false)] {
            let kept_at = dir.path().join(format!("tree-{}", folders.len()));
            let sync = started(kept_at.clone()).await;
            {
                let mut namespace = sync.namespace.lock_recover();
                let mut parent = crate::namespace::ROOT_INO;
                for folder in folders {
                    parent = namespace.create_dir(parent, folder, 1).unwrap();
                }
                namespace.create_file(parent, "a.md", None, 0, 1).unwrap();
            }
            sync.kept().keep(&sync.namespace).unwrap();
            sync.stop(Duration::from_secs(1)).await;

            let again = started(kept_at).await;
            let path = [folders, &["a.md"]].concat().join("/");
            let held = |path: &str| again.namespace.lock_recover().entry_at(path).is_some();
            assert_eq!(held(&path), kept_whole, "{path}");
            assert!(!held(".workspaces"));
        }
    }

    /// A copy of the workspace's records that still holds the device's folders (`.workspaces` at
    /// the tree's root) loses them when it is merged here, and the change that drops them goes
    /// out, so the copy that held them takes it and never brings them back.
    #[test]
    fn a_record_laid_out_under_the_device_folders_drops_them() {
        let mut desktop = Namespace::new("desktop").unwrap();
        let trees = desktop
            .create_dir(
                crate::namespace::ROOT_INO,
                tilo_paths::WORKSPACE_TREES_DIR,
                1,
            )
            .unwrap();
        let studio = desktop.create_dir(trees, "studio", 1).unwrap();
        desktop.create_file(studio, "a.md", None, 0, 1).unwrap();
        desktop
            .create_file(crate::namespace::ROOT_INO, "b.md", None, 0, 1)
            .unwrap();
        let records: Vec<(TreeChunk, Vec<u8>)> = desktop
            .records()
            .into_iter()
            .map(|chunk| (chunk, desktop.save_document(chunk).unwrap()))
            .collect();
        let known: BTreeMap<TreeChunk, Vec<automerge::ChangeHash>> = desktop.document_heads();

        let mut laptop = Namespace::new("laptop").unwrap();
        laptop.take_documents(records).unwrap();
        assert!(drop_device_layout(&mut laptop));
        assert!(laptop.entry_at(tilo_paths::WORKSPACE_TREES_DIR).is_none());
        assert!(
            laptop.entry_at("b.md").is_some(),
            "the workspace's own files stay"
        );
        assert!(!drop_device_layout(&mut laptop), "nothing is dropped twice");

        let writes = laptop.document_writes(&known);
        assert!(!writes.is_empty(), "the drop goes out");
        desktop
            .take_documents(writes.into_iter().map(|w| (w.chunk, w.changes)).collect())
            .unwrap();
        assert!(
            desktop.entry_at(tilo_paths::WORKSPACE_TREES_DIR).is_none(),
            "the copy that held the folders takes the drop"
        );
        assert!(desktop.entry_at("b.md").is_some());
    }

    /// A refusal of the record's own history is held: a change made here answers with the
    /// workspace's words at once, and the folder says it is stuck in those words — no bound and
    /// no [`STUCK_AFTER`] decide it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_founding_answers_the_change_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let why = "the change was refused: a founding of `files.tree` that is not the one its \
                   kind derives";
        let workspace = Arc::new(RefusesHistory(tell.clone(), why.to_owned()));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Refusing(tell)),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let began = Instant::now();
        let answered = sync.wait_sent(Duration::from_secs(20)).await;
        let said = answered.expect_err("the workspace refuses the record's history");
        assert_eq!(said, why, "the answer is the workspace's words");
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the answer comes at once, not after a bound: {:?}",
            began.elapsed()
        );
        assert_eq!(sync.status().refused_for_good.as_deref(), Some(why));
        let stuck = sync.status().stuck;
        assert!(
            stuck
                .iter()
                .any(|waiting| matches!(waiting, Waiting::Refused(_))),
            "the folder says the record's history was refused: {stuck:?}"
        );
        sync.stop(Duration::from_secs(1)).await;
    }

    /// A refusal a workspace may stop making — a kind its types have not been told of yet — is
    /// one the folder waits on: the record goes again after its refusal's wait and is taken, with
    /// no restart.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refusal_a_type_may_clear_is_retried_until_it_goes() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let workspace = Arc::new(Empty(tell.clone()));
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Retrying(Arc::clone(&writes), tell)),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let answered = sync.wait_sent(Duration::from_secs(15)).await;
        assert!(answered.is_ok(), "the change goes: {answered:?}");
        assert!(
            writes.load(Ordering::SeqCst) >= 2,
            "the refused write went again"
        );
        assert_eq!(sync.status().refused_for_good, None);
        sync.stop(Duration::from_secs(1)).await;
    }

    /// A folder whose tree was written again, whose next write waits for the workspace: the
    /// wait is no refusal of the record's history, so it goes again and lands — the note the
    /// store left belongs to the write it refused and to nothing after it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_repaired_folder_retries_a_write_that_waits_until_it_lands() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let note = Arc::new(std::sync::Mutex::new(None));
        let forgotten = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let workspace = Arc::new(Noted {
            tell: tell.clone(),
            note: Arc::clone(&note),
            forgotten: Arc::clone(&forgotten),
        });
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(RefusedThenWaited {
                writes: Arc::clone(&writes),
                tell,
                note,
            }),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let answered = sync.wait_sent(Duration::from_secs(20)).await;
        assert!(answered.is_ok(), "the change goes: {answered:?}");
        assert!(
            forgotten.load(Ordering::SeqCst) > 0,
            "the tree was written again after the refused history"
        );
        assert!(writes.load(Ordering::SeqCst) >= 3, "the wait went again");
        assert_eq!(sync.status().refused_for_good, None);
        sync.stop(Duration::from_secs(1)).await;
    }

    /// The store's word of a write may arrive after the tree was written again and sent again:
    /// it is about the history the tree left, so the chunk goes again for it instead of standing
    /// stuck, whatever write was last sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_old_word_after_the_tree_went_again_is_no_stuck_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let note = Arc::new(std::sync::Mutex::new(None));
        let forgotten = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let workspace = Arc::new(Noted {
            tell: tell.clone(),
            note: Arc::clone(&note),
            forgotten,
        });
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(ResentThenOldWord {
                writes: Arc::clone(&writes),
                tell,
                note,
            }),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let answered = sync.wait_sent(Duration::from_secs(15)).await;
        assert!(answered.is_ok(), "the re-sent tree goes: {answered:?}");
        until("the old write's word is weighed", || {
            writes.load(Ordering::SeqCst) > 3 || sync.status().refused_for_good.is_some()
        })
        .await;
        assert_eq!(
            sync.status().refused_for_good,
            None,
            "the old write's word is no stuck folder"
        );
        assert!(
            writes.load(Ordering::SeqCst) > 3,
            "the chunk went again for the old word"
        );
        sync.stop(Duration::from_secs(1)).await;
    }
    /// A write made after the tree was written again, refused for its history, stays refused:
    /// the folder says it is stuck in the store's words at once. Only a word about a write sent
    /// before that rewrite is the old tree's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_refused_after_the_repair_is_still_stuck() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let note = Arc::new(std::sync::Mutex::new(None));
        let forgotten = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let workspace = Arc::new(Noted {
            tell: tell.clone(),
            note: Arc::clone(&note),
            forgotten,
        });
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(AlwaysRefused {
                writes: Arc::clone(&writes),
                tell,
                note,
            }),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let began = Instant::now();
        let answered = sync.wait_sent(Duration::from_secs(15)).await;
        let said = answered.expect_err("the workspace refuses the record's history");
        assert!(
            said.contains("a founding of"),
            "the folder says the store's words: {said}"
        );
        assert!(
            began.elapsed() < Duration::from_secs(10),
            "the words come at once, not after a bound: {:?}",
            began.elapsed()
        );
        assert!(
            sync.status()
                .refused_for_good
                .as_deref()
                .is_some_and(|why| why.contains("a founding of")),
            "the folder is stuck in them: {:?}",
            sync.status().refused_for_good
        );
        sync.stop(Duration::from_secs(1)).await;
    }
    /// The store's word of a refused history may arrive after the tree was written again, for a
    /// write that timed out before: it is then the old write's word, retried like any refusal,
    /// and the chunk goes again rather than being held until another write lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_word_of_refusal_that_arrives_after_the_repair_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let note = Arc::new(std::sync::Mutex::new(None));
        let forgotten = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let workspace = Arc::new(LateWord {
            tell: tell.clone(),
            note: Arc::clone(&note),
            forgotten,
        });
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(WaitedRefusedWaited {
                writes: Arc::clone(&writes),
                tell,
                note,
            }),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let answered = sync.wait_sent(Duration::from_secs(15)).await;
        assert!(
            answered.is_ok(),
            "the chunk goes again after the late word: {answered:?}"
        );
        assert_eq!(sync.status().refused_for_good, None);
        sync.stop(Duration::from_secs(1)).await;
    }
    /// A folder reopened beside the note an earlier one left meets a wait first: a wait is no
    /// refusal of the record's history, so it is retried, and no tree is written again for it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reopened_folder_does_not_write_its_tree_again_for_a_wait() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let note = Arc::new(std::sync::Mutex::new(Some(RefusedWrite {
            why: "the change was refused: a founding of `files.tree` that is not the one its \
                  kind derives"
                .to_owned(),
            founding: None,
        })));
        let forgotten = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let workspace = Arc::new(Noted {
            tell: tell.clone(),
            note: Arc::clone(&note),
            forgotten: Arc::clone(&forgotten),
        });
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(WaitedThenLanded {
                writes: Arc::clone(&writes),
                tell,
            }),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let answered = sync.wait_sent(Duration::from_secs(20)).await;
        assert!(answered.is_ok(), "the change goes: {answered:?}");
        assert_eq!(
            forgotten.load(Ordering::SeqCst),
            0,
            "a wait writes no tree again"
        );
        sync.stop(Duration::from_secs(1)).await;
    }

    /// A record whose journal never outgrows its save is still kept: no clock keeps the tree, so
    /// the keep that starts on a journal outgrowing its save never starts for this change, and
    /// the folder's sync keeps what it holds when it ends. Nothing waits on a clock to be saved,
    /// and the change reads back from the tree's own files after the sync ended.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_tree_whose_journal_never_outgrows_its_save_is_kept_when_the_sync_ends() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::default();
        let sync = member_holding(&shared, dir.path(), 1, None).await;
        until("the workspace says it holds none of the tree", || {
            sync.status().opened
        })
        .await;
        // A tree of a thousand files, whose saves are far larger than the journal one more file
        // writes.
        for n in 0..1_000 {
            sync.namespace
                .lock_recover()
                .create_file(crate::namespace::ROOT_INO, format!("file-{n}"), None, 1, 1)
                .unwrap();
        }
        sync.namespace.lock_recover().document_heads();
        sync.kept().keep(&sync.namespace).unwrap();
        // A change made now, journaled as a mount that answered for it journals its file: the
        // frame it writes is far smaller than the save it would have to outgrow.
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "small.txt", None, 1, 1)
            .unwrap();
        let journal = sync.journal();
        journal(&sync.namespace, None).unwrap();
        assert!(
            !sync.kept().keep_due(),
            "the journal outgrew its save; this test needs one that does not"
        );
        let mount = sync.namespace.lock_recover().mount();
        // The unmount ends the folder's sync, which keeps what changed.
        sync.stop(Duration::from_secs(10)).await;
        // Read back from the tree's own files, as a start after a restart does.
        let (kept, documents) = KeptDocuments::open(&dir.path().join("tree-1")).unwrap();
        let (mut reopened, _) = open_namespace(&mount, &kept, documents).unwrap();
        assert!(
            reopened
                .lookup(crate::namespace::ROOT_INO, "small.txt")
                .is_some(),
            "a change whose journal never outgrew its save was not kept when the sync ended"
        );
    }

    /// A keep waits for a pass with nothing left to send: while this device's burst of changes
    /// waits to go out, a journal that outgrew its save is not walked, and the pass that goes
    /// idle keeps it. Counted in the saves on the disk, never timed.
    #[tokio::test(start_paused = true)]
    async fn a_keep_waits_for_the_pass_to_go_idle() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        // A workspace that has not answered: this device's changes wait to go out, so every
        // pass of the burst is busy.
        let workspace = Arc::new(Silent);
        let kept_at = dir.path().join("tree");
        let sync = TreeSync::start(Config {
            workspace: "bursting-keeps".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: kept_at.clone(),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Quiet),
            peer: workspace,
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        let saved = || {
            std::fs::read_dir(&kept_at).map_or(0, |entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_name().to_string_lossy().ends_with(".automerge"))
                    .count()
            })
        };
        // The burst: changes this device cannot send yet, each pass busy with them, so no idle
        // pass walks the journal the start wrote.
        for n in 0..64 {
            sync.namespace
                .lock_recover()
                .create_file(crate::namespace::ROOT_INO, format!("burst-{n}"), None, 1, 1)
                .unwrap();
        }
        for _ in 0..8 {
            let before = sync.passes.load(Ordering::Acquire);
            tell.send(Wake::Moved).unwrap();
            yielding("a pass of the burst runs", || {
                sync.passes.load(Ordering::Acquire) > before
            })
            .await;
        }
        assert_eq!(saved(), 0, "a keep ran while changes waited to go out");
        // The workspace answers for the tree, and this device's changes go out: the pass that
        // leaves nothing to send keeps the journal.
        let listed = sync.namespace.lock_recover().listed_chunks();
        for chunk in std::iter::once(0).chain(listed) {
            tell.send(Wake::Opened {
                chunk,
                answer: DocumentAnswer::Sent { frames: 0 },
            })
            .unwrap();
        }
        sync.whole.store(true, Ordering::Relaxed);
        for _ in 0..16 {
            let before = sync.passes.load(Ordering::Acquire);
            tell.send(Wake::Moved).unwrap();
            yielding("a pass runs on its way to idle", || {
                sync.passes.load(Ordering::Acquire) > before
            })
            .await;
        }
        assert!(saved() > 0, "the idle pass did not keep the journal");
    }

    /// A write that never ends holds the folder no longer than its bound: it counts as refused,
    /// and the change goes again after the refusal's wait and is taken.
    #[tokio::test(start_paused = true)]
    async fn a_write_that_never_ends_is_refused_and_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let workspace = Arc::new(Empty(tell));
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Unanswered(Arc::clone(&writes))),
            peer: workspace,
            content: Some(Arc::new(
                crate::ContentStore::open(dir.path().join("blobs"))
                    .await
                    .unwrap(),
            )),
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        sync.namespace
            .lock_recover()
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        // The refusal's wait is read on the wall clock, the write's bound on the runtime's.
        let began = std::time::Instant::now();
        while writes.load(Ordering::SeqCst) < 2 {
            assert!(
                began.elapsed() < Duration::from_secs(30),
                "the folder never wrote again after a write that did not end: {:?}",
                sync.status()
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// A folder whose content store failed to sync says so first, whatever else it is doing,
    /// and nothing written to it after is kept or answered as on the disk.
    #[tokio::test]
    async fn a_folder_whose_store_failed_to_sync_says_its_changes_are_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let workspace = Arc::new(Empty(tell));
        let files = dir.path().join("files");
        let store = Arc::new(
            crate::ContentStore::open_with_files(dir.path().join("blobs"), &files)
                .await
                .unwrap(),
        );
        store.set_sync_writes(false);
        let sync = TreeSync::start(Config {
            workspace: "studio".to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree"),
            documents: Arc::clone(&workspace) as Arc<dyn Records>,
            writer: Box::new(Unanswered(Arc::new(std::sync::atomic::AtomicUsize::new(0)))),
            peer: workspace,
            content: Some(Arc::clone(&store)),
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        sync.set_paused(true);
        store
            .write_new_content_inline(&crate::store::VersionBytes::Borrowed(
                &crate::test_bytes::pseudo(16 * 1024, 8),
            ))
            .unwrap();
        // The write began a pack, whose name the sync puts on the disk: with the directory moved
        // away meanwhile, that sync fails.
        let (packs, aside) = (files.join("packs"), dir.path().join("aside"));
        std::fs::rename(&packs, &aside).unwrap();
        assert!(store.sync_pending().is_err(), "the sync fails");
        std::fs::rename(&aside, &packs).unwrap();
        let mut changes = sync.status_changes();
        let told = tokio::time::timeout(
            tilo_test_env::hang_bound(),
            changes.wait_for(|status| status.stuck.first() == Some(&Waiting::Unsaved)),
        )
        .await
        .is_ok_and(|told| told.is_ok());
        assert!(
            told,
            "the folder never said its changes are not saved: {:?}",
            sync.status()
        );
        assert_eq!(
            sync.status().state,
            FolderState::Stuck,
            "a paused folder whose changes are not saved says so"
        );
        assert!(
            store
                .write_new_content_inline(&crate::store::VersionBytes::Borrowed(
                    &crate::test_bytes::pseudo(1024, 9)
                ))
                .is_err()
                && store.sync_pending().is_err(),
            "a write after the failed sync was answered as saved"
        );
    }

    /// The workspace the trees of the test below are founded in: no other test's, so the spans
    /// its passes say are told apart from every other test's.
    const WEIGHED: &str = "weighed-holds";

    /// What the holds of a tree's namespace did, as the spans each said: the site it was taken
    /// at, the operations of the tree's documents done under it, and the records it saved whole.
    #[derive(Default)]
    struct Weighed {
        /// Every `record.*` span, with the hold of the namespace it was said under, if any.
        holds_of_span: Mutex<std::collections::HashMap<tracing::Id, Option<tracing::Id>>>,
        /// Each hold whose span is still open, by the id of its span.
        holds: Mutex<std::collections::HashMap<tracing::Id, Hold>>,
        /// Each hold whose span closed, as it stood then: a span's id is used again once it
        /// closes, so a hold is taken out of the map and kept here when it ends.
        closed: Mutex<Vec<Hold>>,
    }

    /// One hold of the namespace: where it was taken, on which workspace's tree, and how much
    /// work its records did under it.
    #[derive(Clone, Default)]
    struct Hold {
        site: String,
        workspace: String,
        ops: u64,
        /// The record the work under this hold was done on: a keep takes one hold a record.
        chunk: Option<TreeChunk>,
    }

    /// The fields a hold or a record span says.
    #[derive(Default)]
    struct Said {
        site: String,
        workspace: String,
        ops: u64,
        chunk: Option<TreeChunk>,
    }

    impl tracing::field::Visit for Said {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            match field.name() {
                "site" => self.site = value.to_owned(),
                "workspace" => self.workspace = value.to_owned(),
                _ => {}
            }
        }
        fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
            match field.name() {
                "ops" => self.ops = value,
                "chunk" => self.chunk = TreeChunk::try_from(value).ok(),
                _ => {}
            }
        }
        fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
    }

    /// Reads the holds of the namespace and the `record.*` spans under them.
    struct WeighLayer(Arc<Weighed>);

    impl<S> tracing_subscriber::Layer<S> for WeighLayer
    where
        S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    {
        fn on_new_span(
            &self,
            attrs: &tracing::span::Attributes<'_>,
            id: &tracing::Id,
            ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            let target = attrs.metadata().target();
            // The span that reads every record's frame is weighed through: the writes it makes
            // for the records it journals are said under it, and under the hold that took it.
            let reading = attrs.metadata().name() == "journal.pending";
            if target != "tilo_fs::namespace_hold" && target != "tilo_fs::tree_record" && !reading {
                return;
            }
            let parent = ctx
                .span(id)
                .and_then(|span| span.parent().map(|parent| parent.id()));
            if attrs.metadata().name() == "namespace.hold" {
                let mut said = Said::default();
                attrs.record(&mut said);
                self.0.holds.lock_recover().insert(
                    id.clone(),
                    Hold {
                        site: said.site,
                        workspace: said.workspace,
                        ..Hold::default()
                    },
                );
                self.0
                    .holds_of_span
                    .lock_recover()
                    .insert(id.clone(), Some(id.clone()));
                return;
            }
            let hold = parent.and_then(|parent| {
                self.0
                    .holds_of_span
                    .lock_recover()
                    .get(&parent)
                    .cloned()
                    .flatten()
            });
            let mut said = Said::default();
            attrs.record(&mut said);
            if let Some(hold) = hold.clone()
                && let Some(held) = self.0.holds.lock_recover().get_mut(&hold)
                && let Some(chunk) = said.chunk
            {
                held.chunk = Some(chunk);
            }
            self.0.holds_of_span.lock_recover().insert(id.clone(), hold);
        }

        fn on_close(&self, id: tracing::Id, _: tracing_subscriber::layer::Context<'_, S>) {
            self.0.holds_of_span.lock_recover().remove(&id);
            let closed = self.0.holds.lock_recover().remove(&id);
            if let Some(hold) = closed {
                self.0.closed.lock_recover().push(hold);
            }
        }

        fn on_record(
            &self,
            id: &tracing::Id,
            values: &tracing::span::Record<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            let Some(hold) = self
                .0
                .holds_of_span
                .lock_recover()
                .get(id)
                .cloned()
                .flatten()
            else {
                return;
            };
            let mut said = Said::default();
            values.record(&mut said);
            if let Some(hold) = self.0.holds.lock_recover().get_mut(&hold) {
                hold.ops = hold.ops.saturating_add(said.ops);
            }
        }
    }

    /// The most a hold at each site did on `workspace`'s tree, and how many were taken there.
    fn holds_of(weighed: &Weighed, workspace: &str) -> BTreeMap<String, (u64, usize)> {
        let mut sites: BTreeMap<String, (u64, usize)> = BTreeMap::new();
        let mut holds: Vec<Hold> = weighed.closed.lock_recover().clone();
        holds.extend(weighed.holds.lock_recover().values().cloned());
        for hold in &holds {
            if hold.workspace != workspace {
                continue;
            }
            let seen = sites.entry(hold.site.clone()).or_insert((0, 0));
            seen.0 = seen.0.max(hold.ops);
            seen.1 = seen.1.saturating_add(1);
        }
        sites
    }

    /// The workspace holds another device's tree of six thousand files, which a device merges on
    /// its first pass. It is put there whole, not by a sync of its own: only the device's passes
    /// are watched.
    fn another_devices_tree(shared: &Shared) {
        let mut host = Namespace::new(MountAuthor::in_workspace(
            WEIGHED.to_owned(),
            hex::encode([3; 32]),
            Some(tilo_actions::MemberId::person(
                tilo_actions::PersonId::from_root([2; 32]),
            )),
        ))
        .unwrap();
        for n in 0..6_000 {
            host.create_file(crate::namespace::ROOT_INO, format!("host-{n}"), None, 1, 1)
                .unwrap();
        }
        for chunk in host.records() {
            let record = automerge::Automerge::load(&host.save_document(chunk).unwrap()).unwrap();
            shared.records.lock_recover().insert(chunk, record);
        }
    }

    /// The operations in the namespace's largest record: one record's work.
    fn largest_record(namespace: &Mutex<Namespace>) -> u64 {
        let mut namespace = namespace.lock_recover();
        namespace
            .records()
            .into_iter()
            .filter_map(|chunk| namespace.save_document(chunk))
            .map(|saved| {
                let mut record = automerge::AutoCommit::load(&saved).unwrap();
                let ops: usize = record
                    .get_changes(&[])
                    .iter()
                    .map(automerge::Change::len)
                    .sum();
                u64::try_from(ops).unwrap_or(u64::MAX)
            })
            .max()
            .unwrap_or(0)
    }

    /// The workspace's records, which read as still on their way until the flag is set.
    struct Unready(Member, Arc<AtomicBool>);

    impl Records for Unready {
        fn read(
            &self,
            workspace: &str,
            app: &str,
            document: &str,
            since: Option<&[[u8; 32]]>,
        ) -> Result<Reading, String> {
            if !self.1.load(Ordering::SeqCst) {
                return Ok(Reading::Pending);
            }
            self.0.read(workspace, app, document, since)
        }
    }

    /// A first tree of six thousand files going out beside a workspace's tree of six
    /// thousand from another device hands the namespace back between each of its pass's steps and between records: every hold
    /// of it does one record's work at most, twice the operations of the largest record, and a
    /// mount's request (a person's `ls`) that takes it while the workspace's tree is merged, this
    /// one gathered, said sent, counted and kept is served between them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_first_tree_going_out_never_holds_the_namespace_for_the_whole_pass() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::ContentStore::open(dir.path().join("content"))
                .await
                .expect("a content store"),
        );
        let shared = Arc::new(Shared::default());
        another_devices_tree(&shared);
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let index = {
            let mut devices = shared.devices.lock_recover();
            devices.push(tell.clone());
            devices.len().saturating_sub(1)
        };
        let readable = Arc::new(AtomicBool::new(false));
        let sync = TreeSync::start(Config {
            workspace: WEIGHED.to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree-1"),
            documents: Arc::new(Unready(
                Member(Arc::clone(&shared), index),
                Arc::clone(&readable),
            )),
            writer: Box::new(Member(Arc::clone(&shared), index)),
            peer: Arc::new(Member(Arc::clone(&shared), index)),
            content: Some(Arc::clone(&store)),
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        // The tree is made, and its changes committed, while the sync waits and before the
        // workspace's tree reads here: what is watched is the first pass over all of it. Each
        // file names content the store does not hold, so the count asks it again.
        sync.set_paused(true);
        let content = iroh_blobs::Hash::new(b"object");
        for n in 0..6_000 {
            sync.namespace
                .lock_recover()
                .create_file(
                    crate::namespace::ROOT_INO,
                    format!("object-{n}"),
                    Some(&content),
                    1,
                    1,
                )
                .unwrap();
        }
        sync.namespace.lock_recover().document_heads();
        // The workspace's word on every chunk is here before the pass starts, so the pass sends
        // them all in one batch: a chunk the host has not answered for waits for the next pass,
        // which would leave the batch one record at a time and the release between two records
        // unshown.
        let listed = sync.namespace.lock_recover().listed_chunks();
        for chunk in listed.iter().copied() {
            tell.send(Wake::Opened {
                chunk,
                answer: DocumentAnswer::Sent { frames: 0 },
            })
            .unwrap();
        }
        readable.store(true, Ordering::SeqCst);
        tell.send(Wake::Moved).unwrap();
        // A mount's request, as a person's `ls` makes it: it takes the namespace and reads the
        // tree, once for each turn the pass says it takes. Being served at a turn after the
        // first is the pass having handed the namespace back between two records of one batch.
        let seen = Arc::new(TurnsSeen {
            namespace: Some(Arc::clone(&sync.namespace)),
            ..TurnsSeen::default()
        });
        let weighed = Arc::new(Weighed::default());
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry()
                .with(TurnsLayer(Arc::clone(&seen)))
                .with(WeighLayer(Arc::clone(&weighed))),
        )
        .expect("no other subscriber in this test");
        // The folder keeps itself on disk with everything made since it last did: a keep holds
        // the namespace a document at a time, and its holds are weighed with the pass's.
        sync.kept().keep(&sync.namespace).unwrap();
        // The count runs once, over the tree as it is when the pass starts.
        sync.namespace.lock_recover().begin_counting();
        sync.set_paused(false);
        sync.wait_sent(Duration::from_secs(120))
            .await
            .unwrap_or_else(|error| panic!("the tree never went out: {error}"));
        // The end of the count wakes the sync, and the pass that follows says where the folder
        // stands: what this waits on is that word, never a clock. The bound only lets a folder
        // that never says it end the test with what it stands at.
        let mut counted = sync.status_changes();
        while counted.borrow().counting {
            let said = tokio::time::timeout(Duration::from_secs(120), counted.changed()).await;
            match said.expect("the folder never said it had counted") {
                Ok(()) => {}
                // The sync ended: no pass comes to say where the folder stands.
                Err(ended) => panic!("the folder ended before it counted: {ended:?}"),
            }
        }
        merged_and_written(&sync, &shared, &listed);
        let turns = seen.turns.load(Ordering::SeqCst);
        let served = seen.served.load(Ordering::SeqCst);
        assert_eq!(
            served, turns,
            "a request between records was served {served} times over the pass's {turns} turns: the namespace was not handed back"
        );
        assert!(
            seen.between.load(Ordering::SeqCst) > 0,
            "no request was served between two records of one batch: the pass took the namespace once for everything it gathered"
        );
        let most = largest_record(&sync.namespace);
        assert!(most > 0, "the tree has no record to weigh its holds by");
        held_one_record(&weighed, most);
    }

    /// That the workspace's tree was merged here and this device's tree was written out.
    fn merged_and_written(sync: &TreeSync, shared: &Shared, listed: &[TreeChunk]) {
        let held = |name: &str| {
            sync.namespace
                .lock_recover()
                .lookup(crate::namespace::ROOT_INO, name)
                .is_some()
        };
        assert!(held("host-0"), "the workspace's tree was merged here");
        let records = shared.records.lock_recover();
        assert!(
            listed.iter().all(|chunk| records.contains_key(chunk)),
            "the tree was written out"
        );
    }

    /// That a pass held the namespace at every step it takes, and no hold did more than one
    /// record's work: `most`, twice the operations of the largest record.
    fn held_one_record(weighed: &Weighed, most: u64) {
        let site_holds = holds_of(weighed, WEIGHED);
        let mut sites: Vec<&str> = site_holds.keys().map(String::as_str).collect();
        sites.sort_unstable();
        // The steps a pass takes of the namespace every time: it merges what the workspace
        // brought, journals and hands out what changed here, counts, and keeps. The heads it
        // reads are weighed as well, whenever the pass finds the namespace free to read them.
        for site in ["count", "keep", "merge", "write"] {
            assert!(
                site_holds.contains_key(site),
                "the pass never held the namespace at {site}: {sites:?}"
            );
        }
        let heavy: Vec<(&str, (u64, usize))> = site_holds
            .iter()
            .filter(|(_, (ops, _))| *ops > most.saturating_mul(2))
            .map(|(site, held)| (site.as_str(), *held))
            .collect();
        assert!(
            heavy.is_empty(),
            "a hold of the namespace did more than one record's work, {most} operations: {heavy:?}"
        );
    }

    /// A batch due beside the tree's own record, whose records the workspace's tree just changed,
    /// journals a record a turn: the tree's own record's turn does one record's work, never that
    /// of every record the merge brought, so a mount's request waits for one of them and not for
    /// the tree. The keep that journals this device's own changes is waited on as the event it
    /// is; nothing here is timed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_tree_own_record_journals_one_record_in_its_turn() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Arc::new(Shared::default());
        another_devices_tree(&shared);
        let (tell, wakes) = tokio::sync::mpsc::unbounded_channel();
        let index = {
            let mut devices = shared.devices.lock_recover();
            devices.push(tell.clone());
            devices.len().saturating_sub(1)
        };
        let readable = Arc::new(AtomicBool::new(false));
        let sync = TreeSync::start(Config {
            workspace: WEIGHED.to_owned(),
            device: [1; 32],
            person: Some([2; 32]),
            kept_at: dir.path().join("tree-1"),
            documents: Arc::new(Unready(
                Member(Arc::clone(&shared), index),
                Arc::clone(&readable),
            )),
            writer: Box::new(Member(Arc::clone(&shared), index)),
            peer: Arc::new(Member(Arc::clone(&shared), index)),
            content: None,
            wakes,
            kept: None,
            fill: None,
        })
        .await
        .unwrap();
        // This device's own tree of six thousand files, whose nodes fill the records the
        // workspace's tree lists: the batch that goes out names them beside the tree's own
        // record, and the merge of what the workspace brought changes the very same records.
        {
            let mut namespace = sync.namespace.lock_recover();
            for n in 0..6_000 {
                namespace
                    .create_file(
                        crate::namespace::ROOT_INO,
                        format!("object-{n}"),
                        None,
                        1,
                        1,
                    )
                    .unwrap();
            }
            namespace.document_heads();
        }
        // A mount journals each change as it answers for it; here that is done once for all of
        // them, which is what a close of a folder that copied files in does. The merge that
        // follows changes the very records the batch carries, and no keep has journaled those.
        sync.kept().keep(&sync.namespace).unwrap();
        let weighed = Arc::new(Weighed::default());
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(WeighLayer(Arc::clone(&weighed))),
        )
        .expect("no other subscriber in this test");
        // The workspace's tree reads here now, and its records are asked for again: the merge of
        // what it brought changes the very records the batch carries, so the turn of the tree's
        // own record is weighed over changes no keep has journaled.
        readable.store(true, Ordering::SeqCst);
        tell.send(Wake::Moved).unwrap();
        sync.whole.store(true, Ordering::Relaxed);
        sync.wait_sent(Duration::from_secs(120))
            .await
            .unwrap_or_else(|error| panic!("the tree never went out: {error}"));
        assert!(
            sync.namespace
                .lock_recover()
                .lookup(crate::namespace::ROOT_INO, "host-0")
                .is_some(),
            "the workspace's tree was merged here"
        );
        let most = largest_record(&sync.namespace);
        assert!(most > 0, "the tree has no record to weigh its holds by");
        let sites = holds_of(&weighed, WEIGHED);
        let write = sites.get("write").copied().unwrap_or_default();
        assert!(
            write.1 > 1,
            "the batch carried only one turn of the namespace, so no turn of it could journal a record the merge brought: {sites:?}"
        );
        assert!(
            write.0 <= most.saturating_mul(2),
            "a turn of the batch did {} operations where one record does {most}, so its hold was over more than one record of the tree: {sites:?}",
            write.0
        );
    }

    /// A record this device sent all of, then merged as the workspace held it before (a holder
    /// restarted after a kill reads the records it kept), counts the workspace's older heads as
    /// sent beside its own: the next pass finds nothing more to send and counts the record sent,
    /// rather than holding it as unsent for good with every change in place.
    #[test]
    fn a_record_merged_as_the_workspace_held_it_before_counts_as_sent() {
        let mut laptop = Namespace::new("laptop").unwrap();
        laptop
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        // What a write reads out is what the namespace stands at.
        laptop.document_writes(&BTreeMap::new());
        let older = laptop.document_heads();
        laptop
            .create_file(crate::namespace::ROOT_INO, "b.txt", None, 1, 1)
            .unwrap();
        laptop.document_writes(&BTreeMap::new());
        let now = laptop.document_heads();
        assert!(
            now.iter()
                .any(|(chunk, heads)| older.get(chunk) != Some(heads)),
            "a record moved on"
        );
        let mut documents: BTreeMap<TreeChunk, Held> = BTreeMap::new();
        for (chunk, heads) in &now {
            let held = documents.entry(*chunk).or_default();
            held.sent.clone_from(heads);
            held.founded = true;
            held.durable = true;
            // The merge adds the heads the record stood at to what counts as sent.
            for merged in older.get(chunk).into_iter().flatten() {
                if !held.sent.contains(merged) {
                    held.sent.push(*merged);
                }
            }
        }
        let (mut server, mut confirmed) = (Server::new(), Vec::new());
        pass(&mut laptop, &mut documents, &mut server, &mut confirmed);
        for (chunk, heads) in &now {
            assert_eq!(
                documents.get(chunk).map(|held| &held.sent),
                Some(heads),
                "record {chunk} still counts as not sent"
            );
        }
    }

    /// A write to the tree's own document is planned under the namespace lock. The
    /// mount can close more files before the sync takes that lock again to encode it.
    #[test]
    fn a_chunk_added_while_the_tree_waits_to_be_encoded_goes_out_first() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, _) = KeptDocuments::open(dir.path()).unwrap();
        let kept = Arc::new(kept);
        let mut laptop = Namespace::new("laptop").unwrap();
        kept.opened(&mut laptop, ReadHeads::new()).unwrap();
        let planned = |checked_root, held: &[TreeChunk]| DueWrite {
            chunk: 0,
            sent: Vec::new(),
            kept: Arc::clone(&kept),
            held: Arc::new(held.iter().copied().collect()),
            content: None,
            checked_root,
        };
        let create = |tree: &mut Namespace, n| {
            tree.create_file(crate::namespace::ROOT_INO, format!("entry-{n}"), None, 1, 1)
                .unwrap();
        };
        create(&mut laptop, 0);
        let _ = laptop.document_heads();
        let checked = laptop.document_revision(0);
        let first = laptop.listed_chunks();
        assert_eq!(first.len(), 1);

        // The server has the first chunk. A second one is created before the
        // blocking worker encodes the pending listing of the first.
        for n in 1..=fs_protocol::tree::CHUNK_NODES {
            create(&mut laptop, n);
        }
        let _ = laptop.document_heads();
        let both = laptop.listed_chunks();
        assert!(both.len() > first.len());
        let current = laptop.document_revision(0);
        assert_ne!(current, checked);
        assert!(
            journaled_write(&mut laptop, planned(checked, &first)).is_none(),
            "the earlier durability check did not cover the second chunk"
        );

        // Once the server holds both, this revision can go out in full.
        let (write, _) = journaled_write(&mut laptop, planned(current, &both)).unwrap();
        let mut root = automerge::AutoCommit::new();
        tilo_automerge::ApplyIncoming::load_incoming(&mut root, &write.changes).unwrap();
        assert_eq!(fs_protocol::tree::listed_chunks(&root), both);
    }

    /// A repository's worth of files written into the folder in bursts, each burst going out as
    /// the sync orders it: wherever the process is killed, the server's tree lists only chunks
    /// it holds, and once the bursts end every change reaches the server.
    #[test]
    fn the_tree_never_lists_a_chunk_the_workspace_does_not_hold() {
        let mut laptop = Namespace::new("laptop").unwrap();
        let mut documents: BTreeMap<TreeChunk, Held> = BTreeMap::new();
        documents.entry(0).or_default().durable = true;
        let mut server = Server::new();
        let mut confirmed_next = Vec::new();
        for burst in 0..45 {
            for n in 0..70 {
                laptop
                    .create_file(
                        crate::namespace::ROOT_INO,
                        format!("object-{burst}-{n}"),
                        None,
                        1,
                        1,
                    )
                    .unwrap();
            }
            pass(
                &mut laptop,
                &mut documents,
                &mut server,
                &mut confirmed_next,
            );
        }
        while pass(
            &mut laptop,
            &mut documents,
            &mut server,
            &mut confirmed_next,
        ) {}
        let listed = fs_protocol::tree::listed_chunks(server.get(&0).unwrap());
        assert!(
            listed.len() > 2,
            "the files filled several chunks: {listed:?}"
        );
        for (chunk, heads) in laptop.document_heads() {
            assert_eq!(
                server.get_mut(&chunk).map(automerge::AutoCommit::get_heads),
                Some(heads),
                "document {chunk} reached the server whole"
            );
        }
    }

    /// Keeping saves each chunk that changed in a file of its own, and then nothing until a
    /// chunk changes again: a stop pays for the chunks that changed, not for the tree.
    #[test]
    fn keeping_writes_what_changed_and_then_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (kept, _) = KeptDocuments::open(dir.path()).unwrap();
        let mut namespace = Namespace::new("laptop").unwrap();
        kept.opened(&mut namespace, ReadHeads::new()).unwrap();
        namespace
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 1, 1)
            .unwrap();
        let namespace = Mutex::new(namespace);
        let saved = |chunk: TreeChunk| {
            std::fs::metadata(dir.path().join(format!("{chunk}.automerge")))
                .and_then(|file| file.modified())
                .ok()
        };
        kept.keep(&namespace).unwrap();
        let chunks: Vec<TreeChunk> = namespace
            .lock_recover()
            .document_heads()
            .into_keys()
            .collect();
        let first: Vec<_> = chunks.iter().map(|chunk| saved(*chunk)).collect();
        assert!(
            first.iter().all(Option::is_some),
            "every chunk of the tree is saved"
        );
        // Nothing changed: nothing is written again.
        std::thread::sleep(Duration::from_millis(20));
        kept.keep(&namespace).unwrap();
        assert_eq!(
            chunks.iter().map(|chunk| saved(*chunk)).collect::<Vec<_>>(),
            first
        );
    }

    #[test]
    fn a_server_that_sent_frames_of_a_document_holds_it() {
        assert!(!holds_some(None));
        assert!(!holds_some(Some(DocumentAnswer::Sent { frames: 0 })));
        assert!(holds_some(Some(DocumentAnswer::Sent { frames: 2 })));
        assert!(!holds_some(Some(DocumentAnswer::NotYours)));
    }

    /// The files the tree names, each with the hash of its content and its size, are what
    /// `tilo status` counts: a text document the tree holds itself has no hash.
    #[test]
    fn the_files_the_tree_names_are_counted_with_their_sizes() {
        let mut namespace = Namespace::new("laptop").unwrap();
        namespace
            .create_file(crate::namespace::ROOT_INO, "a.txt", None, 7, 1)
            .unwrap();
        namespace
            .create_dir(crate::namespace::ROOT_INO, "folder", 1)
            .unwrap();
        let files = namespace.tree_files();
        assert_eq!(
            (files.len(), files.bytes(), namespace.local_bytes()),
            (1, 7, 7),
            "a text document the tree holds is held here with it"
        );
        assert_eq!(files.contents().collect::<Vec<_>>(), [&(None, 7)]);
    }
    /// The daemon socket's answers as the build before this one reads them (`cac2cf5133c6`):
    /// a mount and a daemon need not be one build, so what this build sends must decode there
    /// unchanged. The folder's refusal a store cannot get past is this build's own, held beside
    /// the answers and never among them.
    #[allow(
        dead_code,
        clippy::struct_excessive_bools,
        reason = "a decoder mirrors a wire type whole; a test reads the fields it asserts on"
    )]
    mod before_this_build {
        use super::*;

        #[derive(Debug, serde::Deserialize)]
        pub struct Status {
            pub opened: bool,
            pub waiting_for_workspace: bool,
            pub sent: bool,
            pub durable: bool,
            pub files: usize,
            pub path: String,
            pub bytes: u64,
            #[serde(skip)]
            pub local_bytes: u64,
            pub paused: bool,
            pub stuck: Vec<Waiting>,
            pub host_lacks: Option<u32>,
            pub state: FolderState,
        }

        #[derive(Debug, serde::Deserialize)]
        pub enum Ask {
            Hello {
                workspace: String,
            },
            Read {
                id: u64,
                resource: String,
                since: Option<Vec<[u8; 32]>>,
            },
            Open(TreeChunk),
            Write {
                id: u64,
                chunk: TreeChunk,
                changes: Vec<u8>,
            },
            Served {
                id: u64,
                chunks: Vec<TreeChunk>,
            },
            ReaskContent,
            Want {
                id: u64,
                hash: [u8; 32],
            },
            Keys {
                id: u64,
                workspace: String,
            },
            Lent {
                id: u64,
                bytes: Option<Vec<u8>>,
            },
            Status(Status),
            Shown,
            Wrote {
                file: u64,
                version: [u8; 32],
            },
            Goodbye {
                id: u64,
            },
        }

        #[derive(Debug, serde::Deserialize)]
        pub enum Told {
            Refused(String),
            Read {
                id: u64,
                reading: Result<Reading, String>,
            },
            Written {
                id: u64,
                written: Result<(), Refusal>,
            },
            Served {
                id: u64,
                served: Result<(), Refusal>,
            },
            Peer {
                holds: Vec<TreeChunk>,
                pending: u64,
                workspace: bool,
                lacks: Option<u32>,
            },
            Wake(Wake),
            Content {
                id: u64,
                bytes: Option<Vec<u8>>,
            },
            Keys {
                id: u64,
                keys: Result<Vec<u8>, String>,
            },
            Access(String),
            Lend {
                id: u64,
                hash: [u8; 32],
            },
            Keep {
                bytes: Vec<u8>,
            },
            Shown(Option<String>),
            Goodbye {
                id: u64,
            },
        }
    }

    /// What this build says on the socket, and to `tilo.folders`, decodes in the build before
    /// it: the folder's own finality is held here, where no older build looks.
    #[test]
    fn the_socket_and_the_folders_reading_decode_before_this_build() {
        let status = Status {
            opened: true,
            waiting_for_workspace: false,
            sent: false,
            durable: true,
            files: 3,
            path: "/home/ada/Studio".to_owned(),
            bytes: 4096,
            local_bytes: 2048,
            counting: false,
            count_failed: false,
            paused: false,
            stuck: vec![Waiting::Refused(Refusal::Other(
                "a change was refused".to_owned(),
            ))],
            host_lacks: Some(1),
            refused_for_good: Some("a founding is not the one its kind derives".to_owned()),
            state: FolderState::Stuck,
        };
        let bytes = postcard::to_allocvec(&status).expect("the stand writes");
        let older: before_this_build::Status =
            postcard::from_bytes(&bytes).expect("a build before this one reads the stand");
        assert_eq!(older.opened, status.opened);
        assert_eq!(older.stuck, status.stuck);
        assert_eq!(older.state, FolderState::Stuck);
        // One way only, which is the way a rollback reads: postcard reads a struct by the
        // field count the reader knows, so a build that knows fewer fields takes this build's
        // bytes and stops at the fields it knows. A build that knows more cannot read fewer
        // bytes, so a field added here goes after every field a build before it reads.
        // A daemon tells a mount where the folder stands with `Ask::Status`, and the mount
        // answers a refusal with `Told::Written`: both decode where the build before this one
        // expects them, in the order it lists them.
        let ask = crate::tree_sync::remote::Ask::Status(status.clone());
        let bytes = postcard::to_allocvec(&ask).expect("the stand's answer writes");
        match postcard::from_bytes::<before_this_build::Ask>(&bytes)
            .expect("a build before this one reads the answer")
        {
            before_this_build::Ask::Status(older) => {
                assert_eq!(older.path, status.path);
                assert_eq!(older.files, status.files);
                assert_eq!(older.stuck, status.stuck);
            }
            other => panic!("the answer is a stand, not {other:?}"),
        }
        let written = crate::tree_sync::remote::Told::Written {
            id: 7,
            written: Err(Refusal::Other("a change was refused".to_owned())),
        };
        let bytes = postcard::to_allocvec(&written).expect("the refusal writes");
        match postcard::from_bytes::<before_this_build::Told>(&bytes)
            .expect("a build before this one reads the refusal")
        {
            before_this_build::Told::Written { id, written } => {
                assert_eq!(id, 7);
                assert_eq!(
                    written,
                    Err(Refusal::Other("a change was refused".to_owned()))
                );
            }
            other => panic!("the answer is a write's, not {other:?}"),
        }
        let json = serde_json::to_vec(&status).expect("the stand's JSON writes");
        let older: before_this_build::Status =
            serde_json::from_slice(&json).expect("a build before this one reads the stand's JSON");
        assert_eq!(older.files, status.files);
        assert_eq!(older.host_lacks, status.host_lacks);
    }
}
