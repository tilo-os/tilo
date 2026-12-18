//! A workspace's file tree on a device: the Files app's records, held in this device's own
//! workspace service as every device holding a member copy of the workspace holds them.
//!
//! The records of a workspace's tree ([`fs_protocol::tree`]) and the device's
//! [`tilo_fs::Namespace`] of it are kept converged by [`tilo_fs::tree_sync`], which knows the
//! order a tree goes out in, its pacing and what it does when the workspace refuses a change.
//! This module wires that sync to the member copy: its reads ([`ServiceDocuments`]), its writes
//! as this device ([`ServiceWrites`]), the serving device's word that it holds them
//! ([`tilo_peer_state::workspace_documents::DeviceWrites::served`]), and the writes the serving device sends the copy
//! ([`Workspaces::document_writes`]).
//!
//! Two answers decide what a sync may found, and both come from the copy alone: a record is
//! absent from the workspace only once the copy caught up with the device serving it
//! ([`Workspaces::member_caught_up`]) and still reads absent; and a record the copy holds is
//! held by the workspace only once the serving device said it holds every write of this
//! device's to it.
//!
//! The bytes a tree's files are made of travel beside its records, on the record's route
//! ([`crate::content`]): [`StoreShelf`] answers for them from a device's content store, and
//! [`WorkspaceSource`] asks the workspace for what a read lacks.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fs_protocol::TreeChunk;
use iroh_blobs::Hash;
use tilo_fs::hydration::ContentSource;
use tilo_fs::tree_sync::{FILES_APP, Reading, TreeSync, Wake};
use tilo_lock::MutexRecover as _;
use tilo_peer_state::workspace_documents::{DeviceWrites as _, DocumentPort as _, DocumentRead};
use tilo_server_protocol::{DocumentAnswer, WorkspaceId};
use tokio::sync::broadcast::error::RecvError;

use crate::content::{ContentScope, ContentShelf, ContentState, CrdtRoute, RouteContent};
use crate::device_documents::{ServiceDocuments, ServiceWrites};
use crate::workspaces::Workspaces;
use tilo_fs::tree_sync::Refusal;
use tilo_peer_state::owner::WriteRefusal;

pub mod access;
mod folders;
mod opened;
pub mod paths;
mod pushed;
mod puts;
pub mod socket;

pub use folders::{FOLDERS_APP, Folder, FolderList, Folders};
pub use opened::OpenedFiles;
pub use paths::{ContentRead, Entry, EntryKind, Paths, ReadError};
pub use pushed::WrittenPushes;
pub use puts::{FilesWatch, FolderEntry, Puts};

/// How long the serving device's word that it holds a write is waited for. It answers only the
/// writes it decides on: one it keeps while it waits for something it lacks gets no word, so a
/// wait that ends unanswered sends the record's changes again (a change it holds already merges
/// as nothing) rather than counting them held.
const SERVED_WITHIN: Duration = Duration::from_secs(20);

/// How long a read of a file waits for bytes this device does not hold.
pub(crate) const CONTENT_WAIT: Duration = Duration::from_secs(20);

/// Hold `workspace`'s tree in `workspaces`, this device's own service, kept in `kept_at` between
/// runs, as the device whose key is `device`; its file bytes are kept in `store` and asked of
/// the workspace through `content`, where this device keeps and asks for them. The tree's writes
/// name the person the workspace knows this device as: a device acts in a workspace as the
/// person it was admitted for there, whichever person this daemon serves. A tree whose workspace
/// is not here yet names no one until it is.
///
/// # Errors
/// The kept namespace cannot be read.
pub async fn start(
    workspaces: &Workspaces,
    workspace: WorkspaceId,
    kept_at: &Path,
    device: [u8; 32],
    store: Option<Arc<tilo_fs::ContentStore>>,
    content: Option<Arc<RouteContent>>,
) -> std::io::Result<TreeSync> {
    // A workspace this device hosts has no device serving it: its copy here is the workspace. One
    // founded here after the folder opened is found hosted then ([`follow`]).
    let hosted = workspaces.hosts_here(workspace).await;
    let backend = Backend::of(workspaces, (workspace, device), content, hosted);
    TreeSync::start(tilo_fs::tree_sync::Config {
        workspace: backend.copy.name.clone(),
        device,
        person: tilo_fs::tree_sync::TreePeer::acting_as(&*backend.copy),
        kept_at: kept_at.to_path_buf(),
        documents: Arc::new(backend.reads),
        writer: Box::new(backend.writer),
        peer: backend.copy,
        content: store,
        wakes: backend.wakes,
        kept: None,
        fill: None,
    })
    .await
}

/// What a tree's sync reads, writes and hears of one workspace in this device's service.
struct Backend {
    copy: Arc<Copy>,
    reads: Records,
    writer: Writer,
    wakes: tokio::sync::mpsc::UnboundedReceiver<Wake>,
}

impl Backend {
    /// `workspace`'s copy in `workspaces`, followed until the wakes are no longer taken.
    fn of(
        workspaces: &Workspaces,
        (workspace, device): (WorkspaceId, [u8; 32]),
        content: Option<Arc<RouteContent>>,
        hosted: bool,
    ) -> Self {
        let copy = Arc::new(Copy {
            device,
            workspaces: workspaces.clone(),
            documents: ServiceDocuments::of(workspaces.clone()),
            writes: ServiceWrites::of(workspaces.clone()),
            workspace,
            hosted: AtomicBool::new(hosted),
            name: workspace.to_string(),
            answers: Mutex::new(BTreeMap::new()),
            unserved: Arc::new(AtomicUsize::new(0)),
            content,
            asked: tokio::sync::Notify::new(),
            lacks: Mutex::new(None),
        });
        let (wakes, wake_events) = tokio::sync::mpsc::unbounded_channel();
        // Follow the copy's news before the sync reads a resource, so a write the serving device
        // sends meanwhile is heard; what it tells waits in the channel until the sync takes it.
        tokio::spawn(follow(
            Arc::clone(&copy),
            workspaces.document_writes(),
            wakes.clone(),
        ));
        Self {
            reads: Records(Arc::clone(&copy)),
            writer: Writer {
                copy: Arc::clone(&copy),
                wakes,
            },
            copy,
            wakes: wake_events,
        }
    }
}

/// This device's copy of one workspace, a member copy or the one it hosts, as its tree's sync
/// reads and writes it.
struct Copy {
    /// This device's key, as the tree's writer.
    device: [u8; 32],
    workspaces: Workspaces,
    documents: ServiceDocuments,
    writes: ServiceWrites,
    workspace: WorkspaceId,
    /// Whether this device hosts the workspace: then what the copy holds is what the
    /// workspace holds, with no serving device to catch up with. A workspace founded on this
    /// device after its folder opened (a new person's own, founded at their first call) comes to
    /// be hosted while the folder runs.
    hosted: AtomicBool,
    name: String,
    /// The records of the tree the sync opened, each with what the copy answered of it: `None`
    /// until it can say.
    answers: Mutex<BTreeMap<TreeChunk, Option<DocumentAnswer>>>,
    /// This device's writes the serving device has not said it holds yet.
    unserved: Arc<AtomicUsize>,
    content: Option<Arc<RouteContent>>,
    /// Poked when the sync opens a record, so its answer comes now rather than at the next look.
    asked: tokio::sync::Notify,
    /// What of the workspace's content is on this device alone, as [`Copy::read_host_lacks`]
    /// last read it.
    lacks: Mutex<Option<u32>>,
}

impl Copy {
    /// Whether this device hosts the workspace, as [`follow`] last found.
    fn hosted(&self) -> bool {
        self.hosted.load(Ordering::Acquire)
    }

    /// What the copy answers of `chunk` now, when it can say: the workspace holds none of it only
    /// once the copy caught up with the serving device and the record still reads absent; it
    /// holds it once the copy does and the serving device holds every write of this device's to
    /// it.
    fn answer_now(&self, chunk: TreeChunk) -> Option<DocumentAnswer> {
        let caught_up = self.hosted() || self.workspaces.member_settled(self.workspace);
        if !caught_up {
            return None;
        }
        let document = record_for(self, chunk);
        if !self.documents.holds(&self.name, FILES_APP, &document) {
            return match self.documents.read(&self.name, FILES_APP, &document, None) {
                Ok(DocumentRead::Absent) => Some(DocumentAnswer::Sent { frames: 0 }),
                Ok(DocumentRead::Pending) => None,
                Err(error) => {
                    tracing::warn!(workspace = %self.name, %document, %error, "a record of the tree does not read, so the folder waits for it");
                    None
                }
                Ok(_) => Some(DocumentAnswer::Sent { frames: 1 }),
            };
        }
        let held = match self.writes.served(&self.name, &[(FILES_APP, &document)]) {
            None => true,
            Some(served) => matches!(futures::FutureExt::now_or_never(served), Some(Ok(()))),
        };
        held.then_some(DocumentAnswer::Sent { frames: 1 })
    }

    /// How many contents this device pushed to the workspace's holders that none of them said it
    /// keeps yet: what a folder says is only here until it reaches a holder.
    fn read_host_lacks(&self) -> u32 {
        u32::try_from(self.workspaces.content_going(&self.name)).unwrap_or(u32::MAX)
    }

    /// Answer each record the sync opened that has no answer yet and can have one now.
    fn answer_opened(&self) -> Vec<Wake> {
        let asked: Vec<TreeChunk> = self
            .answers
            .lock_recover()
            .iter()
            .filter(|(_, answer)| answer.is_none())
            .map(|(chunk, _)| *chunk)
            .collect();
        let mut told = Vec::new();
        for chunk in asked {
            if let Some(answer) = self.answer_now(chunk) {
                self.answers.lock_recover().insert(chunk, Some(answer));
                told.push(Wake::Opened { chunk, answer });
            }
        }
        told
    }
}

/// The copy as the reader of the tree's records.
struct Records(Arc<Copy>);

impl tilo_fs::tree_sync::Records for Records {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<Reading, String> {
        self.0
            .documents
            .read(workspace, app, document, since)
            .map(|read| match read {
                DocumentRead::Whole { heads, bytes, .. } => Reading::Whole { heads, bytes },
                DocumentRead::Changes { heads, bytes, .. } => Reading::Changes { heads, bytes },
                DocumentRead::Unchanged(_) => Reading::Unchanged,
                DocumentRead::Absent => Reading::Absent,
                DocumentRead::Pending
                | DocumentRead::CheckpointPending
                | DocumentRead::Arriving
                | DocumentRead::Held
                | DocumentRead::Later => Reading::Pending,
            })
    }
}

impl tilo_fs::tree_sync::TreePeer for Copy {
    /// The copy holds every record the serving device sends it; opening one asks only for the
    /// copy's answer of it, which [`follow`] gives once it can.
    fn open(&self, chunk: TreeChunk) {
        self.answers.lock_recover().insert(chunk, None);
        self.asked.notify_one();
    }

    fn answer(&self, chunk: TreeChunk) -> Option<DocumentAnswer> {
        self.answers.lock_recover().get(&chunk).copied().flatten()
    }

    fn holds(&self, chunk: TreeChunk) -> bool {
        self.documents
            .holds(&self.name, FILES_APP, &record_for(self, chunk))
    }

    /// A write of this device's is in the copy, and read back, the moment it is made.
    fn holding(&self, _chunk: TreeChunk) -> bool {
        false
    }

    fn pending(&self) -> usize {
        self.unserved
            .load(Ordering::Relaxed)
            .saturating_add(usize::from(!self.workspaces.transfers_verified(&self.name)))
    }

    fn reask_content(&self) {
        if let Some(content) = &self.content {
            content.ask_unheld(&CrdtRoute::app(FILES_APP, &self.name));
        }
    }

    fn content_waits(&self) -> bool {
        self.content
            .as_ref()
            .is_some_and(|content| content.waits_for_holder(&CrdtRoute::app(FILES_APP, &self.name)))
    }

    fn host_lacks(&self) -> Option<u32> {
        self.workspaces
            .transfers_verified(&self.name)
            .then(|| self.read_host_lacks())
    }

    /// The person the workspace's copy here knows this device as.
    fn acting_as(&self) -> Option<[u8; 32]> {
        self.workspaces
            .read_now(&self.name, |peer| peer.person_of_device(&self.device))
            .and_then(|(_, person)| person)
    }

    /// Why this device's copy will not take the record's own history, when its store said so:
    /// a founding that is not the one its kind and id derives, handed out once for the write it
    /// refused. It is not part of the refusal the write answers with, which an older build reads
    /// as any other: a peer that never noted one lets its folder wait and retry as before.
    fn refused_for_good(&self, chunk: TreeChunk) -> Option<tilo_fs::tree_sync::RefusedWrite> {
        self.workspaces
            .take_refused_for_good(&self.name, &tilo_fs::tree_sync::document_for(chunk))
            .map(|refused| tilo_fs::tree_sync::RefusedWrite {
                why: refused.why,
                founding: refused.founding,
            })
    }

    /// The tree was written again: what its store refused before no longer holds this copy.
    fn forgotten_refused_for_good(&self, chunk: TreeChunk) {
        self.workspaces
            .refused_history_is_written_again(&self.name, &tilo_fs::tree_sync::document_for(chunk));
    }

    /// The folder waits for the workspace until this device takes it in as a member copy:
    /// the same link, kept up or not, whose answers [`Self::answer_now`] reads. A workspace this
    /// device hosts is here from the moment it hosts it.
    fn holds_workspace(&self) -> Option<bool> {
        Some(self.hosted() || self.workspaces.member_link(self.workspace).is_some())
    }
}

/// The copy as the writer of the tree: a record goes out as this device's own write, sealed
/// with the keys of the tree's group where the workspace seals it.
struct Writer {
    copy: Arc<Copy>,
    wakes: tokio::sync::mpsc::UnboundedSender<Wake>,
}

impl tilo_fs::tree_sync::TreeWriter for Writer {
    fn write<'a>(
        &'a mut self,
        chunk: TreeChunk,
        changes: &'a [u8],
    ) -> tilo_fs::tree_sync::WriteFuture<'a> {
        Box::pin(async move {
            let written = write_as_device(&self.copy, chunk, changes).await;
            match &written {
                Ok(()) => {
                    count_until_served(&self.copy, &record_for(&self.copy, chunk));
                }
                // A write the copy does not take waits as one the workspace refused would, rather
                // than going again at every look.
                Err(why) => {
                    let _ = self.wakes.send(Wake::Refused {
                        chunk,
                        reason: why.clone(),
                    });
                }
            }
            written
        })
    }

    fn served(&self, chunks: &[TreeChunk]) -> Option<tilo_fs::tree_sync::Served> {
        served(&self.copy, chunks)
    }
}

/// Resolves once the serving device holds every earlier write of this device's to `chunks` in
/// `copy`, or with why not. A workspace this device hosts kept them in its own store as they
/// were made: that answers at once, so the records that name them go out.
fn served(copy: &Copy, chunks: &[TreeChunk]) -> Option<tilo_fs::tree_sync::Served> {
    if copy.hosted() {
        return Some(Box::pin(std::future::ready(Ok(()))));
    }
    let documents: Vec<String> = chunks
        .iter()
        .map(|chunk| record_for(copy, *chunk))
        .collect();
    let named: Vec<(&str, &str)> = documents
        .iter()
        .map(|document| (FILES_APP, document.as_str()))
        .collect();
    let served = copy.writes.served(&copy.name, &named)?;
    Some(Box::pin(async move {
        match tokio::time::timeout(SERVED_WITHIN, served).await {
            Ok(served) => served.map_err(Refusal::Other),
            Err(_) => Err(Refusal::Unanswered),
        }
    }))
}

/// The record chunk `chunk` of the tree travels as in `copy`: one sealed to readers as the
/// tree's own record lists it, else its own.
fn record_for(copy: &Copy, chunk: TreeChunk) -> String {
    copy.workspaces
        .read_now(&copy.name, |peer| peer.tree_chunk_record(FILES_APP, chunk))
        .map_or_else(
            || tilo_fs::tree_sync::document_for(chunk),
            |(_, record)| record,
        )
}

/// Write `changes` to record `chunk` of the tree in `copy` as this device, through the workspace's
/// store: the write founds the record when the workspace holds none of it.
async fn write_as_device(copy: &Copy, chunk: TreeChunk, changes: &[u8]) -> Result<(), Refusal> {
    copy.writes
        .write(
            &copy.name,
            changes,
            tilo_peer_state::workspace_documents::DocumentWriting {
                app: FILES_APP,
                kind: Some(fs_protocol::tree::TREE_KIND),
                record: &record_for(copy, chunk),
            },
        )
        .await
        .map_err(|refusal| match refusal {
            WriteRefusal::HistoryFull { .. } => Refusal::HistoryFull,
            // Why the workspace refused it, in its own words, a change it refused included: a
            // folder that waits says which rule or which mismatch took the change.
            refusal => Refusal::Other(refusal.to_string()),
        })
}

/// Count a write of this device's to `document` as unserved until the serving device answers
/// for it, or the wait for its word ends: what the tree's status says is still going out.
fn count_until_served(copy: &Copy, document: &str) {
    let Some(served) = copy.writes.served(&copy.name, &[(FILES_APP, document)]) else {
        return;
    };
    let unserved = Arc::clone(&copy.unserved);
    unserved.fetch_add(1, Ordering::Relaxed);
    tokio::spawn(async move {
        let _ = tokio::time::timeout(SERVED_WITHIN, served).await;
        unserved.fetch_sub(1, Ordering::Relaxed);
    });
}

/// Carry the copy's news to the sync as wakes: a write to a record of the tree, the copy catching
/// up with the serving device again, a write of this device's answered, and the answers the opened
/// records can have now. Ends once the sync is gone.
async fn follow(
    copy: Arc<Copy>,
    mut writes: tokio::sync::broadcast::Receiver<crate::workspaces::ResourceWrite>,
    wakes: tokio::sync::mpsc::UnboundedSender<Wake>,
) {
    let mut answered = copy.workspaces.member_writes_answered();
    let mut taken_in = copy.workspaces.holds_changed();
    let policy = PolicyMoves::new();
    let mut caught_up: Option<tokio::sync::watch::Receiver<bool>> = None;
    let mut waiting = copy.content.as_ref().map(|it| it.waiting.subscribe());
    // What the files whose readers changed were last read from: read again only once the
    // governance or the tree's own record moved.
    let mut readers_read: Option<Vec<automerge::ChangeHash>> = None;
    let (mut was_caught_up, mut waited) = (copy.hosted(), false);
    if was_caught_up && wakes.send(Wake::HostReady).is_err() {
        return;
    }
    loop {
        // How much of this folder's content is still going to the holders, read before the wait
        // and told when it moved — a Notified is made before the look, so a move between the two
        // is not missed.
        let moved = copy.workspaces.content_moved();
        let lacks = copy.read_host_lacks();
        // Whether some of this folder's content waits for a device that holds it: the content
        // service says when any workspace's set moved, and each folder tells its own.
        let waits = tilo_fs::tree_sync::TreePeer::content_waits(&*copy);
        if (copy.lacks.lock_recover().replace(lacks) != Some(lacks)
            || std::mem::replace(&mut waited, waits) != waits)
            && wakes.send(Wake::Holders).is_err()
        {
            return;
        }
        // A workspace neither hosted nor taken in as a member copy when the folder opened may be
        // founded here since: a workspace taken in says so, and the folder then stops waiting.
        if !copy.hosted() && caught_up.is_none() && copy.workspaces.hosts_here(copy.workspace).await
        {
            copy.hosted.store(true, Ordering::Release);
        }
        let mut told = Vec::new();
        tokio::select! {
            () = moved => {}
            // A workspace was taken in here: the one this folder waits for may be it.
            taken = taken_in.changed() => if taken.is_err() { return },
            written = writes.recv() => match written {
                Ok(written) => {
                    // A write the store took in is told by the document it keeps the record's
                    // content in.
                    let record = collab_types::store_content_resource(&written.record)
                        .map_or(written.record.as_str(), |(_, id)| id);
                    if written.workspace == copy.name
                        && written.app == FILES_APP
                        && let Some(chunk) = fs_protocol::tree::chunk_of_record(record)
                    {
                        told.push(Wake::Wrote(chunk));
                    }
                }
                // Writes went by unheard: any record may have changed.
                Err(RecvError::Lagged(_)) => told.push(Wake::Moved),
                Err(RecvError::Closed) => return,
            },
            () = changed(&mut caught_up) => {}
            // Some workspace's content came to wait for a device that holds it, or stopped: the
            // next look tells whether this folder's did.
            () = changed(&mut waiting) => {}
            () = copy.asked.notified() => {}
            // Who may read which file moved: a file whose readers changed moves now.
            () = policy.moved() => {}
            _ = answered.changed() => {}
        }
        if caught_up.is_none() {
            // Held as a member copy only once the device took the workspace in.
            caught_up = copy.workspaces.member_caught_up(copy.workspace);
        }
        let now_caught_up = copy.hosted()
            || caught_up
                .as_ref()
                .is_some_and(|caught_up| *caught_up.borrow());
        if now_caught_up && !was_caught_up {
            // Caught up again after its link was made anew: what was answered before it may be
            // older than what the copy holds now, so every record is opened and answered again.
            told.push(Wake::HostReady);
        }
        was_caught_up = now_caught_up;
        let answering = Arc::clone(&copy);
        // An answer may read a record, which waits for the service: off the runtime's workers.
        if let Ok(answers) = tokio::task::spawn_blocking(move || answering.answer_opened()).await {
            told.extend(answers);
        }
        // A file whose readers changed moves where its new readers read: this device moves it
        // when its person may change who reads it.
        let readers_due = tilo_fs::tree_sync::TreePeer::acting_as(&*copy)
            .and_then(|person| {
                copy.workspaces.read_now(&copy.name, |peer| {
                    let basis = peer.tree_readers_basis(FILES_APP);
                    let due = (readers_read.as_ref() != Some(&basis))
                        .then(|| peer.tree_readers_due(FILES_APP, &person, tilo_clock::wall()));
                    (basis, due)
                })
            })
            .map(|(_, read)| read);
        if let Some((basis, due)) = readers_due {
            readers_read = Some(basis);
            if let Some(due) = due.filter(|due| !due.is_empty()) {
                told.push(Wake::Readers(due));
            }
        }
        for wake in told {
            if wakes.send(wake).is_err() {
                return;
            }
        }
        if wakes.is_closed() {
            return;
        }
    }
}

/// A want a read made, forgotten once the read ends however it does: content nobody waits for
/// any more holds no folder waiting for a device that holds it. Its `order` says which want
/// that was, so a read ending never forgets a want another read made since.
struct Asked(Arc<RouteContent>, CrdtRoute, String, Option<u64>);

impl Drop for Asked {
    fn drop(&mut self) {
        if let Some(order) = self.3 {
            self.0.forget(&self.1, &self.2, order);
        }
    }
}

/// Wakes the files' follower when the workspaces' governance moves, which decides who reads
/// each file: a build without the device's keys decides nothing for others, and never wakes.
struct PolicyMoves {
    #[cfg(feature = "device-keys")]
    watch: tilo_identity::policy_change::Watch,
    #[cfg(feature = "device-keys")]
    moved: Arc<tokio::sync::Notify>,
}

impl PolicyMoves {
    fn new() -> Self {
        #[cfg(feature = "device-keys")]
        {
            let moved = Arc::new(tokio::sync::Notify::new());
            let wake = Arc::clone(&moved);
            Self {
                watch: tilo_identity::policy_change::Watch::new(move || wake.notify_one()),
                moved,
            }
        }
        #[cfg(not(feature = "device-keys"))]
        Self {}
    }

    /// Resolves at the next move of the governance after this is asked.
    async fn moved(&self) {
        #[cfg(feature = "device-keys")]
        {
            self.watch.arm();
            self.moved.notified().await;
        }
        #[cfg(not(feature = "device-keys"))]
        std::future::pending::<()>().await;
    }
}

/// Once what is `watched` changes; never while there is none to follow, or once it ended.
async fn changed<T: Send + Sync>(watched: &mut Option<tokio::sync::watch::Receiver<T>>) {
    match watched {
        Some(receiver) => {
            if receiver.changed().await.is_err() {
                *watched = None;
                std::future::pending::<()>().await;
            }
        }
        None => std::future::pending().await,
    }
}

/// A device's content store as the service's shelf: the bytes of the files of the
/// workspaces it keeps folders of, and nothing of any other app's records.
pub struct StoreShelf(pub Arc<tilo_fs::ContentStore>);

impl StoreShelf {
    /// Run `work` on the store from a thread of its own: the service asks from its own tasks,
    /// and the store is never read by blocking a runtime worker on another runtime.
    fn on_store<T: Send>(
        &self,
        work: impl FnOnce(Arc<tilo_fs::ContentStore>) -> futures::future::BoxFuture<'static, T> + Send,
    ) -> Option<T> {
        let store = Arc::clone(&self.0);
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .ok()?;
                    Some(runtime.block_on(work(store)))
                })
                .join()
                .ok()
                .flatten()
        })
    }
}

impl ContentShelf for StoreShelf {
    fn read(&self, scope: &ContentScope, hash: &str) -> Option<Vec<u8>> {
        if scope.app != FILES_APP {
            return None;
        }
        let hash: Hash = hash.parse().ok()?;
        // Asked once for each blob a holder lacks: a read of a few kilobytes, done here rather
        // than on a thread and runtime of its own.
        self.0.local_now(hash).map(|bytes| bytes.to_vec())
    }

    fn keep_file(
        &self,
        scope: &ContentScope,
        hash: &str,
        path: &std::path::Path,
        size: u64,
    ) -> Result<(), String> {
        if scope.app != FILES_APP {
            return Err("this device keeps only the bytes of the workspaces' files".to_owned());
        }
        let hash: Hash = hash
            .parse()
            .map_err(|_| "not a content address".to_owned())?;
        let owned = path.to_owned();
        let kept = self
            .on_store(move |store| {
                Box::pin(async move {
                    store
                        .ingest_file(&owned)
                        .await
                        .map_err(|error| error.to_string())
                })
            })
            .ok_or_else(|| "the content store could not be reached".to_owned())??;
        if kept == hash && std::fs::metadata(path).is_ok_and(|file| file.len() == size) {
            Ok(())
        } else {
            Err("the store kept other content than the file's address names".to_owned())
        }
    }

    fn keep(&self, scope: &ContentScope, hash: &str, bytes: &[u8]) -> Result<(), String> {
        if scope.app != FILES_APP {
            return Err("this device keeps only the bytes of the workspaces' files".to_owned());
        }
        let hash: Hash = hash
            .parse()
            .map_err(|_| "not a content address".to_owned())?;
        self.0
            .store_fetched_now(hash, Bytes::copy_from_slice(bytes))
            .map_err(|error| error.to_string())
    }
}

/// One workspace's files as the source of the bytes this device lacks: asked of the device
/// serving the workspace, through the service's record content.
pub struct WorkspaceSource {
    content: Arc<RouteContent>,
    route: CrdtRoute,
    /// How long a read waits for content the workspace is asked for.
    wait: Duration,
    /// Set when the caller stops the read: a wait on a chunk no device holds ends at once.
    stop: Option<tokio::sync::watch::Receiver<bool>>,
}

impl WorkspaceSource {
    #[must_use]
    pub fn new(content: Arc<RouteContent>, workspace: &str, wait: Duration) -> Self {
        Self {
            content,
            route: CrdtRoute::app(FILES_APP, workspace),
            wait,
            stop: None,
        }
    }

    /// Stop waiting for a chunk as soon as `stop` says the caller gave up.
    #[must_use]
    pub fn stopping(mut self, stop: tokio::sync::watch::Receiver<bool>) -> Self {
        self.stop = Some(stop);
        self
    }
}

impl ContentSource for WorkspaceSource {
    fn fetch(&self, hash: Hash) -> futures::future::BoxFuture<'static, Option<Bytes>> {
        let (content, route, wait, stop) = (
            Arc::clone(&self.content),
            self.route.clone(),
            self.wait,
            self.stop.clone(),
        );
        Box::pin(async move {
            let hash = hash.to_hex();
            // Subscribed before the want goes out: an answer that comes at once is heard.
            let mut news = content.subscribe(&route);
            let order = {
                let (content, route, hash) = (Arc::clone(&content), route.clone(), hash.clone());
                tokio::task::spawn_blocking(move || content.want(&route, &hash))
                    .await
                    .ok()?
            };
            // Nobody waits for this content any more once the read ends, however it ends: the
            // folder then says no file waits for a device that holds it.
            let _waiting = Asked(Arc::clone(&content), route.clone(), hash.clone(), order);
            let waited = tokio::time::timeout(wait, async {
                while let Some(news) = news.recv().await {
                    if news.hash != hash {
                        continue;
                    }
                    match news.state {
                        ContentState::Resolved => return Some(Bytes::from(news.bytes)),
                        ContentState::Unavailable => return None,
                        _ => {}
                    }
                }
                None
            });
            match stop {
                Some(mut stop) => tokio::select! {
                    fetched = waited => fetched.ok().flatten(),
                    _ = stop.changed() => None,
                },
                None => waited.await.ok().flatten(),
            }
        })
    }
}
