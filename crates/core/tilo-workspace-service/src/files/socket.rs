//! This device's service's side of a workspace tree's sync, served on a socket to the files
//! daemon that mounts it ([`tilo_fs::tree_sync::remote`]).
//!
//! The daemon is a process of its own, and this device runs one workspace service. A connection
//! is taken only from a process of this user that its embedder admits (`attest`), and it
//! reaches only the Files resources of the one workspace it names first. What it writes, it writes as this device, as the daemon's own mount did when
//! it signed the tree's changes itself.
//!
//! The connection carries the rest of what the mount needs of the workspace too: the bytes its
//! files are made of, asked of the workspace on the tree's route ([`super::WorkspaceSource`]);
//! the keys of the tree's group; who may read and write the tree's folders, told again the moment
//! the workspace's member list changes; this device's one store of file bytes, which the
//! service's record content reads and keeps through the connected daemon ([`Daemons`]); and each
//! version written through the mount, pushed from that store to the device serving the workspace
//! as a folder of this process pushes its own ([`super::WrittenPushes`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use fs_protocol::TreeChunk;
use tilo_fs::tree_sync::TreePeer as _;
use tilo_fs::tree_sync::remote::{Ask, FRAMING, Told};
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;
use tokio::sync::{mpsc, watch};

use super::{Backend, Copy, FILES_APP};
use crate::content::RouteContent;
use crate::service::ServiceSlot;

/// Whether process `pid` is the Files endpoint the session recorded for workspace `workspace`.
pub type Attest = Arc<dyn Fn(u32, &str) -> bool + Send + Sync>;

/// The encoded content keys of a workspace's tree, or why they are not handed over.
pub type Keys = Arc<
    dyn Fn(WorkspaceId) -> futures::future::BoxFuture<'static, Result<Vec<u8>, String>>
        + Send
        + Sync,
>;

/// The device's live record of the app and workspace of a hosted process.
pub type HostedApp = Arc<dyn Fn(u32) -> Option<(String, String)> + Send + Sync>;

/// What the service offers an admitted connection beside its tree.
#[derive(Clone)]
pub struct Offers {
    /// The connected daemons, whose stores the service's record content reads and keeps.
    pub daemons: Arc<Daemons>,
    /// The keys of a workspace's tree.
    pub keys: Keys,
    /// Identifies a hosted process. The mount checks the app's grants separately.
    pub hosted_app: HostedApp,
    /// The capability list (JSON) the mounts enforce, as the workspaces' member lists and the
    /// shell's grants decide it now; `None` until decided.
    pub access: watch::Receiver<Option<String>>,
    /// The policy of each workspace this device's session showed, with its id (JSON), by that
    /// id: what the apps the device hosts are decided by on a mount of it.
    pub policy: watch::Receiver<std::collections::BTreeMap<String, String>>,
    /// The workspace this device's session shows, as its device keeps it: the mount serves this
    /// one's files. `None` until a session shows one.
    pub shown: watch::Receiver<Option<String>>,
}

/// How long a want of the workspace waits for its bytes.
const WANT_WITHIN: Duration = Duration::from_secs(60);
/// How long the service waits for a daemon to lend what it keeps.
const LEND_WITHIN: Duration = Duration::from_secs(10);

/// How often what the copy holds is told again when nothing else told it.
const PEER_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// The tree's sync served on a socket, until dropped.
pub struct Serving {
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// The runtime the trees' sockets are read and written on: a thread of their own, for the part
/// of the process the trees are served for, ending with it. The service waits for a daemon's
/// bytes on whatever thread needs them ([`Lender::lend`]), the app runtime's one thread
/// included, and the daemon's answer is read here meanwhile.
fn sockets() -> Result<tokio::runtime::Handle, String> {
    static SOCKETS: tilo_rt::PartLocal<Result<tokio::runtime::Handle, String>> =
        tilo_rt::PartLocal::new();
    SOCKETS.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        tilo_rt::until_part_ends("tilo-tree-sockets", runtime).map_err(|error| error.to_string())
    })
}

/// Serve the trees of the workspaces `service` holds at `path`, to the processes `attest`
/// admits, with `content` asked again for the bytes whose answer stalled; where each folder
/// stands is shown in `folders`.
///
/// The socket is bound once the service is open: its appearing is what tells a files daemon to
/// dial, so it never appears while a connection would only be refused.
#[must_use]
pub fn serve(
    path: &Path,
    service: ServiceSlot,
    content: Arc<RouteContent>,
    attest: Attest,
    offers: Offers,
    folders: super::Folders,
) -> Serving {
    let path = path.to_path_buf();
    let sockets = match sockets() {
        Ok(sockets) => sockets,
        Err(error) => {
            tracing::error!(%error, "the workspace trees' socket has no thread to run on: no files daemon reaches this device's workspaces");
            return Serving { task: None };
        }
    };
    tracing::info!(path = %path.display(), "serving the workspaces' trees to the files daemons");
    let task = sockets.spawn(async move {
        service.installed().await;
        let bound = tilo_files::native::private::bind_socket(&path)
            .and_then(tilo_socket::tokio::listener);
        let listener = match bound {
            Ok(listener) => listener,
            Err(error) => {
                tracing::error!(%error, path = %path.display(), "the workspace trees' socket cannot be bound: no files daemon reaches this device's workspaces");
                return;
            }
        };
        tracing::info!(path = %path.display(), "the workspaces' trees' socket is bound");
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let (service, content, attest, offers, folders) = (
                service.clone(),
                Arc::clone(&content),
                Arc::clone(&attest),
                offers.clone(),
                folders.clone(),
            );
            tokio::spawn(async move {
                if let Err(error) = carry(stream, service, content, attest, offers, folders).await
                {
                    tracing::debug!(%error, "a workspace tree's connection ended");
                }
            });
        }
    });
    Serving { task: Some(task) }
}

/// One connection's frames, read and written on the sockets' thread ([`sockets`]) and served on
/// the app runtime ([`serve_one`]) until either ends. The bytes a daemon lends are handed to the
/// lend that waits for them right where they are read.
async fn carry(
    stream: tilo_socket::tokio::Stream,
    service: ServiceSlot,
    content: Arc<RouteContent>,
    attest: Attest,
    offers: Offers,
    folders: super::Folders,
) -> Result<(), String> {
    let own = of_this_account(&stream).map_err(|error| error.to_string())?;
    let pid = tilo_socket::tokio::peer_pid(&stream)
        .ok()
        .filter(|pid| *pid > 0);
    let (mut reader, writer) = tokio::io::split(stream);
    let (tell, told) = mpsc::unbounded_channel();
    let sending = tokio::spawn(send(writer, told));
    let lender = Arc::new(Lender {
        tell: tell.clone(),
        lent: Mutex::new(BTreeMap::new()),
        next: AtomicU64::new(0),
    });
    let (asked, asks) = mpsc::unbounded_channel();
    let wire = Wire {
        own,
        pid,
        asks,
        tell,
        sending,
        lender: Arc::clone(&lender),
    };
    let served = tilo_rt::part()
        .spawn(async move { serve_one(wire, &service, content, &attest, offers, folders).await });
    loop {
        tokio::select! {
            read = FRAMING.read_value_async::<_, Ask>(&mut reader) => match read {
                Ok(Some(Ask::Lent { id, bytes })) => lender.lent(id, bytes),
                Ok(Some(ask)) => {
                    if asked.send(Ok(ask)).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = asked.send(Err(error.to_string()));
                    break;
                }
            },
            // The service is done with the connection: so is its reading.
            () = asked.closed() => break,
        }
    }
    drop(asked);
    served
        .await
        .map_err(|error| format!("a tree's connection was not served to its end: {error}"))?
}

/// A connection as [`serve_one`] serves it: what the daemon asks, and how it is told.
struct Wire {
    own: bool,
    pid: Option<u32>,
    asks: mpsc::UnboundedReceiver<Result<Ask, String>>,
    tell: mpsc::UnboundedSender<Told>,
    sending: tokio::task::JoinHandle<()>,
    lender: Arc<Lender>,
}

/// One connection, admitted and served until it ends.
async fn serve_one(
    wire: Wire,
    service: &ServiceSlot,
    content: Arc<RouteContent>,
    attest: &Attest,
    offers: Offers,
    folders: super::Folders,
) -> Result<(), String> {
    let Wire {
        own,
        pid,
        mut asks,
        tell,
        sending,
        lender,
    } = wire;
    // Which workspace this device's session shows is asked before the tree is named: the daemon
    // mounts that one, and cannot know it from the account alone. A session that shows none yet
    // is told the one it shows as soon as it does, before the tree is named.
    let mut watching = offers.shown.clone();
    watching.mark_changed();
    let mut updates = watching.clone();
    let hello = loop {
        tokio::select! {
            changed = updates.changed() => {
                if changed.is_ok() {
                    let _ = tell.send(Told::Shown(watching.borrow_and_update().clone()));
                }
            }
            ask = asks.recv() => match ask.transpose()? {
                Some(Ask::Shown) => {
                    let _ = tell.send(Told::Shown(watching.borrow_and_update().clone()));
                }
                ask => break ask,
            },
        }
    };
    let (workspaces, workspace) = match admit(own, pid, hello, service, attest) {
        Ok(admitted) => admitted,
        Err(Unadmitted::Words(why)) => {
            let _ = tell.send(Told::Refused(why.clone()));
            drop(tell);
            let _ = sending.await;
            return Err(why);
        }
        Err(Unadmitted::Protocol { workspace, theirs }) => {
            return refuse_protocol(&folders, &workspace.to_string(), theirs, tell, sending).await;
        }
    };
    let hosted = workspaces.hosts_here(workspace).await;
    let source =
        super::WorkspaceSource::new(Arc::clone(&content), &workspace.to_string(), WANT_WITHIN);
    let Backend {
        copy,
        reads,
        writer,
        wakes,
    } = Backend::of(
        &workspaces,
        (workspace, workspaces.device_cert().device_public_key),
        Some(content),
        hosted,
    );
    offers.daemons.connected(&workspace.to_string(), &lender);
    // A version the mount wrote is in its store alone: its manifest is lent by the mount, and
    // its bytes are read through the record content, which reads them from the mount too.
    let written = {
        let lender = Arc::downgrade(&lender);
        super::WrittenPushes::start(
            workspaces.clone(),
            workspace,
            Arc::new(move |hash: iroh_blobs::Hash| lender.upgrade()?.lend(*hash.as_bytes())),
        )
    };
    let name = copy.name.clone();
    // A mount holds the folder again: what was waiting for the files service is linked.
    folders.linked(&name);
    let served = Connection {
        copy,
        reads: Arc::new(reads),
        writer: Arc::new(tokio::sync::Mutex::new(writer)),
        named: Arc::new(Mutex::new(BTreeSet::new())),
        told: Arc::new(Mutex::new(None)),
        tell,
        workspace,
        source: Arc::new(source),
        keys: offers.keys,
        hosted_app: offers.hosted_app,
        folders: folders.clone(),
        shown: offers.shown,
        written,
    }
    .run(asks, wakes, (offers.access, offers.policy))
    .await;
    match &served {
        // The mount said it was done: nothing of the folder stays shown.
        Ok(Ended::Gone) => folders.gone(&name),
        // The connection ended under it: the folder stays listed, waiting for the files service.
        Ok(Ended::Lost) | Err(_) => folders.waiting(&name),
    }
    served.map(|_| ())
}

/// Whether the process behind `stream` may hold this device's trees: one of this user's, or the
/// superuser's. A machine's files daemon is root's (Tilo OS's `fs.service`), mounting the
/// workspace for its person, and the superuser could reach every tree here anyway; the process
/// must still be the Files endpoint the session recorded ([`admit`]). A Windows pipe admits no
/// other account.
fn of_this_account(stream: &tilo_socket::tokio::Stream) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        let uid = stream.peer_cred()?.uid();
        Ok(uid == rustix::process::geteuid().as_raw() || uid == 0)
    }
    #[cfg(windows)]
    {
        let _ = stream;
        Ok(true)
    }
}

/// Refuse the mount of `workspace` for the folder protocol it speaks: the folder says the two
/// versions, and the connection ends with the words naming them.
async fn refuse_protocol(
    folders: &super::Folders,
    workspace: &str,
    theirs: Option<u32>,
    tell: mpsc::UnboundedSender<Told>,
    sending: tokio::task::JoinHandle<()>,
) -> Result<(), String> {
    let ours = tilo_fs::tree_sync::remote::WIRE;
    let _ = tell.send(Told::Unsupported { ours, theirs });
    folders.unsupported(workspace, theirs, ours);
    drop(tell);
    let _ = sending.await;
    Err(format!(
        "the mount of {workspace} speaks {}, and this device's files service speaks folder protocol {ours}",
        theirs.map_or_else(
            || "a folder protocol from before this one".to_owned(),
            |it| format!("folder protocol {it}")
        )
    ))
}

/// Why a connection was not admitted.
enum Unadmitted {
    /// The words the mount is refused with.
    Words(String),
    /// The mount speaks another folder protocol than this service: the workspace it named, and
    /// the version it spoke — none for a build from before the version was asked for.
    Protocol {
        workspace: WorkspaceId,
        theirs: Option<u32>,
    },
}

impl From<&str> for Unadmitted {
    fn from(why: &str) -> Self {
        Self::Words(why.to_owned())
    }
}

/// The workspace a hello names: a connection's first frame names one.
fn workspace_named(hello: &Ask) -> Option<&str> {
    match hello {
        Ask::Hello { workspace } | Ask::HelloAt { workspace, .. } => Some(workspace),
        _ => None,
    }
}

/// A folder protocol a hello speaks that is not the one this build speaks.
enum OtherProtocol {
    /// A mount of a build from before [`tilo_fs::tree_sync::remote::Ask::HelloAt`], which names
    /// no version.
    Before,
    /// A mount of another version, named.
    Version(u32),
}

/// The folder protocol a hello speaks, when it is not this service's: `None` for a mount of
/// this build.
fn other_protocol(hello: &Ask) -> Option<OtherProtocol> {
    let ours = tilo_fs::tree_sync::remote::WIRE;
    match hello {
        Ask::Hello { .. } => Some(OtherProtocol::Before),
        Ask::HelloAt { wire, .. } if *wire != ours => Some(OtherProtocol::Version(*wire)),
        _ => None,
    }
}

/// The workspace the connection's first frame names, in the service this device runs, once
/// the process behind it is this user's Files endpoint for it and speaks this build's folder
/// protocol: a mount of another reads the frames in a layout neither meant.
fn admit(
    own: bool,
    pid: Option<u32>,
    hello: Option<Ask>,
    service: &ServiceSlot,
    attest: &Attest,
) -> Result<(crate::workspaces::Workspaces, WorkspaceId), Unadmitted> {
    if !own {
        return Err(Unadmitted::Words("a process of another user (not this one, nor the superuser) may not sync this device's trees".to_owned()));
    }
    let pid = pid.ok_or("the connecting process has no usable pid")?;
    let Some(hello) = hello else {
        return Err(Unadmitted::Words(
            "a tree's connection starts by naming its workspace".to_owned(),
        ));
    };
    let workspace = workspace_named(&hello)
        .ok_or("a tree's connection starts by naming its workspace")?
        .to_owned();
    if !attest(pid, &workspace) {
        return Err(Unadmitted::Words(format!(
            "process {pid} is not the Files endpoint this session recorded for {workspace}"
        )));
    }
    let id = WorkspaceId::parse(&workspace).ok_or("not a workspace id")?;
    // Whose connection this is, and for which workspace, is settled: only then is the mount
    // told its folder cannot be read here, so no process can put a word in `tilo.folders` for a
    // workspace it could not otherwise reach.
    let theirs = match other_protocol(&hello) {
        Some(OtherProtocol::Before) => Some(None),
        Some(OtherProtocol::Version(theirs)) => Some(Some(theirs)),
        None => None,
    };
    if let Some(theirs) = theirs {
        return Err(Unadmitted::Protocol {
            workspace: id,
            theirs,
        });
    }
    let service = service
        .service()
        .ok_or("this device's workspace service is not open yet")?;
    Ok((service.workspaces().clone(), id))
}

/// Write what the connection is told until there is nothing more to tell.
async fn send(
    mut writer: tokio::io::WriteHalf<tilo_socket::tokio::Stream>,
    mut told: mpsc::UnboundedReceiver<Told>,
) {
    while let Some(told) = told.recv().await {
        // A refused hello waits for this task before dropping the connection.
        // Its lender still owns a sender, so waiting for channel closure here
        // would keep both halves of the refused socket alive.
        if FRAMING.write_value_async(&mut writer, &told).await.is_err()
            || matches!(told, Told::Refused(_) | Told::Unsupported { .. })
        {
            return;
        }
    }
}

/// The parts of the tree the service has anything of, how many writes it still keeps, whether
/// this device holds the workspace, how much of its content the workspace's holders lack, and
/// whether some of it waits for a device that holds it.
type Holding = (Vec<TreeChunk>, u64, bool, Option<u32>, bool);

/// One admitted connection's copy, and what it was told.
struct Connection {
    copy: Arc<Copy>,
    reads: Arc<super::Records>,
    writer: Arc<tokio::sync::Mutex<super::Writer>>,
    /// The parts of the tree the connection named: those it is told the service has.
    named: Arc<Mutex<BTreeSet<TreeChunk>>>,
    /// What it was last told the copy holds.
    told: Arc<Mutex<Option<Holding>>>,
    tell: mpsc::UnboundedSender<Told>,
    workspace: WorkspaceId,
    /// The workspace as the source of the bytes the daemon lacks.
    source: Arc<super::WorkspaceSource>,
    keys: Keys,
    hosted_app: HostedApp,
    folders: super::Folders,
    /// The workspace this device's session shows, told to the mount as it changes.
    shown: watch::Receiver<Option<String>>,
    /// The versions written through the mount, pushed to the device serving the workspace.
    written: super::WrittenPushes,
}

/// How a mount's connection to its folder ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ended {
    /// The mount said it was done with the workspace (it was unmounted, or the person left
    /// it): the folder goes from what this device shows.
    Gone,
    /// The connection ended without that: the mount or this daemon went away, and the folder
    /// stays shown, waiting for the files service to reach it again.
    Lost,
}

impl Connection {
    /// Answer what the daemon asks on `reader`, and tell it what `wakes` brings, until either
    /// ends.
    async fn run(
        self,
        mut asks: mpsc::UnboundedReceiver<Result<Ask, String>>,
        mut wakes: mpsc::UnboundedReceiver<tilo_fs::tree_sync::Wake>,
        (mut access, mut policy): (
            watch::Receiver<Option<String>>,
            watch::Receiver<std::collections::BTreeMap<String, String>>,
        ),
    ) -> Result<Ended, String> {
        let mut look = tokio::time::interval(PEER_EVERY);
        // What the mount enforces goes first, before anything of the tree, and the workspace
        // the session shows with it.
        access.mark_changed();
        policy.mark_changed();
        let mut policed = true;
        let mut shown = self.shown.clone();
        shown.mark_changed();
        let mut deciding = true;
        let mut showing = true;
        loop {
            tokio::select! {
                changed = shown.changed(), if showing => {
                    if changed.is_err() {
                        showing = false;
                        continue;
                    }
                    let now = shown.borrow_and_update().clone();
                    if self.tell.send(Told::Shown(now)).is_err() {
                        return Ok(Ended::Lost);
                    }
                }
                changed = policy.changed(), if policed => {
                    if changed.is_err() {
                        policed = false;
                        continue;
                    }
                    // This connection's own workspace's, whichever the session shows now.
                    let now = policy
                        .borrow_and_update()
                        .iter()
                        .find(|(id, _)| WorkspaceId::parse(id) == Some(self.workspace))
                        .map(|(_, policy)| policy.clone());
                    if let Some(now) = now
                        && self.tell.send(Told::Policy(now)).is_err()
                    {
                        return Ok(Ended::Lost);
                    }
                }
                changed = access.changed(), if deciding => {
                    if changed.is_err() {
                        // Nothing decides any more: the mount keeps what it was told last.
                        deciding = false;
                        continue;
                    }
                    let now = access.borrow_and_update().clone();
                    if let Some(now) = now
                        && self.tell.send(Told::Access(now)).is_err()
                    {
                        return Ok(Ended::Lost);
                    }
                }
                asked = asks.recv() => {
                    match asked.transpose()? {
                        Some(Ask::Goodbye { id }) => {
                            // The mount is done with the folder for good: it is told the word
                            // was taken, and what it showed goes when this returns.
                            let _ = self.tell.send(Told::Goodbye { id });
                            return Ok(Ended::Gone);
                        }
                        Some(ask) => self.take(ask)?,
                        None => return Ok(Ended::Lost),
                    }
                }
                wake = wakes.recv() => {
                    let Some(wake) = wake else { return Ok(Ended::Lost) };
                    // What the copy holds goes first: the sync decides on the wake with it.
                    self.peer(true);
                    if self.tell.send(Told::Wake(wake)).is_err() {
                        return Ok(Ended::Lost);
                    }
                }
                _ = look.tick() => self.peer(false),
            }
        }
    }

    fn name(&self, chunk: TreeChunk) {
        self.named.lock_recover().insert(chunk);
    }

    /// Tell what the copy holds, when it changed or `always`.
    fn peer(&self, always: bool) {
        tell_peer(&self.copy, &self.named, &self.told, &self.tell, always);
    }

    /// Reading the launcher's process tree can block. Keep serving file
    /// requests while the device checks this mount's workspace.
    fn send_hosted_app(&self, id: u64, pid: u32) {
        let launch = Arc::clone(&self.hosted_app);
        let workspace = self.copy.name.clone();
        let tell = self.tell.clone();
        tokio::task::spawn_blocking(move || {
            let app = launch(pid)
                .filter(|(_, held)| *held == workspace)
                .map(|(app, _)| app);
            let _ = tell.send(Told::HostedApp { id, app });
        });
    }

    /// Answer ask `id` with the keys of this connection's workspace, once they are handed over.
    fn send_keys(&self, id: u64) {
        let (keys, tell) = ((self.keys)(self.workspace), self.tell.clone());
        tokio::spawn(async move {
            let _ = tell.send(Told::Keys {
                id,
                keys: keys.await,
            });
        });
    }

    /// Show where the daemon's folder stands, under the names a person knows its workspace and
    /// server by.
    fn show(&self, status: tilo_fs::tree_sync::Status) {
        let (copy, folders) = (Arc::clone(&self.copy), self.folders.clone());
        // Whether some of the folder's content waits for a device that holds it: the content
        // routes are this daemon's, so the daemon knows it of every folder, mount or not, and
        // says it beside the state the mount's own asks came to.
        let waits = tilo_fs::tree_sync::TreePeer::content_waits(&*copy);
        tokio::spawn(async move {
            let (name, server) = names(&copy).await;
            folders.show(super::Folder {
                workspace: copy.name.clone(),
                name,
                server,
                path: status.path.clone(),
                waiting: false,
                content_waits: waits,
                mount_wire: None,
                service_wire: None,
                status,
            });
        });
    }

    fn take(&self, ask: Ask) -> Result<(), String> {
        match ask {
            Ask::Hello { .. } | Ask::HelloAt { .. } => {
                return Err("a connection names its workspace once".to_owned());
            }
            // `run` ends the connection on a goodbye before it reaches here.
            Ask::Goodbye { .. } => return Err("a goodbye ends the connection".to_owned()),
            Ask::Shown => {
                let _ = self.tell.send(Told::Shown(self.shown.borrow().clone()));
            }
            Ask::HostedApp { id, pid } => self.send_hosted_app(id, pid),
            Ask::Open(chunk) => {
                self.name(chunk);
                self.copy.open(chunk);
            }
            Ask::ReaskContent => self.copy.reask_content(),
            Ask::Status(status) => self.show(status),
            Ask::Read {
                id,
                resource,
                since,
            } => {
                let Some(chunk) = fs_protocol::tree::chunk_of_record(&resource) else {
                    return Err(format!("{resource} is no part of the tree"));
                };
                self.name(chunk);
                let (reads, tell) = (Arc::clone(&self.reads), self.tell.clone());
                let name = self.copy.name.clone();
                tokio::task::spawn_blocking(move || {
                    let reading = tilo_fs::tree_sync::Records::read(
                        &*reads,
                        &name,
                        FILES_APP,
                        &resource,
                        since.as_deref(),
                    );
                    let _ = tell.send(Told::Read { id, reading });
                });
            }
            Ask::Write { id, chunk, changes } => {
                self.name(chunk);
                let writer = Arc::clone(&self.writer);
                let (copy, named, told, tell) = (
                    Arc::clone(&self.copy),
                    Arc::clone(&self.named),
                    Arc::clone(&self.told),
                    self.tell.clone(),
                );
                tokio::spawn(async move {
                    let written = {
                        let mut writer = writer.lock().await;
                        tilo_fs::tree_sync::TreeWriter::write(&mut *writer, chunk, &changes).await
                    };
                    // The copy holds what it took before the write is answered.
                    tell_peer(&copy, &named, &told, &tell, true);
                    let _ = tell.send(Told::Written { id, written });
                });
            }
            Ask::Want { id, hash } => {
                let (source, tell) = (Arc::clone(&self.source), self.tell.clone());
                tokio::spawn(async move {
                    let bytes = tilo_fs::hydration::ContentSource::fetch(
                        &*source,
                        iroh_blobs::Hash::from_bytes(hash),
                    )
                    .await
                    .map(|bytes| bytes.to_vec());
                    let _ = tell.send(Told::Content { id, bytes });
                });
            }
            Ask::Keys { id, workspace } => {
                if WorkspaceId::parse(&workspace) != Some(self.workspace) {
                    return Err(format!(
                        "a connection for {} asked for the keys of {workspace}",
                        self.workspace
                    ));
                }
                self.send_keys(id);
            }
            // Handed to the lend waiting for it where it is read ([`carry`]).
            Ask::Lent { .. } => {}
            Ask::Wrote { file, version } => self
                .written
                .wrote(file, iroh_blobs::Hash::from_bytes(version)),
            Ask::Served { id, chunks } => {
                for chunk in &chunks {
                    self.name(*chunk);
                }
                let waiting = super::served(&self.copy, &chunks);
                let tell = self.tell.clone();
                tokio::spawn(async move {
                    let served = match waiting {
                        Some(waiting) => waiting.await,
                        // The copy's own store kept them: nothing to wait for.
                        None => Ok(()),
                    };
                    let _ = tell.send(Told::Served { id, served });
                });
            }
        }
        Ok(())
    }
}

/// One connected daemon's store, as the service reaches it.
struct Lender {
    tell: mpsc::UnboundedSender<Told>,
    /// The asks for bytes the daemon has not answered yet.
    lent: Mutex<BTreeMap<u64, std::sync::mpsc::SyncSender<Option<Vec<u8>>>>>,
    next: AtomicU64,
}

impl Lender {
    /// The bytes the daemon keeps under `hash`, waited for on this thread.
    fn lend(&self, hash: [u8; 32]) -> Option<Vec<u8>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = std::sync::mpsc::sync_channel(1);
        self.lent.lock_recover().insert(id, answer);
        if self.tell.send(Told::Lend { id, hash }).is_err() {
            self.lent.lock_recover().remove(&id);
            return None;
        }
        let bytes = answered.recv_timeout(LEND_WITHIN).ok().flatten();
        self.lent.lock_recover().remove(&id);
        bytes.filter(|bytes| *blake3::hash(bytes).as_bytes() == hash)
    }

    fn lent(&self, id: u64, bytes: Option<Vec<u8>>) {
        let answer = self.lent.lock_recover().remove(&id);
        if let Some(answer) = answer {
            let _ = answer.try_send(bytes);
        }
    }

    fn keep(&self, bytes: &[u8]) -> bool {
        self.tell
            .send(Told::Keep {
                bytes: bytes.to_vec(),
            })
            .is_ok()
    }
}

/// The Files daemons connected to this service, by the workspace each mounts: the one store of
/// this device's file bytes, which the service's record content reads and keeps through them.
#[derive(Default)]
pub struct Daemons {
    connected: Mutex<HashMap<String, Vec<Weak<Lender>>>>,
    /// Called when a daemon connects for a workspace, with what keeps in its store.
    on_connect: Mutex<Option<OnConnect>>,
}

/// Hands a daemon that connected for a workspace what is to be kept in its store.
pub type OnConnect = Arc<dyn Fn(&str, &dyn Fn(&[u8]) -> bool) + Send + Sync>;

impl Daemons {
    /// Call `on_connect` each time a daemon connects for a workspace, with what keeps bytes in
    /// that daemon's store: content an earlier store of this device held moves there once.
    pub fn on_connect(&self, on_connect: OnConnect) {
        *self.on_connect.lock_recover() = Some(on_connect);
    }

    fn connected(&self, workspace: &str, lender: &Arc<Lender>) {
        self.connected
            .lock_recover()
            .entry(workspace.to_owned())
            .or_default()
            .retain(|lender| lender.strong_count() > 0);
        self.connected
            .lock_recover()
            .entry(workspace.to_owned())
            .or_default()
            .push(Arc::downgrade(lender));
        let on_connect = self.on_connect.lock_recover().clone();
        if let Some(on_connect) = on_connect {
            on_connect(workspace, &|bytes| lender.keep(bytes));
        }
    }

    fn lenders(&self, workspace: &str) -> Vec<Arc<Lender>> {
        self.connected
            .lock_recover()
            .get(workspace)
            .map(|lenders| lenders.iter().filter_map(Weak::upgrade).collect())
            .unwrap_or_default()
    }

    /// Whether a daemon keeps `workspace`'s file bytes on this device now.
    #[must_use]
    pub fn serves(&self, workspace: &str) -> bool {
        !self.lenders(workspace).is_empty()
    }

    /// The bytes named `hash` a connected daemon of `workspace` keeps, waited for on this thread:
    /// never a fetch of what none keeps.
    #[must_use]
    pub fn read(&self, workspace: &str, hash: &str) -> Option<Vec<u8>> {
        let hash: [u8; 32] = hex::decode(hash).ok()?.try_into().ok()?;
        self.lenders(workspace)
            .into_iter()
            .find_map(|lender| lender.lend(hash))
    }

    /// Keep `bytes`, named `hash`, in the store of a connected daemon of `workspace`.
    ///
    /// # Errors
    /// The bytes are not the ones `hash` names, or no daemon of the workspace is connected.
    pub fn keep(&self, workspace: &str, hash: &str, bytes: &[u8]) -> Result<(), String> {
        if blake3::hash(bytes).to_hex().as_str() != hash.to_ascii_lowercase() {
            return Err("the bytes are not the ones their address names".to_owned());
        }
        if self
            .lenders(workspace)
            .iter()
            .any(|lender| lender.keep(bytes))
        {
            Ok(())
        } else {
            Err(format!(
                "no Files mount of {workspace} runs on this device to keep its files' bytes"
            ))
        }
    }
}

/// The names a person knows `copy`'s workspace by, and the device that keeps its content (the
/// first its governance names), each empty while none is said.
async fn names(copy: &Copy) -> (String, String) {
    let Some(state) = copy.workspaces.state(&copy.name).await else {
        return (String::new(), String::new());
    };
    let governance = state.governance();
    let name = governance.workspace_name().unwrap_or_default();
    let server = governance
        .keeping_devices()
        .into_iter()
        .next()
        .map(|kept| kept.host.device_label)
        .unwrap_or_default();
    (name, server)
}

/// Tell `tell` which of the `named` parts `copy` has and how many writes it still keeps,
/// when that changed since `told` or `always`.
fn tell_peer(
    copy: &Copy,
    named: &Mutex<BTreeSet<TreeChunk>>,
    told: &Mutex<Option<Holding>>,
    tell: &mpsc::UnboundedSender<Told>,
    always: bool,
) {
    let named = named.lock_recover().clone();
    let holds: Vec<TreeChunk> = named
        .into_iter()
        .filter(|chunk| copy.holds(*chunk))
        .collect();
    let pending = u64::try_from(copy.pending()).unwrap_or(u64::MAX);
    // A workspace this device hosts is here from the start, as the copy says in-process too.
    let workspace = tilo_fs::tree_sync::TreePeer::holds_workspace(copy).unwrap_or(false);
    let lacks = tilo_fs::tree_sync::TreePeer::host_lacks(copy);
    let now = (holds, pending, workspace, lacks, copy.content_waits());
    let mut told = told.lock_recover();
    if !always && told.as_ref() == Some(&now) {
        return;
    }
    let _ = tell.send(Told::Peer {
        holds: now.0.clone(),
        pending: now.1,
        workspace: now.2,
        lacks: now.3,
        waits: now.4,
    });
    *told = Some(now);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mount whose folder protocol is not this service's is refused in the hello, in words
    /// naming both: a build before this one names no version, and one of another version names
    /// its own. A mount of this build is admitted.
    #[test]
    fn a_mount_of_another_folder_protocol_is_refused_in_the_hello() {
        let ours = tilo_fs::tree_sync::remote::WIRE;
        assert!(
            other_protocol(&Ask::HelloAt {
                workspace: "studio".to_owned(),
                wire: ours,
            })
            .is_none(),
            "a mount of this build is admitted"
        );
        assert!(
            matches!(
                other_protocol(&Ask::HelloAt {
                    workspace: "studio".to_owned(),
                    wire: ours - 1,
                }),
                Some(OtherProtocol::Version(theirs)) if theirs == ours - 1
            ),
            "a mount of another version is refused, its version named"
        );
        assert!(
            matches!(
                other_protocol(&Ask::Hello {
                    workspace: "studio".to_owned(),
                }),
                Some(OtherProtocol::Before)
            ),
            "a mount from before the version was asked for is refused too"
        );
        assert_eq!(
            workspace_named(&Ask::HelloAt {
                workspace: "studio".to_owned(),
                wire: ours,
            }),
            Some("studio")
        );
        assert_eq!(workspace_named(&Ask::Shown), None);
    }
}
