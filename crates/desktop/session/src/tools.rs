//! The tools service: the typed opens an app asks this session for.
//!
//! An app the launcher starts is handed the `tools` socket ([`runtime_interface::tools`]) and asks
//! for what only the session can do: open a tool at a typed context, list or open the drives the
//! person plugged in, list or uninstall the person's apps ([`ToolIntent`] is the whole
//! vocabulary). Who asks is read from the connection's peer credentials, and the request must
//! belong to the workspace that launch recorded.

use std::io::{BufRead, BufReader, ErrorKind, Read as _, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;
use std::time::Duration;

use runtime_interface::tools::{
    AppEntry, DriveEntry, MAX_LISTED_APPS, MAX_LISTED_DRIVES, MAX_REPLY_BYTES, MAX_WIRE_BYTES,
    TOOL_PROTOCOL_VERSION, ToolIntent, ToolReply, ToolRequest, WorkspaceSettingsRoute,
};
use tilo_app_launch::Launch;
use tilo_broker_core::services::LaunchPlace;
use tilo_desktop_model::app::AppKind as Builtin;
use tilo_lock::MutexRecover as _;
use tilo_service::Wake;

use crate::Launches;
use crate::drives::{Medium, files_on};

/// The app the person's own app list is answered to. Every other app is told nothing of it.
fn files() -> String {
    String::from(Builtin::FileExplorer.app_id())
}

/// The `tools` socket's name: the launcher hands an app its number as `TILO_SVC_TOOLS_FD` .
pub(crate) const SERVICE: &str = "tools";

/// How long a request that only a sheet on the loop can answer waits for that pass.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// A question the tools service leaves for the session's loop: only a pass of the loop can put a
/// sheet up. Each ask carries the channel its answer goes back on.
pub(crate) enum Ask {
    /// Show workspace settings for `workspace` , on `route` 's tab.
    WorkspaceSettings {
        workspace: String,
        route: WorkspaceSettingsRoute,
        reply: SyncSender<Result<(), String>>,
    },
    /// Ask the person whether to uninstall `app` .
    Uninstall {
        app: String,
        reply: SyncSender<Result<(), String>>,
    },
    /// Put the identity backup up, where the person writes a backup of this computer's identity:
    /// the layer only a pass of the loop can raise. The answer says why it could not.
    IdentityBackup {
        reply: SyncSender<Result<(), String>>,
    },
}

/// What the session's loop and the broker reach of the service.
#[derive(Clone)]
pub(crate) struct Handle {
    inner: Arc<Inner>,
}

struct Inner {
    launches: Arc<Launches>,
    /// What wakes the loop when a sheet is left for it.
    wake: Wake,
    /// The sheets the service left for the loop, until its next pass takes them.
    asks: std::sync::Mutex<Vec<Ask>>,
    /// The drives and the apps as they were last told.
    now: std::sync::Mutex<Now>,
    /// What decides which app opens a file or a link, as the shell last showed it.
    defaults: std::sync::Mutex<Defaults>,
}

#[derive(Default)]
struct Now {
    media: Vec<Medium>,
    apps: Option<Vec<AppEntry>>,
}

/// The person at this device, and the defaults each workspace the shell shows keeps for opening
/// files and links, as of the shell's tree at `revision`.
#[derive(Default)]
struct Defaults {
    revision: Option<u64>,
    person: String,
    workspaces: std::collections::BTreeMap<String, desktop_policy::WorkspaceDefaults>,
}

/// The tools service, served until the session ends.
pub(crate) struct Tools {
    handle: Handle,
    _acceptor: crate::services::SocketAcceptor,
}

impl Inner {
    /// Put the identity backup up and wait for the pass that raises it, answering the asker with
    /// what it said: the backup is the loop's, which alone puts a layer over the desktop.
    fn identity_backup(&self) -> Result<(), String> {
        let (reply, answered) = std::sync::mpsc::sync_channel(1);
        self.asks.lock_recover().push(Ask::IdentityBackup { reply });
        (self.wake)();
        match answered.recv_timeout(ANSWER_WAIT) {
            Ok(answered) => answered,
            Err(_) => Err("this session did not put the identity backup up".to_owned()),
        }
    }
}

impl Handle {
    /// Ask the session's loop to put the identity backup up, as the resource's own
    /// `back-up-identity` verb does: the person writes a backup of this computer's identity to a
    /// file they choose, sealed with a passphrase. What it answers is that ask's answer.
    pub(crate) fn identity_backup(&self) -> Result<(), String> {
        self.inner.identity_backup()
    }

    /// A handle whose lists the loop keeps: nothing is served until [`Tools::serve`] binds the
    /// socket.
    pub(crate) fn new(launches: Arc<Launches>, wake: Wake) -> Self {
        Self {
            inner: Arc::new(Inner {
                launches,
                wake,
                asks: std::sync::Mutex::new(Vec::new()),
                now: std::sync::Mutex::new(Now::default()),
                defaults: std::sync::Mutex::new(Defaults::default()),
            }),
        }
    }

    /// The media attached now, as the session's own list of them reads.
    pub(crate) fn saw_media(&self, media: Vec<Medium>) {
        self.inner.now.lock_recover().media = media;
    }

    /// The person's apps, as the session's lists last read them.
    pub(crate) fn saw_apps(&self, apps: &[AppEntry]) {
        self.inner.now.lock_recover().apps = Some(apps.to_vec());
    }

    /// The person at this device, and the defaults each workspace keeps as the shell's tree at
    /// `revision` holds them: `read` is asked for them only when the tree moved since.
    pub(crate) fn saw_defaults(
        &self,
        revision: u64,
        person: &str,
        read: impl FnOnce() -> std::collections::BTreeMap<String, desktop_policy::WorkspaceDefaults>,
    ) {
        let mut defaults = self.inner.defaults.lock_recover();
        if defaults.revision == Some(revision) && defaults.person == person {
            return;
        }
        defaults.workspaces = read();
        person.clone_into(&mut defaults.person);
        defaults.revision = Some(revision);
    }

    /// The sheet questions left for the loop since its last pass: taken once,
    /// by the pass that puts them up.
    pub(crate) fn take_asks(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.inner.asks.lock_recover())
    }

    /// A connection to this service answering as `app` in `workspace`, for the process the session
    /// runs the app's code in: who asks is fixed here, when the connection is made, since that
    /// process is the session's own host rather than a launch of the app. The app's end goes to
    /// that process; this one is served here.
    ///
    /// # Errors
    /// The connection cannot be made, or the thread that answers it cannot start.
    #[allow(
        clippy::disallowed_methods,
        reason = "session helper: the tools service answers on a thread of its own"
    )]
    pub(crate) fn for_app(
        &self,
        app: &str,
        workspace: &str,
    ) -> Result<std::os::fd::OwnedFd, String> {
        let (ours, theirs) =
            UnixStream::pair().map_err(|error| format!("make the tools connection: {error}"))?;
        let caller = Caller {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
        };
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("tilo-tools-app".into())
            .spawn(move || serve_lines(&inner, ours, Some(&caller)))
            .map_err(|error| format!("start the tools connection: {error}"))?;
        Ok(theirs.into())
    }
}

impl Tools {
    /// Bind the tools socket and serve it on threads of its own.
    ///
    /// # Errors
    /// The services root or the socket cannot be made, or the acceptor
    /// cannot start.
    #[allow(
        clippy::disallowed_methods,
        reason = "session helper: the tools service accepts and serves on its own threads"
    )]
    pub(crate) fn serve(handle: Handle) -> Result<Self, String> {
        launcher::services::ensure_services_root()
            .map_err(|error| format!("create the services directory: {error}"))?;
        let path = launcher::services::socket_for(SERVICE);
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| format!("remove the stale tools socket: {error}"))?;
        }
        let listener = tilo_files::native::socket::bind(&path)
            .map_err(|error| format!("bind the tools socket {}: {error}", path.display()))?;
        let accepting = handle.clone();
        let acceptor = crate::services::SocketAcceptor::spawn(
            "tilo-tools",
            listener,
            move |listener, stopped| {
                accept(listener, &accepting, stopped);
            },
        )
        .map_err(|error| format!("start the tools service: {error}"))?;
        tracing::info!(path = %path.display(), "serving an app's typed opens");
        Ok(Self {
            handle,
            _acceptor: acceptor,
        })
    }

    /// What the loop and the broker reach of the service.
    pub(crate) fn handle(&self) -> &Handle {
        &self.handle
    }
}

/// Accept an app's connection until the session ends.
#[allow(
    clippy::disallowed_methods,
    reason = "session helper: the tools service accepts and serves on its own threads"
)]
fn accept(listener: &UnixListener, handle: &Handle, stopped: &AtomicBool) {
    for stream in listener.incoming() {
        if stopped.load(Ordering::Acquire) {
            return;
        }
        match stream {
            Ok(stream) => {
                let handle = handle.clone();
                if let Err(error) = std::thread::Builder::new()
                    .name("tilo-tools-app".into())
                    .spawn(move || serve(&handle, stream))
                {
                    tracing::warn!(%error, "a tool connection could not be served");
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => {
                tracing::warn!(%error, "the tools service's accept failed");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Who asked: the app this session launched, and the workspace its launch recorded. Read from the
/// connection, never from the request.
struct Caller {
    app: String,
    workspace: String,
}

/// Serve one app's connection: its requests, answered one line at a time. Who asked is read off
/// the connection, since a launched app made it; a connection the session made itself is served by
/// [`serve_lines`] with the caller it fixed.
fn serve(handle: &Handle, stream: UnixStream) {
    let inner = Arc::clone(&handle.inner);
    let caller = caller_of(&inner, &stream);
    serve_lines(&inner, stream, caller.as_ref());
}

/// Serve `stream` as `caller`, one request per line: the connection a launched app made
/// (`caller` read from its credentials) or one the session made for an app's process.
fn serve_lines(inner: &Arc<Inner>, stream: UnixStream, caller: Option<&Caller>) {
    let Ok(mut writing) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    loop {
        match read_request(&mut reader) {
            Line::Done => return,
            Line::TooLarge => {
                let _ = tilo_failure::ignored!(
                    "the connection ends whether or not it read the refusal",
                    say(&mut writing, &refused("the tool request is too large"))
                );
                return;
            }
            Line::Refused(message) => {
                if !say(&mut writing, &refused(message)) {
                    return;
                }
            }
            Line::Request(request) => {
                let reply = answer(inner, caller, &request);
                if !say(&mut writing, &reply) {
                    return;
                }
            }
        }
    }
}

/// Write one reply as its line, `false` when the app stopped reading.
fn say(writing: &mut UnixStream, reply: &ToolReply) -> bool {
    let Ok(mut line) = serde_json::to_vec(reply) else {
        return false;
    };
    if line.len() > MAX_REPLY_BYTES {
        tracing::warn!("a tool reply is larger than the wire allows");
        return false;
    }
    line.push(b'\n');
    writing.write_all(&line).is_ok()
}

/// What one line of an app's connection was.
enum Line {
    /// A request to answer.
    Request(ToolRequest),
    /// A line that does not decode, with what to tell the app.
    Refused(&'static str),
    /// A line past the wire's bound: the app is told so and its connection ends, since the next
    /// byte read is still that line.
    TooLarge,
    /// The app closed its end.
    Done,
}

/// One request line from `reading` .
fn read_request(reading: &mut BufReader<UnixStream>) -> Line {
    let mut line = Vec::new();
    let read = {
        let mut bounded = reading.take((MAX_WIRE_BYTES as u64).saturating_add(1));
        match bounded.read_until(b'\n', &mut line) {
            Ok(read) => read,
            Err(_) => return Line::Done,
        }
    };
    if read == 0 {
        return Line::Done;
    }
    if line.len() > MAX_WIRE_BYTES {
        return Line::TooLarge;
    }
    match serde_json::from_slice::<ToolRequest>(&line) {
        Ok(request) => Line::Request(request),
        Err(error) => {
            tracing::warn!(%error, "a tool request does not decode");
            Line::Refused("the tool request does not decode")
        }
    }
}

/// The app and workspace behind `stream`: the process at the other end,
/// while this session's launch of it still runs.
fn caller_of(inner: &Inner, stream: &UnixStream) -> Option<Caller> {
    let pid = peer_facts::facts(stream).ok()?.pid?;
    let app = inner.launches.app_of_descendant(pid)?;
    let workspace = inner.launches.workspace_of(pid, &app)?;
    Some(Caller { app, workspace })
}

/// Answer one request.
fn answer(inner: &Inner, caller: Option<&Caller>, request: &ToolRequest) -> ToolReply {
    if request.protocol != TOOL_PROTOCOL_VERSION {
        return refused("this app was built for another tool protocol");
    }
    if let Err(message) = request.intent.validate() {
        return refused(&message);
    }
    let Some(caller) = caller else {
        return refused("this session did not start the app that asked");
    };
    if request.workspace_id != caller.workspace {
        return refused("the request belongs to another workspace");
    }
    if request.on_behalf_of.is_some() {
        // An open made for a broker invocation is the broker's to admit, and it delivers that open
        // itself; nothing hands an app an invocation to name here yet.
        return refused("an open made for an invocation does not come over this socket");
    }
    match &request.intent {
        ToolIntent::Drives => ToolReply {
            accepted: true,
            message: "listed".into(),
            drives: drives(inner),
            ..ToolReply::default()
        },
        ToolIntent::OpenDrive { drive } => open_drive(inner, caller, drive),
        ToolIntent::Applications => {
            if caller.app != files() {
                return refused("the app list is answered to Files alone");
            }
            ToolReply {
                accepted: true,
                message: "listed".into(),
                applications: applications(inner),
                ..ToolReply::default()
            }
        }
        ToolIntent::DocumentApps { path } => document_apps(inner, caller, path),
        ToolIntent::OpenDocument { path, app } => {
            open_document(inner, caller, path, app.as_deref())
        }
        ToolIntent::OpenContent { name, hash, app } => open_content(inner, caller, name, hash, app),
        ToolIntent::OpenLink { url } => open_link(inner, caller, url),
        ToolIntent::OpenApplication { app } => open_application(inner, caller, app),
        ToolIntent::UninstallApplication { app } => uninstall(inner, caller, app),
        ToolIntent::WorkspaceSettings { route } => workspace_settings(inner, caller, *route),
        ToolIntent::IdentityBackup => match inner.identity_backup() {
            Ok(()) => accepted("opened"),
            Err(why) => refused(&why),
        },
        // Every other intent opens a package at the typed context it carries.
        _ => open_tool(inner, caller, request),
    }
}

/// The media attached now, as Files lists them.
fn drives(inner: &Inner) -> Vec<DriveEntry> {
    inner
        .now
        .lock_recover()
        .media
        .iter()
        .take(MAX_LISTED_DRIVES)
        .map(|medium| DriveEntry {
            id: drive_id(medium),
            label: medium.label.clone().unwrap_or_default(),
            size_bytes: medium.size,
            // The session announces the media a person plugs in, not the disks the machine was
            // built with.
            internal: false,
            open_at: medium
                .mount
                .exists()
                .then(|| medium.mount.display().to_string()),
        })
        .collect()
}

/// What [`ToolIntent::OpenDrive`] names a medium by: its block device's own name, which the wire's
/// drive ids allow.
fn drive_id(medium: &Medium) -> String {
    medium
        .device
        .rsplit('/')
        .next()
        .unwrap_or(&medium.device)
        .to_owned()
}

/// The person's apps, as the session's lists last read them.
fn applications(inner: &Inner) -> Vec<AppEntry> {
    inner
        .now
        .lock_recover()
        .apps
        .clone()
        .unwrap_or_default()
        .into_iter()
        .take(MAX_LISTED_APPS)
        .collect()
}

/// Open the drive `drive` in Files, where it is mounted: the folder is what the person asked to
/// see.
fn open_drive(inner: &Inner, caller: &Caller, drive: &str) -> ToolReply {
    if caller.app != files() {
        return refused("a drive is opened from Files alone");
    }
    let Some(medium) = inner
        .now
        .lock_recover()
        .media
        .iter()
        .find(|medium| drive_id(medium) == drive)
        .cloned()
    else {
        return refused("no such drive is attached");
    };
    match inner.launches.ask(
        files_on(&medium.mount),
        &caller.workspace,
        LaunchPlace::Focus,
        None,
    ) {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// Whether `caller` may open a file and list the apps that open its kind: Files is the person's
/// own view of their files, and any other app only when the signed manifest it was installed with
/// declares `files.open` — its own deliberate ask, which the person saw when they installed it.
fn opens_files(inner: &Inner, caller: &Caller) -> bool {
    caller.app == files() || inner.launches.declares_files_open(&caller.app)
}

/// Open the link `url` in the app this workspace opens links of its scheme with, as a person
/// pressing a link does: the app the person or the workspace chose for the scheme, else a Tilo
/// app that claims it, else the app this machine opens it with.
fn open_link(inner: &Inner, caller: &Caller, url: &str) -> ToolReply {
    let (workspace, person) = defaults_of(inner, caller);
    let Some(launch) = crate::documents::opener(workspace.as_ref(), &person, url) else {
        return refused("nothing on this device opens this link");
    };
    match inner
        .launches
        .ask(launch, &caller.workspace, LaunchPlace::Focus, None)
    {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// The defaults the caller's workspace keeps, and the person at this device, as the shell last
/// showed them.
fn defaults_of(
    inner: &Inner,
    caller: &Caller,
) -> (Option<desktop_policy::WorkspaceDefaults>, String) {
    let defaults = inner.defaults.lock_recover();
    (
        defaults.workspaces.get(&caller.workspace).cloned(),
        defaults.person.clone(),
    )
}

/// The apps that open the document at `path` in the caller's workspace, the one it opens with
/// today first: what Files' "Open with" lists and what opening the document starts. Decided on
/// the asking thread, from what the shell last showed: no pass of the session's loop is waited on.
fn openers(inner: &Inner, caller: &Caller, path: &Path) -> Vec<Launch> {
    let (workspace, person) = defaults_of(inner, caller);
    crate::documents::openers(workspace.as_ref(), &person, path)
}

/// The apps that open the document at `path` , the one this workspace opens it with today first:
/// what Files' "Open with" lists.
fn document_apps(inner: &Inner, caller: &Caller, path: &str) -> ToolReply {
    if !opens_files(inner, caller) {
        return refused(
            "a file's apps are listed for Files, or for an app that declares files.open",
        );
    }
    // A file of the workspace is read where this device shows it; a kind's name, which names no
    // file, is routed by its extension.
    let shown = document_path(
        &tilo_app_launch::downloaded::workspace_roots(),
        caller,
        path,
    )
    .unwrap_or_else(|_| std::path::PathBuf::from(path));
    let launches = openers(inner, caller, &shown);
    let lists = crate::app_icons::app_lists().unwrap_or_default();
    let documents = crate::documents::candidates(&launches, &lists)
        .into_iter()
        .take(MAX_LISTED_APPS)
        .map(|mut app| {
            // This thread may read the disk: the menu has the app's own icon the first time it opens.
            app.artwork = crate::app_icons::app_png(
                &app.id,
                runtime_interface::tools::DOCUMENT_APP_ARTWORK_PX,
            );
            app
        })
        .collect();
    ToolReply {
        accepted: true,
        message: "listed".into(),
        documents,
        ..ToolReply::default()
    }
}

/// Open the document at `path` in `app`, one of the apps that open its type,
/// or in the app this workspace opens the type with today.
fn open_document(inner: &Inner, caller: &Caller, path: &str, app: Option<&str>) -> ToolReply {
    if !opens_files(inner, caller) {
        return refused("a file is opened by Files, or by an app that declares files.open");
    }
    let shown = match document_path(
        &tilo_app_launch::downloaded::workspace_roots(),
        caller,
        path,
    ) {
        Ok(shown) => shown,
        Err(message) => return refused(&message),
    };
    let launches = openers(inner, caller, &shown);
    let launch = match app {
        Some(app) => launches
            .into_iter()
            .find(|launch| crate::documents::app_of(launch) == Some(app)),
        None => launches.into_iter().next(),
    };
    let Some(launch) = launch else {
        return refused(if app.is_some() {
            "no such app opens this document"
        } else {
            "nothing on this device opens this document"
        });
    };
    match inner
        .launches
        .ask(launch, &caller.workspace, LaunchPlace::Focus, None)
    {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// Where this device shows the document `path` names: a file of this device stays at its path,
/// and a file of the caller's workspace, named by its path there as the workspace's reading of
/// its folders names it (`Plans/trip.pdf`), is that file of the workspace's tree in the mount of
/// `roots` that shows it (`<mount>/.workspaces/<workspace>/Plans/trip.pdf`), so the app that
/// opens it reads the workspace's own file, as the workspace's grants let it.
fn document_path(
    roots: &[std::path::PathBuf],
    caller: &Caller,
    path: &str,
) -> Result<std::path::PathBuf, String> {
    if path.starts_with('/') {
        return Ok(std::path::PathBuf::from(path));
    }
    let shown = roots
        .iter()
        .filter_map(|root| tilo_paths::workspace_tree(root, &caller.workspace))
        .find(|tree| tree.is_dir())
        .ok_or("this device shows none of the workspace's files")?;
    let file = shown.join(path);
    if !file.exists() {
        return Err(format!("the workspace has no {path:?}"));
    }
    Ok(file)
}

/// Open the file `name`, whose bytes the caller's workspace keeps under `hash`, in `app`: the
/// launch a file an app holds opens with, `content:` naming the bytes both apps read, never a
/// path this device has.
fn open_content(inner: &Inner, caller: &Caller, name: &str, hash: &str, app: &str) -> ToolReply {
    if !opens_files(inner, caller) {
        return refused("a file is opened by Files, or by an app that declares files.open");
    }
    let launch = Launch::Content {
        app: app.to_owned(),
        hash: hash.to_owned(),
        name: Some(name.to_owned()),
    };
    match inner
        .launches
        .ask(launch, &caller.workspace, LaunchPlace::Focus, None)
    {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// Open an app from the person's list, by a Tilo package id or the machine's own desktop id.
fn open_application(inner: &Inner, caller: &Caller, app: &str) -> ToolReply {
    if caller.app != files() {
        return refused("an app is opened from Files alone");
    }
    let known = inner.now.lock_recover().apps.as_ref().is_some_and(|apps| {
        apps.iter().any(|listed| {
            listed.id == app
                || listed
                    .package
                    .as_deref()
                    .is_some_and(|package| package == app)
        })
    });
    if !known {
        return refused("no such app is listed here");
    }
    let launch = Launch::parse(app)
        .or_else(|| Launch::parse(&format!("{}{app}", tilo_app_launch::launch::HOST_PREFIX)));
    let Some(launch) = launch else {
        return refused("this app has nothing to start");
    };
    match inner
        .launches
        .ask(launch, &caller.workspace, LaunchPlace::Focus, None)
    {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// Open the package `request` names at the context it asks for: a terminal at a folder, a settings
/// route, a container shell.
fn open_tool(inner: &Inner, caller: &Caller, request: &ToolRequest) -> ToolReply {
    let Some(package) = request.intent.package_id() else {
        return refused("this request opens no app");
    };
    let Some(launch) = Launch::parse(package) else {
        return refused("this request opens no app");
    };
    // The tool reads what it was opened for from its own process: the launcher hands it on as
    // `TILO_TOOL_CONTEXT` .
    let context = serde_json::to_string(&request.intent).ok();
    match inner
        .launches
        .ask(launch, &caller.workspace, LaunchPlace::Focus, context)
    {
        Ok(()) => accepted("opened"),
        Err(message) => refused(&message),
    }
}

/// Ask the person whether to uninstall `app` : the loop asks it on its next pass.
fn uninstall(inner: &Inner, caller: &Caller, app: &str) -> ToolReply {
    if caller.app != files() {
        return refused("an app is uninstalled from Files alone");
    }
    let (reply, answered) = std::sync::mpsc::sync_channel(1);
    inner.asks.lock_recover().push(Ask::Uninstall {
        app: app.to_owned(),
        reply,
    });
    (inner.wake)();
    match answered.recv_timeout(ANSWER_WAIT) {
        Ok(Ok(())) => accepted("asked"),
        Ok(Err(message)) => refused(&message),
        Err(_) => refused("the question could not be put up"),
    }
}

/// Show workspace settings for the caller's workspace, on `route` 's tab: the loop puts the sheet
/// up on its next pass, and only where that workspace is the one in front, so a request never
/// switches what the person sees.
fn workspace_settings(inner: &Inner, caller: &Caller, route: WorkspaceSettingsRoute) -> ToolReply {
    let (reply, answered) = std::sync::mpsc::sync_channel(1);
    inner.asks.lock_recover().push(Ask::WorkspaceSettings {
        workspace: caller.workspace.clone(),
        route,
        reply,
    });
    (inner.wake)();
    match answered.recv_timeout(ANSWER_WAIT) {
        Ok(Ok(())) => accepted("opened"),
        Ok(Err(message)) => refused(&message),
        Err(_) => refused("workspace settings did not open in time"),
    }
}

/// A request that was taken.
fn accepted(message: &str) -> ToolReply {
    ToolReply {
        accepted: true,
        message: message.into(),
        ..ToolReply::default()
    }
}

/// A request that was not taken, and why.
fn refused(message: &str) -> ToolReply {
    ToolReply {
        accepted: false,
        message: message.into(),
        ..ToolReply::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn medium(device: &str) -> Medium {
        Medium {
            device: format!("/org/freedesktop/UDisks2/block_devices/{device}"),
            label: Some("KINGSTON".into()),
            size: 64_000_000_000,
            mount: std::path::PathBuf::from("/run/media/themselves/KINGSTON"),
        }
    }

    tilo_test_env::scenario! {
        fn the_tools_api_answers_drives_openers_and_the_app_list;

        phase a_drive_is_named_by_its_block_device_and_is_open_only_when_mounted;
        {
            let handle = Handle::new(Arc::new(Launches::default()), std::sync::Arc::new(|| {}));
            handle.saw_media(vec![medium("sdb1")]);
            let listed = drives(&handle.inner);
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].id, "sdb1");
            assert_eq!(listed[0].label, "KINGSTON");
            assert!(
                listed[0].open_at.is_none(),
                "a mount the machine does not have is not open"
            );
        }

        phase the_apps_that_open_a_document_are_answered_to_files_alone;
        {
            let handle = Handle::new(Arc::new(Launches::default()), std::sync::Arc::new(|| {}));
            let caller = Caller {
                app: "so.tilo.notes".into(),
                workspace: "ws".into(),
            };
            let reply = document_apps(&handle.inner, &caller, "/home/you/notes.pdf");
            assert!(!reply.accepted);
            assert!(reply.documents.is_empty());
        }

        phase a_workspace_file_opens_from_the_workspace_tree_on_this_device;
        {
            let mount = tempfile::tempdir().unwrap();
            let workspace = "ws1";
            let tree = tilo_paths::workspace_tree(mount.path(), workspace).unwrap();
            std::fs::create_dir_all(tree.join("Plans")).unwrap();
            std::fs::write(tree.join("Plans/trip.pdf"), b"%PDF-1.4").unwrap();
            let caller = Caller {
                app: "so.tilo.file-explorer".into(),
                workspace: workspace.into(),
            };
            let roots = [
                std::path::PathBuf::from("/nowhere/mounted"),
                mount.path().to_path_buf(),
            ];
            assert_eq!(
                document_path(&roots, &caller, "Plans/trip.pdf").unwrap(),
                tree.join("Plans/trip.pdf"),
                "a path in the workspace is its file in the mount that shows the workspace"
            );
            assert_eq!(
                document_path(&roots, &caller, "/home/you/notes.pdf").unwrap(),
                std::path::PathBuf::from("/home/you/notes.pdf"),
                "a file of this device stays where it is"
            );
            let gone = document_path(&roots, &caller, "Plans/gone.pdf").unwrap_err();
            assert!(gone.contains("Plans/gone.pdf"), "{gone}");
            let other = Caller {
                app: "so.tilo.file-explorer".into(),
                workspace: "ws2".into(),
            };
            assert!(
                document_path(&roots, &other, "Plans/trip.pdf").is_err(),
                "another workspace's path never reaches this workspace's tree"
            );
        }
    }

    /// Which app opens a file is decided on the asking thread, from what the shell last showed:
    /// two opens at once both reach the launcher with the app that opens the file while the
    /// session's loop makes no pass, as when it is busy starting what the last open asked for.
    #[test]
    fn two_opens_at_once_are_routed_while_the_loop_makes_no_pass() {
        const READER: &str = "so.tilo.reader";
        crate::app_icons::set_lists(crate::lists::Lists::fixed(crate::lists::AppLists {
            candidates: vec![desktop_policy::AppCandidate::package(
                READER.into(),
                "Reader".into(),
                &["md".into()],
                &[],
                &[],
                false,
            )],
            ..crate::lists::AppLists::default()
        }));
        let launches = Arc::new(Launches::default());
        let (woke, wakes) = std::sync::mpsc::channel();
        launches.waking(Arc::new(move || {
            let _ = woke.send(());
        }));
        let handle = Handle::new(Arc::clone(&launches), Arc::new(|| {}));
        handle.saw_defaults(1, "person", std::collections::BTreeMap::new);
        let folder = tempfile::tempdir().unwrap();
        let walk = folder.path().join("walk.md");
        std::fs::write(&walk, "# A walk").unwrap();

        let opens: Vec<_> = (0..2)
            .map(|_| {
                let inner = Arc::clone(&handle.inner);
                let path = walk.display().to_string();
                std::thread::spawn(move || {
                    let files = Caller {
                        app: files(),
                        workspace: "ws".into(),
                    };
                    open_document(&inner, &files, &path, None)
                })
            })
            .collect();
        // Nothing takes the tools service's asks: each open is decided where it was asked, and
        // reaches the launcher as a launch of the app that opens the file.
        for _ in 0..2 {
            wakes
                .recv_timeout(Duration::from_secs(60))
                .expect("each open reaches the launcher without a pass of the loop");
        }
        let waiting = launches.take_waiting();
        assert_eq!(waiting.len(), 2, "both opens reach the launcher");
        assert!(
            handle.take_asks().is_empty(),
            "no open asked the loop anything"
        );
        for request in waiting {
            assert_eq!(
                crate::documents::app_of(&request.launch),
                Some(READER),
                "the app that opens Markdown opens it"
            );
            request.answer(Ok(()));
        }
        for open in opens {
            let reply = open.join().expect("the opening thread");
            assert!(reply.accepted, "{}", reply.message);
        }
    }
}
