//! Tilolang processes: one process per workspace and app, which runs that app's code in that
//! workspace, each view's call in it (`docs/designs/app-language/app-window.md`).
//!
//! The device's daemon runs them, as it runs the rest of its work: one [`Processes`] per daemon,
//! started with it whether or not anyone is signed in at a desktop. A desktop session is a client
//! that hands each window's instance over on the shell link the daemon started it with
//! (`runtime_portal::device_processes`, [`Processes::for_the_shell`]), and the daemon starts the
//! process of a call that shows nothing the same way ([`Processes::hand_over_now`]).
//!
//! A tilolang app's window holds none of its data and no collaboration connection: on Linux a spare
//! window process the session binds to the app, on macOS a launch of the window. The session hands each window's instance to the process of its
//! workspace and app, and the daemon takes it from the person's shell alone, for a workspace the
//! device has for them:
//!
//! - the process's end of the window's patch connection, whose other end the window took on its
//!   link (`runtime_portal::process_link::ToProcess::Patch`);
//! - the instance's collaboration connection, attested as that window of the app's launch, exactly
//!   as a later window's own connection is: the broker attributes it from the session's record,
//!   never from the process;
//! - its identity-service connection, opened and named for the app and workspace;
//! - the connection to the app's origin connector, when its types hold an outside service's
//!   resources;
//! - its module, read from the installation verified as a launch verifies it, in a sealed memfd.
//!
//! The person's region formats and zone ride with the instance, and are said again on every
//! process's socket when they change them in Settings ([`Processes::locale_changed`]): their
//! windows' dates, clocks and weeks follow where they stand, without waiting for a restart.
//!
//! A process is started through the platform's launcher ([`spawn_host`]; on Linux the launch kind
//! "tilolang process", `tilo-launcher tilolang-process`; on macOS the tilolang runtime's binary in a
//! Seatbelt sandbox), keyed by its workspace, its app and the runtimes it runs on, with the storage
//! of that workspace and app. It stays once the last of its calls ended, which it says on its
//! socket, and ends when nothing called it for [`IDLE`]: a person who closes an app and opens it
//! again finds it running.
//!
//! On Linux the daemon keeps one spare process ready for each pair of runtimes it started a
//! process on ([`Processes::keep_spare`]): started through the same launcher into the same sandbox,
//! its runtime loaded, holding nothing of any app's and no connection but its link. The next start
//! of a process on those runtimes, a window's or a call's that shows nothing, takes it instead of
//! starting one: it is recorded as that app's in that workspace then, and handed its line and its
//! instance as a process started for it would be. Starting a process and entering its sandbox is
//! most of what opening an app costs, and it is paid ahead, off any open's path.
//!
//! In a development session (`TILO_LAUNCHER_LIVE_MODULES`), a reinstall of an app a process runs is
//! verified as a launch verifies it and handed to the process on its socket ([`Processes::reinstalled`]):
//! its open windows take the new build over without restarting, as `tilolang dev` expects.
//!
//! Every call opens what it works on from the workspace's store:
//! a process keeps no copy of its own on disk.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[cfg(target_os = "linux")]
use runtime_portal::device_processes::{FromDevice, HandedFds, HandedInstance, ToDevice};
use runtime_portal::device_processes::{MediaChange, Running};
use runtime_portal::process_link::{
    AppBuild, Descriptor, FromProcess, InstanceFds, InstanceRequest, MediaCommand, MediaView,
    OpenRequest, Packet as _, Shows, TaskFds, TaskRequest, ToProcess,
};
use tilo_actions::remote::launch_attestation::OpenLine;
use tilo_app_host::collab_app_broker::CallReach;
use tilo_lock::MutexRecover as _;

use super::package_runs::{Verified, installed_apps, runs_in_process, verified_installed};

mod engines;

/// Hand the process behind `socket` the instance `request` with its connections, keeping them
/// to hand to another process should this one have ended.
fn send_instance(
    socket: &Descriptor,
    request: &InstanceRequest,
    fds: &InstanceFds,
) -> std::io::Result<()> {
    ToProcess::Instance {
        request: Box::new(request.clone()),
        fds: fds.try_clone()?,
    }
    .send(socket)
}

/// The resident memory of the process `pid` in KiB, as the kernel counts it: what a spare costs
/// while it waits to be taken.
#[cfg(target_os = "linux")]
fn resident_kib(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

/// What the last hand-over found of the modules it handed a process: the app, how many parts it
/// carries and how many the device's cache held. A test reads this to say an open compiled
/// nothing, without a clock.
#[cfg(feature = "test-support")]
static LAST_HANDOVER: std::sync::Mutex<Option<(String, usize, usize)>> =
    std::sync::Mutex::new(None);

/// Keep what a hand-over of `app` found as [`LAST_HANDOVER`].
#[cfg(feature = "test-support")]
fn remember_handover(app: &str, parts: usize, cached: usize) {
    *LAST_HANDOVER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((app.to_owned(), parts, cached));
}

/// What the device's providers published and what the last hand-over handed of it, in bytes.
#[cfg(feature = "test-support")]
static LAST_PROVIDED: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

/// [`LAST_PROVIDED`], for a test.
#[cfg(feature = "test-support")]
pub fn last_provided() -> Option<(usize, usize)> {
    *LAST_PROVIDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`LAST_HANDOVER`], for a test.
#[cfg(feature = "test-support")]
pub fn last_handover() -> Option<(String, usize, usize)> {
    LAST_HANDOVER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// The app that keeps each person's own views (`apps/tl/views`): views they, their agents or
/// others wrote, which read whatever the workspace has installed.
const PERSON_VIEWS_APP: &str = "so.tilo.lang.views";

/// How long a process runs on with no call before it ends: long enough that an app closed and
/// opened again finds its process running, short enough that the apps of an afternoon don't hold a
/// small device's memory. It is the one period every app process the daemon runs keeps
/// ([`crate::IDLE`]).
pub use crate::IDLE;

/// How many of its last error lines a process that ended without saying why is reported by.
const SAID_LINES: usize = 8;

/// Where the hosts of a workspace's agent tasks keep what they compile, beside its apps': no app
/// id starts with a dot.
const TASK_STORAGE: &str = ".tasks";

/// What the windows a workspace's views show on web pages are granted to write: nothing an app
/// or a task keeps.
const PAGE_STORAGE: &str = ".pages";

// Where each spare process keeps what it keeps, beside the workspaces' processes: a directory of
// its own, which no other process is handed and which goes when it ends. No workspace id starts
// with a dot.
#[cfg(target_os = "linux")]
use launcher::run::tilolang_process::SPARE_STORAGE;
/// [`SPARE_STORAGE`] where no launcher keeps spares: a page session's storage is named as one.
#[cfg(not(target_os = "linux"))]
const SPARE_STORAGE: &str = ".spares";

/// How long after a start a spare is started for the next one: the start opens its app in this
/// time, and a spare entering its sandbox and loading its runtime at once would take the cores
/// that open runs on.
#[cfg(target_os = "linux")]
const SPARE_AFTER_START: std::time::Duration = std::time::Duration::from_secs(2);

/// A process started ahead of the start that takes it ([`Processes::keep_spare`]): in its
/// sandbox, its runtime loaded, waiting on its link, of no app and no workspace yet.
#[cfg(target_os = "linux")]
struct Spare {
    /// The daemon's end of its link.
    socket: Descriptor,
    /// As it started, already let go by the app host that holds it: it was handed nothing to hold.
    started: Started,
    said: Said,
    /// Its storage, its alone, which the daemon removes once it ends; none where the app host
    /// started it, whose launcher removes it in its own account.
    storage: Option<PathBuf>,
}

/// A process that runs no app's instances: an agent task's host, or the window of a view shown on
/// a web page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Alone {
    Task(String),
    /// The page window's start, numbered apart from every other.
    Page(u64),
    /// The device's engine host, which runs every app's engine work that needs nothing of the
    /// app's own ([`engines`]).
    Engines,
}

/// What identifies one process: one workspace and one app, on the runtimes its package names; or
/// one process of its own ([`Alone`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct HostKey {
    workspace: String,
    app: String,
    /// What the process runs instead of instances, for one that takes none.
    alone: Option<Alone>,
    /// The page session of another person this process runs, apart from every other: named
    /// afresh for each, so no process and no storage is ever shared with the device's own
    /// person's instances or with another session's ([`Instance::apart`]).
    session: Option<Apart>,
    /// The tilolang runtime and the Tilo runtime it runs on: an instance runs only in a process of
    /// the runtimes its package names.
    runtime: String,
    app_runtime: String,
}

/// A page session of another person than the device's: named afresh, and the person at it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Apart {
    named: String,
    person: String,
}

impl HostKey {
    /// The name of what the process keeps within its workspace's storage: its app's id, or the
    /// name of what runs alone, which for the engine host is named beside the workspaces' since
    /// it serves every one of them.
    fn storage_name(&self) -> &str {
        match &self.alone {
            Some(Alone::Task(_)) => TASK_STORAGE,
            Some(Alone::Page(_)) => PAGE_STORAGE,
            Some(Alone::Engines) => engines::ENGINE_STORAGE,
            None => &self.app,
        }
    }

    /// Where within the processes' storage this process keeps what it keeps: the engine host's
    /// own directory beside the workspaces' (it runs every workspace's shared work, so it has
    /// none of its own), its workspace's directory for its app or what runs alone, or for a page
    /// session a spare's own directory, which is removed with the process ([`remove_storage`]).
    fn storage_named(&self) -> String {
        match (&self.alone, &self.session) {
            (Some(Alone::Engines), _) => self.storage_name().to_owned(),
            (_, Some(session)) => format!("{SPARE_STORAGE}/{}", session.named),
            (_, None) => format!("{}/{}", self.workspace, self.storage_name()),
        }
    }

    /// Whether this is the process of the app's own instances in its workspace: what its
    /// daemon line and its own secrets are for. A page session of another person is not.
    fn own(&self) -> bool {
        self.alone.is_none() && self.session.is_none()
    }
}

/// How the start of an app's run that shows nothing ends ([`Processes::starts`]).
pub(crate) type Ends = tokio::sync::oneshot::Sender<Result<(), String>>;

/// A running process.
struct Host {
    /// The daemon's end of its socket.
    socket: Arc<Descriptor>,
    /// The process this host runs in, as the daemon started it: whose line asks for its calls.
    pid: u32,
    /// The windows whose instances it runs, each with its app and which call it reaches.
    instances: HashMap<u64, (String, CallReach)>,
    /// Which start of the process this is, so the end of an earlier one never retires a later one.
    generation: u64,
    /// The build of each app it runs, the one it was handed last.
    builds: HashMap<String, Build>,
    /// Since when it runs no call: it ends [`IDLE`] after.
    idle_since: Option<Instant>,
    /// The sessions whose seats handed it the instances it runs: the process ends when the last
    /// of them does, since what it drew was that session's windows. Empty for a process the
    /// daemon started on its own (a call that shows nothing), which no session served.
    sessions: std::collections::HashSet<u64>,
}

/// The build of an app a process runs: its module's hash.
struct Build {
    module: u64,
}

/// What became of an app's installed build for a process that runs the app
/// ([`Processes::reinstalled`]).
#[derive(Debug, PartialEq, Eq)]
enum Later {
    /// The process was handed it, and runs it from now on.
    Handed,
    /// It is the build the process runs.
    Same,
    /// It names other runtimes than the process runs: only a process of those runs it.
    OtherRuntimes,
}

/// What a session is told of the instances it handed over that must move to a process of other
/// runtimes: whether it still listens.
pub(crate) type Moves = dyn Fn(Running) -> bool + Send + Sync;

/// One instance, as the desktop hands it over: the app and workspace it runs in, the window it
/// draws (or none, for an action that shows nothing), who is at it, and the connections the
/// desktop made for it.
pub struct Instance {
    pub app: String,
    pub workspace: String,
    /// The window's instance: the tab it takes.
    pub instance: u64,
    /// The member at the window, whose steps its undo takes back.
    pub person: String,
    /// The process's end of the window's patch connection: `None` for an instance that shows
    /// nothing.
    pub patch: Option<Descriptor>,
    /// The instance's collaboration connection, attested as that window, or as an instance that
    /// shows nothing.
    pub collaboration: Descriptor,
    /// Its identity-service connection, named for the app and workspace.
    pub identity: Descriptor,
    /// Its connection to the app's origin connector, when the app has one.
    pub origin: Option<Descriptor>,
    /// Its connection to the device's content store, scoped to the app in its workspace: the
    /// files a person chooses, the pictures its document holds.
    pub content: Option<Descriptor>,
    /// Its connection to the person's chooser, when this session serves one.
    pub chooser: Option<Descriptor>,
    /// Its connection to the person's clipboard, when this session serves one.
    pub clipboard: Option<Descriptor>,
    /// Its connection to this session's tools service, whose far end answers for this app: what
    /// `File.open` asks which app opens a file and starts it.
    pub tools: Option<Descriptor>,
    /// The record the window was asked to show, by its id.
    pub document: Option<String>,
    /// The item the window opens on, by its anchor.
    pub reveal: Option<String>,
    /// What the window opens: a file, as content the instance reads from the content store, or a
    /// link it hands its package's `open-link`.
    pub open: Option<OpenRequest>,
    /// The person's formats and language, as the session resolved them: what the instance writes
    /// its dates and clocks in, and the language its window reads every word in.
    pub locale: runtime_portal::process_link::Locale,
    /// Where the workspace's resources open on the web, as JSON, when the session knows it: what
    /// the instance's host mints a resource's `share-link` under
    /// ([`runtime_portal::process_link::InstanceRequest::link_home`]).
    pub link_home: Option<String>,
    /// The instance is a page session of another person than this device's: it runs in a
    /// process of its own, with storage of its own that goes with it, so nothing of theirs is
    /// in memory or on disk beside the device's own instances or past the session.
    pub apart: bool,
    /// The session whose seat handed the instance over, when a person's shell did: the process
    /// it runs in ends with that session, since what it draws is that session's window. None for
    /// a call the daemon starts on its own, which no session served.
    pub session: Option<u64>,
    /// The instance shows the person at an apart page their own records, which only their own
    /// devices hold: its collaboration connection is the page's line, and it runs on its
    /// process's memory alone (`InstanceRequest::carried`).
    pub carried: bool,
    /// The instance is a view a web page of a workspace shows, not a window a person's desktop
    /// holds: a page fills a whole browser tab, and reads what the shell shows from the device's
    /// dispatch (`InstanceRequest::page`).
    pub page: bool,
}

#[cfg(target_os = "linux")]
impl Instance {
    /// The instance the shell of `session` handed over, with the connections it opened for it.
    fn handed(
        instance: HandedInstance,
        fds: HandedFds,
        origin: Option<Descriptor>,
        session: u64,
    ) -> Self {
        Self {
            app: instance.app,
            workspace: instance.workspace,
            instance: instance.instance,
            person: instance.person,
            patch: fds.patch,
            collaboration: fds.collaboration,
            identity: fds.identity,
            origin,
            content: fds.content,
            chooser: fds.chooser,
            clipboard: fds.clipboard,
            tools: fds.tools,
            document: instance.document,
            reveal: instance.reveal,
            open: instance.open,
            locale: instance.locale,
            link_home: instance.link_home,
            // The shell hands over its own person's windows.
            apart: false,
            session: Some(session),
            carried: false,
            page: false,
        }
    }
}

/// Whether the device has the person's workspace of this id: the only workspaces the shell's
/// hand-overs run in. Only a Linux shell hands its windows' instances over.
#[cfg(target_os = "linux")]
pub(crate) type Has = dyn Fn(&str) -> bool + Send + Sync;

#[cfg(target_os = "linux")]
use crate::apps::presses::SignsPresses;

/// How an installed app is verified for a process: the workspace it is installed in, the app,
/// and the publisher keys that workspace refuses.
type Verifies =
    dyn Fn(&str, &str, &tilo_app_package::RevocationList) -> Result<Verified, String> + Send + Sync;

/// What starts a host here ([`spawn_host`]): `tilo-launcher`, which builds its sandbox, on Linux.
#[cfg(target_os = "linux")]
pub type Launcher = PathBuf;

/// What starts a host here ([`spawn_host`]): the installed packages, whose tilolang runtime the
/// host runs from in its sandbox (Seatbelt on macOS, an `AppContainer` on Windows).
#[cfg(any(target_os = "macos", windows))]
pub type Launcher = package_store::Catalog;

/// Nothing, on Android: the daemon starts no host there ([`spawn_host`]), since an app runs in
/// the Tilo app's own process.
#[cfg(target_os = "android")]
pub type Launcher = ();

/// Who plays what: what the system's media controls are told, and which process and instance
/// plays each Playback, so a control the person presses reaches it.
#[derive(Default)]
struct Playing {
    told: Option<Arc<dyn Fn(MediaChange) + Send + Sync>>,
    /// The process and instance playing each Playback, by its id.
    where_played: HashMap<String, (HostKey, u64)>,
}

/// How the shell's hand-overs reach the device's origin connectors, which the daemon runs
/// ([`crate::apps::Apps`]).
#[cfg(target_os = "linux")]
pub(crate) trait Origins: Send + Sync {
    /// The connection an instance of `app` in `workspace` reaches its origin's connector over,
    /// when the app has one.
    ///
    /// # Errors
    /// Its connector cannot be started.
    fn connection(&self, app: &str, workspace: &str) -> Result<Option<Descriptor>, String>;

    /// Attach `connection` to `app`'s connector of `origin` in `workspace`.
    ///
    /// # Errors
    /// The app reaches no such origin, or its connector cannot be started.
    fn attach(
        &self,
        app: &str,
        origin: &str,
        workspace: &str,
        connection: &Descriptor,
    ) -> Result<(), String>;
}

/// What records that an app was started from the cache: its id.
type Opened = dyn Fn(&str) + Send + Sync;

/// Where a workspace's content as this device's person reads it comes from: its owners' limits
/// on what members post there and the content a limit refused, as the Workspace package's root
/// carries them (`tilolang_tilo::content::WorkspaceContent` JSON). The daemon hands it to each
/// window's process, which serves it as `workspace.content`.
#[cfg(target_os = "linux")]
pub(crate) trait ContentOf: Send + Sync {
    /// The reading of `workspace` for this device's person, now. It reads the workspace's store,
    /// so it is awaited: a process starting never waits on it.
    fn content(&self, workspace: &str) -> futures_util::future::BoxFuture<'static, Option<String>>;
}

/// What this device says of the actions an app declares, for the person at a window of it
/// (`tilo_actions::shown::ActionDecision` JSON): handed with the window's launch, so its first
/// frame shows its controls as decided. It reads only what the device keeps, so a launch does
/// not wait on it.
pub(crate) trait VerdictsOf: Send + Sync {
    /// The decisions of `app`'s declared actions for `person` in `workspace` now, and of anything
    /// of each app in `uses` (the packages it uses that are installed as apps).
    fn declared(
        &self,
        workspace: &str,
        person: &str,
        app: &str,
        uses: &[&str],
    ) -> std::io::Result<String>;
}

/// The tilolang processes this device runs, by workspace, app and runtimes.
pub struct Processes {
    /// Where processes keep what their instances keep, and where windows kept it before.
    data_home: PathBuf,
    /// The platform's launcher, which starts each process in its sandbox ([`spawn_host`]).
    launcher: Launcher,
    verifies: Box<Verifies>,
    /// Records each app started, through the device's package cache ([`super::packages::opened`]).
    opened: Box<Opened>,
    /// The daemon ended this person's part. No delayed warm-up or outstanding
    /// call may launch another process on their behalf.
    stopped: AtomicBool,
    running: Mutex<HashMap<HostKey, Host>>,
    /// The runs that show nothing, by number, with their app and workspace: each start is told
    /// why once its run or its process ends. One that took a call by then was answered.
    pub(crate) starts: Mutex<HashMap<u64, (String, String, Ends)>>,
    /// The line each run that holds an app's connection for its holder came on, with its app and
    /// workspace: closed when that run or its process ends, or the device stops the connection.
    held_lines: Mutex<HashMap<u64, (String, String, OpenLine)>>,
    generations: AtomicU64,
    /// Whether the app store is watched for reinstalls.
    follows_reinstalls: AtomicBool,
    /// What each app here plays, as the system's media controls hear it.
    playing: Mutex<Playing>,
    /// Who is told of the instances that must move to a process of other runtimes, by the session
    /// whose seat follows them ([`Self::follow_moves`]).
    moves: Mutex<HashMap<u64, Arc<Moves>>>,
    /// Runs of a window's instance that are no longer the window's, by their process's start and
    /// the instance: one that moved to another process, or one whose window was closed and opened
    /// again (it takes its tab, and so its instance, again) before this run said it ended. The
    /// process still says each ended, later, and that end is not the window's instance's, which
    /// runs on, elsewhere or in that same process.
    superseded: Mutex<std::collections::HashSet<(u64, u64)>>,
    /// The seat whose session handed each window's instance over, by instance: a move is told to
    /// that seat alone, of its own instances alone.
    handed_by: Mutex<HashMap<u64, u64>>,
    /// The providers this device registered, whose packages each instance is handed
    /// ([`InstanceRequest::provided`]).
    provided: OnceLock<tilo_workspace_service::workspaces::providers::Providers>,
    /// What each workspace trusts for packages, as this device holds it, once the daemon keeps
    /// its workspaces here ([`Self::read_trust_from`]): the publishers an instance's app is
    /// refused by. Nothing runs before then.
    /// Kept weakly: the workspaces this device serves supply it, and the processes it starts
    /// for them never keep them alive.
    trust: OnceLock<std::sync::Weak<dyn crate::apps::LaunchGrantsSource>>,
    /// Where each workspace's content is read, once the daemon keeps its workspaces here
    /// ([`Self::read_content_from`]): what each window's process serves as `workspace.content`.
    #[cfg(target_os = "linux")]
    content_of: OnceLock<Arc<dyn ContentOf>>,
    /// What each window is handed of its app's declared actions, once the daemon decides them
    /// here ([`Self::decide_verdicts_with`]).
    verdicts_of: OnceLock<Arc<dyn VerdictsOf>>,
    /// The content last handed to each workspace's processes, so a reading that did not move is
    /// said no second time.
    contents: Mutex<HashMap<String, String>>,
    /// What the tests say is installed here, in place of the app store's catalogue: the apps an
    /// instance that uses packages is handed.
    #[cfg(test)]
    installed_for_test: OnceLock<std::collections::BTreeMap<String, String>>,
    /// The daemon's launch records, once it keeps them: each process this device starts is
    /// written there, so a connection from it is admitted as the app it runs.
    attests: OnceLock<Arc<crate::apps::Launched>>,
    /// The engine jobs its processes run, once the daemon keeps them: each move a process reports
    /// is written there as the device's record, and a process that runs one is never closed as
    /// idle.
    jobs: OnceLock<Arc<super::jobs::DeviceJobs>>,
    /// Where each engine job this device admitted runs, until it ends.
    engines: Mutex<engines::Engines>,
    /// What makes the daemon line of each app's own process, once the daemon serves them.
    own_lines: OnceLock<OwnLines>,
    /// The device's one wasm compiler: the cache of modules compiled ahead of time for this
    /// device, under the person's data directory. `None` when it cannot be made, and each
    /// module then runs on the interpreter in the process that gets it.
    compiler: OnceLock<Option<Arc<tilo_wasm_aot::Cache>>>,
    /// The device's app host (`runtime_portal::app_host`), where a daemon that runs as the
    /// device's own account has each process started as `tilo-app`, once this daemon is the
    /// device's ([`crate::apps::Apps::from_env`]).
    #[cfg(target_os = "linux")]
    app_host: OnceLock<PathBuf>,
    /// The spare process ready on each pair of runtimes, the tilolang runtime's and the Tilo
    /// runtime's, and the pairs one is being started on.
    #[cfg(target_os = "linux")]
    spares: Mutex<Spares>,
    /// Whether this device keeps spares, once its daemon says so ([`Self::keep_spares`]).
    #[cfg(target_os = "linux")]
    keeps_spares: AtomicBool,
}

/// The spares of a device ([`Processes::keep_spare`]).
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Spares {
    ready: HashMap<(String, String), Spare>,
    starting: std::collections::HashSet<(String, String)>,
}

impl Processes {
    /// The processes this device starts through `launcher`, keeping what they keep under the
    /// person's data directory: the XDG data home on Linux, Application Support on a Mac.
    #[must_use]
    pub fn new(launcher: Launcher) -> Arc<Self> {
        let data_home = tilo_paths::data_dir().unwrap_or_else(|| PathBuf::from("/nonexistent"));
        Self::with(data_home, launcher, Box::new(verified_installed))
    }

    /// Processes over `data_home`, started through `launcher` and running what `verifies` verified.
    #[must_use]
    pub fn with(data_home: PathBuf, launcher: Launcher, verifies: Box<Verifies>) -> Arc<Self> {
        Self::recording(
            data_home,
            launcher,
            verifies,
            Box::new(super::packages::opened),
        )
    }

    /// [`Self::with`], recording each app it starts with `opened`.
    fn recording(
        data_home: PathBuf,
        launcher: Launcher,
        verifies: Box<Verifies>,
        opened: Box<Opened>,
    ) -> Arc<Self> {
        Arc::new(Self {
            data_home,
            launcher,
            verifies,
            opened,
            stopped: AtomicBool::new(false),
            running: Mutex::new(HashMap::new()),
            starts: Mutex::default(),
            held_lines: Mutex::default(),
            generations: AtomicU64::new(1),
            follows_reinstalls: AtomicBool::new(false),
            playing: Mutex::new(Playing::default()),
            moves: Mutex::default(),
            superseded: Mutex::default(),
            handed_by: Mutex::default(),
            provided: OnceLock::new(),
            trust: OnceLock::new(),
            #[cfg(target_os = "linux")]
            content_of: OnceLock::new(),
            verdicts_of: OnceLock::new(),
            contents: Mutex::new(HashMap::new()),
            #[cfg(test)]
            installed_for_test: OnceLock::new(),
            attests: OnceLock::new(),
            jobs: OnceLock::new(),
            engines: Mutex::default(),
            own_lines: OnceLock::new(),
            compiler: OnceLock::new(),
            #[cfg(target_os = "linux")]
            app_host: OnceLock::new(),
            #[cfg(target_os = "linux")]
            spares: Mutex::default(),
            #[cfg(target_os = "linux")]
            keeps_spares: AtomicBool::new(false),
        })
    }

    /// Have the device's app host listening at `socket` start every process from now on: a
    /// daemon that runs as the device's own account runs none of an app's code itself.
    #[cfg(target_os = "linux")]
    pub(crate) fn hosting_connections_at(&self, socket: PathBuf) {
        let _ = self.app_host.set(socket);
    }

    /// The device's compiled modules, on the one compiler, made the first time a module is
    /// handed to a process.
    fn compiler(&self) -> Option<Arc<tilo_wasm_aot::Cache>> {
        self.compiler
            .get_or_init(|| package_actions::compiled::compiler_in(&self.data_home))
            .clone()
    }

    /// Fill in the machine code the process `module` runs from the cache the installs fill:
    /// each part it holds is handed over, and a part it does not is left without an entry — it
    /// runs on the interpreter this time — and compiled on a thread of its own for the next
    /// hand-over, so no open waits for a compile. Answers how many parts the module carries and
    /// how many the cache held.
    fn compile(&self, module: &mut runtime_portal::process_link::Module) -> (usize, usize) {
        let parts: Vec<&[u8]> = std::iter::once(&module.wasm)
            .chain(module.imports.iter())
            .map(Vec::as_slice)
            .collect();
        if parts.is_empty() {
            return (0, 0);
        }
        let Some(compiler) = self.compiler() else {
            return (parts.len(), 0);
        };
        let (entries, cached) = super::compiled::at_open(&compiler, &parts);
        // A part the cache does not hold leaves an empty place so the rest stay aligned; none
        // held leaves the bundle as the session handed it over.
        if cached > 0 {
            module.compiled = entries;
        }
        if cached < parts.len() {
            tracing::debug!(
                parts = parts.len(),
                cached,
                "a tilolang module runs interpreted this time: the cache does not hold it yet"
            );
        }
        (parts.len(), cached)
    }

    /// Record each process this device starts in `attests` from now on: the daemon's launch
    /// records, from which a connection is admitted as the app the process runs.
    pub(crate) fn attesting(self: &Arc<Self>, attests: Arc<crate::apps::Launched>) -> Arc<Self> {
        let _ = self.attests.set(attests);
        Arc::clone(self)
    }

    /// Keep the engine jobs these processes run in `jobs` from now on: each move a process
    /// reports is written there as the device's record, and a job cancelled there is told to the
    /// process that runs it.
    pub fn serving_jobs(self: &Arc<Self>, jobs: Arc<super::jobs::DeviceJobs>) -> Arc<Self> {
        let running = Arc::downgrade(self);
        jobs.serve_processes(running);
        let _ = self.jobs.set(jobs);
        Arc::clone(self)
    }

    /// The engine jobs these processes run, once the daemon keeps them.
    fn jobs(&self) -> Option<&Arc<super::jobs::DeviceJobs>> {
        self.jobs.get()
    }

    /// Whether a job `key`'s process runs has not ended: such a process is never idle.
    fn holds_jobs(&self, key: &HostKey, generation: u64) -> bool {
        self.jobs().is_some_and(|jobs| {
            jobs.live(&super::jobs::ProcessKey {
                workspace: key.workspace.clone(),
                app: key.app.clone(),
                generation,
            }) > 0
        })
    }

    /// Hand the process of each app's own instances started from now on its daemon line, made by
    /// `lines`: that process, and a page session's (whose line carries its web requests alone),
    /// never a task's host or a page's window, which run code that is not the app's.
    pub(crate) fn serve_own_lines(&self, lines: OwnLines) {
        let _ = self.own_lines.set(lines);
    }

    /// Tell `told` what each app here plays, as its Playback moves, and stop telling the one
    /// before. The system's media controls show every Playback and press the one a key reaches.
    pub fn on_media(&self, told: Arc<dyn Fn(MediaChange) + Send + Sync>) {
        self.playing.lock_recover().told = Some(told);
    }

    /// Tell `told` of the instances the session whose seat is `session` handed over that must move
    /// to a process of other runtimes ([`Self::reinstalled`]), in place of what it was told on
    /// before. `told` answers whether it still listens.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn follow_moves(&self, session: u64, told: Arc<Moves>) {
        self.moves.lock_recover().insert(session, told);
    }

    /// Run `command` as the Playback `id`'s own action, on the instance that plays it. Whether a
    /// process here plays it.
    pub fn media_command(&self, id: &str, command: MediaCommand) -> bool {
        let found = self
            .playing
            .lock_recover()
            .where_played
            .get(id)
            .map(|(key, instance)| (key.clone(), *instance));
        let Some((key, instance)) = found else {
            return false;
        };
        let socket = self
            .running()
            .get(&key)
            .map(|process| Arc::clone(&process.socket));
        let Some(socket) = socket else {
            return false;
        };
        if let Err(error) = (ToProcess::MediaCommand { instance, command }).send(&socket) {
            tracing::warn!(%error, workspace = %key.workspace, app = %key.app, "a media control did not reach its app");
            return false;
        }
        true
    }

    /// Show `anchor` in the window `instance` of `app` in `workspace`, in the process that runs
    /// it: whether one does.
    pub fn reveal(&self, workspace: &str, app: &str, instance: u64, anchor: String) -> bool {
        let socket = self
            .running()
            .iter()
            .find(|(key, process)| {
                key.workspace == workspace
                    && key.app == app
                    && process.instances.contains_key(&instance)
            })
            .map(|(_, process)| Arc::clone(&process.socket));
        let Some(socket) = socket else {
            return false;
        };
        if let Err(error) = (ToProcess::Reveal { instance, anchor }).send(&socket) {
            tracing::warn!(%error, workspace, app, "a window was not told what to show");
            return false;
        }
        true
    }

    /// What the instance `instance` of `key` plays now, told to whoever serves the media
    /// controls: its Playback's view, or the id of the one it stopped playing.
    fn media(&self, key: &HostKey, instance: u64, view: Option<&MediaView>) {
        let change = {
            let mut playing = self.playing.lock_recover();
            let change = if let Some(view) = view {
                playing
                    .where_played
                    .insert(view.id.clone(), (key.clone(), instance));
                MediaChange::Playing(view.clone())
            } else {
                let stopped = playing
                    .where_played
                    .iter()
                    .find(|(_, (held, held_instance))| {
                        held.workspace == key.workspace
                            && held.app == key.app
                            && *held_instance == instance
                    })
                    .map(|(id, _)| id.clone());
                let Some(stopped) = stopped else {
                    return;
                };
                playing.where_played.remove(&stopped);
                MediaChange::Stopped(stopped)
            };
            drop(playing);
            change
        };
        let told = self.playing.lock_recover().told.clone();
        if let Some(told) = told {
            told(change);
        }
    }

    /// Hand each instance started from now on what `providers` publish.
    pub fn read_provided_from(
        &self,
        providers: tilo_workspace_service::workspaces::providers::Providers,
    ) {
        let _ = self.provided.set(providers);
    }

    /// Verify every app an instance runs against what its workspace trusts, as `trust` reads it
    /// from the workspace this device holds, from now on.
    pub(crate) fn read_trust_from(&self, trust: &Arc<dyn crate::apps::LaunchGrantsSource>) {
        let _ = self.trust.set(Arc::downgrade(trust));
    }

    /// The publisher keys `workspace` refuses, as this device holds it now.
    ///
    /// # Errors
    /// The daemon keeps no workspaces here yet, or holds no copy of `workspace`: nothing of it is
    /// judged, so nothing of it runs.
    fn revoked(&self, workspace: &str) -> Result<tilo_app_package::RevocationList, String> {
        self.trust
            .get()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(super::package_runs::not_loaded)?
            .refused_publishers(workspace)
    }

    /// Read each workspace's content from `content` from now on: what each window's process
    /// serves as `workspace.content` when it starts, and what they are told again whenever
    /// [`Self::content_changed`] says the workspace's content moved. Only a Linux daemon serves
    /// the shell's windows a content reading.
    #[cfg(target_os = "linux")]
    pub(crate) fn read_content_from(&self, content: Arc<dyn ContentOf>) {
        let _ = self.content_of.set(content);
    }

    /// Hand each window started from now on what `verdicts` says of its app's declared actions.
    #[cfg(target_os = "linux")]
    pub(crate) fn decide_verdicts_with(&self, verdicts: Arc<dyn VerdictsOf>) {
        let _ = self.verdicts_of.set(verdicts);
    }

    /// The workspace's content as an instance is handed it: how long the reading is, and the
    /// reading sealed (none where none was read yet). The content a limit refused has no cap, so
    /// it travels beside the packet, as the module does. Reading it waits on the workspace's
    /// store, which a process starting never does: [`Self::content_changed`] tells the instance
    /// once it is read.
    fn content(&self, workspace: &str) -> std::io::Result<(u64, Option<Descriptor>)> {
        let reading = self
            .contents
            .lock_recover()
            .get(workspace)
            .cloned()
            .unwrap_or_default();
        seal_text("tilo-content", &reading)
    }

    /// What an instance is handed beside its request, sealed: the device's verdicts for its app,
    /// the apps installed here (when its app uses packages), the workspace's content and the
    /// providers' packages it uses.
    fn sealed_beside(
        &self,
        instance: &Instance,
        uses_packages: bool,
        uses: &[String],
    ) -> std::io::Result<SealedBeside> {
        let began = std::time::Instant::now();
        let installed = if uses_packages {
            // The tests name the apps installed here in place of the app store's catalogue.
            #[cfg(test)]
            let installed = self
                .installed_for_test
                .get()
                .cloned()
                .unwrap_or_else(installed_apps);
            #[cfg(not(test))]
            let installed = installed_apps();
            installed
        } else {
            std::collections::BTreeMap::new()
        };
        let listed_us = began.elapsed().as_micros();
        let (verdicts_len, verdicts) = self.launch_verdicts(instance, &installed)?;
        let (installed_len, installed) = seal_installed(&installed)?;
        let decided_us = began.elapsed().as_micros();
        let (content_len, workspace_content) = self.content(&instance.workspace)?;
        let content_us = began.elapsed().as_micros();
        let (provided_len, provided) = self.provided(uses)?;
        let provided_us = began.elapsed().as_micros();
        Ok(SealedBeside {
            steps_us: [listed_us, decided_us, content_us, provided_us],
            verdicts_len,
            verdicts,
            installed_len,
            installed,
            content_len,
            workspace_content,
            provided_len,
            provided,
        })
    }

    /// The members of `workspace` moved — its governance named or admitted someone, a person
    /// renamed themselves, or an agent's grant was made or one was installed: say it on every
    /// process running a window of it, so the views that name people read the workspace's
    /// members again. The reading itself is the store's, which each process asks for.
    #[cfg(target_os = "linux")]
    pub(crate) fn members_changed(&self, workspace: &str) {
        // Only the processes running instances read the members: a spare waiting on its window
        // names nobody yet, and a task's or a page's host is no window's. The sockets are taken
        // before anything is sent: a send blocks while a link is full, and that process may be
        // waiting on this daemon to answer before it reads again.
        let sockets: Vec<(String, Arc<Descriptor>)> = {
            let hosts = self.running();
            hosts
                .iter()
                .filter(|(key, host)| {
                    key.alone.is_none() && key.workspace == workspace && !host.instances.is_empty()
                })
                .map(|(key, host)| (key.app.clone(), Arc::clone(&host.socket)))
                .collect()
        };
        for (app, socket) in sockets {
            if let Err(error) = (ToProcess::Members {
                workspace: workspace.to_owned(),
            })
            .send(&socket)
            {
                tracing::warn!(
                    %error,
                    workspace,
                    app,
                    "a tilolang process was not told the workspace's members changed"
                );
            }
        }
    }

    /// The content of `workspace` moved — its owners set another limit, or a host refused content
    /// or kept it once a limit was raised, or a process of it started before it was read: say it
    /// on every process running a window of it, so the views that read `workspace.content` show
    /// the refusal or its going. A reading that did not move is said no second time.
    #[cfg(target_os = "linux")]
    pub(crate) async fn content_changed(&self, workspace: &str) {
        let Some(content) = self.content_of.get() else {
            return;
        };
        let reading = content.content(workspace).await.unwrap_or_default();
        {
            let mut contents = self.contents.lock_recover();
            if contents.get(workspace).is_some_and(|said| said == &reading) {
                return;
            }
            contents.insert(workspace.to_owned(), reading.clone());
        }
        for (app, socket) in self.sockets(|key| key.workspace == workspace) {
            // Each process reads the reading from a buffer of its own, so the whole of it travels
            // beside the packet however much a limit refused.
            let sealed = match seal_text("tilo-content", &reading) {
                Ok(sealed) => sealed,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        workspace,
                        app,
                        "a workspace's content was sealed for no process"
                    );
                    continue;
                }
            };
            if let Err(error) = ToProcess::Content(runtime_portal::process_link::WorkspaceContent {
                workspace: workspace.to_owned(),
                content_len: sealed.0,
                reading: sealed.1,
            })
            .send(&socket)
            {
                tracing::warn!(
                    %error,
                    workspace,
                    app,
                    "a tilolang process was not told the workspace's content changed"
                );
            }
        }
    }

    /// Read every workspace's content again: what a daemon told of writes it missed does, so no
    /// process keeps a reading that moved without it hearing.
    #[cfg(target_os = "linux")]
    pub(crate) async fn content_refresh_all(&self) {
        let mut workspaces: Vec<String> = {
            let running = self.running();
            running.keys().map(|key| key.workspace.clone()).collect()
        };
        workspaces.sort();
        workspaces.dedup();
        for workspace in workspaces {
            self.content_changed(&workspace).await;
        }
    }

    /// What the providers publish of the packages `uses` names, as an instance is handed it: how
    /// long the JSON list is, and the list sealed (none where it names none). An instance is
    /// handed only the packages its app compiles against, so its opening costs the same however
    /// many the device's providers publish.
    fn provided(&self, uses: &[String]) -> std::io::Result<(u64, Option<Descriptor>)> {
        let mut packages = self
            .provided
            .get()
            .map(tilo_workspace_service::workspaces::providers::Providers::packages)
            .unwrap_or_default();
        #[cfg(feature = "test-support")]
        let published = serde_json::to_string(&packages).map_or(0, |all| all.len());
        packages.retain(|package| uses.contains(&package.app));
        #[cfg(feature = "test-support")]
        let handed = serde_json::to_string(&packages).map_or(0, |some| some.len());
        #[cfg(feature = "test-support")]
        LAST_PROVIDED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace((published, handed));
        if packages.is_empty() {
            return Ok((0, None));
        }
        let packages = serde_json::to_vec(&packages).map_err(std::io::Error::other)?;
        let sealed = runtime_portal::process_link::descriptor_of_buffer(
            tilo_render_protocol::shm::sealed_blob("tilo-provided", &packages)?,
        )?;
        Ok((packages.len() as u64, Some(sealed)))
    }

    fn running(&self) -> std::sync::MutexGuard<'_, HashMap<HostKey, Host>> {
        self.running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The app and link of every process running windows (not a task's host) that `which` picks.
    /// A send to a process blocks while its link is full, and a process may be waiting on this
    /// daemon to answer before it reads again: what is told to several processes is sent with
    /// the lock on the running ones let go, so no start waits behind one busy process.
    fn sockets(&self, which: impl Fn(&HostKey) -> bool) -> Vec<(String, Arc<Descriptor>)> {
        self.running()
            .iter()
            .filter(|(key, _)| key.alone.is_none() && which(key))
            .map(|(key, process)| (key.app.clone(), Arc::clone(&process.socket)))
            .collect()
    }

    /// The processes running now, each by its workspace and app, with the calls it runs.
    #[must_use]
    pub fn instances(&self) -> Vec<Running> {
        let mut processes: Vec<_> = self
            .running()
            .iter()
            .filter(|(key, _)| key.alone.is_none())
            .map(|(key, process)| {
                let mut instances: Vec<u64> = process.instances.keys().copied().collect();
                instances.sort_unstable();
                Running {
                    workspace: key.workspace.clone(),
                    app: key.app.clone(),
                    instances,
                }
            })
            .collect();
        processes.sort();
        processes
    }

    /// Say on every process running now that the person's formats or language changed: the
    /// instances write the times and days their windows show again in the new formats (their
    /// week's first day, their date and clock styles), and their windows read their words in the
    /// language, where they stand. A process started later is handed them with its first instance.
    pub fn locale_changed(&self, locale: &runtime_portal::process_link::Locale) {
        // A task's host takes nothing after its task.
        for (app, socket) in self.sockets(|_| true) {
            if let Err(error) = ToProcess::Locale(locale.clone()).send(&socket) {
                // Its follow thread reads the end of the socket and forgets it: the next instance
                // starts another.
                tracing::warn!(
                    %error,
                    app,
                    "a tilolang process was not told the person's formats or language changed"
                );
            }
        }
    }

    /// What the daemon hands each connection the person's shell opened to these
    /// processes: a packet socket handed over on the native endpoint, admitted by the account the
    /// kernel names for it and a one-use secret the shell asked for on its own link
    /// (`runtime_collab::wire::shell::ShellCall::Processes`), whose one ask is answered on a
    /// thread of its own, for a workspace `has` says the device has for the person. What reaches
    /// an app's origin connector, for a handed instance or a service of the shell, is `origins`,
    /// and what signs each press of the person at a handed window is `signs`. Only a Linux shell
    /// hands its windows' instances over.
    #[cfg(target_os = "linux")]
    pub(crate) fn for_the_shell(
        self: &Arc<Self>,
        has: Box<Has>,
        origins: Arc<dyn Origins>,
        signs: Arc<SignsPresses>,
    ) -> tilo_app_host::shell::ShellProcesses {
        let (processes, has) = (Arc::clone(self), Arc::<Has>::from(has));
        Arc::new(move |connection: Descriptor, session: u64| {
            let (processes, has, origins, signs) = (
                Arc::clone(&processes),
                Arc::clone(&has),
                Arc::clone(&origins),
                Arc::clone(&signs),
            );
            let answering = std::thread::Builder::new()
                .name("tilolang-handover".into())
                .spawn(move || processes.answer(&connection, session, &*has, &*origins, signs));
            if let Err(error) = answering {
                tracing::error!(%error, "a hand-over to the processes was not answered");
            }
        })
    }

    /// Answer the one ask on `connection`, which the shell opened.
    #[cfg(target_os = "linux")]
    fn answer(
        self: &Arc<Self>,
        connection: &Descriptor,
        session: u64,
        has: &Has,
        origins: &dyn Origins,
        signs: Arc<SignsPresses>,
    ) {
        let asked = match ToDevice::receive(connection) {
            Ok(Some(asked)) => asked,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "a hand-over to the processes does not read");
                return;
            }
        };
        let answer = match asked {
            ToDevice::Instance { instance, fds } => {
                FromDevice::Handed(self.take_handed(*instance, fds, has, (origins, signs), session))
            }
            ToDevice::Locale(locale) => {
                self.locale_changed(&locale);
                FromDevice::Told
            }
            // The windows ask what their person may do of the device itself.
            ToDevice::Access { .. } => FromDevice::Told,
            ToDevice::Running => FromDevice::Running(self.instances()),
            ToDevice::Task { request, fds } => FromDevice::Started(if has(&request.workspace) {
                super::package_runs::task_runtimes().and_then(|runs_on| {
                    self.start_task(*request, fds, runs_on)
                        .map_err(|error| error.to_string())
                })
            } else {
                Err(format!(
                    "this device has no workspace {} of yours",
                    request.workspace
                ))
            }),
            ToDevice::Origin {
                app,
                origin,
                workspace,
                connection: theirs,
            } => FromDevice::Attached(if has(&workspace) {
                origins.attach(&app, &origin, &workspace, &theirs)
            } else {
                Err(format!("this device has no workspace {workspace} of yours"))
            }),
            ToDevice::Media { id, command } => {
                FromDevice::Pressed(self.media_command(&id, command))
            }
            ToDevice::Reveal {
                workspace,
                app,
                instance,
                anchor,
            } => FromDevice::Pressed(
                has(&workspace) && self.reveal(&workspace, &app, instance, anchor),
            ),
            ToDevice::FollowMoves => {
                if let Err(error) = FromDevice::Following.send(connection) {
                    tracing::warn!(%error, "the session follows no moves");
                    return;
                }
                let following = match connection.try_clone() {
                    Ok(following) => following,
                    Err(error) => {
                        tracing::warn!(%error, "the session follows no moves");
                        return;
                    }
                };
                self.follow_moves(
                    session,
                    Arc::new(move |moved| {
                        FromDevice::Moved(moved)
                            .send(&following)
                            .inspect_err(|error| {
                                tracing::debug!(%error, "a session stopped following moves");
                            })
                            .is_ok()
                    }),
                );
                return;
            }
            ToDevice::FollowMedia => {
                if let Err(error) = FromDevice::Following.send(connection) {
                    tracing::warn!(%error, "the desktop's media controls follow nothing");
                    return;
                }
                // The connection stays open while it is told: the next to follow replaces it.
                let following = match connection.try_clone() {
                    Ok(following) => following,
                    Err(error) => {
                        tracing::warn!(%error, "the desktop's media controls follow nothing");
                        return;
                    }
                };
                self.on_media(Arc::new(move |change| {
                    if let Err(error) = FromDevice::Media(change).send(&following) {
                        tracing::debug!(%error, "the desktop's media controls stopped following");
                    }
                }));
                return;
            }
        };
        if let Err(error) = answer.send(connection) {
            tracing::warn!(%error, "a hand-over to the processes was not answered");
        }
    }

    /// Run the instance the shell handed over, in a workspace the device has for the person:
    /// whether its process started for it, or why it runs nowhere.
    #[cfg(target_os = "linux")]
    fn take_handed(
        self: &Arc<Self>,
        instance: HandedInstance,
        mut fds: HandedFds,
        has: &Has,
        (origins, signs): (&dyn Origins, Arc<SignsPresses>),
        session: u64,
    ) -> Result<bool, String> {
        if !has(&instance.workspace) {
            return Err(format!(
                "this device has no workspace {} of yours",
                instance.workspace
            ));
        }
        let (app, window) = (instance.app.clone(), instance.instance);
        // The window's presses are signed for this app in this workspace, and nothing else: the
        // instance never holds the connection, so its process asks for none.
        if let Some(presses) = fds.presses.take() {
            crate::apps::presses::serve(presses, (instance.workspace.clone(), app.clone()), signs);
        }
        // The instance reaches its app's origin connector, which the daemon runs, as the daemon's
        // own instances do.
        let origin = origins.connection(&app, &instance.workspace)?;
        self.hand_over_now(Instance::handed(instance, fds, origin, session))
            .map_err(|error| {
                tracing::error!(
                    %error,
                    app,
                    instance = window,
                    "a tilolang instance was not handed to its process"
                );
                error.to_string()
            })
    }

    /// Hand `instance` to the process of its workspace and app, starting the process when none
    /// runs: whether it started the process. It verifies the package and may start the process, so
    /// it runs off any thread that must not wait. An [`Instance`] with no patch shows nothing: the
    /// host runs the app's code for the call and draws nothing, till its caller ends it.
    ///
    /// # Errors
    /// The app does not verify, its module cannot be sealed, or no process takes the instance.
    pub fn hand_over_now(self: &Arc<Self>, instance: Instance) -> std::io::Result<bool> {
        let refused =
            |what: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, what);
        let began = std::time::Instant::now();
        let revoked = self.revoked(&instance.workspace).map_err(refused)?;
        let trusted_us = began.elapsed().as_micros();
        let verified =
            (self.verifies)(&instance.workspace, &instance.app, &revoked).map_err(refused)?;
        let verified_us = began.elapsed().as_micros();
        self.record_opened(&instance.app);
        let key = HostKey {
            workspace: instance.workspace.clone(),
            app: instance.app.clone(),
            alone: None,
            session: instance.apart.then(|| Apart {
                named: uuid::Uuid::new_v4().simple().to_string(),
                person: instance.person.clone(),
            }),
            runtime: verified.runtime,
            app_runtime: verified.app_runtime,
        };
        let mut module = self.module_for(&instance.app, verified.module, &key);
        let read_us = began.elapsed().as_micros();
        // The machine code this device runs it as, as the installs compiled it.
        let (parts, cached) = self.compile(&mut module);
        let compiled_us = began.elapsed().as_micros();
        #[cfg(feature = "test-support")]
        remember_handover(&instance.app, parts, cached);
        // A package the app uses that is installed as an app is another app: its instance reads
        // that app's records from where it keeps them.
        let uses_packages = !module.imports.is_empty();
        let uses = module.uses()?;
        let module = module.encode();
        let build = Build {
            module: hash(&module),
        };
        let module_len = module.len() as u64;
        let module = runtime_portal::process_link::descriptor_of_buffer(
            tilo_render_protocol::shm::sealed_blob("tilolang-module", &module)?,
        )?;
        let sealed = self.sealed_beside(&instance, uses_packages, &uses)?;
        let request = InstanceRequest {
            app: instance.app.clone(),
            workspace: instance.workspace.clone(),
            instance: instance.instance,
            person: instance.person,
            module_len,
            // An instance with no patch connection draws nothing: it runs the app's actions for
            // whoever invokes them.
            shows: if instance.patch.is_some() {
                runtime_portal::process_link::Shows::View
            } else {
                runtime_portal::process_link::Shows::Nothing
            },
            formats: instance.locale.formats,
            // The person's language, as this session resolved it: their windows read every word in
            // it, so the process that draws them must not read its own process's language instead.
            language: instance.locale.language,
            // The zone they read their dates and clocks in, as the session resolved it: what a day
            // and the time of day their windows show read by, wherever the device is.
            zone: instance.locale.zone,
            document: instance.document,
            reveal: instance.reveal,
            open: instance.open,
            installed_len: sealed.installed_len,
            content_len: sealed.content_len,
            link_home: instance.link_home.clone(),
            provided_len: sealed.provided_len,
            verdicts_len: sealed.verdicts_len,
            carried: instance.carried,
            page: instance.page,
        };
        let fds = InstanceFds {
            broker: instance.collaboration,
            identity: instance.identity,
            module,
            window: instance.patch,
            origin: instance.origin,
            content: instance.content,
            chooser: instance.chooser,
            clipboard: instance.clipboard,
            tools: instance.tools,
            verdicts: sealed.verdicts,
            provided: sealed.provided,
            installed: sealed.installed,
            workspace_content: sealed.workspace_content,
        };
        let sealed_us = began.elapsed().as_micros();
        // A window's call is this device's, a page's view's the browser's that shows the page,
        // and a run that shows nothing reaches none.
        let reach = match (request.shows, instance.page) {
            (Shows::Nothing, _) => CallReach::Nothing,
            (Shows::View, true) => CallReach::Page(request.instance),
            (Shows::View, false) => CallReach::Window,
        };
        let started = self.send(&key, (&request, reach), &fds, build, instance.session)?;
        // The workspace's content is read from its store, which waits: off this call, which may
        // come on the app runtime's own thread. The instance is told it once it is read.
        #[cfg(target_os = "linux")]
        if self.content_of.get().is_some() {
            let processes = Arc::clone(self);
            let workspace = key.workspace;
            tilo_rt::part()
                .handle()
                .spawn(async move { processes.content_changed(&workspace).await });
        }
        handed_over(
            (&instance.app, instance.instance),
            began,
            [trusted_us, verified_us, read_us, compiled_us, sealed_us],
            sealed.steps_us,
            (parts, cached, started),
        );
        Ok(started)
    }

    /// Record that `app` was opened, off the caller's thread: it is the store's bookkeeping, and
    /// writing it takes the store's lock and rewrites its registry, which waits on whatever else
    /// holds the store (most of a second, measured). The window waits on none of it.
    fn record_opened(self: &Arc<Self>, app: &str) {
        let (processes, opened) = (Arc::clone(self), app.to_owned());
        let recording = std::thread::Builder::new()
            .name("tilolang-opened".into())
            .spawn(move || (processes.opened)(&opened));
        if recording.is_err() {
            (self.opened)(app);
        }
    }

    /// What this device says of the actions `instance`'s app and the `installed` packages it uses
    /// declare, sealed beside the module so its first frame shows controls already decided: how
    /// long it is, and the sealed answers (none when the device has none to give).
    fn launch_verdicts(
        &self,
        instance: &Instance,
        installed: &std::collections::BTreeMap<String, String>,
    ) -> std::io::Result<(u64, Option<Descriptor>)> {
        let Some(decisions) = self.verdicts_of.get() else {
            return Ok((0, None));
        };
        let uses: Vec<&str> = installed.keys().map(String::as_str).collect();
        let verdicts =
            decisions.declared(&instance.workspace, &instance.person, &instance.app, &uses)?;
        if verdicts.is_empty() {
            return Ok((0, None));
        }
        let sealed = runtime_portal::process_link::descriptor_of_buffer(
            tilo_render_protocol::shm::sealed_blob("tilo-verdicts", verdicts.as_bytes())?,
        )?;
        Ok((verdicts.len() as u64, Some(sealed)))
    }

    /// The module the process `key` runs `app` from, its verified `module`: the person's views get
    /// every installed tilolang app its process can run (`key`'s runtimes), each verified as a launch
    /// verifies it, since a written view reads any type the workspace has.
    fn module_for(
        &self,
        app: &str,
        mut module: runtime_portal::process_link::Module,
        key: &HostKey,
    ) -> runtime_portal::process_link::Module {
        if app != PERSON_VIEWS_APP {
            return module;
        }
        let apps = match app_catalogue::apps::read_from_env() {
            Ok(apps) => apps,
            Err(error) => {
                tracing::error!(%error, "the person's views get no other app: the installed apps are not known");
                return module;
            }
        };
        let revoked = match self.revoked(&key.workspace) {
            Ok(revoked) => revoked,
            Err(error) => {
                tracing::warn!(%error, "the person's views get no other app");
                return module;
            }
        };
        for app in apps
            .iter()
            .filter(|app| app.app_id != PERSON_VIEWS_APP && runs_in_process(&app.app_id))
        {
            let Ok(verified) = (self.verifies)(&key.workspace, &app.app_id, &revoked) else {
                tracing::warn!(package_id = %app.app_id, "the person's views leave out an app that could not be verified");
                continue;
            };
            if verified.runtime != key.runtime || verified.app_runtime != key.app_runtime {
                tracing::warn!(package_id = %app.app_id, "the person's views leave out an app on other runtimes");
                continue;
            }
            if !module.imports.contains(&verified.module.wasm) {
                module.imports.push(verified.module.wasm);
            }
        }
        module
    }

    /// A package was installed, in a development session: every app a running process runs whose
    /// installed build changed is verified as a launch verifies it and handed to that process on its
    /// socket, once, so its open windows take the new build over. A build that only a process of
    /// other runtimes runs moves there: each session that handed over one of the app's instances is
    /// told to hand it over again ([`Self::follow_moves`]), which starts that process, and the
    /// window shows it from there. A build that does not verify is left for the app's next start.
    pub fn reinstalled(&self) {
        let mut moved: Vec<(String, String, Vec<u64>)> = Vec::new();
        {
            let mut running = self.running();
            for (key, process) in running.iter_mut() {
                let mut moving = Vec::new();
                for (app, build) in &mut process.builds {
                    match self.send_later_build(key, &process.socket, app, build) {
                        Ok(Later::Handed) => {
                            tracing::info!(app, workspace = %key.workspace, "a later build was handed to its process");
                        }
                        Ok(Later::Same) => {}
                        Ok(Later::OtherRuntimes) => moving.push(app.clone()),
                        Err(error) => {
                            tracing::warn!(app, workspace = %key.workspace, %error, "a later build was not handed to its process");
                        }
                    }
                }
                for app in moving {
                    // Told once: the process no longer counts the build as one it runs, so the
                    // next reinstall does not move its instances again.
                    process.builds.remove(&app);
                    let mut instances: Vec<u64> = process
                        .instances
                        .iter()
                        .filter(|(_, (runs, _))| *runs == app)
                        .map(|(instance, _)| *instance)
                        .collect();
                    instances.sort_unstable();
                    // They run elsewhere from now on: this process no longer counts them, and
                    // the end it says of each once its window lets go is not theirs.
                    process.instances.retain(|_, (runs, _)| *runs != app);
                    if process.instances.is_empty() {
                        process.idle_since = Some(Instant::now());
                    }
                    self.superseded.lock_recover().extend(
                        instances
                            .iter()
                            .map(|instance| (process.generation, *instance)),
                    );
                    tracing::info!(app, workspace = %key.workspace, ?instances, "a later build runs on other runtimes: its instances move to a process of those");
                    moved.push((key.workspace.clone(), app, instances));
                }
            }
        }
        for (workspace, app, instances) in moved {
            // Each seat hears of the instances it handed over, and of no other seat's.
            let mut by_seat: std::collections::BTreeMap<u64, Vec<u64>> =
                std::collections::BTreeMap::new();
            {
                let handed_by = self.handed_by.lock_recover();
                for instance in instances {
                    if let Some(seat) = handed_by.get(&instance) {
                        by_seat.entry(*seat).or_default().push(instance);
                    }
                }
            }
            for (seat, instances) in by_seat {
                self.tell_moved(
                    seat,
                    Running {
                        workspace: workspace.clone(),
                        app: app.clone(),
                        instances,
                    },
                );
            }
        }
    }

    /// The seat `session` handed over the window `instance`: it alone hears of the instance's
    /// moves. The seat that handed a window's instance first keeps it until it ends, so another
    /// seat naming the same window learns nothing of it.
    fn handed(&self, instance: u64, session: u64) {
        let first = *self
            .handed_by
            .lock_recover()
            .entry(instance)
            .or_insert(session);
        if first != session {
            tracing::warn!(
                instance,
                session,
                "a seat handed over a window another seat's session handed first: it is told nothing of its moves"
            );
        }
    }

    /// Tell the seat `session`, when it follows moves, that its instances `moved` must move.
    fn tell_moved(&self, session: u64, moved: Running) {
        let told = self.moves.lock_recover().get(&session).map(Arc::clone);
        let Some(told) = told else {
            tracing::warn!(app = %moved.app, workspace = %moved.workspace, session, "the session that handed the instances over follows no move: its windows keep the build they run");
            return;
        };
        if !told(moved) {
            let mut following = self.moves.lock_recover();
            if following
                .get(&session)
                .is_some_and(|now| Arc::ptr_eq(now, &told))
            {
                following.remove(&session);
            }
        }
    }

    /// Hand the process `key` behind `socket` the installed build of `app` when it is not `build`, the
    /// one it runs, which it is from then on: whether it was handed, the same, or one only a
    /// process of other runtimes runs.
    fn send_later_build(
        &self,
        key: &HostKey,
        socket: &Descriptor,
        app: &str,
        build: &mut Build,
    ) -> std::io::Result<Later> {
        let refused =
            |what: String| std::io::Error::new(std::io::ErrorKind::PermissionDenied, what);
        let revoked = self.revoked(&key.workspace).map_err(refused)?;
        let verified = (self.verifies)(&key.workspace, app, &revoked).map_err(refused)?;
        let runs_in = HostKey {
            workspace: key.workspace.clone(),
            app: app.to_owned(),
            alone: key.alone.clone(),
            session: key.session.clone(),
            runtime: verified.runtime,
            app_runtime: verified.app_runtime,
        };
        if runs_in != *key {
            return Ok(Later::OtherRuntimes);
        }
        let mut module = self.module_for(app, verified.module, key);
        self.compile(&mut module);
        let module = module.encode();
        let hashed = hash(&module);
        if hashed == build.module {
            return Ok(Later::Same);
        }
        let later = AppBuild {
            app: app.to_owned(),
            module_len: module.len() as u64,
        };
        let module = runtime_portal::process_link::descriptor_of_buffer(
            tilo_render_protocol::shm::sealed_blob("tilolang-module", &module)?,
        )?;
        ToProcess::Build {
            build: later,
            module,
        }
        .send(socket)?;
        build.module = hashed;
        Ok(Later::Handed)
    }

    /// Watch the person's app store for reinstalls, once, in a development session: each one is
    /// [`Self::reinstalled`].
    fn follow_reinstalls(self: &Arc<Self>) {
        let develops = package_store::dev_env::dev_override(launcher::dev_env::LIVE_MODULES_ENV)
            .is_some_and(|value| value == "1");
        if !develops || self.follows_reinstalls.swap(true, Ordering::AcqRel) {
            return;
        }
        let Some(store) = package_store::layout::default_user_root() else {
            tracing::warn!("reinstalls are not followed: there is no app store");
            return;
        };
        let processes = Arc::downgrade(self);
        let started = std::thread::Builder::new()
            .name("tilolang-reinstalls".into())
            .spawn(move || {
                let (replaced, replacements) = std::sync::mpsc::channel();
                let watch = tilo_files::native::watch_changes(
                    &store,
                    |path| {
                        path.file_name()
                            .is_some_and(|name| name == package_store::layout::REGISTRY_FILE)
                    },
                    move || {
                        let _ = replaced.send(());
                    },
                );
                let _watch = match watch {
                    Ok(watch) => watch,
                    Err(error) => {
                        tracing::warn!(%error, store = %store.display(), "reinstalls are not followed");
                        return;
                    }
                };
                while replacements.recv().is_ok() {
                    // A burst of replacements is one look at the store.
                    while replacements.try_recv().is_ok() {}
                    let Some(processes) = processes.upgrade() else {
                        return;
                    };
                    processes.reinstalled();
                }
            });
        if let Err(error) = started {
            tracing::warn!(%error, "reinstalls are not followed");
        }
    }

    /// Send the instance to the process `key`, starting it first when none runs, and note which
    /// call it reaches. Whether it started the process.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "a process is chosen, started and handed the instance in one hold, so it never ends in between"
    )]
    fn send(
        self: &Arc<Self>,
        key: &HostKey,
        (request, reach): (&InstanceRequest, CallReach),
        fds: &InstanceFds,
        build: Build,
        session: Option<u64>,
    ) -> std::io::Result<bool> {
        runs_only_its_app(key, request);
        if let Some(session) = session {
            self.handed(request.instance, session);
        }
        let mut processes = self.running();
        if let Some(process) = processes.get_mut(key) {
            // The window's previous run here has not said it ended yet (its window closed and
            // opened again at once): that end, when it comes, is not this run's.
            let rerun = process.instances.contains_key(&request.instance);
            match send_instance(&process.socket, request, fds) {
                Ok(()) => {
                    if rerun {
                        self.superseded
                            .lock_recover()
                            .insert((process.generation, request.instance));
                    }
                    process.idle_since = None;
                    if let Some(session) = session {
                        process.sessions.insert(session);
                    }
                    // Noted in the same hold that sends it, so a call the instance asks for at once
                    // is resolved only after this.
                    process
                        .instances
                        .insert(request.instance, (request.app.clone(), reach));
                    // Its other windows run the build handed last; a later one reaches them all.
                    process.builds.entry(request.app.clone()).or_insert(build);
                    // No process was started for it: this one takes it, and how soon it runs is
                    // its own loop's to say.
                    tracing::info!(
                        workspace = %key.workspace,
                        app = %key.app,
                        instance = request.instance,
                        "an existing tilolang process took the instance"
                    );
                    return Ok(false);
                }
                // The process is ending: start another.
                Err(error) => {
                    tracing::info!(%error, "a tilolang process's socket is closed");
                    if let Some(ended) = processes.remove(key) {
                        self.starts_end(&ended, &error.to_string());
                    }
                }
            }
        }
        let mut process = self.start(key, None, None)?;
        send_instance(&process.socket, request, fds)?;
        process
            .instances
            .insert(request.instance, (request.app.clone(), reach));
        process.builds.insert(request.app.clone(), build);
        process.sessions.extend(session);
        processes.insert(key.clone(), process);
        self.follow_reinstalls();
        Ok(true)
    }

    /// Which call a command on the line of process `pid` reaches, by the instance it names: the
    /// one that instance was handed with, and none for an instance this process was not handed.
    /// A command that names no instance reaches no call: this process runs its person's windows
    /// and pages and other callers' runs side by side, and its runtime names the instance of
    /// every command it sends. `None` for a pid that is no process of these, which runs no
    /// instance.
    pub(crate) fn call_reach(&self, pid: u32, instance: Option<u64>) -> Option<CallReach> {
        let processes = self.running();
        let process = processes.values().find(|process| process.pid == pid)?;
        let reach = instance
            .and_then(|instance| process.instances.get(&instance))
            .map_or(CallReach::Nothing, |(_, reach)| reach.clone());
        drop(processes);
        Some(reach)
    }

    /// Start a host of its own for the agent task `request`, handed `fds`: a tilolang process
    /// started like every other ([`spawn_host`]), on the tilolang and Tilo runtimes `runs_on`
    /// (those the apps installed here run on, [`super::package_runs::task_runtimes`]), in the same
    /// sandbox as an app's process and granted less: its own storage, and nothing any
    /// app kept. It takes no other task and no instance, and it is followed like every process
    /// here until it ends: once the API closes the task's program connection, or with this
    /// process, whose end of its socket is its lifeline.
    ///
    /// # Errors
    /// The process did not start, or did not take the task.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "the process is started and kept in one hold, so its follow never misses it"
    )]
    pub fn start_task(
        self: &Arc<Self>,
        request: TaskRequest,
        fds: TaskFds,
        (runtime, app_runtime): (String, String),
    ) -> std::io::Result<()> {
        let key = HostKey {
            workspace: request.workspace.clone(),
            app: String::new(),
            alone: Some(Alone::Task(request.task.clone())),
            session: None,
            runtime,
            app_runtime,
        };
        let mut running = self.running();
        let process = self.start(&key, None, None)?;
        let (workspace, task) = (request.workspace.clone(), request.task.clone());
        ToProcess::Task { request, fds }.send(&process.socket)?;
        // It takes nothing more: it ends once its task did.
        let _ = ToProcess::Finish.send(&process.socket);
        running.insert(key, process);
        tracing::info!(%workspace, %task, "a task's host started");
        Ok(())
    }

    /// Show the view `view` of `app` in `workspace` on a web page: its window, started in the
    /// app's own sandbox ([`spawn_host`]) — the profile, network and `/proc` rule the app's
    /// manifest declares — on the runtimes the app's package names and granted none of what the
    /// app keeps, holding the view's patch connection and its end of the page's link. The answer
    /// is the device's end of that link: the window ends once it is closed, and is followed like
    /// every process here until it has.
    ///
    /// # Errors
    /// The app does not verify, or its window did not start.
    pub(crate) fn show_page(
        self: &Arc<Self>,
        app: &str,
        workspace: &str,
        view: crate::apps::OpenedView,
    ) -> std::io::Result<tilo_socket::Stream> {
        let verified = self
            .revoked(workspace)
            .and_then(|revoked| (self.verifies)(workspace, app, &revoked))
            .map_err(std::io::Error::other)?;
        (self.opened)(app);
        let key = HostKey {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            alone: Some(Alone::Page(
                self.generations.fetch_add(1, Ordering::Relaxed),
            )),
            session: None,
            runtime: verified.runtime,
            app_runtime: verified.app_runtime,
        };
        // The window shows the app's page, so it runs in the app's own sandbox: the installation
        // it was verified from is the manifest the launcher reads the profile, network and
        // `/proc` rule from.
        let sandbox = launcher::AppSandbox {
            manifest: verified.manifest,
            payload_root: verified.payload_root,
        };
        let mut running = self.running();
        let process = self.start(&key, Some((view.patch, view.page)), Some(&sandbox))?;
        running.insert(key, process);
        drop(running);
        tracing::info!(%workspace, %app, "a view's page window started");
        Ok(view.link)
    }

    /// Where the process `key` keeps what its instances keep, when this daemon's account runs it.
    fn storage(&self, key: &HostKey) -> PathBuf {
        self.data_home
            .join("tilo")
            .join("tilolang-processes")
            .join(key.storage_named())
    }

    /// Admit the process `pid` behind `socket` as `key`'s: a connection from it is the app it
    /// runs, and the app's own process alone is handed its daemon line.
    fn admit(
        self: &Arc<Self>,
        key: &HostKey,
        socket: &Arc<Descriptor>,
        generation: u64,
        #[cfg_attr(
            not(target_os = "linux"),
            expect(
                unused_mut,
                reason = "only the Linux launch is let go on, and that takes the mut"
            )
        )]
        (mut started, said): (Started, Said),
        storage_alone: Option<PathBuf>,
    ) -> std::io::Result<()> {
        let pid = started.pid;
        self.tell_jobs_under(key, socket);
        // A connection from this process is the app it runs, not the account that started it. A
        // process the app host started is recorded by its pidfd, before it is let go on: the
        // daemon cannot read the start time of another account's process.
        if key.alone != Some(Alone::Engines)
            && let Some(attests) = self.attests.get()
        {
            let own = key.own();
            #[cfg(target_os = "linux")]
            match started.pin() {
                Some(pin) => {
                    attests.record_started_at_pidfd(pid, pin, &key.app, &key.workspace, own);
                }
                None => {
                    if own {
                        let _ = attests.record_own_tilolang(pid, &key.app, &key.workspace);
                    } else {
                        let _ = attests.record_started(pid, &key.app, &key.workspace);
                    }
                }
            }
            #[cfg(not(target_os = "linux"))]
            if own {
                let _ = attests.record_own_tilolang(pid, &key.app, &key.workspace);
            } else {
                let _ = attests.record_started(pid, &key.app, &key.workspace);
            }
        }
        // Recorded: a launch the app host holds goes on with the connections the daemon made for
        // it. One that cannot be released ends here, before anything is handed to it.
        #[cfg(target_os = "linux")]
        started.release()?;
        // The app's own process is handed its daemon line, over the link alone ([`OwnLines`]):
        // recorded first, so the line answers it from its first call. A page session of another
        // person is handed one that carries its web requests alone, made as that person's.
        let viewer = match (&key.alone, &key.session) {
            (None, None) => Some(None),
            (None, Some(apart)) => Some(Some(apart.person.as_str())),
            (Some(_), _) => None,
        };
        if let Some(viewer) = viewer
            && let Some(lines) = self.own_lines.get()
        {
            let handed = lines(pid, &key.app, &key.workspace, viewer)
                .and_then(|line| ToProcess::Daemon { line }.send(socket));
            if let Err(error) = handed {
                tracing::warn!(%error, workspace = %key.workspace, app = %key.app, "an app's tilolang process has no daemon line: it keeps no secret of its own and reaches no web");
            }
        }
        let (processes, followed, key) = (Arc::clone(self), Arc::clone(socket), key.clone());
        std::thread::Builder::new()
            .name("tilolang-process".into())
            .spawn(move || {
                processes.follow(&key, generation, pid, &followed, started.wait, said);
                if let Some(storage) = storage_alone {
                    remove_storage(&storage);
                }
            })?;
        Ok(())
    }

    /// Start the process `key`, with its socket at the launch kind's descriptor (a `page` window
    /// with its patch connection and page link besides), and follow it on a thread of its own
    /// until it ends.
    fn start(
        self: &Arc<Self>,
        key: &HostKey,
        page: Option<(Descriptor, Descriptor)>,
        sandbox: Option<&launcher::AppSandbox>,
    ) -> std::io::Result<Host> {
        // The caller holds running until this host is on the books.
        if self.stopped.load(Ordering::Acquire) {
            return Err(std::io::Error::other(
                "the device stopped serving this person",
            ));
        }
        // An app's process is the spare ready on its runtimes, when one is: the next start there
        // finds another, started off its path.
        #[cfg(target_os = "linux")]
        let spares = page.is_none() && key.alone.is_none();
        #[cfg(target_os = "linux")]
        if spares
            && let Some(spare) = self.take_spare(&(key.runtime.clone(), key.app_runtime.clone()))
        {
            match self.take_up(key, spare) {
                Ok(host) => {
                    self.keep_spare(
                        &(key.runtime.clone(), key.app_runtime.clone()),
                        SPARE_AFTER_START,
                    );
                    return Ok(host);
                }
                Err(error) => {
                    tracing::warn!(%error, workspace = %key.workspace, app = %key.app, "a spare process was not taken up: one is started");
                }
            }
        }
        let storage = self.storage(key);
        // An engine host runs no app, as a spare runs none: no workspace's refusals apply to it,
        // and every job's app is checked as it is handed over.
        let revoked = if key.alone == Some(Alone::Engines) {
            tilo_app_package::RevocationList::default()
        } else {
            self.revoked(&key.workspace)
                .map_err(|why| std::io::Error::new(std::io::ErrorKind::PermissionDenied, why))?
        };
        #[cfg(target_os = "linux")]
        let started_host = self.app_host.get().map(PathBuf::as_path);
        #[cfg(not(target_os = "linux"))]
        let started_host: Option<&Path> = None;
        // A process the app host starts keeps its storage in that account's own data
        // ([`spawn_host`]); one this daemon's account runs keeps it in the daemon's.
        // A page session's storage is its own, made afresh as a spare's is, and removed with the
        // process: by this daemon when its account keeps it, by the app host's launcher when that
        // account does.
        let alone_storage = if started_host.is_some() {
            None
        } else if key.session.is_some() {
            #[cfg(target_os = "linux")]
            launcher::run::tilolang_process::make_storage_dir(&storage)?;
            #[cfg(not(target_os = "linux"))]
            std::fs::create_dir_all(&storage)?;
            Some(storage.clone())
        } else {
            std::fs::create_dir_all(&storage)?;
            None
        };
        let spawned = spawn_host(
            &self.launcher,
            started_host,
            key,
            &storage,
            page,
            sandbox,
            &revoked,
        );
        let (ours, mut started) = match spawned {
            Ok(spawned) => spawned,
            Err(error) => {
                if let Some(storage) = &alone_storage {
                    remove_storage(storage);
                }
                return Err(error);
            }
        };
        let tag = format!("{} {}", key.workspace, key.app);
        let said = started.stderr.take().map(|stderr| {
            std::thread::Builder::new()
                .name("tilolang-process-err".into())
                .spawn(move || last_lines(stderr, &tag))
        });
        let generation = self.generations.fetch_add(1, Ordering::Relaxed);
        let socket = Arc::new(ours);
        let pid = started.pid;
        self.admit(key, &socket, generation, (started, said), alone_storage)?;
        tracing::info!(
            workspace = %key.workspace,
            app = %key.app,
            %pid,
            "tilolang process started"
        );
        // It started on these runtimes: the next start on them finds a spare.
        #[cfg(target_os = "linux")]
        if spares {
            self.keep_spare(
                &(key.runtime.clone(), key.app_runtime.clone()),
                SPARE_AFTER_START,
            );
        }
        Ok(Host {
            socket,
            pid,
            instances: HashMap::new(),
            generation,
            builds: HashMap::new(),
            idle_since: None,
            sessions: std::collections::HashSet::new(),
        })
    }

    /// Keep a spare process ready from now on, as the device's daemon does: each start of an
    /// app's process takes one where it is ready ([`Self::keep_spare`]).
    #[cfg(target_os = "linux")]
    pub(crate) fn keep_spares(&self) {
        self.keeps_spares.store(true, Ordering::Relaxed);
    }

    /// Have a spare process ready on `runtimes`, the tilolang runtime and the Tilo runtime, unless
    /// one is ready or starting, or the person turned spares off (`launch.spare_processes`): it is
    /// started on a thread of its own, `after` from now, never on the path of the start that asked.
    #[cfg(target_os = "linux")]
    pub(crate) fn keep_spare(
        self: &Arc<Self>,
        runtimes: &(String, String),
        after: std::time::Duration,
    ) {
        if self.stopped.load(Ordering::Acquire) || !self.keeps_spares.load(Ordering::Relaxed) {
            return;
        }
        if !settings_store::launch::SPARE_PROCESSES.get() {
            let ready: Vec<Spare> = std::mem::take(&mut self.spares.lock_recover().ready)
                .into_values()
                .collect();
            ready.into_iter().for_each(let_go);
            return;
        }
        {
            let mut spares = self.spares.lock_recover();
            if spares.ready.contains_key(runtimes) || !spares.starting.insert(runtimes.clone()) {
                return;
            }
        }
        let processes = Arc::clone(self);
        let starting = runtimes.clone();
        let spawned = std::thread::Builder::new()
            .name("tilolang-spare".into())
            .spawn(move || {
                std::thread::sleep(after);
                if processes.stopped.load(Ordering::Acquire) {
                    processes.spares.lock_recover().starting.remove(&starting);
                    return;
                }
                let started = if settings_store::launch::SPARE_PROCESSES.get() {
                    processes.start_spare(&starting)
                } else {
                    Err(std::io::Error::other("spare processes were turned off"))
                };
                let mut spares = processes.spares.lock_recover();
                spares.starting.remove(&starting);
                match started {
                    Ok(spare) if processes.stopped.load(Ordering::Acquire) => {
                        drop(spares);
                        let_go(spare);
                    }
                    Ok(spare) => {
                        if let Some(replaced) = spares.ready.insert(starting, spare) {
                            drop(spares);
                            let_go(replaced);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, runtime = %starting.0, app_runtime = %starting.1, "no spare process");
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "no thread to start a spare process on");
            self.spares.lock_recover().starting.remove(runtimes);
        }
    }

    /// Start a spare on `runtimes`: as every process is started ([`spawn_host`]), with storage of
    /// its own, and let go at once by the app host that holds it, since nothing is handed to it
    /// before a start takes it ([`Self::take_up`]). Its storage is named afresh, so no spare is
    /// ever handed what another kept; the daemon removes it when the process ends, and where the
    /// app host started it, in an account the daemon cannot reach, its launcher does.
    #[cfg(target_os = "linux")]
    fn start_spare(&self, (runtime, app_runtime): &(String, String)) -> std::io::Result<Spare> {
        let key = HostKey {
            workspace: SPARE_STORAGE.to_owned(),
            app: uuid::Uuid::new_v4().simple().to_string(),
            alone: None,
            session: None,
            runtime: runtime.clone(),
            app_runtime: app_runtime.clone(),
        };
        let path = self.storage(&key);
        let started_host = self.app_host.get().map(PathBuf::as_path);
        let storage = if started_host.is_some() {
            None
        } else {
            launcher::run::tilolang_process::make_storage_dir(&path)?;
            Some(path.clone())
        };
        // A spare runs no app: no workspace's refusals apply to it until a start takes it, and
        // the start that does checked its app against them.
        let spawned = spawn_host(
            &self.launcher,
            started_host,
            &key,
            &path,
            None,
            None,
            &tilo_app_package::RevocationList::default(),
        );
        let (socket, mut started) = match spawned {
            Ok(spawned) => spawned,
            Err(error) => {
                if let Some(storage) = &storage {
                    remove_storage(storage);
                }
                return Err(error);
            }
        };
        if let Err(error) = started.release() {
            if let Some(storage) = &storage {
                remove_storage(storage);
            }
            return Err(error);
        }
        let said = started.stderr.take().map(|stderr| {
            std::thread::Builder::new()
                .name("tilolang-process-err".into())
                .spawn(move || last_lines(stderr, "spare"))
        });
        tracing::info!(
            pid = started.pid,
            runtime,
            app_runtime,
            "a spare tilolang process started"
        );
        Ok(Spare {
            socket,
            started,
            said,
            storage,
        })
    }

    /// The spare ready on `runtimes`, if one is and it still runs.
    #[cfg(target_os = "linux")]
    fn take_spare(&self, runtimes: &(String, String)) -> Option<Spare> {
        let spare = self.spares.lock_recover().ready.remove(runtimes)?;
        if runtime_portal::process_link::hung_up(&spare.socket) {
            tracing::warn!(
                pid = spare.started.pid,
                "a spare process ended before a start took it"
            );
            let_go(spare);
            return None;
        }
        Some(spare)
    }

    /// Make `spare` the process `key` names: recorded as that app's in that workspace, handed its
    /// own line and followed, exactly as a process started for it ([`Self::start`]).
    #[cfg(target_os = "linux")]
    fn take_up(self: &Arc<Self>, key: &HostKey, spare: Spare) -> std::io::Result<Host> {
        let generation = self.generations.fetch_add(1, Ordering::Relaxed);
        let socket = Arc::new(spare.socket);
        let pid = spare.started.pid;
        self.admit(
            key,
            &socket,
            generation,
            (spare.started, spare.said),
            spare.storage,
        )?;
        tracing::info!(
            target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
            workspace = %key.workspace,
            app = %key.app,
            pid,
            rss_kib = resident_kib(pid),
            "a spare process was taken up"
        );
        Ok(Host {
            socket,
            pid,
            instances: HashMap::new(),
            generation,
            builds: HashMap::new(),
            idle_since: None,
            sessions: std::collections::HashSet::new(),
        })
    }

    /// Follow the process `key` of `generation` over its socket `followed` until it ends: each
    /// instance that ends is noted, then the process's own end and why, and the process is
    /// forgotten.
    fn follow(
        self: &Arc<Self>,
        key: &HostKey,
        generation: u64,
        pid: u32,
        followed: &Descriptor,
        wait: Wait,
        said: Said,
    ) {
        // Why the process says it exits; none when it ended without saying (killed, crashed).
        let mut reason: Option<String> = None;
        loop {
            match FromProcess::receive(followed) {
                Ok(Some(FromProcess::Ended(instance))) => self.ended(key, generation, instance),
                Ok(Some(FromProcess::Exiting(why))) => reason = Some(why),
                Ok(Some(FromProcess::Serves)) => {}
                Ok(Some(FromProcess::Media { instance, view })) => {
                    self.media(key, instance, view.as_ref());
                }
                Ok(Some(FromProcess::EngineStart(job))) => {
                    self.engine_start(key, generation, &job);
                }
                Ok(Some(FromProcess::EngineCancel { job })) => self.engine_cancel(key, &job),
                Ok(Some(FromProcess::Job { job, record })) => {
                    self.job_moved(key, generation, &job, record);
                }
                Ok(None) => break,
                // The packet was taken: the socket carries the next one.
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                    tracing::error!(%error, workspace = %key.workspace, app = %key.app, "a tilolang process said something unreadable");
                }
                // The socket failed: it carries nothing more; the process is waited for.
                Err(error) => {
                    tracing::error!(%error, workspace = %key.workspace, app = %key.app, "a tilolang process's socket failed");
                    break;
                }
            }
        }
        let status = wait();
        // The process ended: nothing that connects from its pid is its app any more, and the
        // jobs it ran did not outlive it.
        if let Some(attests) = self.attests.get() {
            attests.forget(pid);
        }
        if let Some(jobs) = self.jobs() {
            jobs.ended_process(&super::jobs::ProcessKey {
                workspace: key.workspace.clone(),
                app: key.app.clone(),
                generation,
            });
        }
        let clean = status.as_ref().is_ok_and(std::process::ExitStatus::success);
        // Its error output ends with it: what it said last is all read by now.
        let last = said
            .and_then(Result::ok)
            .and_then(|reading| reading.join().ok())
            .unwrap_or_default();
        let reason = reason.unwrap_or_else(|| seen_end(&status, &last));
        if clean {
            tracing::info!(workspace = %key.workspace, app = %key.app, ?status, reason, "tilolang process ended");
        } else {
            tracing::error!(workspace = %key.workspace, app = %key.app, ?status, reason, "tilolang process ended");
        }
        {
            let mut processes = self.running();
            if processes
                .get(key)
                .is_some_and(|process| process.generation == generation)
                && let Some(ended) = processes.remove(key)
            {
                self.starts_end(&ended, &reason);
            }
        }
        self.engines().ended_process(key, generation);
    }

    /// Keep `line`, the line the run `instance` of `app` in `workspace` holds its connection on,
    /// until that run or its process ends ([`Self::close_line_of`]) or the device stops the
    /// connection ([`Self::close_held_lines`]).
    pub(crate) fn hold_line(&self, instance: u64, app: &str, workspace: &str, line: OpenLine) {
        self.held_lines
            .lock_recover()
            .insert(instance, (app.to_owned(), workspace.to_owned(), line));
    }

    /// Close the line the run `instance` held its connection on, if it held one: what its device
    /// attested holds on it no more.
    pub(crate) fn close_line_of(&self, instance: u64) {
        let held = self.held_lines.lock_recover().remove(&instance);
        if let Some((_, _, line)) = held {
            line.close();
        }
    }

    /// Close the line of every run that holds `app`'s connection in `workspace`: the device
    /// stopped it.
    pub(crate) fn close_held_lines(&self, app: &str, workspace: &str) {
        let mut held = self.held_lines.lock_recover();
        held.retain(|_, (of, at, line)| {
            let stopped = of == app && at == workspace;
            if stopped {
                line.close();
            }
            !stopped
        });
    }

    /// Tell the start of each run `ended` carried that it ended with its process, and why.
    fn starts_end(&self, ended: &Host, why: &str) {
        for run in ended.instances.keys() {
            self.close_line_of(*run);
        }
        let mut starts = self.starts.lock_recover();
        for (_, _, start) in ended.instances.keys().filter_map(|run| starts.remove(run)) {
            let _ = start.send(Err(format!("its process ended: {why}")));
        }
    }

    /// The process `key` (its start `generation`) says the instance of the window `instance` ended.
    /// Once its last instance ended it is idle, and ends [`IDLE`] later unless called again.
    fn ended(self: &Arc<Self>, key: &HostKey, generation: u64, instance: u64) {
        // The end of a run the window's instance no longer is: it runs on, and ends with its own.
        if self
            .superseded
            .lock_recover()
            .remove(&(generation, instance))
        {
            return;
        }
        self.handed_by.lock_recover().remove(&instance);
        self.close_line_of(instance);
        let start = self.starts.lock_recover().remove(&instance);
        if let Some((_, _, start)) = start {
            let _ = start.send(Err("it ended before it took a call".to_owned()));
        }
        let idle = {
            let mut processes = self.running();
            let Some(process) = processes
                .get_mut(key)
                .filter(|process| process.generation == generation)
            else {
                return;
            };
            if let Some((app, _)) = process.instances.remove(&instance)
                && !process
                    .instances
                    .values()
                    .any(|(running, _)| *running == app)
            {
                process.builds.remove(&app);
            }
            let idle = process.instances.is_empty();
            if idle {
                process.idle_since = Some(Instant::now());
            }
            // A page session ends with its last instance: what it held goes with it now, not
            // once an idle process would be let go of.
            let ended = (idle && key.session.is_some())
                .then(|| processes.remove(key))
                .flatten();
            drop(processes);
            if let Some(ended) = ended {
                let _ = ToProcess::Finish.send(&ended.socket);
                return;
            }
            idle
        };
        if idle {
            self.idle_later();
        }
    }

    /// Close the processes that are idle by then, [`IDLE`] from now.
    fn idle_later(self: &Arc<Self>) {
        let processes = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("tilolang-process-idle".into())
            .spawn(move || {
                std::thread::sleep(IDLE);
                processes.close_idle(Instant::now());
            });
        if let Err(error) = spawned {
            // With no thread to end it later, it ends now: a process is never left for good.
            tracing::warn!(%error, "no thread to end an idle tilolang process later");
            self.close_idle(
                Instant::now()
                    .checked_add(IDLE)
                    .unwrap_or_else(Instant::now),
            );
        }
    }

    /// Close every process that ran no call for [`IDLE`] by `now`: each ends once it has written
    /// what it keeps.
    fn close_idle(&self, now: Instant) {
        let closed: Vec<Host> = {
            let mut processes = self.running();
            let idle: Vec<HostKey> = processes
                .iter()
                // A process that runs a job is doing work, though it shows nothing: it is never
                // idle while that job has not ended.
                .filter(|(key, process)| {
                    !self.holds_jobs(key, process.generation)
                        && process.instances.is_empty()
                        && process
                            .idle_since
                            .is_some_and(|since| now.saturating_duration_since(since) >= IDLE)
                })
                .map(|(key, _)| key.clone())
                .collect();
            let closed: Vec<Host> = idle
                .iter()
                .filter_map(|key| processes.remove(key))
                .collect();
            drop(processes);
            closed
        };
        for process in closed {
            // The process lets its link go and ends once it runs nothing.
            let _ = ToProcess::Finish.send(&process.socket);
        }
    }

    /// End the process links when the daemon stops serving this person. The
    /// threads following them hold this pool until the processes themselves
    /// exit, so waiting for its last reference would leave both sides waiting.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let running = std::mem::take(&mut *self.running());
        for process in running.into_values() {
            self.starts_end(&process, "the device stopped serving this person");
            let _ = runtime_portal::process_link::close(&process.socket);
        }
        #[cfg(target_os = "linux")]
        {
            let ready = std::mem::take(&mut self.spares.lock_recover().ready);
            ready.into_values().for_each(let_go);
        }
    }

    /// The session whose seat is `session` ended: every process it handed instances to ends with
    /// it, since what it draws is that session's windows and the connection it reads them
    /// through. What it was running ends too, as it would have with the session; the next session
    /// starts a process of its own, a spare where one waits.
    #[cfg(any(target_os = "linux", test))]
    pub(crate) fn seat_ended(&self, session: u64) {
        self.moves.lock_recover().remove(&session);
        let closed: Vec<Host> = {
            let mut processes = self.running();
            let ended: Vec<HostKey> = processes
                .iter_mut()
                .filter_map(|(key, process)| {
                    (process.sessions.remove(&session) && process.sessions.is_empty())
                        .then(|| key.clone())
                })
                .collect();
            let closed: Vec<Host> = ended
                .iter()
                .filter_map(|key| processes.remove(key))
                .collect();
            drop(processes);
            closed
        };
        for process in closed {
            // The process lets its link go and ends once it runs nothing: what it held belonged
            // to the session that ended. What waited on a start of it is told here, since this
            // process is no longer one the follow thread finds to tell.
            self.starts_end(&process, "the session that served it ended");
            let _ = ToProcess::Finish.send(&process.socket);
        }
    }
}

/// A process runs the instances of the one app it was keyed and started for, and never another's:
/// its daemon line is bound to that app, and the grants every request on it is decided by (its
/// secrets, its web) are that app's. Sharing a process between apps would let one app's code act
/// under the other's grants, so handing it another app's instance is a bug that stops here.
fn runs_only_its_app(key: &HostKey, request: &InstanceRequest) {
    assert_eq!(
        request.app, key.app,
        "a tilolang process runs only the instances of the app it was started for"
    );
}

/// What makes the daemon line of the process `pid` the daemon started to run `app`'s instances in
/// `workspace`: the daemon's end served as that app's own connection, or, for a page session of
/// the person `viewer`, as a line that carries that session's web requests alone; and the end the
/// process is handed (`daemon::own_lines`).
pub(crate) type OwnLines =
    Arc<dyn Fn(u32, &str, &str, Option<&str>) -> std::io::Result<Descriptor> + Send + Sync>;

/// What waits for a started host to end, and answers how it ended.
type Wait = Box<dyn FnOnce() -> std::io::Result<std::process::ExitStatus> + Send>;

/// A host as it started: its process, its error output, and what waits for its end.
struct Started {
    pid: u32,
    /// Read here: what it said last is why it ended when it could not say so itself.
    stderr: Option<Box<dyn std::io::Read + Send>>,
    wait: Wait,
    /// The pidfd that pins a process the app host started, as an account of its own whose
    /// `/proc` this daemon cannot read (`ProtectProc=invisible`).
    #[cfg(target_os = "linux")]
    pin: Option<Arc<std::os::fd::OwnedFd>>,
    /// What lets a launch the app host holds go on, once this daemon recorded it, with the
    /// connections the daemon made for it.
    #[cfg(target_os = "linux")]
    release: Option<Box<dyn FnOnce() -> std::io::Result<()> + Send>>,
}

impl Started {
    /// The pidfd that pins it, where the app host started it: the daemon cannot read the start
    /// time of a process of another account.
    #[cfg(target_os = "linux")]
    fn pin(&self) -> Option<Arc<std::os::fd::OwnedFd>> {
        self.pin.clone()
    }

    /// Let a launch the app host holds go on, once it is recorded. Nothing to do for a process
    /// this daemon started itself.
    #[cfg(target_os = "linux")]
    fn release(&mut self) -> std::io::Result<()> {
        match self.release.take() {
            Some(release) => release(),
            None => Ok(()),
        }
    }
}

/// Start the tilolang host `key`, keeping `storage`, on its process link: the one place a host is started, and the only one that names the platform. On Linux the launcher
/// is `tilo-launcher tilolang-process`, which takes the link off its stdin and starts the host in
/// its sandbox; a `page` window's patch connection and page link go to it as descriptors 3 and 4,
/// and it keeps the link while the window runs. The runtime it starts is a bundle the launcher
/// proves against the runtime publishers it trusts, so the keys the workspace refuses
/// (`revoked`, which the macOS and Windows hosts check their runtime package against) are its
/// app's alone, checked before the host is asked for.
#[cfg(target_os = "linux")]
fn spawn_host(
    launcher: &Launcher,
    host: Option<&Path>,
    key: &HostKey,
    storage: &Path,
    page: Option<(Descriptor, Descriptor)>,
    sandbox: Option<&launcher::AppSandbox>,
    _revoked: &tilo_app_package::RevocationList,
) -> std::io::Result<(runtime_portal::process_link::Descriptor, Started)> {
    use std::os::fd::AsRawFd as _;
    let mut command = std::process::Command::new(launcher);
    command
        .arg(launcher::run::tilolang_process::SUBCOMMAND)
        .arg("--runtime")
        .arg(&key.runtime)
        .arg("--app-runtime")
        .arg(&key.app_runtime);
    if page.is_some() {
        command.arg("--page");
        // A page window shows the app's page, so it runs in the app's own sandbox: the manifest
        // it was verified from is handed to the launcher, which reads the profile, the network
        // and the `/proc` rule from it. A host runs the app's code and keeps the default.
        if let Some(app) = sandbox {
            command
                .arg("--manifest")
                .arg(&app.manifest)
                .arg("--payload-root")
                .arg(&app.payload_root);
        }
    }
    if let Some(host) = host {
        // The app host's account keeps the storage in its own data, named by the workspace and
        // what keeps it there: a directory of this daemon's is one that account can neither write
        // to nor reach, and bwrap mounts a directory only by a path it resolves, a descriptor's
        // too.
        command
            .arg(launcher::run::tilolang_process::OWN_STORAGE_FLAG)
            .arg(key.storage_named());
        return hosted(host, &command, page);
    }
    // Its storage is a directory this daemon opened, handed down as a descriptor.
    let storage = std::fs::File::open(storage)?;
    let mut placed = vec![(
        storage.as_raw_fd(),
        runtime_portal::process_link::STORAGE_FD,
    )];
    if let Some((patch, page)) = &page {
        placed.extend([(patch.as_raw_fd(), 3), (page.as_raw_fd(), 4)]);
    }
    launcher::inherit::hand_down(&mut command, placed, false);
    command.stderr(std::process::Stdio::piped());
    let spawned = runtime_portal::process_link::spawn(command);
    drop(page);
    let (link, mut child) = spawned?;
    drop(storage);
    let stderr = child
        .stderr
        .take()
        .map(|stderr| Box::new(stderr) as Box<dyn std::io::Read + Send>);
    Ok((
        link,
        Started {
            pid: child.id(),
            stderr,
            wait: Box::new(move || child.wait()),
            pin: None,
            release: None,
        },
    ))
}

/// [`spawn_host`] where the daemon is the device's: the app host at `host` starts the launcher as
/// `tilo-app`, and the daemon makes the process's link and page connections, to release to it
/// once it recorded the process. It never inherits a descriptor of the daemon's, and the daemon
/// never reads its `/proc`: its pidfd pins it.
#[cfg(target_os = "linux")]
fn hosted(
    host: &Path,
    command: &std::process::Command,
    page: Option<(Descriptor, Descriptor)>,
) -> std::io::Result<(runtime_portal::process_link::Descriptor, Started)> {
    use std::os::fd::AsFd as _;
    let mut order =
        runtime_portal::app_host::Order::new(Path::new(command.get_program()), command.get_args());
    // What the launcher reads of this daemon's own environment: what it names of Tilo's, and the
    // person's region the sandbox passes on. Its runtime directory is the host's.
    let inherited = launcher::sandbox::INHERITED_ENV;
    order.env = std::env::vars_os()
        .filter(|(name, _)| {
            name.to_str().is_some_and(|name| {
                name.starts_with("TILO_") || name == "RUST_LOG" || inherited.contains(&name)
            })
        })
        .map(|(name, value)| {
            use std::os::unix::ffi::OsStrExt as _;
            (name.as_bytes().to_vec(), Some(value.as_bytes().to_vec()))
        })
        .collect();
    let (ours, theirs) = runtime_portal::process_link::pair()?;
    let mut links: Vec<Descriptor> = vec![theirs];
    if let Some((patch, page)) = page {
        links.extend([patch, page]);
    }
    let (heard, mut said) = std::io::pipe()?;
    let hosted = std::sync::Arc::new(runtime_portal::app_host::order(
        host,
        order,
        move |bytes| {
            use std::io::Write as _;
            // The pipe's reader is started with the process: what it says before that is at most the
            // launcher's own, and a pipe holds far more than that.
            let _ = said.write_all(bytes);
        },
    )?);
    let pin = hosted.process();
    let waiting = std::sync::Arc::clone(&hosted);
    let releasing = std::sync::Arc::clone(&hosted);
    Ok((
        ours,
        Started {
            pid: hosted.pid(),
            stderr: Some(Box::new(heard)),
            wait: Box::new(move || {
                waiting.wait().map(exit_status).ok_or_else(|| {
                    std::io::Error::other("the app host went without saying how the process ended")
                })
            }),
            pin: Some(pin),
            release: Some(Box::new(move || {
                let links: Vec<_> = links.iter().map(|fd| fd.as_fd()).collect();
                releasing.release(runtime_portal::app_host::Handed::default(), links)
            })),
        },
    ))
}

/// The wait status `raw` names, as a process's end.
#[cfg(target_os = "linux")]
fn exit_status(raw: i32) -> std::process::ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    std::process::ExitStatus::from_raw(raw)
}

/// [`spawn_host`] on Android: none, since an app runs in the Tilo app's own process.
#[cfg(target_os = "android")]
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the launcher every platform's spawn_host is handed"
)]
fn spawn_host(
    (): &Launcher,
    _host: Option<&Path>,
    _key: &HostKey,
    _storage: &Path,
    _page: Option<(Descriptor, Descriptor)>,
    _sandbox: Option<&launcher::AppSandbox>,
    _revoked: &tilo_app_package::RevocationList,
) -> std::io::Result<(runtime_portal::process_link::Descriptor, Started)> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Android starts no process for an app: its apps run in the Tilo app's own process",
    ))
}

/// [`spawn_host`] on macOS: the tilolang runtime's own binary, from the installed runtime package
/// the host runs on (verified as a launch verifies it), in a deny-default Seatbelt sandbox that
/// reads the runtime, keeps its storage and reaches nothing else: no network, no service socket,
/// no other app's storage. Its link and a `page` window's connections are inherited at their own
/// numbers, named in its environment.
#[cfg(target_os = "macos")]
fn spawn_host(
    launcher: &Launcher,
    _host: Option<&Path>,
    key: &HostKey,
    storage: &Path,
    page: Option<(Descriptor, Descriptor)>,
    _sandbox: Option<&launcher::AppSandbox>,
    revoked: &tilo_app_package::RevocationList,
) -> std::io::Result<(runtime_portal::process_link::Descriptor, Started)> {
    use runtime_portal::process_link::{FD_ENV, PAGE_ENV, STORAGE_ENV};
    use std::ffi::OsString;
    use std::os::fd::AsRawFd as _;
    let runtime = crate::apps::installed_runtime(launcher, &key.runtime, revoked)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::NotFound, error))?;
    let (ours, theirs) = runtime_portal::process_link::pair()?;
    let (said, says) = std::io::pipe()?;
    let mut inherit_fds = vec![theirs.as_raw_fd()];
    let mut env = vec![(OsString::from(STORAGE_ENV), storage.as_os_str().to_owned())];
    match &page {
        Some((patch, page)) => {
            inherit_fds.extend([patch.as_raw_fd(), page.as_raw_fd()]);
            env.push((
                OsString::from(PAGE_ENV),
                OsString::from(format!("{},{}", patch.as_raw_fd(), page.as_raw_fd())),
            ));
        }
        None => env.push((
            OsString::from(FD_ENV),
            OsString::from(theirs.as_raw_fd().to_string()),
        )),
    }
    let request = launcher_macos::LaunchRequest {
        package_id: key.app.clone(),
        executable: runtime.join(launcher::manifest::TILOLANG_BIN),
        args: Vec::new(),
        payload_dir: runtime.clone(),
        runtime_dir: None,
        container_dir: storage.to_path_buf(),
        capabilities: launcher::capabilities::CapabilityPlan::default(),
        egress: launcher::egress_proxy::EgressDecision::Blocked,
        inherit_fds,
        stderr: Some(says.as_raw_fd()),
        env,
        trust: launcher_macos::TrustRequirement::DeveloperId,
    };
    let launched = launcher_macos::launch(&request).map_err(std::io::Error::other);
    // The host holds its own ends now.
    drop((theirs, says, page));
    let mut launched = launched?;
    let pid = u32::try_from(launched.pid()).map_err(|_| std::io::ErrorKind::InvalidData)?;
    Ok((
        ours,
        Started {
            pid,
            stderr: Some(Box::new(said)),
            wait: Box::new(move || launched.wait()),
        },
    ))
}

/// [`spawn_host`] on Windows: the tilolang runtime's own binary, from the installed runtime
/// package the host runs on (verified as on macOS), in an `AppContainer` of the app's own that
/// reads the runtime, keeps its storage and reaches nothing else: no network, no pipe of the
/// daemon's, no other app's storage. It inherits its link alone and takes everything else on it,
/// and its job ends it, and whatever it started, with the daemon. A visitor's page window is
/// started with two connections besides its link, which a confined Windows start does not hand
/// over yet, so a page view is refused on Windows.
#[cfg(windows)]
fn spawn_host(
    launcher: &Launcher,
    _host: Option<&Path>,
    key: &HostKey,
    storage: &Path,
    page: Option<(Descriptor, Descriptor)>,
    _sandbox: Option<&launcher::AppSandbox>,
    revoked: &tilo_app_package::RevocationList,
) -> std::io::Result<(runtime_portal::process_link::Descriptor, Started)> {
    if page.is_some() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "a page view's window is not started on a Windows device",
        ));
    }
    let runtime = crate::apps::installed_runtime(launcher, &key.runtime, revoked)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::NotFound, error))?;
    let mut command = std::process::Command::new(
        runtime
            .join(launcher::manifest::TILOLANG_BIN)
            .with_extension(std::env::consts::EXE_EXTENSION),
    );
    command.env(runtime_portal::process_link::STORAGE_ENV, storage);
    let (link, mut started) =
        super::capabilities::launch_confined(launcher_windows::LaunchRequest {
            package_id: key.app.clone(),
            command,
            read: vec![runtime],
            read_write: vec![storage.to_path_buf()],
        })?;
    let stderr = started
        .take_stderr()
        .map(|stderr| Box::new(stderr) as Box<dyn std::io::Read + Send>);
    Ok((
        link,
        Started {
            pid: started.pid(),
            stderr,
            wait: Box::new(move || started.wait()),
        },
    ))
}

/// Let a spare no start took go: its link closes, which ends it, and it is waited for and its
/// storage removed off the caller's thread.
#[cfg(target_os = "linux")]
fn let_go(spare: Spare) {
    let Spare {
        socket,
        started,
        storage,
        ..
    } = spare;
    drop(socket);
    let ending = std::thread::Builder::new()
        .name("tilolang-spare-end".into())
        .spawn(move || {
            let _ = (started.wait)();
            if let Some(storage) = &storage {
                remove_storage(storage);
            }
        });
    if let Err(error) = ending {
        tracing::warn!(%error, "a spare that ended is not waited for");
    }
}

/// Remove the storage of a process that kept it alone, once it ended.
fn remove_storage(storage: &Path) {
    // Spares run on Linux alone; anywhere else a process keeps no storage of its own.
    #[cfg(target_os = "linux")]
    let removed = launcher::run::tilolang_process::remove_spare_storage_dir(storage);
    #[cfg(not(target_os = "linux"))]
    let removed = match std::fs::remove_dir_all(storage) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    };
    if let Err(error) = removed {
        tracing::warn!(%error, storage = %storage.display(), "a spare's storage stays");
    }
}

/// The hash of an encoded module: whether a process runs that build already.
fn hash(module: &[u8]) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    module.hash(&mut hasher);
    hasher.finish()
}

/// The reading `reading` sealed, with how long it is: what a workspace's content travels as
/// beside a packet, as the module does. `None` where the reading is empty.
fn seal_text(name: &str, reading: &str) -> std::io::Result<(u64, Option<Descriptor>)> {
    if reading.is_empty() {
        return Ok((0, None));
    }
    let sealed = runtime_portal::process_link::descriptor_of_buffer(
        tilo_render_protocol::shm::sealed_blob(name, reading.as_bytes())?,
    )?;
    Ok((reading.len() as u64, Some(sealed)))
}

/// The tilolang apps installed here, as an instance is handed them: how long the JSON map is, and
/// the map sealed (none where none is installed). A device with many apps installed lists more
/// than a packet holds, so it travels beside it, as the module does.
fn seal_installed(
    installed: &std::collections::BTreeMap<String, String>,
) -> std::io::Result<(u64, Option<Descriptor>)> {
    if installed.is_empty() {
        return Ok((0, None));
    }
    let installed = serde_json::to_vec(installed).map_err(std::io::Error::other)?;
    let sealed = runtime_portal::process_link::descriptor_of_buffer(
        tilo_render_protocol::shm::sealed_blob("tilo-installed", &installed)?,
    )?;
    Ok((installed.len() as u64, Some(sealed)))
}

/// Log that the instance `instance` of `app` was handed over, `began` when the hand-over did: where it went (`steps` and
/// `sealing`, as [`handover_steps`] names them), how many parts its machine code has and how many
/// were cached, and whether its host started for it.
fn handed_over(
    (app, instance): (&str, u64),
    began: std::time::Instant,
    steps: [u128; 5],
    sealing: [u128; 4],
    (parts, cached, started): (usize, usize, bool),
) {
    tracing::info!(
        target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
        package_id = %app,
        instance,
        handed_us = began.elapsed().as_micros(),
        steps_us = %handover_steps(steps, sealing),
        parts,
        cached,
        host_started = started,
        "tilolang instance handed over"
    );
}

/// Where a hand-over went, each step after it began: the workspace's trust read, the package
/// verified, the module read, its machine code found and the request sealed (`steps`); and where
/// the sealing went, each after the sealing began: the installed apps listed, the verdicts
/// decided, the content read and what the app's packages provide read (`sealing`).
fn handover_steps(steps: [u128; 5], sealing: [u128; 4]) -> String {
    let [trusted, verified, read, compiled, sealed] = steps;
    let [listed, decided, content, provided] = sealing;
    format!(
        "trusted={trusted},verified={verified},read={read},compiled={compiled},sealed={sealed}\
         [listed={listed},decided={decided},content={content},provided={provided}]"
    )
}

/// What an instance is handed beside its request, sealed, with how long each is: the device's
/// verdicts for its app, the apps installed here, the workspace's content and the providers'
/// packages its app uses. Each grows with the workspace or the device's apps, so each travels
/// beside the packet, as the module does.
struct SealedBeside {
    verdicts_len: u64,
    verdicts: Option<Descriptor>,
    installed_len: u64,
    installed: Option<Descriptor>,
    content_len: u64,
    workspace_content: Option<Descriptor>,
    provided_len: u64,
    provided: Option<Descriptor>,
    /// Where the sealing went, each after it began: the installed apps listed, the verdicts
    /// decided, the content read and what the app's packages provide read.
    steps_us: [u128; 4],
}

/// A process's error output, read on a thread of its own: its last lines once it has ended.
type Said = Option<std::io::Result<std::thread::JoinHandle<VecDeque<String>>>>;

/// Relay each line `stderr` says to the daemon's log under `tag`, and answer the last ones once
/// it ends.
fn last_lines(mut stderr: impl std::io::Read, tag: &str) -> VecDeque<String> {
    let mut last = VecDeque::with_capacity(SAID_LINES);
    let mut chunk = [0_u8; 4096];
    let mut lines = wire_frame::BoundedLines::new(wire_frame::LINE_BYTES);
    let mut keep = |bytes: &[u8], truncated: bool| {
        let mut line = String::from_utf8_lossy(bytes).into_owned();
        if truncated {
            line.push_str("… [truncated]");
        }
        tracing::info!(
            target: tilo_startup_metrics::APP_OUTPUT_TARGET,
            "[tilolang-process {tag}] {line}"
        );
        if last.len() == SAID_LINES {
            last.pop_front();
        }
        last.push_back(line);
    };
    loop {
        let read = match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let bytes = chunk.get(..read).unwrap_or_default();
        lines.push(bytes, &mut keep);
    }
    lines.finish(keep);
    last
}

/// Why a process ended that did not say so itself: how it ended, as the daemon saw it, and the last
/// lines of its error output.
fn seen_end(status: &std::io::Result<std::process::ExitStatus>, last: &VecDeque<String>) -> String {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt as _;
    #[cfg(unix)]
    let signal = |status: &std::process::ExitStatus| status.signal();
    // A Windows process always ends with a code: one the system's end of it set says so itself.
    #[cfg(windows)]
    let signal = |_: &std::process::ExitStatus| None::<i32>;
    let how = match status {
        Ok(status) => match (status.code(), signal(status)) {
            (Some(code), _) => format!("it exited with status {code} without saying why"),
            (None, Some(signal)) => {
                #[cfg(unix)]
                let name = match signal {
                    libc::SIGTERM => " (SIGTERM)",
                    libc::SIGKILL => " (SIGKILL: killed, as memory pressure kills)",
                    libc::SIGSEGV | libc::SIGBUS | libc::SIGILL => " (it crashed)",
                    libc::SIGABRT => " (SIGABRT: it aborted)",
                    libc::SIGSYS => " (SIGSYS: its sandbox refused a system call)",
                    _ => "",
                };
                #[cfg(windows)]
                let name = "";
                format!("it was ended by signal {signal}{name} before it could say why")
            }
            (None, None) => format!("it ended ({status}) without saying why"),
        },
        Err(error) => format!("it ended, and waiting for it failed: {error}"),
    };
    if last.is_empty() {
        return format!("{how}; it wrote no error output");
    }
    let said: Vec<&str> = last.iter().map(String::as_str).collect();
    format!("{how}; it last wrote: {}", said.join(" | "))
}

impl super::jobs::JobProcesses for Processes {
    /// Tell the process that reported `job` to stop running it: the call that started it was
    /// cancelled. The process names the job by its record's path.
    fn cancel(&self, process: &super::jobs::ProcessKey, job: &str) {
        let job = &self.jobs().map_or_else(
            || job.to_owned(),
            |jobs| tilo_actions::remote::device_job_path(&jobs.device(), job),
        );
        let socket = self
            .running()
            .iter()
            .find(|(key, host)| {
                key.workspace == process.workspace
                    && key.app == process.app
                    && host.generation == process.generation
            })
            .map(|(_, host)| Arc::clone(&host.socket));
        let sent = socket.map(|socket| {
            ToProcess::CancelJob {
                job: job.to_owned(),
            }
            .send(&socket)
        });
        if let Some(Err(error)) = sent {
            tracing::warn!(%error, job, "the process running a cancelled job was not told");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;

    /// An instance entry of a window of the notes app.
    fn window() -> (String, CallReach) {
        (NOTES.to_owned(), CallReach::Window)
    }

    const NOTES: &str = "so.tilo.notes";

    fn key(workspace: &str, app: &str) -> HostKey {
        HostKey {
            workspace: workspace.to_owned(),
            app: app.to_owned(),
            alone: None,
            session: None,
            runtime: "tilolang@1".to_owned(),
            app_runtime: "tilo@1".to_owned(),
        }
    }

    /// A launcher that starts nothing.
    fn no_launcher() -> Launcher {
        #[cfg(target_os = "linux")]
        return PathBuf::from("/nonexistent");
        #[cfg(target_os = "macos")]
        return package_store::Catalog::at(PathBuf::from("/nonexistent"), None);
    }

    fn processes(data_home: PathBuf) -> Arc<Processes> {
        let processes = Processes::with(
            data_home,
            no_launcher(),
            Box::new(|_, _, _| Err("no package store here".to_owned())),
        );
        trusting(&processes);
        processes
    }

    /// The workspaces a daemon keeps, as its processes read them once it opened them: every one
    /// held, none of its publishers refused.
    struct Trusting;

    impl crate::apps::LaunchGrantsSource for Trusting {
        fn launch_grants(&self, _: &str) -> tilo_capabilities::LaunchGrants {
            tilo_capabilities::LaunchGrants::default()
        }

        fn serves(&self, _: &str) -> bool {
            true
        }

        fn app_keeps_its_records(&self, _: &str, _: &str) -> bool {
            true
        }

        fn refused_publishers(&self, _: &str) -> Result<tilo_app_package::RevocationList, String> {
            Ok(tilo_app_package::RevocationList::default())
        }
    }

    /// Hand `processes` [`Trusting`], kept for the test's life: they read it weakly.
    fn trusting(processes: &Processes) {
        let source: Arc<dyn crate::apps::LaunchGrantsSource> = Arc::new(Trusting);
        processes.read_trust_from(&source);
        std::mem::forget(source);
    }

    #[test]
    fn a_device_job_reader_does_not_keep_its_processes_alive() {
        let data = tempfile::tempdir().unwrap();
        let running = processes(data.path().to_owned());
        let jobs = crate::device::jobs::DeviceJobs::new([4; 32]);
        running.serving_jobs(Arc::clone(&jobs));
        let previous = Arc::downgrade(&running);
        drop(running);
        assert!(previous.upgrade().is_none());
        assert_eq!(jobs.cancel_invocation("already ended"), 0);
    }

    /// A run that holds an app's connection for its holder keeps the line its device attested it
    /// on only while it runs: once the run ends, its process ends, or the device stops that
    /// connection, the line is closed, and the broker refuses the next call carrying it (it
    /// reads an open line from `Lines::is_open`, and a closed one is `LineClosed`).
    #[test]
    fn a_held_runs_line_closes_when_the_run_ends_or_its_connection_stops() {
        use tilo_actions::remote::launch_attestation::Lines;
        const WORKSPACE: &str = "5ba25f73-87c5-447f-a5a6-880dc4249a81";
        const BRIDGE: &str = "so.tilo.bridge";
        let data = tempfile::tempdir().unwrap();
        let processes = processes(data.path().to_owned());
        let lines = Lines::default();
        let (ends, stays, stopped) = (lines.open(), lines.open(), lines.open());
        processes.hold_line(1, NOTES, WORKSPACE, ends.clone());
        processes.hold_line(2, BRIDGE, WORKSPACE, stays.clone());
        processes.hold_line(
            3,
            NOTES,
            "4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11",
            stopped.clone(),
        );

        processes.ended(&key(WORKSPACE, NOTES), 1, 1);
        assert!(
            !lines.is_open(&ends),
            "the run ended, so a call on its line is refused"
        );
        assert!(
            lines.line(ends.nonce()).is_none(),
            "nor does a new caller get that line"
        );
        assert!(lines.is_open(&stays), "another run's line stays open");

        processes.close_held_lines(NOTES, "4b0d9a52-7b4e-4e0d-9e0e-2b1c2a0c9a11");
        assert!(
            !lines.is_open(&stopped),
            "the device stopped the connection, so its run's line closed"
        );
        assert!(
            lines.is_open(&stays),
            "a connection of another app keeps its line"
        );
    }

    /// The processes a launcher starts: a script that starts this test binary, which says what it
    /// was handed. A Mac starts the runtime package's own binary from its catalog instead.
    #[cfg(target_os = "linux")]
    mod launched {
        use super::*;

        /// The variable that makes this test binary the process the test launcher starts, and the
        /// pipe it says what it was handed on.
        const LAUNCHED_ENV: &str = "TILO_TEST_TILOLANG_PROCESS_SAYS";
        /// Set when this test binary is started by the device's app host, which releases its link
        /// and storage with its hold.
        const HOSTED_ENV: &str = "TILO_TEST_TILOLANG_HOSTED";
        const LAUNCHED_TEST: &str =
            "device::processes::tests::launched::the_process_the_tests_launcher_starts";
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000a1";
        const ELSEWHERE: &str = "7a110d00-0000-4000-8000-0000000000a2";

        /// What the process the test launcher started was handed: the launcher's arguments, the
        /// instance, and which of its connections came with it.
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Handed {
            args: String,
            request: InstanceRequest,
            window: bool,
            content: bool,
            /// Whether the daemon handed it its line over the link before the instance.
            daemon_line: bool,
            /// Where the storage it was handed as a directory descriptor stands.
            storage: String,
            /// The app of each package the providers publish, as it read them from the sealed
            /// buffer beside the instance.
            provided: Vec<String>,
            /// The installed apps, by id and document, as it read them from the sealed buffer
            /// beside the instance.
            installed: std::collections::BTreeMap<String, String>,
            /// The workspace's content, as JSON, as it read it from the sealed buffer beside the
            /// instance.
            workspace_content: Option<String>,
        }

        /// Run as the process the test launcher starts: read the first message on the link the
        /// daemon handed it, and say what it held on the pipe its test reads.
        #[test]
        fn the_process_the_tests_launcher_starts() {
            use std::os::fd::AsFd as _;
            let Some(says) = std::env::var_os(LAUNCHED_ENV) else {
                return;
            };
            // Started by the device's app host, its link comes from what the host released it
            // with, as the launcher takes it, and its storage is the one its arguments name in
            // its own account's data; started by the daemon, both are the numbers it inherits.
            let (link, storage) = if std::env::var_os(HOSTED_ENV).is_some() {
                runtime_portal::launch_hold::wait_on_stdin().unwrap();
                let link = runtime_portal::launch_hold::take_window_link()
                    .expect("the release hands its link");
                let args = std::env::var("TILO_TEST_LAUNCHER_ARGS").unwrap();
                let mut words = args.split(' ');
                let named = words
                    .find(|word| *word == launcher::run::tilolang_process::OWN_STORAGE_FLAG)
                    .and_then(|_| words.next())
                    .unwrap_or_default()
                    .to_owned();
                (link, named)
            } else {
                let link = std::io::stdin().as_fd().try_clone_to_owned().unwrap();
                let held = std::fs::read_link(format!(
                    "/proc/self/fd/{}",
                    runtime_portal::process_link::STORAGE_FD
                ))
                .unwrap_or_default()
                .display()
                .to_string();
                (link, held)
            };
            let mut daemon_line = false;
            let (request, fds) = loop {
                match ToProcess::receive(&link).unwrap() {
                    Some(ToProcess::Daemon { line: carried }) => {
                        assert!(!daemon_line, "the line is handed once");
                        daemon_line = true;
                        // Said on the line, so the test reads that it is the daemon's end's.
                        let mut stream = std::os::unix::net::UnixStream::from(carried);
                        std::io::Write::write_all(&mut stream, b"own\n").unwrap();
                    }
                    Some(ToProcess::Instance { request, fds }) => break (request, fds),
                    other => panic!("the process is handed an instance first: {other:?}"),
                }
            };
            let sealed_bytes = |sealed: Descriptor| {
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut std::fs::File::from(sealed), &mut bytes).unwrap();
                bytes
            };
            let provided = fds.provided.map_or_else(Vec::new, |sealed| {
                let json = sealed_bytes(sealed);
                assert_eq!(
                    json.len() as u64,
                    request.provided_len,
                    "the length it was told"
                );
                serde_json::from_slice::<Vec<tilo_actions::remote::ProvidedPackage>>(&json)
                    .unwrap()
                    .into_iter()
                    .map(|package| package.app)
                    .collect()
            });
            let installed = fds
                .installed
                .map_or_else(std::collections::BTreeMap::new, |sealed| {
                    let json = sealed_bytes(sealed);
                    assert_eq!(
                        json.len() as u64,
                        request.installed_len,
                        "the length it was told"
                    );
                    serde_json::from_slice(&json).unwrap()
                });
            let workspace_content = fds.workspace_content.map(|sealed| {
                let json = sealed_bytes(sealed);
                assert_eq!(
                    json.len() as u64,
                    request.content_len,
                    "the length it was told"
                );
                String::from_utf8(json).unwrap()
            });
            let handed = Handed {
                args: std::env::var("TILO_TEST_LAUNCHER_ARGS").unwrap(),
                request: *request,
                window: fds.window.is_some(),
                content: fds.content.is_some(),
                daemon_line,
                storage,
                provided,
                installed,
                workspace_content,
            };
            std::fs::write(says, serde_json::to_vec(&handed).unwrap()).unwrap();
            // It runs on, as a host does, until the device says nothing more comes: the test stops
            // it the way the device closes an idle process.
            loop {
                match ToProcess::receive(&link).unwrap() {
                    Some(ToProcess::Finish) | None => break,
                    Some(_) => {}
                }
            }
        }

        /// `value` as the LEB128 the wasm binary form writes it in.
        fn leb(out: &mut Vec<u8>, mut value: u32) {
            loop {
                let byte = (value & 0x7f) as u8;
                value >>= 7;
                if value == 0 {
                    out.push(byte);
                    return;
                }
                out.push(byte | 0x80);
            }
        }

        /// A module whose `tilolang.meta` section names `uses`, the packages its app compiles
        /// against, as the compiler writes it. The daemon reads it to decide which providers'
        /// packages to hand the instance ([`Module::uses`]).
        fn module_using(uses: &[String]) -> runtime_portal::process_link::Module {
            let meta = serde_json::to_vec(&serde_json::json!({ "uses": uses })).unwrap();
            let mut section = Vec::new();
            leb(&mut section, u32::try_from(b"tilolang.meta".len()).unwrap());
            section.extend_from_slice(b"tilolang.meta");
            section.extend_from_slice(&meta);
            let mut wasm = b"\0asm\x01\0\0\0".to_vec();
            wasm.push(0);
            leb(&mut wasm, u32::try_from(section.len()).unwrap());
            wasm.extend_from_slice(&section);
            runtime_portal::process_link::Module {
                wasm,
                ..runtime_portal::process_link::Module::default()
            }
        }

        /// A daemon line a test device made: the app and workspace, the person at the page
        /// session if any, and the daemon's end.
        type MadeLine = (String, String, Option<String>, OwnedFd);

        /// A device whose launcher starts this test binary as each process, which says on a pipe what
        /// it was handed, and that runs `NOTES` alone: any other app does not verify.
        struct Device {
            dir: tempfile::TempDir,
            processes: Arc<Processes>,
            _launcher: tilo_test_env::StandIn,
            /// Each daemon line the device made: the app and workspace it was made for, the
            /// person at the page session it was made for if any, and the daemon's end of it.
            lines: Arc<Mutex<Vec<MadeLine>>>,
            /// The device's app host's hosts, one a launch, where its daemon is the device's.
            hosts: Arc<Mutex<Vec<std::process::Child>>>,
            /// The pid of the host that started each launch, and the launch's own: what the
            /// launcher said when it started.
            pids: PathBuf,
            /// The daemon's launch records, where each process the app host started is written.
            launched: Arc<crate::apps::Launched>,
        }

        impl Device {
            fn new() -> Self {
                Self::under(false)
            }

            /// A device whose daemon is the device's own: the app host starts each process as an
            /// account of its own, and the daemon records it by the pidfd the host passes back.
            fn hosted() -> Self {
                Self::under(true)
            }

            fn under(hosting: bool) -> Self {
                Self::configured(hosting, false, Vec::new())
            }

            /// A device whose apps use packages, so an instance is handed the apps installed here.
            fn with_packages() -> Self {
                Self::configured(false, true, Vec::new())
            }

            /// A device whose app's module names `uses` the packages it compiles against, as the
            /// compiler writes them, so an instance is handed the providers' packages it uses.
            fn using(uses: Vec<String>) -> Self {
                Self::configured(false, false, uses)
            }

            fn configured(hosting: bool, uses_packages: bool, uses: Vec<String>) -> Self {
                let dir = tempfile::tempdir().unwrap();
                let says = dir.path().join("says");
                let pids = dir.path().join("pids");
                let pipe = std::ffi::CString::new(says.as_os_str().as_encoded_bytes()).unwrap();
                // SAFETY: a NUL-terminated path this test owns.
                assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
                let launcher = tilo_test_env::stand_in(
                    dir.path().join("tilo-launcher"),
                    &format!(
                        "export TILO_TEST_LAUNCHER_ARGS=\"$*\" {LAUNCHED_ENV}='{says}'{hosted}\n\
                         printf '%s\\n%s\\n' \"$PPID\" \"$$\" > '{pids}'\n\
                         exec '{exe}' --exact {LAUNCHED_TEST} --nocapture --quiet\n",
                        says = says.display(),
                        hosted = if hosting {
                            format!(" {HOSTED_ENV}=1")
                        } else {
                            String::new()
                        },
                        pids = pids.display(),
                        exe = std::env::current_exe().unwrap().display(),
                    ),
                )
                .unwrap();
                let processes = Processes::with(
                    dir.path().join("data"),
                    launcher.path().to_owned(),
                    Box::new(move |_, app, _| {
                        if app != NOTES {
                            return Err(format!("{app} is not installed here"));
                        }
                        // An app that uses a package carries its import; one that names the packages
                        // it uses in its meta section is handed those providers' packages; one that
                        // uses none is handed no installed apps.
                        let module = if !uses.is_empty() {
                            module_using(&uses)
                        } else if uses_packages {
                            runtime_portal::process_link::Module {
                                imports: vec![b"\0asm\x01\0\0\0".to_vec()],
                                ..runtime_portal::process_link::Module::default()
                            }
                        } else {
                            runtime_portal::process_link::Module::default()
                        };
                        Ok(crate::device::package_runs::Verified {
                            runtime: "tilolang@1".to_owned(),
                            app_runtime: "tilo@1".to_owned(),
                            module,
                            manifest: std::path::PathBuf::new(),
                            payload_root: std::path::PathBuf::new(),
                        })
                    }),
                );
                trusting(&processes);
                let records: Arc<crate::apps::Launched> = Arc::default();
                let processes = processes.attesting(Arc::clone(&records));
                let hosts = if hosting {
                    let socket = dir.path().join("app-host.sock");
                    processes.hosting_connections_at(socket.clone());
                    app_host_at(&socket)
                } else {
                    Arc::new(Mutex::new(Vec::new()))
                };
                let lines = Arc::new(Mutex::new(Vec::new()));
                processes.serve_own_lines({
                    let lines = Arc::clone(&lines);
                    Arc::new(
                        move |_pid, app: &str, workspace: &str, viewer: Option<&str>| {
                            let (ours, theirs) = runtime_portal::process_link::pair()?;
                            lines.lock().unwrap().push((
                                app.to_owned(),
                                workspace.to_owned(),
                                viewer.map(str::to_owned),
                                ours,
                            ));
                            Ok(theirs)
                        },
                    )
                });
                Self {
                    dir,
                    processes,
                    _launcher: launcher,
                    lines,
                    hosts,
                    pids,
                    launched: records,
                }
            }

            /// What the process its launcher started says it was handed, once it says it.
            fn handed(&self) -> Handed {
                let says = self.dir.path().join("says");
                let (told, telling) = std::sync::mpsc::channel();
                std::thread::spawn(move || told.send(std::fs::read(says)));
                let said = telling
                    .recv_timeout(std::time::Duration::from_secs(120))
                    .expect("the process says what it was handed")
                    .unwrap();
                serde_json::from_slice(&said).unwrap()
            }

            /// The processes as the person's shell reaches them, in [`WORKSPACE`] alone: each ask
            /// on a packet socket handed to them as the daemon's dispatch hands the one a shell's
            /// admitted connection carried.
            fn shell(&self) -> runtime_portal::device_processes::Device {
                let handing = self.processes.for_the_shell(
                    Box::new(|workspace| workspace == WORKSPACE),
                    Arc::new(NoOrigins),
                    Arc::new(|_, _| Err("this test signs no press".to_owned())),
                );
                runtime_portal::device_processes::Device::over(Arc::new(
                    move || -> std::io::Result<OwnedFd> {
                        let (ours, theirs) = runtime_portal::packet::pair()?;
                        handing(theirs, 0);
                        Ok(ours)
                    },
                ))
            }
        }

        fn connection() -> (OwnedFd, OwnedFd) {
            runtime_portal::process_link::pair().unwrap()
        }

        /// The app host, as systemd runs it for each connection to `socket`: `tilo-launcher host`,
        /// the connection its standard input, as an account of its own. The hosts it started so
        /// far.
        fn app_host_at(socket: &Path) -> Arc<Mutex<Vec<std::process::Child>>> {
            use tilo_test_env::SpawnUnderEnvLock as _;
            let listener = rustix::net::socket_with(
                rustix::net::AddressFamily::UNIX,
                rustix::net::SocketType::SEQPACKET,
                rustix::net::SocketFlags::CLOEXEC,
                None,
            )
            .unwrap();
            rustix::net::bind(
                &listener,
                &rustix::net::SocketAddrUnix::new(socket).unwrap(),
            )
            .unwrap();
            rustix::net::listen(&listener, 4).unwrap();
            let host = tilo_test_env::sibling_binary("launcher", "tilo-launcher");
            let hosts = Arc::new(Mutex::new(Vec::new()));
            let started = Arc::clone(&hosts);
            std::thread::spawn(move || {
                while let Ok(link) =
                    rustix::net::accept_with(&listener, rustix::net::SocketFlags::CLOEXEC)
                {
                    let child = std::process::Command::new(&host)
                        .arg("host")
                        .stdin(std::process::Stdio::from(link))
                        .spawn_locked()
                        .expect("the app host starts");
                    started.lock().unwrap().push(child);
                }
            });
            hosts
        }

        /// The apps these tests hand over reach no outside service.
        struct NoOrigins;

        impl Origins for NoOrigins {
            fn connection(&self, _: &str, _: &str) -> Result<Option<OwnedFd>, String> {
                Ok(None)
            }

            fn attach(&self, app: &str, origin: &str, _: &str, _: &OwnedFd) -> Result<(), String> {
                Err(format!("{app} reaches no outside service called {origin}"))
            }
        }

        fn handed(app: &str, workspace: &str) -> (HandedInstance, HandedFds, Vec<OwnedFd>) {
            let (patch, patch_peer) = connection();
            let (collaboration, collaboration_peer) = connection();
            let (identity, identity_peer) = connection();
            let (content, content_peer) = connection();
            let instance = HandedInstance {
                app: app.to_owned(),
                workspace: workspace.to_owned(),
                instance: 7,
                person: "ada".to_owned(),
                document: None,
                reveal: None,
                open: None,
                locale: runtime_portal::process_link::Locale::default(),
                link_home: None,
            };
            let fds = HandedFds {
                patch: Some(patch),
                collaboration,
                identity,
                content: Some(content),
                chooser: None,
                clipboard: None,
                tools: None,
                presses: None,
            };
            (
                instance,
                fds,
                vec![patch_peer, collaboration_peer, identity_peer, content_peer],
            )
        }

        /// A window's instance the shell hands over on its link runs in the process the daemon starts
        /// for its workspace and app, with the window's connections, and the daemon
        /// lists that process as running it.
        #[test]
        fn a_window_instance_handed_over_the_shell_link_runs_in_the_daemons_process() {
            let device = Device::new();
            let daemon = device.shell();
            let (instance, fds, _peers) = handed(NOTES, WORKSPACE);
            assert!(
                daemon.hand_over(instance, fds).unwrap(),
                "the daemon starts the process of the workspace and app"
            );
            assert_eq!(
                daemon.running().unwrap(),
                vec![Running {
                    workspace: WORKSPACE.to_owned(),
                    app: NOTES.to_owned(),
                    instances: vec![7],
                }],
                "the daemon's process runs the window's instance"
            );
            let handed = device.handed();
            let storage = device
                .dir
                .path()
                .join("data/tilo/tilolang-processes")
                .join(WORKSPACE)
                .join(NOTES);
            assert_eq!(
                handed.storage,
                storage.display().to_string(),
                "the launcher starts a tilolang process with the storage of the workspace and app, as a directory descriptor: {}",
                handed.args
            );
            assert!(
                !handed.args.contains("--storage"),
                "its storage is no path on its command line: {}",
                handed.args
            );
            assert_eq!(
                (
                    handed.request.app.as_str(),
                    handed.request.workspace.as_str(),
                    handed.request.instance,
                    handed.request.person.as_str(),
                    handed.request.shows,
                ),
                (
                    NOTES,
                    WORKSPACE,
                    7,
                    "ada",
                    runtime_portal::process_link::Shows::View
                ),
                "the process runs the window's instance, for the person at it"
            );
            assert!(
                handed.window && handed.content,
                "the window's own connections reach the process"
            );
            // The process of the app's own instances is handed its daemon line over its link,
            // before its first instance, made for that app and workspace alone.
            assert!(handed.daemon_line, "the app's own process holds its line");
            // The other end of the one line the device made, taken while it is held: the read
            // below waits on the process, and the record itself is not held for that.
            let ours = {
                let mut lines = device.lines.lock().unwrap();
                let [(app, workspace, viewer, ours)] = &mut lines[..] else {
                    panic!("one line is made, for the one process");
                };
                assert_eq!((app.as_str(), workspace.as_str()), (NOTES, WORKSPACE));
                assert_eq!(*viewer, None, "the app's own process's line is the app's");
                let ours = ours.try_clone().unwrap();
                drop(lines);
                ours
            };
            let mut said = String::new();
            std::io::BufRead::read_line(
                &mut std::io::BufReader::new(std::os::unix::net::UnixStream::from(ours)),
                &mut said,
            )
            .unwrap();
            assert_eq!(said, "own\n", "the process holds the other end of the line");
        }

        /// On a device whose daemon is the device's own, a tilolang process is started by the
        /// app host as an account of its own: the host starts it, it holds the link the daemon
        /// made for it and keeps its storage in its own account's data, the daemon records it by
        /// the pidfd the host passed back, and stops it as it closes an idle process.
        #[test]
        fn a_tilolang_process_the_device_starts_runs_at_the_app_host() {
            let device = Device::hosted();
            let daemon = device.shell();
            let (instance, fds, _peers) = handed(NOTES, WORKSPACE);
            assert!(
                daemon.hand_over(instance, fds).unwrap(),
                "the daemon starts the process of the workspace and app"
            );
            let handed = device.handed();
            assert_eq!(
                handed.storage,
                format!("{WORKSPACE}/{NOTES}"),
                "it keeps its storage in its own account's data, named by the workspace and app: {}",
                handed.args
            );
            assert!(
                !device
                    .dir
                    .path()
                    .join("data/tilo/tilolang-processes")
                    .join(WORKSPACE)
                    .exists(),
                "the daemon keeps no storage of its own for a process its account cannot write to"
            );
            // The host started it, never the daemon: the launcher says who its parent is.
            let pids = std::fs::read_to_string(&device.pids).expect("the launcher says who ran it");
            let mut said = pids.lines();
            let host: u32 = said.next().unwrap().parse().unwrap();
            let pid: u32 = said.next().unwrap().parse().unwrap();
            assert_eq!(
                device
                    .hosts
                    .lock()
                    .unwrap()
                    .iter()
                    .map(std::process::Child::id)
                    .collect::<Vec<_>>(),
                [host],
                "the app host started it"
            );
            assert_ne!(pid, host);
            assert_eq!(
                device.launched.process_of(pid),
                Some(crate::apps::ProcessOf::Started {
                    app: NOTES.to_owned(),
                    workspace: WORKSPACE.to_owned(),
                    own: true,
                }),
                "the daemon recorded it by the pidfd the host passed back"
            );
            // The daemon stops it as it closes an idle process: it says nothing more comes, and
            // the host ends with what it ran.
            let key = key(WORKSPACE, NOTES);
            let generation = device
                .processes
                .running()
                .get(&key)
                .expect("it runs")
                .generation;
            device.processes.ended(&key, generation, 7);
            device.processes.close_idle(Instant::now() + IDLE);
            // Closed before it is told, so its record goes when its follow sees the end.
            let until = Instant::now() + std::time::Duration::from_secs(30);
            while device.launched.process_of(pid).is_some() {
                assert!(Instant::now() < until, "the stopped process is forgotten");
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(
                device.processes.running().is_empty(),
                "the stopped process is forgotten"
            );
            for mut host in device.hosts.lock().unwrap().drain(..) {
                let status = host.wait().unwrap();
                assert!(
                    status.success(),
                    "the host ends with the process it ran: {status}"
                );
            }
        }

        /// The desktop's media controls follow what the daemon's processes play over the shell's
        /// connection, and a control for a Playback nothing here plays reaches no process.
        #[test]
        fn the_desktops_media_controls_follow_the_daemons_processes() {
            use runtime_portal::device_processes::MediaChange;
            let device = Device::new();
            let daemon = device.shell();
            let following = daemon.follow_media().unwrap();
            let key = HostKey {
                workspace: WORKSPACE.to_owned(),
                app: NOTES.to_owned(),
                alone: None,
                session: None,
                runtime: "tilolang@1".to_owned(),
                app_runtime: "tilo@1".to_owned(),
            };
            let view = MediaView {
                id: "playback-1".to_owned(),
                identity: "Video".to_owned(),
                title: "Undersea cables".to_owned(),
                artist: String::new(),
                art_url: String::new(),
                playing: true,
                position_us: 0,
                length_us: 60_000_000,
                volume: 1.0,
                rate: 1.0,
                can_next: false,
                can_prev: false,
            };
            device.processes.media(&key, 7, Some(&view));
            assert_eq!(
                FromDevice::receive(&following).unwrap(),
                Some(FromDevice::Media(MediaChange::Playing(view))),
                "what an app plays reaches the desktop's controls"
            );
            device.processes.media(&key, 7, None);
            assert_eq!(
                FromDevice::receive(&following).unwrap(),
                Some(FromDevice::Media(MediaChange::Stopped(
                    "playback-1".to_owned()
                ))),
                "a Playback that stopped leaves them"
            );
            assert!(
                !daemon
                    .media_command("playback-1", MediaCommand::Toggle)
                    .unwrap(),
                "a control for a Playback nothing plays reaches no process"
            );
        }

        /// A page of `NOTES` that `person` opened on this device, as instance `instance`: apart
        /// when they are another person than the device's. With the far ends of its connections.
        fn page_of(instance: u64, person: &str, apart: bool) -> (Instance, Vec<OwnedFd>) {
            let (patch, patch_peer) = connection();
            let (collaboration, collaboration_peer) = connection();
            let (identity, identity_peer) = connection();
            let page = Instance {
                app: NOTES.to_owned(),
                workspace: WORKSPACE.to_owned(),
                instance,
                person: person.to_owned(),
                patch: Some(patch),
                collaboration,
                identity,
                origin: None,
                content: None,
                chooser: None,
                clipboard: None,
                tools: None,
                document: None,
                reveal: None,
                open: None,
                locale: runtime_portal::process_link::Locale::default(),
                link_home: None,
                apart,
                session: None,
                carried: false,
                page: true,
            };
            (page, vec![patch_peer, collaboration_peer, identity_peer])
        }

        /// Another person's page runs in a process of its own, never the one the device's own
        /// person's windows of the app run in: with storage of its own, which goes when the
        /// process does, and without the app's own line to its secrets here.
        #[test]
        fn another_persons_page_runs_apart_and_keeps_nothing_past_it() {
            let device = Device::new();
            let (own, _own) = page_of(7, "ada", false);
            device.processes.hand_over_now(own).unwrap();
            let owners = device.handed();
            let (theirs, _theirs) = page_of(8, "b0", true);
            assert!(
                device.processes.hand_over_now(theirs).unwrap(),
                "another person's page starts a process of its own"
            );
            let session = device.handed();
            assert_eq!(session.request.instance, 8, "the session runs their page");
            let spares = device
                .dir
                .path()
                .join("data/tilo/tilolang-processes")
                .join(SPARE_STORAGE);
            let apart = format!("{}/", spares.display());
            assert!(
                session.storage.starts_with(&apart) && session.storage.len() > apart.len(),
                "the session keeps what it keeps in storage of its own: {}",
                session.storage
            );
            assert!(
                !owners.storage.starts_with(&apart),
                "the device's own person's windows keep the app's storage: {}",
                owners.storage
            );
            assert!(
                owners.daemon_line && session.daemon_line,
                "the app's own process and the session each hold a line"
            );
            assert_eq!(
                device
                    .lines
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(app, _, viewer, _)| (app.clone(), viewer.clone()))
                    .collect::<Vec<_>>(),
                [
                    (NOTES.to_owned(), None),
                    (NOTES.to_owned(), Some("b0".to_owned()))
                ],
                "the session's line is made for the person at it, never as the app's own: it \
                 carries their web requests alone"
            );
            // Its page closes, as the process says once the session's window ended: the process
            // ends at once, never kept idle as the device's own are, and what it kept is gone.
            let (key, generation) = device
                .processes
                .running()
                .iter()
                .find(|(key, _)| key.session.is_some())
                .map(|(key, process)| (key.clone(), process.generation))
                .expect("the session runs");
            device.processes.ended(&key, generation, 8);
            assert!(
                !device.processes.running().contains_key(&key),
                "the session's process is let go of with its last window"
            );
            let until = Instant::now()
                .checked_add(std::time::Duration::from_secs(60))
                .expect("a minute from now is a time");
            while Path::new(&session.storage).exists() {
                assert!(
                    Instant::now() < until,
                    "the session's storage goes with its process: {}",
                    session.storage
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        /// The pid of the process that runs `instance`.
        fn pid_of(device: &Device, instance: u64) -> u32 {
            device
                .processes
                .running()
                .values()
                .find(|process| process.instances.contains_key(&instance))
                .map(|process| process.pid)
                .expect("a process runs the instance")
        }

        /// A command on a process's line reaches the call the instance it names was handed for:
        /// a page's view the browser that shows the page, a window this device's own call, and
        /// an instance the process was not handed none. A line that names no instance reaches no
        /// call, and another process's line names none of these.
        #[test]
        fn an_instance_reaches_the_call_it_was_handed_for() {
            let device = Device::new();
            let (mut window, _window) = page_of(9, "ada", false);
            window.page = false;
            device.processes.hand_over_now(window).unwrap();
            let pid = pid_of(&device, 9);
            let reach = |instance| device.processes.call_reach(pid, instance);
            assert_eq!(
                reach(None),
                Some(CallReach::Nothing),
                "a process that shows only windows reaches no call naming none"
            );
            let (page, _page) = page_of(7, "ada", false);
            device.processes.hand_over_now(page).unwrap();
            assert_eq!(pid_of(&device, 7), pid, "the page runs in the same process");
            assert_eq!(reach(Some(7)), Some(CallReach::Page(7)));
            assert_eq!(reach(Some(9)), Some(CallReach::Window));
            assert_eq!(reach(Some(42)), Some(CallReach::Nothing));
            assert_eq!(reach(None), Some(CallReach::Nothing));
            assert_eq!(
                device.processes.call_reach(pid.wrapping_add(1), Some(7)),
                None,
                "another process's line names no instance of this one"
            );
        }

        /// A page's process that closes with its last instance frees what that instance reached
        /// at once: a pid the system hands a later process names none of it.
        #[test]
        fn a_process_that_closes_on_its_own_frees_what_its_line_held() {
            let device = Device::new();
            let (page, _page) = page_of(3, "b0", true);
            device.processes.hand_over_now(page).unwrap();
            let (key, generation, pid) = device
                .processes
                .running()
                .iter()
                .find(|(key, _)| key.session.is_some())
                .map(|(key, process)| (key.clone(), process.generation, process.pid))
                .expect("the page runs");
            assert_eq!(
                device.processes.call_reach(pid, Some(3)),
                Some(CallReach::Page(3))
            );
            device.processes.ended(&key, generation, 3);
            assert!(
                !device.processes.running().contains_key(&key),
                "the page's process is let go with its last window"
            );
            assert_eq!(
                device.processes.call_reach(pid, Some(3)),
                None,
                "the ended process's line reaches nothing"
            );
        }

        /// A daemon no desktop session asks starts a process the same way: a call that shows nothing
        /// runs in the process of its workspace and app.
        #[test]
        fn a_process_starts_on_a_daemon_with_no_session() {
            let device = Device::new();
            let (collaboration, _collaboration) = connection();
            let (identity, _identity) = connection();
            let started = device
                .processes
                .hand_over_now(Instance {
                    app: NOTES.to_owned(),
                    workspace: WORKSPACE.to_owned(),
                    instance: 9,
                    person: "ada".to_owned(),
                    patch: None,
                    collaboration,
                    identity,
                    origin: None,
                    content: None,
                    chooser: None,
                    clipboard: None,
                    tools: None,
                    document: None,
                    reveal: None,
                    open: None,
                    locale: runtime_portal::process_link::Locale::default(),
                    link_home: None,
                    apart: false,
                    session: None,
                    carried: false,
                    page: false,
                })
                .unwrap();
            assert!(started, "the daemon starts the process itself");
            let handed = device.handed();
            assert_eq!(
                (
                    handed.request.workspace.as_str(),
                    handed.request.app.as_str(),
                    handed.request.instance,
                    handed.request.shows,
                ),
                (
                    WORKSPACE,
                    NOTES,
                    9,
                    runtime_portal::process_link::Shows::Nothing
                ),
                "the call runs in its workspace's process and shows nothing"
            );
            assert!(!handed.window, "a call that shows nothing has no window");
        }

        /// A hand-over for a workspace the device has none of the person's, or for an app that does
        /// not verify there, is refused, naming why, and starts nothing.
        #[test]
        fn a_hand_over_the_caller_may_not_make_is_refused() {
            let device = Device::new();
            let daemon = device.shell();
            for (app, workspace, why) in [
                (NOTES, ELSEWHERE, "has no workspace"),
                ("so.tilo.unknown", WORKSPACE, "is not installed here"),
            ] {
                let (instance, fds, _peers) = handed(app, workspace);
                let refused = daemon.hand_over(instance, fds).unwrap_err();
                assert_eq!(
                    refused.kind(),
                    std::io::ErrorKind::PermissionDenied,
                    "{refused}"
                );
                assert!(refused.to_string().contains(why), "{refused}");
            }
            assert!(daemon.running().unwrap().is_empty(), "nothing started");
        }

        /// The runtimes the test's apps run on.
        fn runtimes() -> (String, String) {
            ("tilolang@1".to_owned(), "tilo@1".to_owned())
        }

        /// The process of the spare `device` keeps ready on [`runtimes`], once one is.
        fn ready_spare(device: &Device) -> u32 {
            let until = Instant::now()
                .checked_add(std::time::Duration::from_secs(60))
                .expect("a minute from now is a time");
            loop {
                if let Some(spare) = device
                    .processes
                    .spares
                    .lock()
                    .unwrap()
                    .ready
                    .get(&runtimes())
                {
                    return spare.started.pid;
                }
                assert!(Instant::now() < until, "a spare is kept ready");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        /// Hand a window of `NOTES` over as the shell does, carrying the content grant or not:
        /// what the process that runs its instance says it was handed.
        fn open_notes(device: &Device, content: bool) -> Handed {
            let (instance, mut fds, _peers) = handed(NOTES, WORKSPACE);
            if !content {
                fds.content = None;
            }
            device.shell().hand_over(instance, fds).unwrap();
            device.handed()
        }

        /// A provider that publishes the vault's resources as its own app's, and answers nothing.
        struct Publishes(String);

        impl tilo_actions::remote::ActionProvider for Publishes {
            fn published(&self) -> Vec<tilo_actions::ResourceSpec> {
                let mut resources = tilo_workspace_records::vault::resources();
                for resource in &mut resources {
                    resource.app_id = Some(self.0.clone());
                }
                resources
            }

            fn query(
                &self,
                _caller: &tilo_actions::remote::Caller,
                _query: tilo_actions::remote::CatalogueQuery,
            ) -> tilo_actions::remote::Pending<
                Result<tilo_actions::remote::CataloguePage, tilo_actions::remote::ActionCallError>,
            > {
                tilo_actions::remote::Pending::ready(Ok(
                    tilo_actions::remote::CataloguePage::default(),
                ))
            }

            fn invoke(
                &self,
                _caller: &tilo_actions::remote::Caller,
                _request: tilo_actions::remote::InvokeRequest,
            ) -> tilo_actions::remote::Pending<
                Result<
                    tilo_actions::remote::InvocationReceipt,
                    tilo_actions::remote::ActionCallError,
                >,
            > {
                tilo_actions::remote::Pending::ready(Err(
                    tilo_actions::remote::ActionCallError::UnknownAction,
                ))
            }

            fn observe(
                &self,
                _caller: &tilo_actions::remote::Caller,
                _id: &tilo_action_types::InvocationId,
            ) -> Option<tilo_actions::remote::InvocationState> {
                None
            }

            fn cancel(
                &self,
                _caller: &tilo_actions::remote::Caller,
                _id: &tilo_action_types::InvocationId,
            ) -> tilo_actions::remote::Pending<Result<(), tilo_actions::remote::ActionCallError>>
            {
                tilo_actions::remote::Pending::ready(Err(
                    tilo_actions::remote::ActionCallError::UnknownInvocation,
                ))
            }
        }

        /// A device whose providers publish more than a packet holds still hands a window its
        /// instance, and the window every package they publish.
        #[test]
        fn a_hand_over_carrying_many_providers_packages_opens() {
            use tilo_workspace_service::workspaces::providers::{Providers, Reach};
            let providers = Providers::default();
            let mut apps: Vec<String> = (0..200).map(|n| format!("test.provider.p{n}")).collect();
            for app in &apps {
                providers.provide(app, app, Reach::Devices, Arc::new(Publishes(app.clone())));
            }
            // The app's module names every provider's package among the packages it uses, so the
            // instance is handed each of them.
            let device = Device::using(apps.clone());
            device.processes.read_provided_from(providers);
            let mut handed = open_notes(&device, true);
            assert!(
                handed.request.provided_len > runtime_portal::packet::MAX_PACKET as u64,
                "the packages are more than a packet holds: {} bytes",
                handed.request.provided_len
            );
            handed.provided.sort();
            apps.sort();
            assert_eq!(handed.provided, apps, "every package reaches the window");
        }

        /// A start whose workspace content and installed apps are together more than a packet
        /// holds still opens, and the instance reads both whole — the same for a windowed start
        /// and one that shows nothing.
        #[test]
        fn a_hand_over_carrying_large_content_and_installed_apps_opens() {
            // A device with many apps installed hands every one of them to an instance that uses
            // packages.
            let many: std::collections::BTreeMap<String, String> = (0..400u64)
                .map(|n| {
                    (
                        format!("test.app.number.p{n}.installed.here"),
                        format!("test.app.number.p{n}.documents"),
                    )
                })
                .collect();
            // Its owners' limits refused a great many files, and the reading lists every one.
            let refusals: Vec<serde_json::Value> = (0..1500u64)
                .map(|n| {
                    serde_json::json!({
                        "record": format!("tl.so.tilo.notes.Note:refused-{n:04}"),
                        "hash": "ab".repeat(32),
                        "bytes": 5000 + n,
                        "limit": "hourly",
                        "allowed": 10000,
                        "member": "ada",
                        "at": 1_700_000_000_000u64 + n,
                        "raise": "owners",
                    })
                })
                .collect();
            let reading = serde_json::json!({
                "file_bytes": 0,
                "member_bytes": 0,
                "hourly_bytes": 0,
                "refusals": refusals,
                "host_person": null,
            })
            .to_string();
            for windowed in [true, false] {
                let device = Device::with_packages();
                device
                    .processes
                    .installed_for_test
                    .set(many.clone())
                    .unwrap();
                device
                    .processes
                    .contents
                    .lock()
                    .unwrap()
                    .insert(WORKSPACE.to_owned(), reading.clone());
                let (instance, mut fds, _peers) = handed(NOTES, WORKSPACE);
                // An instance with no window connection shows nothing: it runs the app's actions
                // for whoever invokes them.
                if !windowed {
                    fds.patch = None;
                }
                device.shell().hand_over(instance, fds).unwrap();
                let said = device.handed();
                assert_eq!(said.window, windowed, "whether it shows a window");
                assert!(
                    said.request.content_len + said.request.installed_len
                        > runtime_portal::packet::MAX_PACKET as u64,
                    "the content and the installed apps are together more than a packet holds: \
                     {} + {} bytes",
                    said.request.content_len,
                    said.request.installed_len
                );
                assert_eq!(
                    said.workspace_content.as_deref(),
                    Some(reading.as_str()),
                    "the workspace's content reaches the instance whole"
                );
                assert_eq!(
                    said.installed, many,
                    "every installed app reaches the instance"
                );
            }
        }

        tilo_test_env::scenario! {
            fn a_spare_is_no_apps_until_a_start_takes_it;

            // A spare holds nothing of any app's and is recorded as none; the next start on its
            // runtimes takes it, with the start's connections and the app's own line, it is
            // recorded as that app's then, and another is kept ready. As it is where the app host
            // starts the processes, as an account of their own.
            phase a_start_takes_the_spare_kept_ready_and_another_is_kept;
            {
                let devices = [(Device::new(), false), (Device::hosted(), true)];
                for (device, hosted) in devices {
                    device.processes.keep_spares();
                    device.processes.keep_spare(&runtimes(), std::time::Duration::ZERO);
                    let spare = ready_spare(&device);
                    assert_eq!(
                        device.launched.process_of(spare),
                        None,
                        "a spare is no app's: nothing it says is the app's"
                    );
                    let handed = open_notes(&device, true);
                    // Where the app host starts it, the storage is named within that account's
                    // own data, as a spare's and nobody else's.
                    let spares = if hosted {
                        format!("{SPARE_STORAGE}/")
                    } else {
                        let data = device.dir.path().join("data/tilo/tilolang-processes");
                        format!("{}/", data.join(SPARE_STORAGE).display())
                    };
                    assert!(
                        handed.storage.starts_with(&spares)
                            && handed.storage.len() > spares.len(),
                        "the spare runs the window's instance, in storage of its own: {}",
                        handed.storage
                    );
                    assert_eq!(
                        (handed.request.app.as_str(), handed.request.instance),
                        (NOTES, 7),
                        "the spare runs the start's instance"
                    );
                    assert!(
                        handed.window && handed.content && handed.daemon_line,
                        "the start's connections and the app's own line reach the spare"
                    );
                    assert_eq!(
                        device.launched.process_of(spare),
                        Some(crate::apps::ProcessOf::Started {
                            app: NOTES.to_owned(),
                            workspace: WORKSPACE.to_owned(),
                            own: true,
                        }),
                        "taken, the spare is the app's in its workspace"
                    );
                    assert_ne!(
                        ready_spare(&device),
                        spare,
                        "the next start on the same runtimes finds another ready"
                    );
                }
            }

            phase ending_the_persons_part_releases_active_and_spare_processes;
            {
                let device = Device::new();
                device.processes.keep_spares();
                device.processes.keep_spare(&runtimes(), std::time::Duration::ZERO);
                let active = ready_spare(&device);
                open_notes(&device, false);
                let ready = ready_spare(&device);
                assert_ne!(active, ready);
                device.processes.stop();
                let until = Instant::now() + std::time::Duration::from_secs(10);
                for pid in [active, ready] {
                    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
                        assert!(Instant::now() < until, "process {pid} outlived its person");
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                let (instance, fds, _peers) = handed(NOTES, WORKSPACE);
                assert!(device.shell().hand_over(instance, fds).is_err());
            }

            // The start hands the spare exactly the connections it carried, and no other.
            phase a_taken_spare_holds_exactly_the_starts_grants;
            {
                let device = Device::new();
                device.processes.keep_spares();
                device.processes.keep_spare(&runtimes(), std::time::Duration::ZERO);
                ready_spare(&device);
                let handed = open_notes(&device, false);
                assert!(
                    handed.window && handed.daemon_line,
                    "the connections the start carried reach the spare"
                );
                assert!(
                    !handed.content,
                    "the content grant the start did not carry reaches it no more for being a spare"
                );
            }
        }

        /// A task's host the shell asks for in a workspace the device has none of the person's is
        /// refused, naming why, and starts nothing: a session reaches the programs of its own
        /// workspaces alone.
        #[test]
        fn a_task_in_a_workspace_the_device_has_not_is_refused() {
            let device = Device::new();
            let daemon = device.shell();
            let (_api, program) = std::os::unix::net::UnixStream::pair().unwrap();
            let refused = daemon
                .start_task(
                    TaskRequest {
                        task: "run-1".to_owned(),
                        workspace: ELSEWHERE.to_owned(),
                        person: Some("ada".to_owned()),
                        apps_len: 2,
                        documents_under: std::collections::BTreeMap::new(),
                        changed_at_document: std::collections::BTreeSet::new(),
                    },
                    TaskFds {
                        program: program.into(),
                        apps: tilo_render_protocol::shm::sealed_blob("tilolang-apps", b"[]")
                            .unwrap(),
                    },
                )
                .unwrap_err();
            assert_eq!(
                refused.kind(),
                std::io::ErrorKind::PermissionDenied,
                "{refused}"
            );
            assert!(
                refused.to_string().contains("has no workspace"),
                "{refused}"
            );
            assert!(device.processes.running().is_empty(), "nothing started");
        }
    }

    /// What changed reaches every process it is about, once, and no other: the person's formats
    /// and language, a reinstall that verified, and the workspace's policy — each said on the
    /// socket of the process running where it changed.
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one flow through what a session tells its running processes, which is what it proves"
    )]
    fn what_changed_reaches_the_processes_it_is_about_once_and_no_others() {
        use runtime_portal::process_link::Module;
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000f1";
        const ELSEWHERE: &str = "7a110d00-0000-4000-8000-0000000000f3";
        const REINSTALLED: &str = "7a110d00-0000-4000-8000-0000000000f4";
        let module = |wasm: &[u8]| Module {
            wasm: wasm.to_vec(),
            ..Module::default()
        };
        // The build the store holds now, when it verifies.
        let installed = Arc::new(Mutex::new(Some(module(b"old"))));
        let store = Arc::clone(&installed);
        let processes = Processes::with(
            std::env::temp_dir(),
            no_launcher(),
            Box::new(move |_, _, _| {
                Ok(Verified {
                    runtime: "tilolang@1".to_owned(),
                    app_runtime: "tilo@1".to_owned(),
                    module: store.lock().unwrap().clone().ok_or("it does not verify")?,
                    manifest: std::path::PathBuf::new(),
                    payload_root: std::path::PathBuf::new(),
                })
            }),
        );
        trusting(&processes);
        let (ours, theirs) = runtime_portal::process_link::pair().unwrap();
        let (other_ours, other_theirs) = runtime_portal::process_link::pair().unwrap();
        let (build_ours, build_theirs) = runtime_portal::process_link::pair().unwrap();
        let (idle_ours, idle_theirs) = runtime_portal::process_link::pair().unwrap();
        let old = Build {
            module: hash(&module(b"old").encode()),
        };
        for (workspace, socket, builds) in [
            (WORKSPACE, ours, HashMap::new()),
            (ELSEWHERE, other_ours, HashMap::new()),
            (
                REINSTALLED,
                build_ours,
                HashMap::from([(NOTES.to_owned(), old)]),
            ),
        ] {
            let process = Host {
                socket: Arc::new(socket),
                pid: 0,
                instances: HashMap::from([(7, window()), (8, window())]),
                generation: 1,
                builds,
                idle_since: None,
                sessions: std::collections::HashSet::new(),
            };
            processes.running().insert(key(workspace, NOTES), process);
        }

        // Every process running says what the person's formats now are, so the instances it runs
        // write their weeks and times again; a process that is not running hears nothing.
        let before = tilo_ui_base::format::region::current();
        let sunday = tilo_ui_base::format::region::RegionFormats {
            first_day: tilo_ui_base::format::region::FirstDayOfWeek::Sunday,
            ..before
        };
        tilo_ui_base::format::region::install(sunday);
        let locale = runtime_portal::process_link::Locale {
            formats: tilo_ui_base::format::region::current(),
            language: tilo_ui_base::i18n::preferred_language().unwrap_or_default(),
            zone: tilo_local_time::Zone::here().name(),
        };
        processes.locale_changed(&locale);
        let handed = ToProcess::receive(&theirs).unwrap();
        tilo_ui_base::format::region::install(before);
        let Some(ToProcess::Locale(locale)) = handed else {
            panic!("a runtime process's socket carries the formats as formats: {handed:?}");
        };
        assert_eq!(
            locale.formats, sunday,
            "the week the person starts on reaches the process its instances run in"
        );
        drop(idle_ours);
        assert!(
            ToProcess::receive(&idle_theirs).unwrap().is_none(),
            "a process that is not running is not told"
        );
        for socket in [&other_theirs, &build_theirs] {
            assert!(
                matches!(ToProcess::receive(socket), Ok(Some(ToProcess::Locale(_)))),
                "every process running is told the formats, wherever it works"
            );
        }

        // In a development session, a reinstall of an app a process runs reaches that process's
        // socket once, as the module that verified; a reinstall that does not verify reaches it
        // not at all.
        processes.reinstalled();
        *installed.lock().unwrap() = Some(module(b"new"));
        processes.reinstalled();
        processes.reinstalled();
        *installed.lock().unwrap() = None;
        processes.reinstalled();
        let handed = ToProcess::receive(&build_theirs).unwrap();
        let Some(ToProcess::Build {
            build: later,
            module: fd,
        }) = handed
        else {
            panic!("the process is handed the later build: {handed:?}");
        };
        assert_eq!(later.app, NOTES);
        let len = usize::try_from(later.module_len).unwrap();
        let mapping = tilo_render_protocol::shm::Mapping::map_sealed(&fd, true, len, len).unwrap();
        let handed = Module::decode(mapping.get(0, len).unwrap()).unwrap();
        assert_eq!(handed, module(b"new"), "the module that verified");

        // Each was said once, however many of its windows are open, and a process of another
        // workspace or of no workspace heard none of it.
        drop(processes);
        for (socket, what) in [
            (&theirs, "the workspace's own process"),
            (&other_theirs, "a process of another workspace"),
            (&build_theirs, "a process where nothing changed"),
        ] {
            assert!(
                ToProcess::receive(socket).unwrap().is_none(),
                "{what} is told once, or not at all"
            );
        }
    }

    /// An app installed again on other runtimes than its running process runs on moves: each seat
    /// that handed over its instances is told once which of its own to hand over again, never
    /// another seat's, the process is handed no build it cannot run, and a seat that handed none
    /// of them over is told nothing. The end the old process says of a moved instance is not the
    /// end of the one that runs on.
    #[test]
    fn a_build_on_other_runtimes_moves_the_instances_of_its_app_once() {
        use runtime_portal::process_link::Module;
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000e1";
        let processes = Processes::with(
            std::env::temp_dir(),
            no_launcher(),
            Box::new(|_, _, _| {
                Ok(Verified {
                    runtime: "tilolang@2".to_owned(),
                    app_runtime: "tilo@1".to_owned(),
                    module: Module {
                        wasm: b"new".to_vec(),
                        ..Module::default()
                    },
                    manifest: std::path::PathBuf::new(),
                    payload_root: std::path::PathBuf::new(),
                })
            }),
        );
        trusting(&processes);
        let (ours, theirs) = runtime_portal::process_link::pair().unwrap();
        processes.running().insert(
            key(WORKSPACE, NOTES),
            Host {
                socket: Arc::new(ours),
                pid: 0,
                instances: HashMap::from([9, 7, 8].map(|instance| (instance, window()))),
                generation: 1,
                builds: HashMap::from([(NOTES.to_owned(), Build { module: 1 })]),
                idle_since: None,
                sessions: std::collections::HashSet::from([4, 5]),
            },
        );
        // Seat 4 handed over two of its windows' instances, seat 5 (another account's) one; seat 6
        // names seat 5's window after it.
        for (instance, seat) in [(9, 4), (7, 4), (8, 5), (8, 6)] {
            processes.handed(instance, seat);
        }
        let told = |seat: u64| {
            let (sends, heard) = std::sync::mpsc::channel();
            processes.follow_moves(seat, Arc::new(move |moved| sends.send(moved).is_ok()));
            heard
        };
        let (served, other_seat, elsewhere) = (told(4), told(5), told(6));
        let moved = |instances| Running {
            workspace: WORKSPACE.to_owned(),
            app: NOTES.to_owned(),
            instances,
        };

        processes.reinstalled();
        processes.reinstalled();

        assert_eq!(
            served.try_iter().collect::<Vec<_>>(),
            [moved(vec![7, 9])],
            "the session that handed the instances over is told once to hand them over again"
        );
        assert_eq!(
            other_seat.try_iter().collect::<Vec<_>>(),
            [moved(vec![8])],
            "another seat is told of its own instance alone, never of seat 4's"
        );
        assert!(
            elsewhere.try_recv().is_err(),
            "a seat that handed none of them over first is told nothing"
        );
        let counted = |processes: &Processes| {
            processes
                .running()
                .get(&key(WORKSPACE, NOTES))
                .map(|process| {
                    (
                        process.instances.keys().copied().collect::<Vec<_>>(),
                        process.builds.contains_key(NOTES),
                    )
                })
                .expect("the process still runs")
        };
        assert_eq!(
            counted(&processes),
            (vec![], false),
            "the instances that moved are not counted here"
        );

        // Instance 7 is handed back to this process before the end of its old run there is said.
        if let Some(process) = processes.running().get_mut(&key(WORKSPACE, NOTES)) {
            process.instances.insert(7, window());
            process.builds.insert(NOTES.to_owned(), Build { module: 2 });
        }
        processes.ended(&key(WORKSPACE, NOTES), 1, 7);
        assert_eq!(
            counted(&processes),
            (vec![7], true),
            "the end of the run that moved out leaves the one that came back"
        );
        processes.ended(&key(WORKSPACE, NOTES), 1, 7);
        assert_eq!(
            counted(&processes),
            (vec![], false),
            "the end of the run that came back is its own"
        );
        // Its socket closes with it: whatever it was sent is read up to there.
        drop(processes.running().remove(&key(WORKSPACE, NOTES)));
        assert!(
            ToProcess::receive(&theirs).unwrap().is_none(),
            "the process is handed no build it cannot run"
        );
    }

    /// A process serves the windows one session handed it: when that seat's shell link ends, the
    /// process ends with it, while a process the daemon started on its own, and one another
    /// session still uses, is left running.
    #[test]
    fn a_session_ending_ends_the_processes_it_served() {
        const SERVED: &str = "7a110d00-0000-4000-8000-0000000000b1";
        const OWN: &str = "7a110d00-0000-4000-8000-0000000000b2";
        const OTHER: &str = "7a110d00-0000-4000-8000-0000000000b3";
        let processes = processes(std::env::temp_dir());
        let (served_ours, served_theirs) = runtime_portal::process_link::pair().unwrap();
        let (own_ours, _own_theirs) = runtime_portal::process_link::pair().unwrap();
        let (other_ours, _other_theirs) = runtime_portal::process_link::pair().unwrap();
        for (workspace, socket, sessions) in [
            (SERVED, served_ours, std::collections::HashSet::from([7])),
            (OWN, own_ours, std::collections::HashSet::new()),
            (OTHER, other_ours, std::collections::HashSet::from([8])),
        ] {
            processes.running().insert(
                key(workspace, NOTES),
                Host {
                    socket: Arc::new(socket),
                    pid: 0,
                    instances: HashMap::from([(7, window())]),
                    generation: 1,
                    builds: HashMap::new(),
                    idle_since: None,
                    sessions,
                },
            );
        }
        let running = |workspace: &str| {
            processes
                .instances()
                .into_iter()
                .any(|running| running.workspace == workspace && running.app == NOTES)
        };

        processes.seat_ended(7);
        assert!(
            !running(SERVED),
            "the process the session served ends with it"
        );
        assert!(running(OWN), "a process no session served runs on");
        assert!(
            running(OTHER),
            "a process another session still serves runs on"
        );
        assert!(
            matches!(
                ToProcess::receive(&served_theirs).unwrap(),
                Some(ToProcess::Finish)
            ),
            "the process the session served is told nothing more comes"
        );
        // The other two are told nothing: their peers stay open, for a process that keeps
        // running.
    }

    /// A process whose last window closed runs on, so the app opened again finds it, and ends only
    /// once nothing called it for [`IDLE`]; a process still running a call is never ended as idle.
    #[test]
    fn a_process_outlives_its_last_window_until_it_is_idle() {
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000a1";
        const BUSY: &str = "7a110d00-0000-4000-8000-0000000000a2";
        let processes = processes(std::env::temp_dir());
        let (ours, theirs) = runtime_portal::process_link::pair().unwrap();
        let (busy_ours, busy_theirs) = runtime_portal::process_link::pair().unwrap();
        for (workspace, socket) in [(WORKSPACE, ours), (BUSY, busy_ours)] {
            processes.running().insert(
                key(workspace, NOTES),
                Host {
                    socket: Arc::new(socket),
                    pid: 0,
                    instances: HashMap::from([(7, window())]),
                    generation: 1,
                    builds: HashMap::new(),
                    idle_since: None,
                    sessions: std::collections::HashSet::new(),
                },
            );
        }
        let running = |workspace: &str| {
            processes
                .instances()
                .into_iter()
                .any(|running| running.workspace == workspace && running.app == NOTES)
        };

        processes.ended(&key(WORKSPACE, NOTES), 1, 7);
        processes.close_idle(Instant::now());
        assert!(
            running(WORKSPACE),
            "its last window closed, and it still runs"
        );

        processes.close_idle(Instant::now() + IDLE);
        assert!(!running(WORKSPACE), "idle for long enough, it is closed");
        assert!(
            matches!(
                ToProcess::receive(&theirs).unwrap(),
                Some(ToProcess::Finish)
            ),
            "the process is told nothing more comes, and ends"
        );
        assert!(running(BUSY), "a process running a window is never idle");
        drop(busy_theirs);
    }

    /// A process that ended without saying why is reported by how it ended and what it last wrote.
    #[test]
    fn a_silent_hosts_end_is_told_as_the_session_saw_it() {
        use std::os::unix::process::ExitStatusExt as _;
        let killed = Ok(std::process::ExitStatus::from_raw(libc::SIGKILL));
        let said = VecDeque::from(vec![
            "loading the module".to_owned(),
            "out of memory".to_owned(),
        ]);
        let told = seen_end(&killed, &said);
        assert!(told.contains("signal 9 (SIGKILL"), "{told}");
        assert!(
            told.ends_with("loading the module | out of memory"),
            "{told}"
        );
        let exited = Ok(std::process::ExitStatus::from_raw(3 << 8));
        assert_eq!(
            seen_end(&exited, &VecDeque::new()),
            "it exited with status 3 without saying why; it wrote no error output"
        );
    }

    /// Where [`a_task_host_reads_until_finished`] says what its link carried.
    #[cfg(target_os = "linux")]
    const TASK_HANDED_ENV: &str = "TILO_TEST_TASK_HANDED";

    /// Run as the task's host the test launcher starts: read the link until the device says
    /// nothing more comes, write what came, and end. Outside that, nothing to do.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_task_host_reads_until_finished() {
        use std::os::fd::AsFd as _;
        let Some(handed) = std::env::var_os(TASK_HANDED_ENV).map(PathBuf::from) else {
            return;
        };
        let link = std::io::stdin().as_fd().try_clone_to_owned().unwrap();
        // Its storage comes as a directory descriptor at a number it inherits, not as a path.
        let storage = std::fs::read_link(format!(
            "/proc/self/fd/{}",
            runtime_portal::process_link::STORAGE_FD
        ));
        std::fs::write(
            handed.with_extension("storage"),
            storage
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
        )
        .ok();
        let mut came = Vec::new();
        loop {
            match ToProcess::receive(&link).unwrap() {
                Some(ToProcess::Finish) | None => break,
                Some(ToProcess::Task { request, .. }) => came.push(request.task),
                Some(other) => panic!("a task's host is handed its task alone: {other:?}"),
            }
        }
        std::fs::write(handed, came.join("\n")).unwrap();
    }

    /// A device whose daemon makes a line for each app's own process, counting the lines it made.
    #[cfg(target_os = "linux")]
    fn counting_lines(processes: &Processes) -> Arc<std::sync::atomic::AtomicUsize> {
        let made = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        processes.serve_own_lines({
            let made = Arc::clone(&made);
            Arc::new(move |_pid, _app: &str, _workspace: &str, _: Option<&str>| {
                made.fetch_add(1, Ordering::SeqCst);
                let (_ours, theirs) = runtime_portal::process_link::pair()?;
                Ok(theirs)
            })
        });
        made
    }

    /// An agent task's host is started as every tilolang process here is, through the launcher's
    /// tilolang process kind, and granted less than an app's: its own storage, and nothing the
    /// workspace's apps kept on this device. It is handed its task and nothing after it, so it
    /// ends with the task, and the device follows it until it has: nothing else keeps it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_tasks_host_starts_through_the_launcher_granted_less_than_an_app() {
        use std::os::unix::fs::PermissionsExt as _;
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000a1";
        let home = tempfile::tempdir().expect("a device's home");
        // A launcher that says what it was asked to start, then runs as the host: it reads its
        // link until the device says nothing more comes ([`a_task_host_reads_until_finished`]).
        let asked = home.path().join("asked");
        let handed = home.path().join("handed");
        let launcher = home.path().join("tilo-launcher");
        std::fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n\
                 {}='{}' exec '{}' device::processes::tests::a_task_host_reads_until_finished \
                 --exact --test-threads 1\n",
                asked.display(),
                TASK_HANDED_ENV,
                handed.display(),
                std::env::current_exe().unwrap().display(),
            ),
        )
        .expect("the launcher is written");
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
            .expect("the launcher runs");
        let processes = Processes::with(
            home.path().to_path_buf(),
            launcher,
            Box::new(|_, _, _| Err("no app is started here".to_owned())),
        );
        trusting(&processes);
        let lines = counting_lines(&processes);

        let (_api, program) = std::os::unix::net::UnixStream::pair().expect("a program link");
        let apps = tilo_render_protocol::shm::sealed_blob("tilolang-apps", b"[]")
            .expect("the task's apps");
        processes
            .start_task(
                TaskRequest {
                    task: "run-1".to_owned(),
                    workspace: WORKSPACE.to_owned(),
                    person: Some("ada".to_owned()),
                    apps_len: 2,
                    documents_under: std::collections::BTreeMap::new(),
                    changed_at_document: std::collections::BTreeSet::new(),
                },
                TaskFds {
                    program: program.into(),
                    apps,
                },
                (
                    "tilolang/0.1.0+tilolang".to_owned(),
                    "tilo-runtime/2026.10.1".to_owned(),
                ),
            )
            .expect("the task's host starts");
        assert!(
            processes.instances().is_empty(),
            "a task's host runs no app's instance"
        );

        // It ends once it read its task: the device said nothing more. Its follow forgets it.
        let ends_by = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !processes.running().is_empty() {
            assert!(
                std::time::Instant::now() < ends_by,
                "the task's host outlived its task"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let asked = std::fs::read_to_string(&asked).expect("the launcher was asked");
        let storage = home
            .path()
            .join("tilo/tilolang-processes")
            .join(WORKSPACE)
            .join(TASK_STORAGE);
        assert_eq!(
            asked.lines().collect::<Vec<_>>(),
            [
                launcher::run::tilolang_process::SUBCOMMAND,
                "--runtime",
                "tilolang/0.1.0+tilolang",
                "--app-runtime",
                "tilo-runtime/2026.10.1",
            ],
            "the launcher's tilolang process, granted its own storage and nothing an app kept"
        );
        assert_eq!(
            std::fs::read_to_string(handed.with_extension("storage"))
                .expect("the storage was handed"),
            storage.display().to_string(),
            "its storage comes as a directory descriptor, never a path"
        );
        assert_eq!(
            std::fs::read_to_string(&handed).expect("the link was read"),
            "run-1",
            "the task was handed over the link, and nothing after it"
        );
        assert_eq!(
            lines.load(Ordering::SeqCst),
            0,
            "a task's host runs code that is not the app's: it gets no daemon line"
        );
    }

    /// A launcher that says what it was asked to start, then stands in for the window: it answers
    /// on the view's patch connection and on the page's link, and reads the link until the device
    /// lets go of it. What it was asked goes to `asked`.
    #[cfg(target_os = "linux")]
    fn standing_in_for_a_window(
        home: &std::path::Path,
        asked: &std::path::Path,
    ) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let launcher = home.join("tilo-launcher");
        std::fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n[ -S /proc/self/fd/3 ] && [ -S /proc/self/fd/4 ] || exit 3\nprintf patch >&3\nprintf drawn >&4\ncat <&4 >/dev/null\n",
                asked.display()
            ),
        )
        .expect("the launcher is written");
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755))
            .expect("the launcher runs");
        launcher
    }

    /// A view shown on a web page gets a window of its own, started through the launcher's
    /// tilolang process on the runtimes the app's package names, granted none of what the app
    /// kept, and holding the view's patch connection and the page's link. The device answers its
    /// end of that link, the window answers on it, and closing it ends the window.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_window_starts_through_the_launcher_and_ends_with_its_link() {
        use std::io::{Read as _, Write as _};
        const WORKSPACE: &str = "7a110d00-0000-4000-8000-0000000000a2";
        let home = tempfile::tempdir().expect("a device's home");
        let asked = home.path().join("asked");
        let launcher = standing_in_for_a_window(home.path(), &asked);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let processes = Processes::recording(
            home.path().to_path_buf(),
            launcher,
            Box::new(|_, app, _| {
                Ok(Verified {
                    runtime: "tilolang/0.1.0+tilolang".to_owned(),
                    app_runtime: format!("tilo-runtime/2026.10.1+{app}"),
                    module: runtime_portal::process_link::Module::default(),
                    manifest: std::path::PathBuf::from(format!("/apps/{app}/manifest.toml")),
                    payload_root: std::path::PathBuf::from(format!("/apps/{app}")),
                })
            }),
            {
                let opened = Arc::clone(&opened);
                Box::new(move |app: &str| opened.lock().unwrap().push(app.to_owned()))
            },
        );
        trusting(&processes);
        let lines = counting_lines(&processes);

        let (patch, mut instance) =
            std::os::unix::net::UnixStream::pair().expect("a patch connection");
        let (link, page) = std::os::unix::net::UnixStream::pair().expect("a page link");
        let mut link = processes
            .show_page(
                NOTES,
                WORKSPACE,
                crate::apps::OpenedView {
                    patch: patch.into(),
                    page: page.into(),
                    link,
                    instance: 1,
                    line: None,
                },
            )
            .expect("the page's window starts");
        let mut answered = [0; 5];
        link.read_exact(&mut answered)
            .expect("the window answers its page");
        assert_eq!(&answered, b"drawn");
        assert_eq!(
            *opened.lock().unwrap(),
            [NOTES],
            "starting the app marks it used in the cache, once"
        );
        instance
            .read_exact(&mut answered)
            .expect("the window holds the view's patch connection");
        assert_eq!(&answered, b"patch");
        assert!(
            processes.instances().is_empty(),
            "a page window runs no instance of its own"
        );
        assert_eq!(
            processes.running().len(),
            1,
            "it is followed as every process here"
        );

        // The device lets go of the page: the window ends, and its follow forgets it.
        link.write_all(b"bye").expect("the link is open");
        drop(link);
        let ends_by = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !processes.running().is_empty() {
            assert!(
                std::time::Instant::now() < ends_by,
                "the page's window outlived its link"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let asked = std::fs::read_to_string(&asked).expect("the launcher was asked");
        assert_eq!(
            asked.lines().collect::<Vec<_>>(),
            [
                launcher::run::tilolang_process::SUBCOMMAND,
                "--runtime",
                "tilolang/0.1.0+tilolang",
                "--app-runtime",
                "tilo-runtime/2026.10.1+so.tilo.notes",
                "--page",
                "--manifest",
                "/apps/so.tilo.notes/manifest.toml",
                "--payload-root",
                "/apps/so.tilo.notes",
            ],
            "the launcher's tilolang process on the app's runtimes, in the app's own sandbox"
        );
        assert_eq!(
            lines.load(Ordering::SeqCst),
            0,
            "a page's window runs code that is not the app's own: it gets no daemon line"
        );
    }

    /// A tilolang process's error output reaches the daemon's log under a development session's
    /// `RUST_LOG=warn`: what it said is the only account of how it failed.
    #[test]
    fn what_a_process_said_reaches_the_log_whatever_rust_log_says() {
        #[derive(Clone, Default)]
        struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock_recover().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(crate::cli::log_filter(Some("warn")))
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            last_lines(
                &b"thread 'main' panicked at app.tl\n"[..],
                "home so.tilo.mail",
            );
        });
        let written = String::from_utf8_lossy(&log.0.lock_recover()).into_owned();
        assert!(
            written
                .contains("[tilolang-process home so.tilo.mail] thread 'main' panicked at app.tl"),
            "the log holds what the process said: {written:?}"
        );
    }

    #[test]
    fn last_lines_cuts_an_overlong_line_and_keeps_the_line_after_it() {
        /// Streams `remaining` copies of `b'a'`, then `tail`, in 4 KiB chunks,
        /// with an `Interrupted` error before the first chunk.
        struct HugeThenShort {
            remaining: usize,
            tail: &'static [u8],
            interrupted: bool,
        }

        impl std::io::Read for HugeThenShort {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if !self.interrupted {
                    self.interrupted = true;
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                if self.remaining > 0 {
                    let count = buf.len().min(4096).min(self.remaining);
                    if let Some(slot) = buf.get_mut(..count) {
                        slot.fill(b'a');
                    }
                    self.remaining = self.remaining.saturating_sub(count);
                    return Ok(count);
                }
                if self.tail.is_empty() {
                    return Ok(0);
                }
                let count = buf.len().min(self.tail.len());
                if let (Some(dst), Some(src)) = (buf.get_mut(..count), self.tail.get(..count)) {
                    dst.copy_from_slice(src);
                }
                self.tail = self.tail.get(count..).unwrap_or_default();
                Ok(count)
            }
        }

        const BOUND: usize = wire_frame::LINE_BYTES;
        const MARK: &str = "… [truncated]";
        let reader = HugeThenShort {
            remaining: 1024 * 1024,
            tail: b"\nshort\n",
            interrupted: false,
        };
        let kept = last_lines(reader, "ws app");
        assert_eq!(kept.len(), 2, "kept both the cut line and the short line");
        for line in &kept {
            assert!(
                line.len() <= BOUND.saturating_add(MARK.len()),
                "kept line length {} exceeds bound + mark",
                line.len()
            );
        }
        assert_eq!(
            kept.front().map(String::as_str),
            Some(format!("{}{MARK}", "a".repeat(BOUND)).as_str())
        );
        assert_eq!(kept.back().map(String::as_str), Some("short"));
    }

    #[test]
    fn last_lines_keeps_reading_past_non_utf8_bytes() {
        let reader = std::io::Cursor::new(b"bad \xff\xfe bytes\nafter\n".to_vec());
        let kept = last_lines(reader, "ws app");
        assert_eq!(kept.len(), 2, "non-UTF-8 must not stop reading: {kept:?}");
        assert_eq!(
            kept.front().map(String::as_str),
            Some("bad \u{FFFD}\u{FFFD} bytes")
        );
        assert_eq!(kept.back().map(String::as_str), Some("after"));
    }

    /// On a Mac, a host runs the tilolang runtime's binary from the installed runtime package in
    /// its sandbox: it keeps what it keeps in its own storage, and reads nothing another app's host
    /// keeps beside it. The runtime here is a probe that tries both and says which it could.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_macs_host_keeps_its_own_storage_and_reads_no_other_apps() {
        use std::process::Command;
        use tilo_test_env::SpawnUnderEnvLock as _;
        const PROBE: &str = r#"
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
int main(void) {
    const char *own = getenv("TILO_TILOLANG_PROCESS_STORAGE");
    if (!own) return 3;
    char path[4096];
    snprintf(path, sizeof path, "%s/kept", own);
    int kept = open(path, O_CREAT | O_WRONLY, 0600);
    if (kept < 0 || write(kept, "kept", 4) != 4) return 4;
    close(kept);
    snprintf(path, sizeof path, "%s/../so.tilo.mail/secret", own);
    if (open(path, O_RDONLY) >= 0) return 5;
    return 0;
}
"#;
        let temp = tempfile::tempdir().unwrap();
        // Seatbelt sees resolved paths (`/var` is `/private/var`).
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let source = root.join("probe.c");
        std::fs::write(&source, PROBE).unwrap();
        let payload = root.join("runtime");
        let binary = payload.join(launcher::manifest::TILOLANG_BIN);
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        for command in [
            Command::new("cc")
                .arg("-O0")
                .arg("-o")
                .arg(&binary)
                .arg(&source)
                .status_locked(),
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&binary)
                .status_locked(),
        ] {
            assert!(command.unwrap().success());
        }
        let identity =
            test_server::tilolang_package::identity_at(&root.join("publisher.json")).unwrap();
        let manifest = format!(
            r#"[package]
id = "so.tilo.runtime.tilolang"
name = "tilolang runtime"
category = "System"
version = "0.1.0"
kind = "runtime"
provides = "tilolang/1"
platforms = ["macos"]
platform-reason = "Its binaries are Mac binaries."

[package.isa]
aarch64 = "aarch64"

[publisher]
identity = "ed25519:{}"
signature = ""

[sandbox]
namespaces = []
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
type = "cli"
bin = "{}"
"#,
            hex::encode(identity.public_key_bytes()),
            launcher::manifest::TILOLANG_BIN,
        );
        let manifest = tilo_app_package::manifest::Manifest::from_toml_str(&manifest).unwrap();
        let packed = tilo_app_package::pack::pack(&payload, &manifest, &identity).unwrap();
        let tapp = root.join("runtime.tapp");
        tilo_app_package::tapp::write_file(
            &tapp,
            &packed.meta,
            Some(&packed as &dyn tilo_app_package::BlobSource),
            tilo_app_package::tapp::WriteOptions::replace(),
        )
        .unwrap();
        let store = root.join("store");
        package_store::PackageStore::at(&store)
            .install(
                std::io::BufReader::new(std::fs::File::open(&tapp).unwrap()),
                |_| {
                    Ok(package_store::Admission {
                        pinned: false,
                        attested_by: String::new(),
                        source: "a test".to_owned(),
                        held: false,
                    })
                },
                None,
            )
            .unwrap();

        // Mail's host kept something; Notes' host starts beside it.
        let processes = root.join("tilo/tilolang-processes/workspace");
        let mail = processes.join("so.tilo.mail");
        std::fs::create_dir_all(&mail).unwrap();
        std::fs::write(mail.join("secret"), "mail's").unwrap();
        let storage = processes.join(NOTES);
        std::fs::create_dir_all(&storage).unwrap();
        let mut key = key("workspace", NOTES);
        key.runtime = "tilolang/1".to_owned();
        let (_link, started) = spawn_host(
            &package_store::Catalog::at(&store, None),
            None,
            &key,
            &storage,
            None,
            None,
            &tilo_app_package::RevocationList::default(),
        )
        .expect("the host starts from the installed runtime");
        let mut said = String::new();
        if let Some(mut stderr) = started.stderr {
            let _ = std::io::Read::read_to_string(&mut stderr, &mut said);
        }
        let status = (started.wait)().unwrap();
        assert_eq!(
            status.code(),
            Some(0),
            "the host keeps its own storage (4 if not) and reads no other app's (5 if it does): \
             {said}"
        );
        assert_eq!(
            std::fs::read_to_string(storage.join("kept")).unwrap(),
            "kept"
        );
    }
}
