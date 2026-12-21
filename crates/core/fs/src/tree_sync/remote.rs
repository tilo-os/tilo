//! A tree sync whose peer is this device's workspace service, in another process.
//!
//! The device daemon holds the device's one workspace service; the files daemon that mounts a
//! workspace is a process of its own. The device daemon serves the service's side of a tree sync
//! (its reads, its writes as this device, the serving device's word that it holds them, and what
//! changed) on a socket, to processes of its own account, and only for the Files resources of the
//! workspace the files daemon names. [`start`] is the files daemon's side: the same [`TreeSync`]
//! every folder runs, with the socket as its peer.
//!
//! The same connection carries everything else the daemon needs of the workspace, so the daemon
//! opens nothing else to reach it:
//!
//! - the bytes of files this device lacks, asked of the workspace by the session's record
//!   content ([`Service::source`]), and the bytes the session's content asks of this device's
//!   store, which is the one store a device keeps file bytes in;
//! - each version written through the mount ([`Service::written`]), which the session pushes to
//!   the device serving the workspace;
//! - the tree's content keys, as the session's identity hands them to the Files endpoint
//!   ([`Service::keys`]);
//! - who may read and write which of the tree's folders, as the session decides it from the
//!   workspace's signed member list, told again the moment that list changes
//!   ([`Service::access`]).
//!
//! The connection comes and goes with the device daemon. While it is down, reads and writes fail
//! and the sync waits as it waits for any peer that cannot be reached. The daemon binds the socket
//! once it serves, so the socket appearing is its word that it is ready: the files daemon dials
//! when it appears, and again each time the daemon binds it anew, and opens every part of the
//! tree again. It also dials again on its own while no connection is up, because a socket bound
//! after the files daemon started may appear without an event reaching it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use fs_protocol::TreeChunk;
use serde::{Deserialize, Serialize};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::DocumentAnswer;
use tokio::sync::{mpsc, oneshot};

use super::{
    Config, FILES_APP, Reading, Records, Served, Status, TreePeer, TreeSync, TreeWriter, Wake,
    WriteFuture,
};

/// The frames both sides send: a little-endian `u32` length, then one postcard value. A whole
/// part read can be large; this bounds what either side takes.
pub const FRAMING: wire_frame::Framing = wire_frame::Framing::little_endian(64 << 20);

/// The folder protocol this build speaks, said in the hello: a mount and the files service it
/// reads through are the same build, and two of different builds refuse each other rather than
/// read each other's frames in a layout neither meant. A change to any frame both sides send
/// moves it.
pub const WIRE: u32 = 3;

/// What the daemon asks the session.
#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    /// The first frame: the workspace whose tree this connection syncs, as a build before
    /// [`Ask::HelloAt`] names it.
    Hello { workspace: String },
    /// Part `resource` of the tree whole, or what changed after `since`.
    Read {
        id: u64,
        resource: String,
        since: Option<Vec<[u8; 32]>>,
    },
    /// Open part `chunk`: the session answers what the workspace has of it.
    Open(TreeChunk),
    /// Write `changes` to part `chunk` as this device.
    Write {
        id: u64,
        chunk: TreeChunk,
        changes: Vec<u8>,
    },
    /// Answer once the serving device holds every earlier write to `chunks`.
    Served { id: u64, chunks: Vec<TreeChunk> },
    /// Ask the workspace again for file content whose answer stalled.
    ReaskContent,
    /// The bytes named `hash`, which this device lacks.
    Want { id: u64, hash: [u8; 32] },
    /// The content keys of `workspace`'s tree.
    Keys { id: u64, workspace: String },
    /// The answer to [`Told::Lend`]: the bytes this device keeps under that hash, if any.
    Lent { id: u64, bytes: Option<Vec<u8>> },
    /// Where the folder stands now, which the session shows: said when it changes, and on each
    /// connection.
    Status(super::Status),
    /// Which workspace this device's session shows: the one whose files its mount serves. Asked
    /// before the first [`Ask::Hello`], and told again whenever the session shows another.
    Shown,
    /// File `file` (its inode in the mount) now holds `version`, written through the mount: the
    /// session pushes it to the device serving the workspace, reading its bytes from this
    /// mount's store, which is the only place they are until that device keeps them.
    Wrote { file: u64, version: [u8; 32] },
    /// This mount is done with the workspace for good: it is unmounted, or the person left the
    /// workspace. What it showed of the folder goes from this device, rather than waiting for a
    /// link that will not come.
    Goodbye { id: u64 },
    /// The first frame: the workspace whose tree this connection syncs, and the folder protocol
    /// this build speaks ([`WIRE`]), which the service refuses when it speaks another.
    HelloAt { workspace: String, wire: u32 },
    /// Which app the daemon started in this tree's workspace for this process.
    HostedApp { id: u64, pid: u32 },
}

/// What the session tells the daemon.
#[derive(Debug, Serialize, Deserialize)]
pub enum Told {
    /// The connection is refused, and why.
    Refused(String),
    Read {
        id: u64,
        reading: Result<Reading, String>,
    },
    Written {
        id: u64,
        written: Result<(), super::Refusal>,
    },
    Served {
        id: u64,
        served: Result<(), super::Refusal>,
    },
    /// What the service has now: the parts of the tree it has anything of, among those
    /// this connection named, how many of this device's writes it still keeps, whether this
    /// device holds the workspace, how many blobs of its content its holders lack, and whether
    /// some of it waits for a device that holds it.
    Peer {
        holds: Vec<TreeChunk>,
        pending: u64,
        workspace: bool,
        lacks: Option<u32>,
        /// Some of the files' content waits for a device that holds it.
        waits: bool,
    },
    Wake(Wake),
    /// The answer to [`Ask::Want`]: the bytes, checked against their hash before they are kept,
    /// or none when the workspace did not hand them over.
    Content {
        id: u64,
        bytes: Option<Vec<u8>>,
    },
    /// The answer to [`Ask::Keys`]: the keys' encoding, or why they are not handed over.
    Keys {
        id: u64,
        keys: Result<Vec<u8>, String>,
    },
    /// Who may read and write the tree's folders now: the capability list (JSON) the mount
    /// enforces, replacing the one it was told before.
    Access(String),
    /// The bytes this device keeps under `hash`, for the workspace's record content.
    Lend {
        id: u64,
        hash: [u8; 32],
    },
    /// Keep `bytes` under their hash in this device's store: content the session's record
    /// content received for the tree, or kept before this store was the one.
    Keep {
        bytes: Vec<u8>,
    },
    /// The workspace this device's session shows, as its daemon keeps it: the mount serves this
    /// one's files, and opens its tree once it is named.
    Shown(Option<String>),
    /// The answer to [`Ask::Goodbye`]: the daemon took the mount's word that it is done with the
    /// workspace.
    Goodbye {
        id: u64,
    },
    /// The connection is refused for the folder protocol it speaks: `ours` is the version this
    /// device's files service speaks, `theirs` the one the mount named, and none for a build
    /// that named none.
    Unsupported {
        ours: u32,
        theirs: Option<u32>,
    },
    /// The policy of the workspace the session shows, with its id (JSON): what the apps the
    /// device hosts are decided by on the mount ([`crate::admission::ToldPolicy`]).
    Policy(String),
    /// A live launch in this workspace, or none. Never a file permission.
    HostedApp {
        id: u64,
        app: Option<String>,
    },
}

/// Hold `workspace`'s tree, kept in `kept_at` between runs, as the device whose key is `device`
/// (of person `person`), with the session's service on `socket` as its peer; its file bytes
/// are kept in `content`. The [`Service`] is the rest of what the connection carries.
///
/// # Errors
/// The kept namespace cannot be read.
pub async fn start(
    socket: PathBuf,
    workspace: String,
    (device, person): ([u8; 32], [u8; 32]),
    kept_at: PathBuf,
    content: Arc<crate::ContentStore>,
    path: PathBuf,
) -> std::io::Result<(TreeSync, Service)> {
    let service = link(socket, (device, person), content);
    let tree = service.attach(workspace, kept_at, None, None, path).await?;
    Ok((tree, service))
}

/// Dial the device daemon at `socket` as the device whose key is `device` (of person `person`),
/// and keep the connection up: what the session says of this device's workspaces reaches the
/// [`Service`] from now on, and a tree opens on it with [`Service::attach`] once the workspace
/// this device's session shows is named. Its file bytes are kept in `content`.
#[must_use]
pub fn link(
    socket: PathBuf,
    (device, person): ([u8; 32], [u8; 32]),
    content: Arc<crate::ContentStore>,
) -> Service {
    let link = Arc::new(Link::new(None, Arc::clone(&content)));
    let (wakes, wake_events) = mpsc::unbounded_channel();
    tokio::spawn(keep_linked(Arc::clone(&link), socket, wakes));
    Service {
        link,
        wake_events: Arc::new(Mutex::new(Some(wake_events))),
        device,
        person,
        content,
    }
}

/// A kept tree always enforces the session's authority. An explicit file also keeps
/// the list between runs. Only a standalone tree can have neither source.
#[must_use]
pub fn mount_acl(
    service: Option<&Service>,
    file: Option<&crate::CapabilityFile>,
) -> Option<(crate::AclHandle, crate::IdentityKey)> {
    if let Some(file) = file {
        return Some((file.handle(), file.identity()));
    }
    let service = service?;
    let acl = service
        .link
        .mount
        .get_or_init(|| crate::AclHandle::new(crate::WorkspaceAcl::new()));
    service
        .link
        .apply_access(service.link.access.borrow().as_deref());
    Some((acl.clone(), service.person))
}

/// Tell the session where the folder stands each time that changes, until the sync is gone: with
/// the mount it stands at, which is the place a file manager shows the workspace by.
async fn tell_status(
    link: Arc<Link>,
    mut changes: tokio::sync::watch::Receiver<Status>,
    path: PathBuf,
) {
    let path = path.display().to_string();
    loop {
        let now = changes.borrow_and_update().clone();
        let now = Status {
            path: path.clone(),
            ..now
        };
        *link.shown.lock_recover() = Some(now.clone());
        link.send(Ask::Status(now));
        if changes.changed().await.is_err() {
            return;
        }
    }
}

/// What the session's connection carries beside the tree: file bytes, keys and access.
#[derive(Clone)]
pub struct Service {
    link: Arc<Link>,
    /// The wakes the attached tree takes, once one is.
    wake_events: Arc<Mutex<Option<mpsc::UnboundedReceiver<Wake>>>>,
    device: [u8; 32],
    person: [u8; 32],
    content: Arc<crate::ContentStore>,
}

impl Service {
    /// Open the tree of `workspace`, kept in `kept_at` (or in `kept` when a mount keeps it
    /// already), on this service's connection: [`start`] for a tree whose workspace is known
    /// before it is dialed.
    ///
    /// `fill`, when named, is the namespace a mount serves before the workspace is known: the
    /// tree's documents replace what it holds, and the mount and the sync share it from then on.
    ///
    /// # Errors
    /// The kept namespace cannot be read, or the tree was attached already.
    pub async fn attach(
        &self,
        workspace: String,
        kept_at: PathBuf,
        fill: Option<Arc<Mutex<crate::namespace::Namespace>>>,
        kept: Option<Arc<crate::kept_documents::KeptDocuments>>,
        path: PathBuf,
    ) -> std::io::Result<TreeSync> {
        *self.link.workspace.lock_recover() = Some(workspace.clone());
        // Kept for the connection's wait if none waits just now, which reads the workspace first
        // and names it at once.
        self.link.chosen.notify_one();
        let wake_events = self
            .wake_events
            .lock_recover()
            .take()
            .ok_or_else(|| std::io::Error::other("this session's tree was attached already"))?;
        let tree = TreeSync::start(Config {
            workspace: workspace.clone(),
            device: self.device,
            person: Some(self.person),
            kept_at,
            documents: Arc::new(Remote(Arc::clone(&self.link))),
            writer: Box::new(Remote(Arc::clone(&self.link))),
            peer: Arc::new(Remote(Arc::clone(&self.link))),
            content: Some(Arc::clone(&self.content)),
            wakes: wake_events,
            kept,
            fill,
        })
        .await?;
        // A list can arrive during attach. Only the opened tree may use it, never
        // the placeholder namespace it replaces.
        self.link.attached.get_or_init(|| (workspace, self.person));
        self.link.apply_access(self.link.access.borrow().as_deref());
        tokio::spawn(tell_status(
            Arc::clone(&self.link),
            tree.status_changes(),
            path,
        ));
        Ok(tree)
    }

    /// The workspace this device's session shows, as its daemon said last: `None` until it says
    /// one, and each change after.
    #[must_use]
    pub fn shown(&self) -> tokio::sync::watch::Receiver<Option<String>> {
        self.link.shown_workspace.subscribe()
    }

    /// The workspace as the source of the bytes this device lacks.
    #[must_use]
    pub fn source(&self) -> Arc<dyn crate::hydration::ContentSource> {
        Arc::new(Remote(Arc::clone(&self.link)))
    }

    /// The content keys of `workspace`'s tree, as the session hands them to this Files endpoint.
    ///
    /// # Errors
    /// The session is not reachable, or refused the keys.
    pub async fn keys(
        &self,
        workspace: collab_types::WorkspaceId,
    ) -> anyhow::Result<key_group::ContentKeys> {
        let told = self
            .link
            .ask(|id| Ask::Keys {
                id,
                workspace: workspace.to_string(),
            })
            .ok_or_else(|| anyhow::anyhow!(UNREACHABLE))?;
        match told.await {
            Ok(Told::Keys {
                keys: Ok(bytes), ..
            }) => {
                let bytes = zeroize::Zeroizing::new(bytes);
                Ok(key_group::ContentKeys::from_bytes(&bytes)?)
            }
            Ok(Told::Keys { keys: Err(why), .. }) => Err(anyhow::anyhow!(why)),
            _ => Err(anyhow::anyhow!(UNREACHABLE)),
        }
    }

    /// What is told each version written through the mount ([`crate::QuickFS::with_written_content`]):
    /// the session, which pushes it to the device serving the workspace. A version written while
    /// the session is away is said once it is back, only each file's newest.
    #[must_use]
    pub fn written(&self) -> Arc<crate::WrittenContent> {
        let link = Arc::clone(&self.link);
        Arc::new(move |file, version| link.wrote(file, *version.as_bytes()))
    }

    /// The capability list (JSON) the session last said the mount enforces: `None` until it said
    /// one on this connection.
    #[must_use]
    pub fn access(&self) -> tokio::sync::watch::Receiver<Option<String>> {
        self.link.access.subscribe()
    }

    /// The policy of the workspace the session shows, as the session tells it: what the apps
    /// the device hosts are decided by on the mount.
    #[must_use]
    pub fn policy(&self) -> Arc<crate::admission::ToldPolicy> {
        Arc::clone(&self.link.policy)
    }

    /// Ask the device which app a process runs now. A spare can acquire a
    /// launch after it starts, so its process id alone is never a cached answer.
    pub async fn hosted_app(&self, pid: u32) -> Option<String> {
        let mut request = 0;
        let answer = self.link.ask(|id| {
            request = id;
            Ask::HostedApp { id, pid }
        })?;
        if let Ok(Ok(Told::HostedApp { app, .. })) =
            tokio::time::timeout(Duration::from_secs(2), answer).await
        {
            app
        } else {
            self.link.waiting.lock_recover().remove(&request);
            None
        }
    }

    /// Say that this mount is done with the workspace for good (it is unmounted, or the person
    /// left the workspace), and wait until the device daemon took the word: the folder this mount
    /// showed leaves the device's published folders rather than waiting for a link that will not
    /// come. A daemon that is not reachable hears nothing, and its folder waits as any lost
    /// connection's does.
    pub async fn goodbye(&self) {
        if let Some(told) = self.link.ask(|id| Ask::Goodbye { id }) {
            let _ = tokio::time::timeout(GOODBYE_WITHIN, told).await;
        }
        self.link.finished();
    }
}

/// How long saying goodbye waits for the device daemon to take the word.
const GOODBYE_WITHIN: Duration = Duration::from_secs(2);

/// What the session said of the tree's parts, as the sync asks it without waiting.
#[derive(Default)]
struct PeerState {
    answers: BTreeMap<TreeChunk, Option<DocumentAnswer>>,
    holds: BTreeSet<TreeChunk>,
    pending: usize,
    /// Whether this device holds the workspace, as the session last said: `None` before it
    /// said.
    workspace: Option<bool>,
    /// How many blobs of the workspace's content its holders lack, as the session last said.
    lacks: Option<u32>,
    /// Whether some of the files' content waits for a device that holds it, as it last said.
    waits: bool,
}

/// The connection to the session, while there is one.
struct Link {
    /// The workspace whose tree this connection syncs, once it is known: a mount whose session
    /// shows none yet waits for one.
    workspace: Mutex<Option<String>>,
    /// Told when a workspace is named, so a connection waiting to say [`Ask::Hello`] says it.
    chosen: tokio::sync::Notify,
    out: Mutex<Option<mpsc::UnboundedSender<Ask>>>,
    waiting: Mutex<BTreeMap<u64, oneshot::Sender<Told>>>,
    next: AtomicU64,
    state: Mutex<PeerState>,
    /// This device's store of file bytes, which the session's record content reads and keeps.
    store: Arc<crate::ContentStore>,
    /// The live list for a session mount with no file, and the tree it actually opened.
    mount: OnceLock<crate::AclHandle>,
    attached: OnceLock<(String, crate::IdentityKey)>,
    /// A reader aborted on disconnect may still finish a frame. Only a reader of
    /// the current connection may install its list.
    access_epoch: AtomicU64,
    /// The access the session said last.
    access: tokio::sync::watch::Sender<Option<String>>,
    /// The policy of the workspace the session shows, as the session said it last.
    policy: Arc<crate::admission::ToldPolicy>,
    /// Where the folder stood when it last said: what a new connection says first.
    shown: Mutex<Option<Status>>,
    /// The workspace this device's session shows, as its daemon said last.
    shown_workspace: tokio::sync::watch::Sender<Option<String>>,
    /// The newest version of each file written while there was no connection to say it on: said
    /// as the next one starts.
    unsaid: Mutex<BTreeMap<u64, [u8; 32]>>,
    /// This mount said goodbye: it links no more.
    done: AtomicBool,
    /// This device's files service refused this mount's folder protocol: the same build answers
    /// no differently, so the mount waits for one bound anew rather than for the clock.
    unsupported: AtomicBool,
}

/// What a sync is told when the session is not reachable.
const UNREACHABLE: &str = "the session serving this device's workspaces is not reachable";

impl Link {
    /// A link not connected yet, for `workspace`'s tree once one is named, keeping file bytes in
    /// `store`.
    fn new(workspace: Option<String>, store: Arc<crate::ContentStore>) -> Self {
        Self {
            workspace: Mutex::new(workspace),
            chosen: tokio::sync::Notify::new(),
            out: Mutex::new(None),
            waiting: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(0),
            state: Mutex::new(PeerState::default()),
            store,
            mount: OnceLock::new(),
            attached: OnceLock::new(),
            access_epoch: AtomicU64::new(0),
            access: tokio::sync::watch::channel(None).0,
            policy: Arc::default(),
            shown: Mutex::new(None),
            shown_workspace: tokio::sync::watch::channel(None).0,
            unsaid: Mutex::new(BTreeMap::new()),
            done: AtomicBool::new(false),
            unsupported: AtomicBool::new(false),
        }
    }

    /// The workspace this connection syncs, for a log line: the one named once the session's
    /// is known.
    fn named(&self) -> String {
        self.workspace
            .lock_recover()
            .clone()
            .unwrap_or_else(|| "no workspace yet".to_owned())
    }

    fn send(&self, ask: Ask) -> bool {
        self.out
            .lock_recover()
            .as_ref()
            .is_some_and(|out| out.send(ask).is_ok())
    }

    /// Say that `file` now holds `version`, or keep it to say on the next connection.
    fn wrote(&self, file: u64, version: [u8; 32]) {
        let mut unsaid = self.unsaid.lock_recover();
        if !self.send(Ask::Wrote { file, version }) {
            unsaid.insert(file, version);
        }
    }

    /// Say on `out` from now on, first what was written while there was no connection.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the unsaid versions stay locked until `out` is the connection, or a version written meanwhile would be kept for a connection that already started"
    )]
    fn connected(&self, out: mpsc::UnboundedSender<Ask>) {
        let mut unsaid = self.unsaid.lock_recover();
        for (file, version) in std::mem::take(&mut *unsaid) {
            let _ = out.send(Ask::Wrote { file, version });
        }
        *self.out.lock_recover() = Some(out);
    }

    /// Send the ask `make` builds and the answer it waits for; `None` while there is no
    /// connection.
    fn ask(&self, make: impl FnOnce(u64) -> Ask) -> Option<oneshot::Receiver<Told>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tell, told) = oneshot::channel();
        self.waiting.lock_recover().insert(id, tell);
        if self.send(make(id)) {
            Some(told)
        } else {
            self.waiting.lock_recover().remove(&id);
            None
        }
    }

    /// Run under the access watch's read or write lock, so installing the first list
    /// cannot race a replacement or the loss of the connection.
    fn apply_access(&self, list: Option<&str>) {
        if let (Some(acl), Some((workspace, person))) = (self.mount.get(), self.attached.get()) {
            acl.replace(crate::caps_file::session_acl(list, workspace, *person));
        }
    }

    /// Take one answer or state of the session's: `false` once the sync is gone.
    fn take(
        &self,
        told: Told,
        wakes: &mpsc::UnboundedSender<Wake>,
        epoch: u64,
    ) -> Result<bool, String> {
        let id = match &told {
            Told::Refused(why) => return Err(why.clone()),
            // This device's files service speaks another folder protocol: dialling again on a
            // clock reaches the same build, so the mount waits for one bound anew instead.
            Told::Unsupported { ours, theirs } => {
                self.unsupported.store(true, Ordering::SeqCst);
                return Err(format!(
                    "this computer's files service speaks folder protocol {ours}, and this folder's mount speaks {}; restart this computer so both run the same build",
                    theirs.map_or_else(
                        || "a protocol from before this one".to_owned(),
                        |it| format!("folder protocol {it}")
                    )
                ));
            }
            Told::Peer {
                holds,
                pending,
                workspace,
                lacks,
                waits,
            } => {
                let holds = holds.iter().copied().collect();
                let pending = usize::try_from(*pending).unwrap_or(usize::MAX);
                let mut state = self.state.lock_recover();
                state.holds = holds;
                state.pending = pending;
                let arrived = state.workspace != Some(*workspace);
                state.workspace = Some(*workspace);
                // Word of what the devices keep moved what the folder says of itself, and what
                // it asks for again: a wake of its own, never a record read for it.
                let keepers = (state.lacks, state.waits) != (*lacks, *waits);
                (state.lacks, state.waits) = (*lacks, *waits);
                drop(state);
                // The workspace came to this device: the tree is read again from the start, as
                // on a connection that just opened, and the folder stops waiting at once.
                if arrived {
                    let _ = wakes.send(Wake::HostReady);
                } else if keepers {
                    let _ = wakes.send(Wake::Holders);
                }
                return Ok(!wakes.is_closed());
            }
            Told::Wake(_) => return Ok(true),
            Told::Access(capabilities) => {
                self.access.send_modify(|current| {
                    if self.done.load(Ordering::SeqCst)
                        || self.access_epoch.load(Ordering::SeqCst) != epoch
                    {
                        return;
                    }
                    self.apply_access(Some(capabilities));
                    *current = Some(capabilities.clone());
                });
                return Ok(true);
            }
            Told::Policy(policy) => {
                if let Err(error) = self.policy.told(policy) {
                    tracing::warn!(%error, "the session told no workspace's policy");
                }
                return Ok(true);
            }
            Told::Shown(workspace) => {
                self.shown_workspace.send_replace(workspace.clone());
                return Ok(true);
            }
            Told::Lend { id, hash } => {
                self.lend(*id, *hash);
                return Ok(true);
            }
            Told::Keep { bytes } => {
                self.keep(bytes.clone());
                return Ok(true);
            }
            Told::Read { id, .. }
            | Told::Written { id, .. }
            | Told::Served { id, .. }
            | Told::Content { id, .. }
            | Told::HostedApp { id, .. }
            | Told::Keys { id, .. }
            | Told::Goodbye { id } => *id,
        };
        let waiting = self.waiting.lock_recover().remove(&id);
        if let Some(waiting) = waiting {
            let _ = waiting.send(told);
        }
        Ok(!wakes.is_closed())
    }

    /// Answer the session's ask for the bytes kept here under `hash`.
    fn lend(&self, id: u64, hash: [u8; 32]) {
        let store = Arc::clone(&self.store);
        let out = self.out.lock_recover().clone();
        tokio::spawn(async move {
            let bytes = store
                .local(iroh_blobs::Hash::from_bytes(hash))
                .await
                .map(|bytes| bytes.to_vec());
            if let Some(out) = out {
                let _ = out.send(Ask::Lent { id, bytes });
            }
        });
    }

    /// Keep what the session hands over for the tree, checked against its hash.
    fn keep(&self, bytes: Vec<u8>) {
        let store = Arc::clone(&self.store);
        tokio::spawn(async move {
            let hash = iroh_blobs::Hash::new(&bytes);
            if let Err(error) = store.store_fetched(hash, bytes.into()).await {
                tracing::debug!(%hash, %error, "the session's content for the tree is not kept");
            }
        });
    }

    /// This mount is done with the workspace for good: it links no more, and the connection, if
    /// there is one, ends.
    fn finished(&self) {
        self.done.store(true, Ordering::SeqCst);
        self.lost();
    }

    /// The connection ended: nothing waits for its answers, and what it said is unsaid.
    fn lost(&self) {
        self.access.send_if_modified(|current| {
            self.access_epoch.fetch_add(1, Ordering::SeqCst);
            if current.take().is_none() {
                return false;
            }
            self.apply_access(None);
            true
        });
        *self.out.lock_recover() = None;
        self.waiting.lock_recover().clear();
        let mut state = self.state.lock_recover();
        for answer in state.answers.values_mut() {
            *answer = None;
        }
        state.holds.clear();
        state.pending = 0;
        state.workspace = None;
        state.lacks = None;
        state.waits = false;
    }
}

/// How long the link waits before dialing again after a dial that did not link, and the longest
/// it waits: a daemon that binds its socket late is reached within a second, and one that stays
/// away is not dialed in a busy loop.
const DIAL_AGAIN_FROM: Duration = Duration::from_millis(20);
const DIAL_AGAIN_AT_MOST: Duration = Duration::from_millis(1000);

/// Keep a connection to the device daemon while the sync runs, dialing again until it links: as
/// soon as the daemon binds its socket or binds it anew, and on its own clock meanwhile, because
/// the socket may appear while nothing announces it (the watch may have started before the
/// directory it follows existed, or the daemon may bind it without an event reaching us).
async fn keep_linked(link: Arc<Link>, socket: PathBuf, wakes: mpsc::UnboundedSender<Wake>) {
    let _unlinked = Unlinked(Arc::clone(&link));
    let bound = Arc::new(tokio::sync::Notify::new());
    let watching = {
        let (bound, named) = (Arc::clone(&bound), socket.clone());
        socket.parent().map(|dir| {
            tilo_files::native::watch_presence(
                dir,
                move |path| path == named,
                move || {
                    bound.notify_one();
                },
            )
        })
    };
    let _watching = match watching {
        Some(Ok(watching)) => Some(watching),
        Some(Err(error)) => {
            // A watch that cannot be made only costs the immediate wake: the dialing waits on
            // its own clock too.
            tracing::warn!(workspace = link.named(), %error, socket = %socket.display(), "the files daemon cannot follow the device daemon's socket; it is dialed until it can be reached");
            None
        }
        None => {
            tracing::warn!(workspace = link.named(), socket = %socket.display(), "the device daemon's socket names no directory; it is dialed until it can be reached");
            None
        }
    };
    let mut said: Option<String> = None;
    let mut linked_before = false;
    let mut dial_again = DIAL_AGAIN_FROM;
    loop {
        // The mount said goodbye: nothing of it is dialed again.
        if link.done.load(Ordering::SeqCst) {
            return;
        }
        let dial = tokio::select! {
            dial = linked_once(&link, &socket, &wakes) => dial,
            () = wakes.closed() => Dial { linked: false, ended: Ok(()) },
        };
        link.lost();
        if wakes.is_closed() {
            return;
        }
        if dial.linked {
            // Said once per stretch of being linked, not at every dial after a connection ended.
            // A link that follows a wait says so where the wait was said, so the recovery from a
            // socket bound late is seen in the daemon's log.
            if !linked_before {
                if said.is_some() {
                    tracing::warn!(
                        workspace = link.named(),
                        "the workspace's tree is linked to the device daemon"
                    );
                } else {
                    tracing::info!(
                        workspace = link.named(),
                        "the workspace's tree is linked to the device daemon"
                    );
                }
                linked_before = true;
            }
            dial_again = DIAL_AGAIN_FROM;
            // A connection that linked and then ended is said once, not at every dial after it.
            if let Err(error) = &dial.ended
                && said.as_ref() != Some(error)
            {
                tracing::warn!(workspace = link.named(), %error, "the link to the device daemon ended; it is dialed again");
                said = Some(error.clone());
            }
        } else {
            linked_before = false;
            // The socket is not bound yet: said once, then dialed until it is, not at every
            // attempt.
            if let Err(error) = &dial.ended
                && said.as_ref() != Some(error)
            {
                tracing::warn!(workspace = link.named(), socket = %socket.display(), %error, "waiting for the device daemon to bind its tree socket; the tree is dialed until it does");
                said = Some(error.clone());
            }
        }
        // The files service speaks another folder protocol: the same build answers no
        // differently, so only a socket bound anew is dialled, and it is the person's restart
        // that brings one.
        if link.unsupported.swap(false, Ordering::SeqCst) {
            tokio::select! {
                () = bound.notified() => {}
                () = wakes.closed() => return,
            }
            continue;
        }
        // A presence event wakes the dial at once; the clock wakes it in case none comes.
        let again = tokio::time::sleep(dial_again);
        tokio::pin!(again);
        tokio::select! {
            () = bound.notified() => {}
            () = &mut again => {
                dial_again = dial_again.saturating_mul(2).min(DIAL_AGAIN_AT_MOST);
            }
            () = wakes.closed() => return,
        }
    }
}

/// The connection lost when the task keeping it is dropped, as a stopping runtime drops it: a
/// read waiting for the session's answer then ends at once instead of waiting for good, as does
/// whoever waits for that read (a stopping runtime waits for its blocking tasks).
struct Unlinked(Arc<Link>);

impl Drop for Unlinked {
    fn drop(&mut self) {
        self.0.lost();
    }
}

/// What one dial of the device daemon came to: whether its socket took the connection, and why
/// the connection ended.
struct Dial {
    /// The device daemon's socket was bound and took the connection.
    linked: bool,
    /// Why the connection ended, in anything but the sync stopping.
    ended: Result<(), String>,
}

/// One dial of the device daemon at `socket`: whether its socket took the connection, and the
/// connection until it ends.
async fn linked_once(
    link: &Arc<Link>,
    socket: &std::path::Path,
    wakes: &mpsc::UnboundedSender<Wake>,
) -> Dial {
    let stream = match tilo_files::native::socket::connect(socket)
        .and_then(tilo_files::native::socket::tokio::from_std)
    {
        Ok(stream) => stream,
        Err(error) => {
            return Dial {
                linked: false,
                ended: Err(format!("connect to {}: {error}", socket.display())),
            };
        }
    };
    Dial {
        linked: true,
        ended: served_once(stream, link, wakes).await,
    }
}

/// The connection `stream` to the device daemon, until it ends: the session's side of the sync.
async fn served_once(
    stream: tilo_files::native::socket::tokio::Stream,
    link: &Arc<Link>,
    wakes: &mpsc::UnboundedSender<Wake>,
) -> Result<(), String> {
    let (reader, mut writer) = tokio::io::split(stream);
    // The frames are read on a task of their own, each whole: a read dropped between a frame's
    // length and its body while the sender waits for a workspace, or for an answer, would leave
    // the stream reading an answer as a length.
    let mut reading = FrameReader({
        let (link, wakes) = (Arc::clone(link), mpsc::UnboundedSender::clone(wakes));
        let epoch = link.access_epoch.load(Ordering::SeqCst);
        tokio::spawn(async move { read_tolds(reader, &link, &wakes, epoch).await })
    });
    // Which workspace this device's session shows comes first: the daemon keeps it, and the
    // tree this mount serves can only be opened once the session said one.
    FRAMING
        .write_value_async(&mut writer, &Ask::Shown)
        .await
        .map_err(|error| error.to_string())?;
    loop {
        // Registered before the workspace is read, so a workspace named as the connection
        // starts is never missed between the check and the wait.
        let chosen = link.chosen.notified();
        tokio::pin!(chosen);
        let named = link.workspace.lock_recover().clone();
        if let Some(workspace) = named {
            FRAMING
                .write_value_async(
                    &mut writer,
                    &Ask::HelloAt {
                        workspace,
                        wire: WIRE,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            break;
        }
        tokio::select! {
            () = &mut chosen => {}
            read = &mut reading.0 => {
                read.map_err(|error| error.to_string())??;
                return Ok(());
            }
        }
    }
    let (out, mut outgoing) = mpsc::unbounded_channel();
    let shown = link.shown.lock_recover().clone();
    if let Some(shown) = shown {
        let _ = out.send(Ask::Status(shown));
    }
    link.connected(out);
    // Whatever was opened before is opened again on this connection.
    let _ = wakes.send(Wake::HostReady);
    let sending = async {
        while let Some(ask) = outgoing.recv().await {
            FRAMING
                .write_value_async(&mut writer, &ask)
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    };
    tokio::select! {
        sent = sending => sent,
        read = &mut reading.0 => read.map_err(|error| error.to_string())?,
    }
}

/// The task reading a connection's frames, aborted when the connection ends. Its half of the
/// stream is what keeps the socket open: left to itself, a link that ended would leave the device
/// daemon reading a connection that is still there, and it would never see the folder lost.
struct FrameReader(tokio::task::JoinHandle<Result<(), String>>);

impl Drop for FrameReader {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Take every answer the session sends on `reader` until the connection ends: each frame whole,
/// on a task of its own.
async fn read_tolds(
    mut reader: tokio::io::ReadHalf<tilo_files::native::socket::tokio::Stream>,
    link: &Arc<Link>,
    wakes: &mpsc::UnboundedSender<Wake>,
    epoch: u64,
) -> Result<(), String> {
    loop {
        let told = FRAMING
            .read_value_async::<_, Told>(&mut reader)
            .await
            .map_err(|error| error.to_string())?;
        let Some(told) = told else {
            // The sender may be waiting for the workspace this connection never named: it is
            // told the connection ended, and dials again.
            link.chosen.notify_one();
            return Err("the session closed the connection".to_owned());
        };
        if let Told::Wake(wake) = told {
            if let Wake::Opened { chunk, answer } = &wake {
                link.state
                    .lock_recover()
                    .answers
                    .insert(*chunk, Some(*answer));
            }
            if wakes.send(wake).is_err() {
                return Ok(());
            }
        } else if !link.take(told, wakes, epoch)? {
            return Ok(());
        }
    }
}

/// The session's service, as the sync's reader, writer and peer.
struct Remote(Arc<Link>);

impl Records for Remote {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<Reading, String> {
        let synced = self.0.named();
        if workspace != synced || app != FILES_APP {
            return Err(format!(
                "this connection syncs {synced}'s tree, not {app}'s resources of {workspace}"
            ));
        }
        let told = self
            .0
            .ask(|id| Ask::Read {
                id,
                resource: document.to_owned(),
                since: since.map(<[_]>::to_vec),
            })
            .ok_or(UNREACHABLE)?;
        match told.blocking_recv() {
            Ok(Told::Read { reading, .. }) => reading,
            _ => Err(UNREACHABLE.to_owned()),
        }
    }
}

impl TreePeer for Remote {
    fn open(&self, chunk: TreeChunk) {
        self.0.state.lock_recover().answers.insert(chunk, None);
        self.0.send(Ask::Open(chunk));
    }

    fn answer(&self, chunk: TreeChunk) -> Option<DocumentAnswer> {
        self.0
            .state
            .lock_recover()
            .answers
            .get(&chunk)
            .copied()
            .flatten()
    }

    fn holds(&self, chunk: TreeChunk) -> bool {
        self.0.state.lock_recover().holds.contains(&chunk)
    }

    /// A write is in the service, and read back, once the session answered it.
    fn holding(&self, _chunk: TreeChunk) -> bool {
        false
    }

    fn pending(&self) -> usize {
        self.0.state.lock_recover().pending
    }

    fn reask_content(&self) {
        self.0.send(Ask::ReaskContent);
    }

    fn holds_workspace(&self) -> Option<bool> {
        self.0.state.lock_recover().workspace
    }

    fn host_lacks(&self) -> Option<u32> {
        self.0.state.lock_recover().lacks
    }

    fn content_waits(&self) -> bool {
        self.0.state.lock_recover().waits
    }
}

impl crate::hydration::ContentSource for Remote {
    fn fetch(
        &self,
        hash: iroh_blobs::Hash,
    ) -> futures_util::future::BoxFuture<'static, Option<bytes::Bytes>> {
        let told = self.0.ask(|id| Ask::Want {
            id,
            hash: *hash.as_bytes(),
        });
        Box::pin(async move {
            match told?.await {
                Ok(Told::Content {
                    bytes: Some(bytes), ..
                }) => Some(bytes.into()),
                _ => None,
            }
        })
    }
}

impl TreeWriter for Remote {
    fn write<'a>(&'a mut self, chunk: TreeChunk, changes: &'a [u8]) -> WriteFuture<'a> {
        let told = self.0.ask(|id| Ask::Write {
            id,
            chunk,
            changes: changes.to_vec(),
        });
        Box::pin(async move {
            match told {
                Some(told) => match told.await {
                    Ok(Told::Written { written, .. }) => written,
                    _ => Err(UNREACHABLE.to_owned().into()),
                },
                None => Err(UNREACHABLE.to_owned().into()),
            }
        })
    }

    fn served(&self, chunks: &[TreeChunk]) -> Option<Served> {
        let told = self.0.ask(|id| Ask::Served {
            id,
            chunks: chunks.to_vec(),
        });
        Some(Box::pin(async move {
            match told {
                Some(told) => match told.await {
                    Ok(Told::Served { served, .. }) => served,
                    _ => Err(UNREACHABLE.to_owned().into()),
                },
                None => Err(UNREACHABLE.to_owned().into()),
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The files daemon dials the device daemon once its socket appears, and again each time the
    /// daemon binds it anew after a connection ended: on the daemon's word, never on a timer.
    #[test]
    fn the_sync_dials_each_time_the_daemon_binds_its_socket() {
        const WITHIN: Duration = Duration::from_secs(10);
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("tree.sock");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let store = runtime
            .block_on(crate::ContentStore::open(dir.path().join("content")))
            .unwrap();
        let link = Arc::new(Link::new(Some("studio".to_owned()), Arc::new(store)));
        let (wakes, _wake_events) = mpsc::unbounded_channel();
        // Started before the daemon serves: nothing to dial yet.
        runtime.spawn(keep_linked(Arc::clone(&link), socket.clone(), wakes));
        for serving in ["its start", "its restart"] {
            let _ = std::fs::remove_file(&socket);
            let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
            let (said, hello) = std::sync::mpsc::channel();
            let daemon = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                // The workspace the session shows is asked before the tree's workspace is named.
                assert!(matches!(
                    FRAMING.read_value::<_, Ask>(&mut stream).unwrap(),
                    Some(Ask::Shown)
                ));
                let _ = said.send(FRAMING.read_value::<_, Ask>(&mut stream).unwrap());
            });
            let first = hello
                .recv_timeout(WITHIN)
                .unwrap_or_else(|_| panic!("the sync dials the daemon after {serving}"));
            assert!(
                matches!(
                    first,
                    Some(Ask::HelloAt {
                        wire: super::WIRE,
                        ref workspace,
                    }) if workspace == "studio"
                ),
                "{first:?}"
            );
            // The daemon goes away, and the connection with it.
            daemon.join().unwrap();
        }
    }

    /// The device daemon's side of a tree sync, as the real one serves it: it binds `socket`
    /// each time `bind` says so, answers with an empty tree for the workspace a sync names, and
    /// sends that workspace on `hello`. It drops each connection once it named a workspace, as a
    /// daemon going away does, and serves the next bind after that.
    fn serve_trees(
        socket: &std::path::Path,
        bind: std::sync::mpsc::Receiver<()>,
        hello: tokio::sync::mpsc::UnboundedSender<String>,
    ) -> std::thread::JoinHandle<()> {
        let socket = socket.to_path_buf();
        std::thread::spawn(move || {
            for _ in 0..2 {
                if bind.recv().is_err() {
                    return;
                }
                // A daemon that binds its socket a moment after the link started following the
                // directory: long enough that no rescan of the replaced directory it followed
                // finds the socket, so nothing announces it but the link's own dialing.
                std::thread::sleep(Duration::from_millis(250));
                let listener = std::os::unix::net::UnixListener::bind(&socket)
                    .expect("the daemon binds its socket");
                let (stream, _) = listener.accept().expect("a link dials the daemon");
                let mut out = stream.try_clone().expect("a writer for the daemon");
                let mut reader = std::io::BufReader::new(stream);
                while let Ok(Some(ask)) = FRAMING.read_value::<_, Ask>(&mut reader) {
                    let told = match ask {
                        Ask::Shown => Some(Told::Shown(Some("studio".to_owned()))),
                        Ask::Hello { workspace } | Ask::HelloAt { workspace, .. } => {
                            let _ = hello.send(workspace);
                            // The connection drops, and the link dials again.
                            break;
                        }
                        Ask::Open(chunk) => Some(Told::Wake(Wake::Opened {
                            chunk,
                            answer: DocumentAnswer::Sent { frames: 0 },
                        })),
                        Ask::Read { id, .. } => Some(Told::Read {
                            id,
                            reading: Ok(Reading::Absent),
                        }),
                        Ask::Served { id, .. } => Some(Told::Served { id, served: Ok(()) }),
                        Ask::Want { id, .. } => Some(Told::Content { id, bytes: None }),
                        _ => None,
                    };
                    if let Some(told) = told
                        && FRAMING.write_value(&mut out, &told).is_err()
                    {
                        break;
                    }
                }
                let _ = std::fs::remove_file(&socket);
            }
        })
    }

    /// A device daemon that binds its tree socket after the link started is still reached: the
    /// link dials again on its own clock, without any presence event announcing the socket. A
    /// connection that drops is dialed again the same way.
    #[test]
    fn the_link_dials_until_a_socket_bound_late_is_reached() {
        const WITHIN: Duration = Duration::from_secs(20);
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        let socket = run.join("files-tree.sock");
        let (hello, mut hellos) = tokio::sync::mpsc::unbounded_channel();
        let (bind, binds) = std::sync::mpsc::channel();
        let daemon = serve_trees(&socket, binds, hello);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let store = crate::ContentStore::open(dir.path().join("content"))
                .await
                .unwrap();
            let service = link(socket.clone(), ([7; 32], [8; 32]), Arc::new(store));
            // The link dials once, finds no socket, and follows the directory as it is now.
            tokio::task::yield_now().await;
            tokio::task::yield_now().await;
            // The directory the link follows is replaced: what is bound under the new one is
            // never announced to it, as when the socket appears after the watch began and no
            // event reaches it.
            std::fs::remove_dir(&run).unwrap();
            std::fs::create_dir(&run).unwrap();
            // The daemon binds its socket only now, as one starting late does.
            bind.send(()).unwrap();
            let tree = service
                .attach(
                    "studio".to_owned(),
                    dir.path().join("tree"),
                    None,
                    None,
                    dir.path().join("mount"),
                )
                .await
                .expect("the tree opens");
            let first = tokio::time::timeout(WITHIN, hellos.recv())
                .await
                .expect("the link dials again until it reaches the daemon")
                .expect("the daemon names the workspace");
            assert_eq!(first, "studio");
            // The daemon binds its socket again after the connection dropped: the link is dialed
            // again and names the workspace again.
            bind.send(()).unwrap();
            let second = tokio::time::timeout(WITHIN, hellos.recv())
                .await
                .expect("the link dials again after its connection ended")
                .expect("the daemon names the workspace");
            assert_eq!(second, "studio");
            drop(tree);
        });
        drop(runtime);
        daemon.join().unwrap();
    }

    /// A read the session never answers ends when the sync's runtime stops: a stopping runtime
    /// waits for its blocking tasks, and a read left waiting would hold it for good.
    #[test]
    fn a_read_the_session_never_answers_ends_with_the_runtime() {
        const WITHIN: Duration = Duration::from_secs(10);
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("tree.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        // The session takes every ask and answers none.
        let (asked, read_asked) = std::sync::mpsc::channel();
        let _session = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            while let Ok(Some(ask)) = FRAMING.read_value::<_, Ask>(&mut stream) {
                if matches!(ask, Ask::Read { .. }) {
                    let _ = asked.send(());
                }
            }
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let store = runtime
            .block_on(crate::ContentStore::open(dir.path().join("content")))
            .unwrap();
        let link = Arc::new(Link::new(Some("studio".to_owned()), Arc::new(store)));
        let (wakes, _wake_events) = mpsc::unbounded_channel();
        runtime.spawn(keep_linked(Arc::clone(&link), socket, wakes));
        let started = std::time::Instant::now();
        while link.out.lock_recover().is_none() {
            assert!(
                started.elapsed() < WITHIN,
                "the sync connects to the session"
            );
            std::thread::sleep(Duration::from_millis(5));
        }

        let remote = Remote(Arc::clone(&link));
        let (done, read_done) = std::sync::mpsc::channel();
        let _reader = std::thread::spawn(move || {
            let _ = done.send(remote.read("studio", FILES_APP, "tree", None));
        });
        read_asked
            .recv_timeout(WITHIN)
            .expect("the session is asked the read");
        drop(runtime);
        let read = read_done
            .recv_timeout(WITHIN)
            .expect("the read ends once the runtime stopped");
        assert_eq!(read.err().as_deref(), Some(UNREACHABLE));
    }
}
