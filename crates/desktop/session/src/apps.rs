//! Opening an app: the launches the desktop asks for, planned into the process that starts them
//! and started in the session's own environment.
//!
//! The desktop surface knows an app by name but cannot start a process: it queues the launch for
//! the session ([`tilo_app_launch`]), which plans it against the workspace in front and the
//! displays this session bound, and starts it without waiting. Search rows, files and links open
//! the same way, and an app that stops without choosing to is offered again where its window was.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use crate::platform::surfaces::ShellDesktop;
use runtime_portal::device_processes::{Device as DeviceProcesses, HandedFds, HandedInstance};
use tilo_actions::remote::{
    APPLICATION_OPEN_ACTION, APPLICATION_RESOURCE_PREFIX, InvokeArgument, InvokeRequest,
    RemoteActionTarget, application_open_target, application_provider, provider_workspace,
};
use tilo_actions::{ActionDescriptor, ApiError, ExecutionLocus, InvocationId};
use tilo_app_launch::{
    Answer, Cause, Folder, HeldLink, Instance, Kind, Launch, Links, PlanContext, Planned, Routed,
    SessionEnvironment, Shown, Spawner, StartAlone, Workspace,
};
use tilo_broker_core::services::LaunchPlace;
use tilo_desktop_search::LaunchPlace as OpenPlace;
use tilo_desktop_search::providers::PublishedActions;
use tilo_desktop_search::providers::jobs::JobEntry;
use tilo_session_core::desktop::outcome::{Closed, Outcome};

mod folders;
mod items;
mod launch;
mod native;
mod reach;
mod recovery;
pub(crate) use native::NativeAnswer;
pub(crate) use reach::{ReachFirst, Reached};
#[cfg(target_os = "linux")]
mod outdated;
#[cfg(target_os = "linux")]
mod spares;
#[cfg(target_os = "linux")]
pub use spares::spares_per_workspace;
#[cfg(target_os = "linux")]
mod windows;

/// The connections and grants a tilolang instance runs with, opened for one app in one
/// workspace: the same for a window's instance and for one that shows nothing.
/// What a test that plays a tilolang app's run takes each run a session hands over
/// with ([`Apps::hosting_runs_in`]), beside the device's processes it hands the runs it
/// does not play to: whether its process started for it.
#[cfg(feature = "test-support")]
pub type RunHost =
    Arc<dyn Fn(&DeviceProcesses, HandedInstance, HandedFds) -> std::io::Result<bool> + Send + Sync>;

struct AppConnections {
    /// The member the instance runs for.
    person: String,
    /// Its identity-service connection, named for the app and workspace.
    identity: std::os::fd::OwnedFd,
    /// Its connection to the device's content store, scoped to the app in its workspace.
    content: Option<std::os::fd::OwnedFd>,
    /// Its connection to the person's chooser, when this session serves one.
    chooser: Option<std::os::fd::OwnedFd>,
    /// Its connection to the person's clipboard, when this session serves one.
    clipboard: Option<std::os::fd::OwnedFd>,
    /// Its connection to this session's tools service, made for this app in this workspace: what
    /// `File.open` asks which app opens a file and starts it.
    tools: Option<std::os::fd::OwnedFd>,
}

use crate::search::AppActions;

/// The answer for `asked` that did not open: the designed sentence `why` with trying again as its
/// button, `said`, what the app itself said, quoted in view under it, and `details`, all the launch
/// printed, behind the card's Details.
/// `title` names the launch when the asked string is an internal one (a Windows program's entry):
/// a person reads the name the manager started it by, never an id.
fn not_opened(
    policy: &tilo_desktop_policy::DesktopPolicy,
    asked: &str,
    title: Option<&str>,
    card: &launch::NotOpened,
) -> Outcome {
    // The name its launch was started with is what a person knows it by; the shell's own name
    // for an asked string can be derived from an internal id.
    let name = match title {
        Some(title) => title.to_owned(),
        None => policy.name_of(asked),
    };
    // An app that asks for a newer Tilo waits on Tilo's own update: the card says so and offers
    // that update, never a retry that cannot help.
    let outcome = if card.needs_newer {
        Outcome::needs_newer(&name, card.details.clone())
    } else {
        Outcome::not_built_because(&name, &card.why, &card.details)
    };
    match card.said.as_deref().filter(|said| !said.trim().is_empty()) {
        Some(said) => outcome.with_said(said),
        None => outcome,
    }
}

/// Why a launch this session planned starts nothing, said where a person reads it: an app this
/// device does not have says what is missing once, under the card's title, and any other refusal
/// names the app as the shell names it, never by its package id.
fn refusal_said(error: &tilo_app_launch::PlanError) -> String {
    let Some(app) = error.app() else {
        return error.to_string();
    };
    let name = tilo_desktop_search::names::app_name(app);
    match error {
        // The card above already names the app: the reason says what is missing, once.
        tilo_app_launch::PlanError::NotInstalled(_) => {
            crate::i18n::t("shell-window-installed-nowhere")
        }
        other => other.to_string().replace(app, &name),
    }
}

/// The apps this session starts, and everything that asks it for one.
pub struct Apps {
    /// The desktop the launches come from, once the session has mounted it: what a launch reads its
    /// workspace from, and where a stopped app's notice goes.
    desktop: RefCell<Option<ShellDesktop>>,
    /// The person's answers about this device's camera, microphone, screen and input: what a
    /// launch hands an app of them.
    device_answers: RefCell<Option<tilo_capabilities::device_answers::DeviceGrants>>,
    state: RefCell<State>,
    /// Why a workspace's apps may not start yet, once the session lent it ([`Self::lend_admission`]).
    admission: RefCell<Option<Admission>>,
    /// Where each workspace's resources open on the web, as JSON, once the session lent it
    /// ([`Self::lend_link_home`]): what a tilolang window's host mints a resource's `share-link`
    /// under ([`Self::link_home`]).
    link_home: RefCell<Option<LinkHomeOf>>,
    /// The folders each running app's sandbox was bound with, followed while it runs: what the
    /// workspace's grants take from it ([`folders`]).
    folders: folders::Folders,
    /// What the person is asked about an app's network before it first starts ([`reach`]).
    reach: reach::Reach,
    /// The packages' native parts this session asked about and runs ([`native`]).
    native: native::NativeParts,
    /// The files and search hits under way for the apps whose windows each show one item of
    /// their library ([`items`]).
    items: items::Items,
    /// What the apps publish on the device's dispatch, as last read ([`AppActions::published`]).
    published: Arc<std::sync::Mutex<PublishedRows>>,
    /// The workspaces the shell holds, by id, as the loop's last pass read them: what the apps'
    /// published rows are asked in. Read on the pass rather than where the rows are read, which
    /// may be inside the desktop's own pass.
    shown_workspaces: RefCell<Vec<String>>,
}

/// The rows of what the apps publish, as the device's dispatch last answered them, and whether a
/// read of them is under way.
#[derive(Default)]
struct PublishedRows {
    rows: Vec<tilo_actions::remote::CatalogueRow>,
    /// The shell's workspaces the rows were read in: a workspace that came or went is read again.
    workspaces: Vec<String>,
    read_at: Option<std::time::Instant>,
    reading: bool,
}

/// How long what the apps publish is offered as last read before it is read again.
const PUBLISHED_FRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// Why the apps of a workspace, by its id, may not start yet: `None` once they may.
pub(crate) type Admission = Rc<dyn Fn(&str) -> Option<String>>;

/// The page a workspace's resources open under, by its id, as JSON: the home a tilolang host
/// mints links under (`tilolang_tilo::share::LinkHome`), and nothing where its host serves none.
pub(crate) type LinkHomeOf = Rc<dyn Fn(&str) -> Option<String>>;

/// What starting an app needs besides the launch itself.
struct State {
    environment: SessionEnvironment,
    /// The compositor's X11 displays, by workspace: the display a launch into `workspace` starts
    /// its app on.
    x11: Option<tilo_compositor::X11Displays>,
    spawner: Spawner,
    /// Each launch this session started, by the id the spawner gave it: how far it got, so its
    /// end is decided from what happened to the launch itself.
    launched: BTreeMap<u64, Launching>,
    /// The `tilo-launcher` every app starts through, a package or one of the machine's own; `None`
    /// when none is installed, and then no app can start.
    launcher: Option<PathBuf>,
    /// The identity record this workspace's apps are given, when the session resolved one.
    identity: Option<PathBuf>,
    /// The person at this device, by the id the workspaces' governance names them by: whose
    /// grants are minted here.
    person: String,
    /// The GPU the compositor renders on, for an app to render on the same.
    render_node: Option<PathBuf>,
    /// The same display and GPU, as a Windows program started by the compatibility service is
    /// given them.
    windows_display: Arc<crate::windows_compat::Display>,
    /// The compositor drew its first frame with no GPU to import from: its apps were pinned to the
    /// software renderer it draws with ([`Apps::follow_render_node`]).
    software: bool,
    /// The session's launch records, once it has lent them: what its broker admits a connection by,
    /// and so what each launch it makes is written into.
    launches: Option<std::sync::Arc<crate::Launches>>,
    /// The window links of the apps this session starts, once it lent them: one process per app per
    /// workspace opens that app's later windows itself.
    links: Option<Rc<Links>>,
    /// The instances this session handed over that the device's daemon says must move to another
    /// process, as its following thread hears them ([`Apps::follow_moves`]).
    moves: Option<std::sync::mpsc::Receiver<runtime_portal::device_processes::Running>>,
    recovery: recovery::Recovery,
    /// The person's own workspace while no device here holds it yet
    /// ([`crate::Shared::awaited_workspace`]): a launch into it waits.
    awaited_workspace: Option<tilo_desktop_model::WorkspaceId>,
    /// The launches held while their workspace has no copy here yet, in the order they were asked:
    /// each starts, in the tab the shell held for it, once a device holds the workspace.
    deferred: Vec<PendingWindow>,
    /// This session, while the links are lent: a window that must start a process of its own starts
    /// it here.
    me: Weak<Apps>,
    /// The link of each launch still running, by the launch's id: the end of the launch retires it,
    /// so the app's next window there starts a process again.
    held: BTreeMap<u64, HeldLink>,
    /// The device daemon's ticket of each launch still running that it decided, by the launch's
    /// id: what the daemon is told of the launch under.
    tickets: BTreeMap<u64, u64>,
    /// The windows apps asked this session for, by app and in ask order: each starts in the tab the
    /// shell holds for it once the shell asks back ([`Apps::start_asked`]).
    planned: BTreeMap<String, VecDeque<WindowAsk>>,
    /// The tab each file a hosted window opened is in, by workspace and the launch that named
    /// it — the app, its content and the name it was handed over under: the same file opened
    /// again brings that window forward, and a window that closed is forgotten.
    content_tabs: BTreeMap<(String, String), u64>,
    /// The tab each sign-in page shows in, by page, while its sign-in goes on.
    sign_in_tabs: BTreeMap<u64, u64>,
    /// Sign-in pages whose sign-in ended before the shell made their tab.
    sign_ins_over: std::collections::BTreeSet<u64>,
    /// Whether the session was told to end ([`crate::termination::asked`]): a stop of the
    /// session's whole process group, a logout or a shutdown, ends its apps in the same stroke,
    /// and an app ended by that stop did not stop working.
    session_ending: fn() -> bool,
    /// What the tool a launch opens was asked to show, for the one launch being planned
    /// (`TILO_TOOL_CONTEXT`): set only while a launch a service asked for is being started, and
    /// read where it is planned.
    tool_context: Option<String>,
    /// The launches the device's daemon is deciding, by the id of its decision.
    deciding: BTreeMap<u64, Deciding>,
    /// The decision the launch planned last waits on, for its asker to take.
    left_deciding: Option<u64>,
    /// The order the daemon decided for the launch made again now, for its plan to take.
    decided_order: Option<runtime_collab::wire::shell::LaunchOrder>,
    /// The device's dispatch, as the person, once the session reaches its daemon: what an action
    /// an app publishes is delivered through, so a row or a card that names one reaches the app
    /// whether it runs or has to start for it.
    dispatch: Option<runtime_collab::ShellDispatch>,
    /// The refusals of calls the person caused, filed from the dispatch's thread: the session's
    /// loop says each as the notice a failed press gets.
    refusals: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
    /// What wakes the session's loop: an answer arrives on the dispatch's own runtime, and the
    /// loop shows it on its next pass.
    wake: Option<tilo_service::Wake>,
    /// The device's tilolang processes, once the session lent its links: the daemon runs one per
    /// workspace and app, and the session hands each tilolang window's instance to it. `Err` says
    /// why this session reaches no daemon.
    processes: Option<Result<DeviceProcesses, String>>,
    /// Where a test that plays a tilolang app's run takes the runs this session hands
    /// over, in place of the device's processes ([`Apps::hosting_runs_in`]).
    #[cfg(feature = "test-support")]
    run_host: Option<RunHost>,
    /// This session's tools service, once it lent it: what a tilolang app's `File.open` asks, on a
    /// connection made for that app.
    tools: Option<crate::tools::Handle>,
    /// The files apps are handed, while the session serves them where a launcher binds each app's
    /// view of them: what a document a package opens reaches its sandbox through.
    chosen: Option<Arc<tilo_dialogs::chosen::ChosenTable>>,
    /// The person's workspaces as the device's daemon publishes them: where a workspace file the
    /// person chose for an app is, and what its grant says of it.
    view: Option<Arc<crate::workspace_view::WorkspaceView>>,
    /// The device's content store, once the session lent it: a file the person opens is kept here
    /// for a tilolang app, which reads its files by content and has no path of its own.
    #[cfg(target_os = "linux")]
    content: Option<std::sync::Arc<crate::record_content::RecordContent>>,
    /// The kept apps this run took back, until the restore claims their saved tabs
    /// ([`Apps::take_kept`]).
    #[cfg(target_os = "linux")]
    kept: Vec<tilo_app_launch::Adopted>,
    /// The launches of the kept apps that ended while no desktop was there, until the restore
    /// closes their saved tabs ([`Apps::take_kept`]).
    #[cfg(target_os = "linux")]
    ended_away: Vec<tilo_app_launch::kept::KeptLaunch>,
    /// The launches of the kept apps whose keeper was killed outright while no desktop was
    /// there, until the restore puts their saved tabs to saying they stopped working
    /// ([`Apps::take_kept`]).
    #[cfg(target_os = "linux")]
    stopped_away: Vec<tilo_app_launch::kept::KeptLaunch>,
    /// The apps from before an update that this desktop cannot show, by launch id.
    #[cfg(target_os = "linux")]
    outdated: BTreeMap<u64, outdated::FromBefore>,
    /// The saved tabs whose Windows programs the service was asked for since the last pass, and
    /// has not answered yet.
    windows_waits: Vec<windows::Waiting>,
    /// The spare window processes a tilolang app's window opens in.
    #[cfg(target_os = "linux")]
    spares: spares::Spares,
}

/// What a start takes from the keepers' registry, once: the launches it took back, the ones that
/// ended while no desktop was there, and the ones whose keeper was killed outright then.
#[cfg(target_os = "linux")]
pub(crate) struct TakenBack {
    pub(crate) kept: Vec<tilo_app_launch::Adopted>,
    pub(crate) ended: Vec<tilo_app_launch::kept::KeptLaunch>,
    pub(crate) killed: Vec<tilo_app_launch::kept::KeptLaunch>,
}

/// A window whose tab the session asked the shell for: the launch that starts it once the shell asks
/// back, and how — the item it shows when one was named, whether it is a window of its own beside
/// the app's, the workspace it was launched into when that is not where the shell made its tab, and
/// what the service that asked for it told the tool to show.
struct WindowAsk {
    launch: Launch,
    reveal: Option<String>,
    new_window: bool,
    workspace: Option<String>,
    tool_context: Option<String>,
    /// The sign-in page this window shows, when the session opened it for one
    /// ([`Apps::show_sign_in`]).
    sign_in: Option<u64>,
}

/// The shell has assigned this request a tab. From here on, changing the order in which
/// workspaces become ready must never change which plan that tab owns.
struct PendingWindow {
    asked: tilo_desktop_policy::LaunchAsk,
    plan: Option<WindowAsk>,
}

/// A launch the device's daemon is deciding: what makes it again once it answers, and the tab
/// held for it or the service that asked for it, which hears how it went.
struct Deciding {
    again: Again,
    app: String,
    tab: Option<u64>,
    asker: Option<crate::launches::LaunchRequest>,
}

type Again = Box<dyn FnOnce(&Apps) -> Result<bool, ApiError>>;

/// What is told the connection [`Apps::connection_as`] made, or why it made none.
pub(crate) type Connected = Box<dyn FnOnce(Result<std::os::fd::OwnedFd, String>)>;

/// How a launch is planned: now, or once the device's daemon decided it.
enum Planning {
    /// The launch as it is planned, with the folders its sandbox binds: the grants the launch's
    /// own capability file was written with, read once while they are still these
    /// ([`Workspace::granted_folders`]), so a grant taken back before the process starts is still
    /// followed.
    Planned(Planned, Vec<Folder>),
    /// The daemon is deciding the launch: its answer comes under this id.
    Deciding(u64),
}

/// How far a launch this session started has got, as everything that waits for its window reads
/// it: `arriving` while no window of it has come, `landed` once one has, and `could-not-open`
/// with what the app said instead. The page names its windows' states by the same words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchState {
    /// Asked for, and no window of this launch has appeared yet.
    Arriving,
    /// A window this launch's own process made appeared: it opened.
    Landed,
    /// The launch ended before any window of it appeared: `why` is what the app itself said,
    /// when it said anything, else the shell's own account.
    CouldNotOpen { why: String },
}

/// A launch this session started, and how far it got: what its end is decided from, rather than
/// from what the shell happens to show of the app.
#[derive(Clone, Debug)]
struct Launching {
    /// The app as this launch asked for it: what a notice's Reopen asks again.
    asked: String,
    /// The app's package id or desktop-file id, as the shell names the app.
    app: String,
    /// The workspace it was launched into.
    workspace: String,
    /// The process this launch started: a window names the launch it belongs to by descent from
    /// it ([`tilo_app_launch::links::ancestry`]).
    pid: Option<u32>,
    /// The tab the shell held for this launch's window, when it held one: where a launch that
    /// could not open says so.
    instance: Option<u64>,
    /// The launch's last window, and the tab it was last seen in: where a launch that stopped
    /// working says so.
    window: Option<u64>,
    tab: Option<u64>,
    /// When it was started, for the log of a launch that could not open.
    started: std::time::Instant,
    /// How far it got.
    got: Got,
}

/// How far a launch got.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Got {
    /// It was started with no window to show, for an action that shows nothing: no window of it
    /// will ever come, and its end is no window that failed to arrive.
    Windowless,
    /// Its window has not appeared yet.
    Arriving,
    /// A window of its own process appeared.
    Landed,
    /// It ended, after opening: an app that closed.
    Closed,
    /// It ended before any window of it appeared: `why` is what the app said, when it said
    /// anything, else the shell's own account.
    CouldNotOpen { why: String },
}

/// What a launch does about the app it names: the window the app has, or is on its way to, comes
/// forward, or the app starts.
enum Beginning {
    /// The window the app has, or the place one is on its way to, came forward: nothing starts.
    Raised,
    /// The app starts, with a window of its own when `new_window` .
    Start { new_window: bool },
    /// The app starts into the tab `tab` , a saved window's that nothing was asking for: the window
    /// the person left open fills it.
    StartIn { tab: u64 },
}

/// The device's tilolang processes, each ask on a connection asked for on `link`, the shell link
/// the device's daemon started this session with: what hands them this session's windows'
/// instances and starts its tasks' hosts.
pub(crate) fn processes_over(link: runtime_collab::ShellClient) -> DeviceProcesses {
    // The asks are the link's: they run on the runtime that carries it, so a hand-over waits on
    // the daemon rather than on the app's own work.
    let runtime = link.runtime();
    DeviceProcesses::over(Arc::new(move || {
        let link = link.clone();
        let runtime = runtime.clone();
        let (opened, opening) = std::sync::mpsc::sync_channel(1);
        runtime.spawn(async move {
            let _ = opened.send(link.processes().await);
        });
        opening
            .recv()
            .map_err(|_| std::io::Error::other("the daemon's link stopped before it answered"))?
            .map_err(std::io::Error::other)
    }))
}

impl Apps {
    /// The apps `environment` starts, waking `wake` 's loop when one ends.
    #[must_use]
    pub fn new(environment: SessionEnvironment, wake: Option<tilo_service::Wake>) -> Self {
        let launcher = PlanContext::find_launcher();
        if launcher.is_none() {
            tracing::warn!("no tilo-launcher is installed: no app can start here");
        }
        Self::with_launcher(environment, wake, launcher)
    }

    /// This session, handing each tilolang run it starts to `host`, which hands the device's
    /// processes what it does not play: a test that plays an app's run in its own process is
    /// the tilolang host the run happens in, and speaks on the connections the session made for
    /// it.
    #[cfg(feature = "test-support")]
    #[must_use]
    pub fn hosting_runs_in(self, host: RunHost) -> Self {
        self.state.borrow_mut().run_host = Some(host);
        self
    }

    /// Hand `handed` with its connections `fds` to the process of its workspace and app:
    /// whether its process started for it.
    fn hand_run(
        processes: &DeviceProcesses,
        #[cfg(feature = "test-support")] host: Option<&RunHost>,
        handed: HandedInstance,
        fds: HandedFds,
    ) -> std::io::Result<bool> {
        #[cfg(feature = "test-support")]
        if let Some(host) = host {
            return host(processes, handed, fds);
        }
        processes.hand_over(handed, fds)
    }

    /// As [`Self::new`], starting packages through `launcher` : a session built beside its own
    /// launcher (a test's) knows where it is.
    #[must_use]
    pub fn with_launcher(
        environment: SessionEnvironment,
        wake: Option<tilo_service::Wake>,
        launcher: Option<PathBuf>,
    ) -> Self {
        Self {
            desktop: RefCell::new(None),
            device_answers: RefCell::new(None),
            admission: RefCell::new(None),
            link_home: RefCell::new(None),
            folders: folders::Folders::default(),
            reach: reach::Reach::default(),
            native: native::NativeParts::default(),
            items: items::Items::default(),
            published: Arc::default(),
            shown_workspaces: RefCell::default(),
            state: RefCell::new(State {
                environment,
                x11: None,
                spawner: Spawner::new(wake.clone()),
                launched: BTreeMap::new(),
                launcher,
                identity: None,
                person: String::new(),
                render_node: None,
                windows_display: Arc::default(),
                software: false,
                launches: None,
                links: None,
                moves: None,
                recovery: recovery::Recovery::default(),
                awaited_workspace: None,
                deferred: Vec::new(),
                me: Weak::new(),
                held: BTreeMap::new(),
                tickets: BTreeMap::new(),
                planned: BTreeMap::new(),
                content_tabs: BTreeMap::new(),
                sign_in_tabs: BTreeMap::new(),
                sign_ins_over: std::collections::BTreeSet::new(),
                session_ending: crate::termination::asked,
                tool_context: None,
                deciding: BTreeMap::new(),
                left_deciding: None,
                decided_order: None,
                dispatch: None,
                refusals: None,
                wake,
                processes: None,
                #[cfg(feature = "test-support")]
                run_host: None,
                tools: None,
                chosen: None,
                view: None,
                #[cfg(target_os = "linux")]
                content: None,
                #[cfg(target_os = "linux")]
                kept: Vec::new(),
                #[cfg(target_os = "linux")]
                ended_away: Vec::new(),
                #[cfg(target_os = "linux")]
                stopped_away: Vec::new(),
                #[cfg(target_os = "linux")]
                outdated: BTreeMap::new(),
                windows_waits: Vec::new(),
                #[cfg(target_os = "linux")]
                spares: spares::Spares::default(),
            }),
        }
    }

    /// The compositor bound its Wayland socket `socket` and its X11 displays `x11` : apps started
    /// from now on connect to these, whatever the session itself was started with. A display is
    /// asked for per workspace, when an app is launched into it.
    pub fn set_displays(
        &self,
        socket: PathBuf,
        x11: Option<tilo_compositor::X11Displays>,
        session_bus: Option<String>,
    ) {
        let mut state = self.state.borrow_mut();
        state.windows_display.bound(socket.clone());
        state.environment.wayland_socket = Some(socket);
        state.x11 = x11;
        state.environment.session_bus = session_bus;
    }

    /// The render node of the GPU the compositor draws on: an app the person granted `gpu` is
    /// pinned to it, as it is pinned to the same driver, instead of choosing whichever GPU wgpu
    /// offers it.
    pub fn set_render_node(&self, node: Option<PathBuf>) {
        let mut state = self.state.borrow_mut();
        state.windows_display.drawn_on(node.clone());
        state.render_node = node;
    }

    /// The display and GPU a Windows program is given, kept current as the compositor binds them.
    pub(crate) fn windows_display(&self) -> Arc<crate::windows_compat::Display> {
        Arc::clone(&self.state.borrow().windows_display)
    }

    /// The `tilo-launcher` every app starts through, when one is installed.
    pub(crate) fn launcher(&self) -> Option<PathBuf> {
        self.state.borrow().launcher.clone()
    }

    /// Take the compositor's render node once it has one: its backend names the GPU clients
    /// import on when it starts importing dma-bufs, which can be after the session first hands
    /// the launcher its node. Until then a launch had none, and an app that opens the GPU itself
    /// got no pin at all (on a machine without a GPU, every installed driver in its loader).
    ///
    /// Once the compositor has drawn (`drawn`) with no GPU to import from, it draws with the
    /// software renderer, and so must its apps: the launcher of each is handed the software pin
    /// (lavapipe alone, Mesa's EGL vendor, no device-select layer), which a launch with no render
    /// node takes into its sandbox (`launcher::gpu::inherited_software_pin`). Without it an app
    /// that opens the GPU itself loaded every installed driver, and Chat crashed in a VM without
    /// 3D.
    pub fn follow_render_node(&self, node: impl FnOnce() -> Option<PathBuf>, drawn: bool) {
        let mut state = self.state.borrow_mut();
        if state.render_node.is_some() || state.software {
            return;
        }
        state.render_node = node();
        let node = state.render_node.clone();
        state.windows_display.drawn_on(node);
        if state.render_node.is_none() && drawn {
            state.software = true;
            #[cfg(target_os = "linux")]
            match launcher::gpu::software_pin(&launcher::gpu::IcdSearch::default()) {
                Ok(pin) => {
                    for (key, value) in pin.env() {
                        state
                            .environment
                            .forwarded
                            .entry(key.to_owned())
                            .or_insert(value);
                    }
                    tracing::info!(
                        vulkan = %pin.vulkan_icd_json.display(),
                        "no GPU: the apps opened from here on render with the software renderer"
                    );
                }
                Err(why) => tracing::info!(%why, "no GPU, and no software renderer to pin apps to"),
            }
        }
    }

    /// The person at this device, by the id the workspaces' governance names them by: whose
    /// grants are minted here.
    pub fn set_person(&self, person: impl Into<String>) {
        self.state.borrow_mut().person = person.into();
    }

    /// The session's launch records: each app started from here on is written into them, so its
    /// connection to the session's services is admitted for the launch that made it.
    /// Lend what says why a workspace's apps may not start yet: the reason, while this device
    /// waits for the workspace's host to admit it ([`crate::session_services::awaited_reason`]).
    /// Lend where each workspace's resources open on the web: the home a tilolang window's host
    /// mints its resources' links under, as the session reads it from the workspace's directory
    /// entry.
    pub(crate) fn lend_link_home(&self, home: LinkHomeOf) {
        *self.link_home.borrow_mut() = Some(home);
    }

    /// Where `workspace`'s resources open on the web, as JSON, when this session knows.
    fn link_home(&self, workspace: &str) -> Option<String> {
        let home = self.link_home.borrow().clone()?;
        home(workspace)
    }

    pub(crate) fn lend_admission(&self, awaited: Admission) {
        *self.admission.borrow_mut() = Some(awaited);
    }

    /// Why an app of `workspace` may not start yet, when this device waits for its host.
    pub(crate) fn awaited(&self, workspace: &str) -> Option<String> {
        let awaited = self.admission.borrow().clone()?;
        awaited(workspace)
    }

    /// Refuse a launch of one of `workspace`'s apps while this device waits for its host to take it
    /// in: nothing of the app would take part there, so whoever asked hears why at once.
    fn admitted(&self, workspace: &str) -> Result<(), ApiError> {
        let Some(reason) = self.awaited(workspace) else {
            return Ok(());
        };
        tracing::warn!(
            %workspace,
            %reason,
            "a launch was refused: this device is not admitted there yet"
        );
        Err(ApiError::Failed(reason))
    }

    pub fn lend_launches(&self, launches: std::sync::Arc<crate::Launches>) {
        self.state.borrow_mut().launches = Some(launches);
    }

    /// The device's dispatch: from here on an action an app publishes is delivered through it,
    /// so a row, a link or a card that names one opens the app on it, starting the app when it is
    /// not up.
    pub fn lend_dispatch(&self, dispatch: Option<runtime_collab::ShellDispatch>) {
        self.state.borrow_mut().dispatch = dispatch;
    }

    /// The queue a refused call the person caused is filed on, from the dispatch's thread: the
    /// session's loop says each as a notice.
    pub fn lend_refusals(&self, refusals: std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        self.state.borrow_mut().refusals = Some(refusals);
    }

    /// Ask the workspace to open a package as the person. A workspace joined
    /// during setup may need to install it first, which the dispatch decides.
    pub(crate) fn open_package(&self, workspace: &str, app: &str) -> Result<(), ApiError> {
        self.deliver(
            application_open_target(workspace, app),
            serde_json::Map::new(),
            workspace,
        )
    }

    /// Hand the app action `target` to the app that publishes it, as the person at this device: the
    /// device's dispatch starts the app when it is closed, waits for it to publish the action and
    /// delivers the call.
    fn deliver(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
        workspace: &str,
    ) -> Result<(), ApiError> {
        self.deliver_answered(target, arguments, workspace, None)
    }

    /// [`Self::deliver`], telling `answered` what the action answered once it ended.
    fn deliver_answered(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
        workspace: &str,
        answered: Option<crate::search::Answered>,
    ) -> Result<(), ApiError> {
        let (dispatch, wake, refusals) = {
            let state = self.state.borrow();
            let Some(dispatch) = &state.dispatch else {
                tracing::debug!("a call has no dispatch to reach its app on");
                return Err(no_action_provider());
            };
            (dispatch.clone(), state.wake.clone(), state.refusals.clone())
        };
        // A call the person caused has no other ear: the app's no is filed for the loop to say.
        let report = answered.is_none();
        let request = InvokeRequest {
            asks: false,
            invocation: InvocationId::new(),
            target,
            argument: InvokeArgument::Json(arguments),
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        // The delivery outlives this pass: its answer arrives on the dispatch's runtime, and
        // wakes this loop, which reports what a person's own action could not do.
        let resource = request.target.address.resource.clone();
        let action = request.target.address.action.clone();
        dispatch
            .follow(Some(workspace.to_owned()), request)
            .then(move |answer| {
                // The person reads a refusal in its words.
                let answer = answer.map_or_else(
                    || Err("the action host never answered".to_owned()),
                    |answer| answer.map_err(|failure| failure.message),
                );
                if let Err(error) = &answer {
                    tracing::warn!(%error, %resource, %action, "an app action was not delivered");
                    if report
                        && let Some(refusals) = &refusals
                        && let Ok(mut refused) = refusals.lock()
                    {
                        refused.push(error.clone());
                    }
                }
                if let Some(answered) = answered {
                    answered(answer);
                }
                if let Some(wake) = &wake {
                    wake();
                }
            });
        Ok(())
    }

    /// The window links the session keeps for the apps it starts: from here on the first launch of
    /// an app in a workspace hands its process the link, and every later window of that app there
    /// opens in that process.
    ///
    /// A tilolang app's windows hold none of its data: each window's instance runs in the
    /// tilolang process the device's daemon runs for its workspace and app, which the session
    /// hands it to with the connections it opened; the daemon attaches it to its app's outside
    /// service.
    /// Each hand-over goes to `processes`, the device's as the session reaches them on the shell
    /// link the device's daemon started it with, or why it reaches none.
    pub fn lend_links(
        self: &Rc<Self>,
        links: Rc<Links>,
        processes: Result<DeviceProcesses, String>,
    ) {
        let me = Rc::downgrade(self);
        links.hand_instances_to(Box::new(move |hosted| {
            if let Some(apps) = me.upgrade() {
                apps.host_window(hosted);
            }
        }));
        let mut state = self.state.borrow_mut();
        state.me = Rc::downgrade(self);
        state.processes = state.launcher.is_some().then_some(processes);
        state.links = Some(links);
        state.moves = match &state.processes {
            Some(Ok(processes)) => Self::follow_moves(processes.clone(), state.wake.clone()),
            _ => None,
        };
    }

    /// Follow the instances of this session's windows that the device's daemon says must move to
    /// another process, on a thread of its own: each is queued for the loop, which `wake` wakes to
    /// hand them over again ([`Self::move_instances`]).
    fn follow_moves(
        processes: DeviceProcesses,
        wake: Option<tilo_service::Wake>,
    ) -> Option<std::sync::mpsc::Receiver<runtime_portal::device_processes::Running>> {
        use runtime_portal::device_processes::FromDevice;
        use runtime_portal::packet::Packet as _;
        let (sends, moves) = std::sync::mpsc::channel();
        let following = std::thread::Builder::new()
            .name("tilolang-moves".into())
            .spawn(move || {
                let connection = match processes.follow_moves() {
                    Ok(connection) => connection,
                    Err(error) => {
                        tracing::warn!(%error, "this session follows no move of its windows' instances: an app installed on other runtimes shows in its windows once they open again");
                        return;
                    }
                };
                loop {
                    match FromDevice::receive(&connection) {
                        Ok(Some(FromDevice::Moved(running))) => {
                            if sends.send(running).is_err() {
                                return;
                            }
                            if let Some(wake) = &wake {
                                wake();
                            }
                        }
                        Ok(Some(other)) => {
                            tracing::warn!(?other, "the daemon said something else of moves");
                        }
                        Ok(None) => return,
                        Err(error) => {
                            tracing::warn!(%error, "the daemon's moves no longer read");
                            return;
                        }
                    }
                }
            });
        following
            .inspect_err(|error| tracing::warn!(%error, "this session follows no move of its windows' instances"))
            .ok()
            .map(|_| moves)
    }

    /// Hand each instance the daemon said must move over again, with its window's new connections:
    /// the process of the runtimes its app's installed build names runs it from now on, and the
    /// window shows it from there, where it stands.
    fn move_instances(&self) {
        let (moved, links) = {
            let state = self.state.borrow();
            let Some(moves) = &state.moves else {
                return;
            };
            (moves.try_iter().collect::<Vec<_>>(), state.links.clone())
        };
        let Some(links) = links else {
            return;
        };
        for running in moved {
            for instance in running.instances {
                match links.rehost(&running.app, &running.workspace, instance) {
                    Ok(()) => {}
                    // Not this session's window, or one that closed since: nothing moves.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => tracing::error!(
                        %error,
                        app = running.app,
                        instance,
                        "a window's instance was not handed over again: it shows the build it ran"
                    ),
                }
            }
        }
    }

    /// This session's tools service, which the tilolang apps' `File.open` asks: from here on an
    /// app's process is handed a connection to it made for that app in its workspace.
    pub(crate) fn lend_tools(&self, tools: crate::tools::Handle) {
        self.state.borrow_mut().tools = Some(tools);
    }

    /// The device's content store, which a file the person opens is kept in for a tilolang app:
    /// its windows read their files by content, since a sandbox has no path of the person's.
    #[cfg(target_os = "linux")]
    pub(crate) fn lend_record_content(
        &self,
        content: std::sync::Arc<crate::record_content::RecordContent>,
    ) {
        self.state.borrow_mut().content = Some(content);
    }

    /// The person's region formats or language changed: every tilolang process the device's
    /// daemon runs is told, so the instances it runs write the dates, clocks and weeks their windows show again
    /// in the new formats ([`crate::formats`]), and their windows read their words in the
    /// language ([`crate::i18n`]).
    pub fn locale_changed(&self) {
        let processes = self.state.borrow().processes.clone();
        if let Some(Ok(processes)) = processes
            && let Err(error) = processes.locale_changed(Self::person_locale())
        {
            tracing::warn!(%error, "the tilolang processes were not told the person's formats or language");
        }
    }

    /// The device's tilolang processes, which this session hands its tilolang windows' instances
    /// to, or why it reaches none.
    pub(crate) fn device_processes(&self) -> Result<DeviceProcesses, String> {
        self.state
            .borrow()
            .processes
            .clone()
            .unwrap_or_else(|| Err("this session reaches no tilolang process".to_owned()))
    }

    /// The person's formats and language, as this session resolved them: what every tilolang
    /// instance it starts writes its dates and clocks in, and the language its windows read.
    fn person_locale() -> runtime_portal::process_link::Locale {
        runtime_portal::process_link::Locale {
            formats: tilo_ui_base::format::region::current(),
            language: tilo_ui_base::i18n::preferred_language().unwrap_or_default(),
            // The zone this session reads its own dates and clocks in: what the windows it hands
            // over write theirs in, so a hosted window reads like the one the session draws.
            zone: tilo_local_time::Zone::here().name(),
        }
    }

    /// Whether `app`'s windows hold none of its data, their instances run in a tilolang host:
    /// a tilolang app, in a session with links and a launcher to start processes through.
    fn runs_in_process(&self, app: &str) -> bool {
        let state = self.state.borrow();
        if state.links.is_none() || state.processes.is_none() {
            return false;
        }
        drop(state);
        tilo_runtime::device::package_runs::runs_in_process(app)
    }

    /// The connections and grants a tilolang instance of `app` in `workspace` runs with, opened
    /// as the launcher opens them for a launched app of the app: the windowed and the windowless
    /// instance of it get exactly the same, so what an instance may reach never depends on
    /// whether anyone looks at a window.
    fn app_connections(&self, app: &str, workspace: &str) -> Result<AppConnections, String> {
        let person = self.state.borrow().person.clone();
        // Opened and named for the app and workspace exactly as the launcher opens a launched
        // app's: the identity service signs for that app in that workspace only.
        let identity = match launcher::services::resolve_identity_bind(app, Some(workspace), false)
        {
            Ok(Some(identity)) => identity.host,
            Ok(None) => return Err("the identity service is unavailable".to_owned()),
            Err(error) => return Err(format!("the identity service: {error}")),
        };
        // The device's content store, opened and scoped exactly as the launcher scopes a launched
        // app's: the files a person chooses and the pictures the document holds are kept there,
        // and a document's other readers reach them on its route.
        let content = match launcher::services::resolve_blob_bind(app, Some(workspace), false) {
            Ok(content) => content.map(|bind| bind.host),
            Err(error) => {
                tracing::warn!(app, %error, "the document media service is unusable");
                None
            }
        };
        // The person's chooser, over the shell's socket, as the launcher opens it for a launched
        // app: what `file.choose` asks, so the person picks in the session's own sheet.
        let chooser = match launcher::services::resolve_chooser_bind(app, Some(workspace), false) {
            Ok(chooser) => chooser.map(|bind| bind.host),
            Err(error) => {
                tracing::warn!(app, %error, "the chooser service is unusable");
                None
            }
        };
        // The person's clipboard, over the session's own socket: what `clipboard.copy` and
        // `clipboard.paste` reach, since an instance's process holds no display to offer or read
        // a selection on.
        let clipboard = launcher::services::socket_for(launcher::services::CLIPBOARD_SERVICE);
        let clipboard = if clipboard.exists() {
            match tilo_files::native::socket::connect(&clipboard) {
                Ok(stream) => Some(std::os::fd::OwnedFd::from(stream)),
                Err(error) => {
                    tracing::warn!(%error, "the clipboard service refused connection");
                    None
                }
            }
        } else {
            None
        };
        // This session's tools service, on a connection the session makes for this app in this
        // workspace: what `File.open` asks which app opens a file, and starts it, since the app's
        // process holds no launch identity of its own to be read off a socket.
        let tools = self.state.borrow().tools.clone();
        let tools = match tools {
            Some(tools) => match tools.for_app(app, workspace) {
                Ok(connection) => Some(connection),
                Err(error) => {
                    tracing::warn!(app, %error, "the tools connection is unusable");
                    None
                }
            },
            None => None,
        };
        Ok(AppConnections {
            person,
            identity,
            content,
            chooser,
            clipboard,
            tools,
        })
    }

    /// Hand the instance of the tilolang window `hosted` to the host of its workspace and author,
    /// with the connections an instance holds: who is at it, its identity service and its app's
    /// origin connector, when the app has one.
    fn host_window(&self, hosted: tilo_app_launch::HostedWindow) {
        let (app, workspace, instance) = (
            hosted.app.clone(),
            hosted.workspace.clone(),
            hosted.instance,
        );
        let processes = match self.device_processes() {
            Ok(processes) => processes,
            Err(why) => {
                tracing::error!(
                    app,
                    instance,
                    why,
                    "a tilolang window's instance runs nowhere"
                );
                return;
            }
        };
        let resources = match self.app_connections(&app, &workspace) {
            Ok(resources) => resources,
            Err(why) => {
                tracing::error!(
                    app,
                    instance,
                    why,
                    "a tilolang window's instance runs nowhere"
                );
                return;
            }
        };
        let link_home = self.link_home(&workspace);
        let (native_app, native_workspace) = (app.clone(), workspace.clone());
        let fds = HandedFds {
            patch: Some(hosted.patch),
            collaboration: hosted.collaboration,
            identity: resources.identity,
            content: resources.content,
            chooser: resources.chooser,
            clipboard: resources.clipboard,
            tools: resources.tools,
            presses: Some(hosted.presses),
        };
        let mut handed = HandedInstance {
            // What the person may do in the app is the device's to decide when the action reaches
            // it, so the instance is handed no policy to decide with.
            app,
            workspace,
            instance,
            person: resources.person,
            document: hosted.opens.record,
            reveal: hosted.opens.reveal,
            open: hosted
                .opens
                .content
                .map(|content| runtime_portal::process_link::OpenedFile {
                    hash: content.hash,
                    name: content.name,
                })
                .map(runtime_portal::process_link::OpenRequest::File)
                .or_else(|| {
                    hosted
                        .opens
                        .link
                        .clone()
                        .map(runtime_portal::process_link::OpenRequest::Uri)
                }),
            locale: Self::person_locale(),
            link_home,
        };
        if let Some(item) = hosted.resume_page {
            handed.document = None;
            handed.reveal = Some(tilolang_tilo::naming::resource_id(&handed.app, &item));
            handed.open = Some(runtime_portal::process_link::OpenRequest::ResumePage { item });
        }
        #[cfg(feature = "test-support")]
        let host = self.state.borrow().run_host.clone();
        let native_hosted = self.native_hosted();
        // The daemon verifies the package and may start the process: never on the session's
        // loop.
        let handing = std::thread::Builder::new()
            .name("tilolang-handover".into())
            .spawn(move || {
                let handed = Self::hand_run(
                    &processes,
                    #[cfg(feature = "test-support")]
                    host.as_ref(),
                    handed,
                    fds,
                );
                match handed {
                    Ok(_) => native_hosted(&native_app, &native_workspace),
                    Err(error) => tracing::error!(
                        %error,
                        app = %native_app,
                        workspace = %native_workspace,
                        instance,
                        "a tilolang window's instance was not handed to its process"
                    ),
                }
            });
        if let Err(error) = handing {
            tracing::error!(%error, instance, "a tilolang window's instance could not be handed over");
        }
    }

    /// The files apps are handed outside any workspace: a package opening one of the person's
    /// files is granted it there, and opens it at the reference the answer names.
    pub fn hand_chosen(&self, chosen: Arc<tilo_dialogs::chosen::ChosenTable>) {
        self.state.borrow_mut().chosen = Some(chosen);
    }

    /// The person's workspaces, as the device's daemon publishes them: what an app holds a grant
    /// on among their files, which its launch binds for it.
    pub fn hand_view(&self, view: Arc<crate::workspace_view::WorkspaceView>) {
        self.state.borrow_mut().view = Some(view);
    }

    /// The person's own workspace while no device here holds it yet
    /// ([`crate::Shared::awaited_workspace`]), as the pass last read it: a launch into that
    /// workspace waits in the tab the shell held for it, and starts once its copy arrives. `None`
    /// once it is held.
    pub(crate) fn follow_awaited_workspace(
        &self,
        awaited_workspace: Option<tilo_desktop_model::WorkspaceId>,
    ) {
        self.state.borrow_mut().awaited_workspace = awaited_workspace;
    }

    /// What the person gave `app` a choice on in `workspace`: the workspace file nodes its grants
    /// reach, and the files it chose outside one, each at the reference the app was answered with.
    fn granted_for(
        state: &State,
        app: &str,
        workspace: &Workspace,
    ) -> Vec<launcher::run::GrantedPath> {
        let mut granted = Vec::new();
        if let Some(view) = state.view.as_ref() {
            granted.extend(crate::services::chooser::launch_binds(
                view,
                &workspace.id,
                app,
            ));
        }
        if let Some(chosen) = state.chosen.as_ref()
            && let Some(key) = tilo_dialogs::chosen::AppKey::new(&workspace.id, app)
        {
            granted.extend(
                chosen
                    .entries(&key)
                    .into_iter()
                    // A save the app never made yet names a file that is not there: nothing to
                    // bind, and the app makes it through the descriptor it was handed.
                    .filter(|entry| entry.host.exists())
                    .map(|entry| launcher::run::GrantedPath {
                        source: entry.host,
                        target: entry.reference,
                        write: entry.kind.writes(),
                    }),
            );
        }
        granted
    }

    /// The desktop the person works on, which the launches come from.
    pub fn attach(&self, desktop: ShellDesktop) {
        *self.desktop.borrow_mut() = Some(desktop);
    }

    /// The windows the person can see, as the shell last laid them out: the front tab of each group
    /// on the strip in front, and the dialogs floating over those. `None` while no shell is mounted,
    /// when nothing is known about what is in view.
    pub fn windows_in_view(&self) -> Option<Vec<u64>> {
        let desktop = self.desktop.borrow().clone()?;
        Some(desktop.with_policy(|policy| policy.in_view()))
    }

    /// Put every cgroup a launch of this session runs in in its tier: `on_screen` is the process of
    /// each window the shell shows, `own` the cgroup this session runs in (see
    /// [`tilo_app_launch::Spawner`]).
    pub fn tier_by_visibility(&self, on_screen: &[u32], own: Option<&std::path::Path>) {
        use launcher::priority::Tier;
        use runtime_collab::wire::shell::{LaunchEvent, MemoryTier};
        let state = self.state.borrow();
        let moved = state.spawner.tier_by_visibility(on_screen, own);
        let Some(launches) = state.launches.as_ref() else {
            return;
        };
        // The device's daemon keeps the tier of each launch it decided.
        for (id, tier) in moved {
            let tier = match tier {
                Tier::Startup => MemoryTier::Startup,
                Tier::Foreground => MemoryTier::Foreground,
                Tier::Background => MemoryTier::Background,
                Tier::Session => continue,
            };
            if let Some(ticket) = state.tickets.get(&id) {
                launches.tell(*ticket, LaunchEvent::Tier(tier));
            }
        }
    }

    /// The session is ending: every app it started that still runs is asked to end with it, but
    /// for the kept apps an in-place restart leaves running ([`tilo_app_launch::kept`]).
    pub fn end_running(&self, teardown: tilo_app_launch::Teardown) {
        self.state.borrow().spawner.end_running(teardown);
    }

    /// Start the apps that are not Tilo's behind `keeping`'s keeper from now on.
    #[cfg(target_os = "linux")]
    pub fn keep_behind(&self, keeping: tilo_app_launch::kept::Keeping) {
        self.state.borrow_mut().spawner.keep_behind(keeping);
        self.keep_windows_programs();
    }

    /// The X11 display and cookie file of every kept launch that serves one: what the session's
    /// input method serves as XIM ([`tilo_app_launch::Spawner::kept_x11`]).
    #[cfg(target_os = "linux")]
    pub(crate) fn kept_x11(&self) -> Vec<(String, std::path::PathBuf)> {
        self.state.borrow().spawner.kept_x11()
    }

    /// Take up what the keepers' registry holds as this run starts: after an in-place restart the
    /// apps the run before left running are this session's launches again, as if it had started
    /// them; after any other start what is there is left over, and ends.
    ///
    /// A service's keeper (the Linux VM's window forwarder) is taken up at any start.
    #[cfg(target_os = "linux")]
    pub fn take_up_kept(&self, following_restart: bool) {
        if !following_restart {
            self.state.borrow().spawner.clear_kept();
        }
        let adopted = self.state.borrow_mut().spawner.adopt_kept();
        {
            let mut state = self.state.borrow_mut();
            state.ended_away = state.spawner.away();
            state.stopped_away = state.spawner.stopped_away();
        }
        self.took_up(adopted, true);
        self.windows_display().took_up_kept(following_restart);
    }

    /// Show the keepers a service started since the last pass.
    #[cfg(target_os = "linux")]
    fn follow_kept(&self) {
        let adopted = self.state.borrow_mut().spawner.adopt_appeared();
        self.took_up(adopted, false);
    }

    /// Make `adopted` this run's launches; at the start of the run their windows claim the saved
    /// tabs they stood in (`claim`). A service's keeper is no launch of the person's: only its
    /// windows are claimed.
    #[cfg(target_os = "linux")]
    fn took_up(&self, adopted: Vec<tilo_app_launch::Adopted>, claim: bool) {
        self.take_back_windows_programs(&adopted);
        let launches = self.state.borrow().launches.clone();
        let mut state = self.state.borrow_mut();
        for kept in adopted {
            if !kept.launch.service {
                if let Some(launches) = &launches {
                    // A kept app is never the session's own program, whatever it was: only a
                    // surface this run started is.
                    launches.started(kept.pid, &kept.launch.app, &kept.launch.workspace, false);
                    // A kept app the run before started is a launch the daemon decides again for
                    // this run: its connections are vouched for by the ticket it answers.
                    launches.adopt(adopted_launch(&kept.launch), kept.pid);
                }
                state.launched.insert(
                    kept.id,
                    Launching {
                        asked: kept
                            .launch
                            .asked
                            .clone()
                            .unwrap_or_else(|| kept.launch.app.clone()),
                        app: kept.launch.app.clone(),
                        workspace: kept.launch.workspace.clone(),
                        pid: Some(kept.pid),
                        instance: None,
                        window: None,
                        tab: None,
                        started: std::time::Instant::now(),
                        got: Got::Landed,
                    },
                );
            }
            if claim {
                state.kept.push(kept);
            }
        }
    }

    /// The kept apps this run took back: each of their windows claims the saved tab its keeper
    /// was last told it stood in, which waits for that window rather than starting the app again.
    /// Beside them, the launches of the kept apps that ended while no desktop was there: their
    /// saved tabs close, as any the app closed meanwhile, and those of the apps whose keeper was
    /// killed outright: their tabs stay to say they stopped working. Taken once.
    #[cfg(target_os = "linux")]
    pub(crate) fn take_kept(&self) -> TakenBack {
        let mut state = self.state.borrow_mut();
        TakenBack {
            kept: std::mem::take(&mut state.kept),
            ended: std::mem::take(&mut state.ended_away),
            killed: std::mem::take(&mut state.stopped_away),
        }
    }

    /// End the app whose process is `pid`, as the person's own quit does, when one of this
    /// session's launches runs it: its end is theirs, so no notice says it stopped working.
    /// Whether one did.
    pub(crate) fn end_by_pid(&self, pid: u32) -> bool {
        self.state.borrow().spawner.end_pid(pid)
    }

    /// Tell each kept window's keeper the tab it stands in now (`placements`), where that changed:
    /// what the run after an in-place restart puts it back in.
    #[cfg(target_os = "linux")]
    pub(crate) fn place_kept(&self, placements: &[(tilo_desktop_policy::KeptWindow, u64)]) {
        let state = self.state.borrow();
        for (window, tab) in placements {
            state
                .spawner
                .place_kept(window.keeper, &window.tag, &tab.to_string());
        }
    }

    /// Show the windows of the kept app whose keeper is `keeper`: once its saved tabs wait for
    /// them.
    #[cfg(target_os = "linux")]
    pub(crate) fn attach_kept(&self, keeper: u32) {
        self.state.borrow().spawner.attach_kept(keeper);
    }

    /// Start what the desktop queued since the last pass, show what stopped, and start what a
    /// service, an app or an agent asked for: called once per pass of the session's loop.
    pub fn follow(&self) {
        self.move_instances();
        self.start_asked_now();
        self.follow_items();
        self.follow_folders();
        self.follow_ended();
        self.follow_workspaces();
        self.forget_closed_content();
        self.follow_native_parts();
        #[cfg(target_os = "linux")]
        self.follow_kept();
        #[cfg(target_os = "linux")]
        self.follow_windows_programs();
        let launches = self.state.borrow().launches.clone();
        if let Some(launches) = launches {
            let front = self.active_workspace();
            launches.decide_ahead(if front.is_workspace() { &front.id } else { "" });
        }
    }

    /// Start what the desktop and anything waiting on a launch asked for: a launch's answer, and
    /// the app's own start, then run beside the frame this pass waits for instead of after it.
    pub(crate) fn start_asked_now(&self) {
        self.start_asked();
        self.start_asked_of_services();
    }

    /// Start the launches a service, an app or an agent waits on, when one waits: what a pass woken
    /// while it waits for its frame does at once, so the asker hears back before the frame.
    pub(crate) fn start_waiting(&self) {
        let waiting = self
            .state
            .borrow()
            .launches
            .as_ref()
            .is_some_and(|launches| launches.waiting());
        if waiting {
            self.start_asked_of_services();
        }
    }

    /// The launches services, apps and agents asked the session for: each is started on the path
    /// the shell's own launches take, in the workspace the asker named, and the asker is told how it
    /// went.
    fn start_asked_of_services(&self) {
        let Some(launches) = self.state.borrow().launches.clone() else {
            return;
        };
        self.start_decided(&launches);
        for request in launches.take_waiting() {
            self.state.borrow_mut().left_deciding = None;
            let workspace = if request.workspace.is_empty() {
                self.active_workspace()
            } else {
                self.workspace_named(&request.workspace)
            };
            let started = if request.windowless {
                self.start_windowless(&request.launch, &workspace)
            } else {
                let context = request.context.clone();
                self.starting_tool(context.as_deref(), || {
                    // The place the asker named is where the window it asks for stands, and never
                    // that there is a second one: an app the shell already shows comes forward, as
                    // it does for the person's own launches.
                    self.start_at_place(&request.launch, &workspace, None, Some(&request.place))
                        .map(|_| ())
                })
            };
            if let Err(error) = &started {
                tracing::warn!(
                    app = %request.launch.id(),
                    workspace = %workspace.id,
                    windowless = request.windowless,
                    %error,
                    "an app a service asked for did not start"
                );
            }
            let mut state = self.state.borrow_mut();
            let left = state.left_deciding.take().filter(|_| started.is_ok());
            match left.and_then(|id| state.deciding.get_mut(&id)) {
                Some(deciding) => deciding.asker = Some(request),
                None => request.answer(started.map_err(|error| error.to_string())),
            }
        }
    }

    /// A pending window belongs to its own tab, even after the person switches workspaces.
    /// An open with no tab (a service's, for example) has nothing to cancel here.
    fn launch_tab_gone(&self, tab: u64) -> bool {
        self.desktop.borrow().as_ref().is_some_and(|desktop| {
            desktop.with_policy(|policy| policy.handle().read(|tree| tree.tab(tab).is_none()))
        })
    }

    /// Make again each launch the device's daemon decided since the last pass, by the order it
    /// decided. An order no launch took is forgotten by the daemon.
    fn start_decided(&self, launches: &crate::Launches) {
        for (id, answer) in launches.take_decided() {
            let deciding = self.state.borrow_mut().deciding.remove(&id);
            let deciding = deciding.and_then(|deciding| {
                if !deciding.tab.is_some_and(|tab| self.launch_tab_gone(tab)) {
                    return Some(deciding);
                }
                if let Some(asker) = deciding.asker {
                    asker.answer(Err("the window was closed before the launch started".into()));
                }
                None
            });
            let Some(deciding) = deciding else {
                if let Ok(order) = answer {
                    launches.let_go(
                        order.ticket,
                        "the open that asked for it was given up before the daemon answered",
                    );
                }
                continue;
            };
            let made = match answer {
                Ok(order) => {
                    self.state.borrow_mut().decided_order = Some(order);
                    let made = (deciding.again)(self);
                    let left = self.state.borrow_mut().decided_order.take();
                    if let Some(left) = left {
                        launches.let_go(left.ticket, crate::launches::ANSWERED_WITHOUT_PROCESS);
                    }
                    made
                }
                Err(why) => Err(ApiError::Failed(refusal_said(
                    &tilo_app_launch::PlanError::Refused(why),
                ))),
            };
            let (app, tab) = (deciding.app, deciding.tab);
            if let Err(error) = &made {
                tracing::warn!(%app, %error, "a launch the daemon decided did not start");
            }
            match (deciding.asker, made) {
                (Some(asker), made) => {
                    // The tab waits for a window this launch made: one it did not make, or could
                    // not, is no tab the person keeps.
                    if !matches!(made, Ok(true)) {
                        self.release_tab(tab);
                    }
                    asker.answer(made.map(|_| ()).map_err(|e| e.to_string()));
                }
                (None, Ok(true)) => {}
                (None, Ok(false)) => self.release_tab(tab),
                (None, Err(error)) => self.could_not_open(tab, &app, None, &error.to_string()),
            }
        }
    }

    /// Open the window `launch` asked for once the daemon answers its decision `id`.
    fn window_once_decided(
        &self,
        id: u64,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        reveal: Option<&str>,
    ) {
        let (launch, workspace) = (launch.clone(), workspace.clone());
        let reveal = reveal.map(str::to_owned);
        let context = self.state.borrow().tool_context.clone();
        self.when_decided(
            id,
            launch.app().to_owned(),
            instance,
            Box::new(move |apps| {
                apps.starting_tool(context.as_deref(), || {
                    apps.start_launched_window(
                        &launch,
                        &workspace,
                        new_window,
                        instance,
                        reveal.as_deref(),
                    )
                })
            }),
        );
    }

    /// Make `again` once the daemon answers its decision `id`, never waiting for it: what it
    /// makes is settled in the tab `tab` held for it, or with the service that asked for it.
    fn when_decided(&self, id: u64, app: String, tab: Option<u64>, again: Again) {
        let mut state = self.state.borrow_mut();
        let asker = None;
        state.deciding.insert(
            id,
            Deciding {
                again,
                app,
                tab,
                asker,
            },
        );
        state.left_deciding = Some(id);
    }

    /// Start what `start` launches with the tool `context` it opens: what the service that asked
    /// for the launch told the tool to show.
    fn starting_tool<T>(
        &self,
        context: Option<&str>,
        start: impl FnOnce() -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let previous = std::mem::replace(
            &mut self.state.borrow_mut().tool_context,
            context.map(str::to_owned),
        );
        let started = start();
        self.state.borrow_mut().tool_context = previous;
        started
    }

    /// The launches the desktop queued: each named app is planned against the workspace whose tab
    /// the shell made for its window, and started there — a window an app asked its session for in
    /// the tab the shell holds for it, from what this session planned.
    fn start_asked(&self) {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return;
        };
        let asked = desktop.take_launches();
        if !asked.is_empty() {
            tilo_startup_metrics::launch_present_phase("launches taken");
        }
        // The shell assigns held tabs in ask order. Pair each new tab with its own plan
        // at that handoff, before a wait, cancellation or start can reorder the requests.
        let mut pending = std::mem::take(&mut self.state.borrow_mut().deferred);
        pending.extend(asked.into_iter().map(|asked| {
            let plan = asked
                .app
                .strip_prefix(tilo_desktop_policy::HELD_PREFIX)
                .and_then(|app| self.take_plan(app));
            PendingWindow { asked, plan }
        }));
        for PendingWindow { asked, plan } in pending {
            if let Some(tab) = asked.tab
                && self.launch_tab_gone(tab)
            {
                desktop.with_policy(|policy| policy.set_launch_aside(tab, false));
                continue;
            }
            // A launch into the person's own workspace before its copy arrived here: no device
            // holds it yet. The open waits in the tab the shell held for it rather than starting
            // the app in a workspace that refuses it.
            let awaited_workspace = self.state.borrow().awaited_workspace;
            let aside = awaited_workspace.is_some_and(|awaited_workspace| {
                let destination = plan.as_ref().and_then(|plan| plan.workspace.as_deref());
                destination.map_or_else(
                    || self.workspace_of(asked.tab).id == awaited_workspace.to_string(),
                    |workspace| workspace == awaited_workspace.to_string(),
                )
            });
            if let Some(tab) = asked.tab {
                desktop.with_policy(|policy| policy.set_launch_aside(tab, aside));
            }
            if aside {
                self.state
                    .borrow_mut()
                    .deferred
                    .push(PendingWindow { asked, plan });
                continue;
            }
            // A tab the shell holds for a window an app asked its session for: the session planned
            // that window, and starts it in the tab, whether it is a hosted app's window or one of
            // the machine's own.
            if let Some(app) = asked.app.strip_prefix(tilo_desktop_policy::HELD_PREFIX) {
                self.start_planned(app, asked.tab, asked.source, plan);
                continue;
            }
            // Restart pressed on an app still running from before the update.
            #[cfg(target_os = "linux")]
            if let Some(tab) = asked.tab
                && self.restart_outdated(tab, &asked.app)
            {
                continue;
            }
            let Some(launch) = Launch::parse(&asked.app) else {
                tracing::warn!(asked = %asked.app, "not a launch this session knows");
                self.could_not_open(
                    asked.tab,
                    &asked.app,
                    None,
                    &tilo_session_core::desktop::i18n::t("answer-why-unknown-app"),
                );
                continue;
            };
            // A window is on its way to its own tab, and a notice starts nothing: neither asks for
            // a process.
            if matches!(launch, Launch::Window { .. } | Launch::Crashed { .. }) {
                continue;
            }
            let launch = as_this_machine_knows_it(launch);
            let workspace = self.workspace_of(asked.tab);
            let started = if asked.beside {
                // A window of the app's own: it opens in the tab the shell made beside the one the
                // app has, as the app's own ask for another window does, and the window the app
                // shows is left where it is.
                self.start_beside_page(&launch, &workspace, asked.tab, asked.source)
            } else {
                self.start_at(&launch, &workspace, asked.tab)
            };
            match &started {
                // The window is coming, or the app's own window came forward in place of a second
                // one: the tab it was held in takes it.
                Ok(true) => {}
                Ok(false) => self.release_tab(asked.tab),
                Err(error) => {
                    tracing::warn!(asked = %asked.app, %error, "an app did not start");
                    self.could_not_open(asked.tab, &asked.app, None, &error.to_string());
                }
            }
        }
    }

    fn take_plan(&self, app: &str) -> Option<WindowAsk> {
        self.state.borrow_mut().planned.get_mut(app)?.pop_front()
    }

    /// Start the launch queued for `app` into `tab`, a saved window's tab that nothing has asked
    /// for again: a launch asked for before the restore read the layout starts the app into the
    /// tab its window was left in, and the place the shell holds for a tab of its own goes, so no
    /// second tab is made beside it. Whether a launch was waiting for the shell to make its tab.
    pub(crate) fn start_into_tab(&self, app: &str, tab: u64) -> bool {
        let Some(ask) = self.take_plan(app) else {
            return false;
        };
        let Some(desktop) = self.desktop.borrow().clone() else {
            return false;
        };
        desktop.with_policy(|policy| policy.give_up_held(app));
        let workspace = match &ask.workspace {
            Some(workspace) => {
                self.carry_to(tab, workspace);
                self.workspace_named(workspace)
            }
            None => self.workspace_of(Some(tab)),
        };
        let started = self.starting_tool(ask.tool_context.as_deref(), || {
            self.start_window(
                &ask.launch,
                &workspace,
                ask.new_window,
                Some(tab),
                ask.reveal.as_deref(),
            )
            .map(|_| ())
        });
        match started {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%error, app, "a launch asked for before the restore did not start");
                self.could_not_open(Some(tab), app, None, &error.to_string());
                true
            }
        }
    }

    /// Start the window an app asked this session for in the tab the shell holds for it: a window of
    /// its own, beside the app's own, showing the item the app named when it named one. The tab is
    /// the window's instance ([`Self::start_window`]).
    fn start_planned(
        &self,
        app: &str,
        tab: Option<u64>,
        source: Option<u64>,
        plan: Option<WindowAsk>,
    ) {
        let Some(planned) = plan else {
            // The tab is held, the window it was asked for is gone: the place goes with it.
            tracing::info!(%app, "a tab was held for a window nothing asked for");
            self.release_tab(tab);
            return;
        };
        let Some(tab) = tab else {
            return;
        };
        if let Some(page) = planned.sign_in {
            self.sign_in_landed(page, tab);
        }
        // A launch into a workspace the shell is not showing: its tab goes there, and the window
        // starts in that workspace's records whether the shell holds it or not.
        let workspace = match &planned.workspace {
            Some(workspace) => {
                self.carry_to(tab, workspace);
                self.workspace_named(workspace)
            }
            None => self.workspace_of(Some(tab)),
        };
        let started = self.starting_tool(planned.tool_context.as_deref(), || {
            if planned.new_window && planned.reveal.is_none() {
                return self
                    .start_beside_page(&planned.launch, &workspace, Some(tab), source)
                    .map(|_| ());
            }
            self.start_window(
                &planned.launch,
                &workspace,
                planned.new_window,
                Some(tab),
                planned.reveal.as_deref(),
            )
            .map(|_| ())
        });
        if let Err(error) = started {
            tracing::warn!(%error, %app, "a window an app asked for did not start");
            // The tab keeps the place the launch held for it and says why the window did not come,
            // with the button that asks for it again: a tab that vanished left the person with
            // nothing to see and nothing to do.
            self.could_not_open(Some(tab), app, None, &error.to_string());
        }
    }

    /// A new tab of a device page starts on the item its engine is serving. The same
    /// authenticated item address that a normal reveal uses reaches the app's host. It
    /// can open a related document without putting a URL or a profile on the launch.
    fn start_beside_page(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        tab: Option<u64>,
        source: Option<u64>,
    ) -> Result<bool, ApiError> {
        let reveal = if let (Some(source), Launch::Package { app, open: None }) = (source, launch)
            && window_is_its_page(app)
        {
            let page = self
                .desktop
                .borrow()
                .clone()
                .filter(|_| {
                    tab != Some(source) && self.workspace_of(Some(source)).id == workspace.id
                })
                .and_then(|desktop| desktop.with_policy(|policy| policy.device_item(app, source)))
                .ok_or_else(|| ApiError::Unavailable {
                    code: "action_unavailable".into(),
                    reason: tilo_session_core::desktop::i18n::t("answer-why-page-closed"),
                })?;
            Some(page)
        } else {
            None
        };
        self.start_window(launch, workspace, true, tab, reveal.as_deref())
    }

    /// Carry the held `tab` into `workspace`, when the shell holds that workspace.
    fn carry_to(&self, tab: u64, workspace: &str) {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return;
        };
        desktop.with_policy(|policy| {
            let to = policy.handle().read(|tree| {
                tree.workspaces
                    .iter()
                    .find(|held| held.id().to_string() == workspace)
                    .map(tilo_desktop_model::Workspace::id)
            });
            if let Some(to) = to
                && let Err(error) = policy.carry(tab, to)
            {
                tracing::warn!(%error, tab, %workspace, "a launched window stays in front");
            }
        });
    }

    /// The tab the shell held for a window that never came goes, with everything it held.
    fn release_tab(&self, tab: Option<u64>) {
        let (Some(tab), Some(desktop)) = (tab, self.desktop.borrow().clone()) else {
            return;
        };
        desktop.with_policy(|policy| policy.release_tab(tab));
    }

    /// Ask the shell for the tab a window of the app's own takes — right after `anchor`, the tab the
    /// app shows there, and over the shell when `floated` — and plan the window that fills
    /// it: the session starts it once the shell asks back, the tab being the window's instance
    /// ([`Self::start_asked`]). `reveal` is the item the window shows, when the app named one.
    /// Nothing comes when the shell holds no tab of the app to open beside. Whether a tab is held.
    pub fn ask_window(
        &self,
        launch: &Launch,
        anchor: Option<u64>,
        background: bool,
        floated: bool,
        reveal: Option<&str>,
    ) -> bool {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return false;
        };
        let app = launch.app();
        // The launch is planned before the shell is asked for its tab: the shell makes the tab on
        // a pass of its own, and an ask from another thread has that pass take the plan
        // ([`Self::start_planned`]) before this call queues it. A tab whose plan is not there yet
        // goes, and no window comes.
        self.plan_window(WindowAsk {
            launch: launch.clone(),
            reveal: reveal.map(str::to_owned),
            new_window: true,
            workspace: None,
            tool_context: None,
            sign_in: None,
        });
        // A page on this device is a launch argument only. The engine reports the id
        // back to this session once open, without writing it into the workspace layout.
        let kept = reveal.filter(|_| !window_is_its_page(app));
        if !desktop.with_policy(|policy| policy.hold(app, anchor, (background, floated), kept)) {
            self.give_up_planned(app);
            return false;
        }
        true
    }

    /// Keep `ask` for the tab the shell holds for it: [`Self::start_planned`] starts it there.
    fn plan_window(&self, ask: WindowAsk) {
        self.state
            .borrow_mut()
            .planned
            .entry(ask.launch.app().to_owned())
            .or_default()
            .push_back(ask);
    }

    /// Ask the shell for the tab `launch`'s window lands in, which is the window's instance: the
    /// window starts once the shell asks back ([`Self::start_planned`]), so every window knows its
    /// tab from its first frame and what it shows is kept for that tab. A window of its own
    /// (`new_window`) lands beside the tab the app has; a launch into a workspace not in front
    /// goes there without taking focus. False when no shell is behind this session.
    /// # Errors
    /// The shell took no open.
    fn ask_shell(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        reveal: Option<&str>,
        sign_in: Option<u64>,
    ) -> Result<bool, ApiError> {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return Ok(false);
        };
        let app = launch.app();
        let elsewhere = workspace.is_workspace() && self.active_workspace().id != workspace.id;
        let tool_context = self.state.borrow().tool_context.clone();
        // The launch is planned before the shell is asked for its tab: the shell makes the tab on
        // a pass of its own, and an open asked from another thread — the person's, which arrives
        // on the session's control thread — has that pass take the plan ([`Self::start_planned`])
        // before this call queues it. A tab whose plan is not there yet goes, and no window comes.
        let ask = WindowAsk {
            launch: launch.clone(),
            reveal: reveal.map(str::to_owned),
            new_window,
            workspace: elsewhere.then(|| workspace.id.clone()),
            tool_context,
            sign_in,
        };
        self.plan_window(ask);
        let reveal = reveal.filter(|_| !window_is_its_page(app));
        let held = desktop.with_policy(|policy| {
            match new_window
                .then(|| policy.anchor_for(app))
                .flatten()
                .filter(|_| !elsewhere)
            {
                // The item the window opens on is kept with its tab, so the layout keeps it and a
                // restart opens the window on it again.
                Some((anchor, ..)) => policy.hold(app, Some(anchor), (false, false), reveal),
                None => policy.hold_open(app, elsewhere, reveal),
            }
        });
        if !held {
            self.give_up_planned(app);
            return Err(ApiError::Failed(format!("the shell took no open of {app}")));
        }
        Ok(true)
    }

    /// Show the page of a sign-in in the shown workspace, in a window of its own that the
    /// session closes once the sign-in is over ([`Self::sign_in_over`]): a window the person was
    /// reading is never navigated away to it, and they never close a page that did its job.
    /// Whether a window was asked for it; when none was, the app that signs in opens the page.
    pub(crate) fn show_sign_in(&self, page: u64, url: &str) -> bool {
        let person = self.state.borrow().person.clone();
        let shell = self
            .desktop
            .borrow()
            .clone()
            .map(|desktop| desktop.with_policy(|policy| policy.handle().clone()));
        let workspace = self.active_workspace();
        let defaults = crate::documents::workspace_defaults(shell.as_ref(), &workspace.id);
        let Some(launch) = crate::documents::opener(defaults.as_ref(), &person, url) else {
            return false;
        };
        match self.ask_shell(&launch, &workspace, true, None, Some(page)) {
            Ok(asked) => asked,
            Err(error) => {
                tracing::warn!(%error, "a sign-in's page did not open");
                false
            }
        }
    }

    /// The sign-in `page` was shown for is over: its window closes, as the system's close of a
    /// page that did its job, with no Undo.
    pub(crate) fn sign_in_over(&self, page: u64) {
        let tab = {
            let mut state = self.state.borrow_mut();
            let tab = state.sign_in_tabs.remove(&page);
            if tab.is_none() {
                state.sign_ins_over.insert(page);
            }
            tab
        };
        if let (Some(tab), Some(desktop)) = (tab, self.desktop.borrow().clone()) {
            desktop.with_policy(|policy| policy.handle().dismiss_window(tab));
        }
    }

    /// Keep the tab sign-in `page` shows in, or close it at once when that sign-in already ended.
    fn sign_in_landed(&self, page: u64, tab: u64) {
        let over = {
            let mut state = self.state.borrow_mut();
            let over = state.sign_ins_over.remove(&page);
            if !over {
                state.sign_in_tabs.insert(page, tab);
            }
            over
        };
        if over && let Some(desktop) = self.desktop.borrow().clone() {
            desktop.with_policy(|policy| policy.handle().dismiss_window(tab));
        }
    }

    /// Take back the plan `app`'s last launch queued, the shell having taken no open for it.
    fn give_up_planned(&self, app: &str) {
        if let Some(queued) = self.state.borrow_mut().planned.get_mut(app) {
            queued.pop_back();
        }
    }

    /// What the person asked for in `tab` did not happen, `why` says why: the tab keeps its place
    /// and shows the answer, with the button that asks for the app again. A launch no tab holds is
    /// answered by whoever asked for it.
    fn could_not_open(&self, tab: Option<u64>, asked: &str, title: Option<&str>, why: &str) {
        self.could_not_open_saying(
            tab,
            asked,
            title,
            &launch::NotOpened {
                why: why.to_owned(),
                said: None,
                details: String::new(),
                needs_newer: false,
            },
        );
    }

    /// [`Self::could_not_open`] with what the launch said of itself, as the card draws it.
    fn could_not_open_saying(
        &self,
        tab: Option<u64>,
        asked: &str,
        title: Option<&str>,
        card: &launch::NotOpened,
    ) {
        let Some(tab) = tab else {
            return;
        };
        self.answer_in_tabs(|policy| {
            let outcome = not_opened(policy, asked, title, card);
            policy.failed_at(tab, asked, outcome);
        });
    }

    /// Close `tab`, the place the shell held for a launch that ended without the window it was
    /// asked for and without anything to say: nothing comes into it.
    fn close_tab(&self, tab: u64) {
        self.answer_in_tabs(|policy| {
            let _ = policy.handle().dispatch(
                tilo_session_core::desktop::navigation::LayoutEffect::CloseTab {
                    tab: tab.to_string(),
                },
            );
        });
    }

    /// Change what tabs say through the desktop's policy. The answer is a shell command like any
    /// other: the shell carries it out, and lays its tabs out, on its next pass.
    fn answer_in_tabs(&self, answer: impl FnOnce(&mut tilo_desktop_policy::DesktopPolicy)) {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return;
        };
        desktop.with_policy(answer);
        desktop.ask();
    }

    /// Start `launch` on the workspace in front, which is where what the session itself
    /// opens belongs.
    /// # Errors
    /// The launch starts nothing, or the process could not be started.
    pub fn open(&self, launch: &Launch) -> Result<(), ApiError> {
        let workspace = self.active_workspace();
        self.start(launch, &workspace)
    }

    /// [`Self::open`] for a launch the shell held the tab `instance` for: the window it opens is
    /// that tab. Whether a window is on its way to fill it: one a running process of the app opens
    /// itself is.
    fn start_at(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        instance: Option<u64>,
    ) -> Result<bool, ApiError> {
        self.start_at_place(launch, workspace, instance, None)
    }

    /// [`Self::start_at`] at `place`, the place a service, an app or an agent named: where the window
    /// this launch starts stands — beside the view of the app the asker works in, or beside the
    /// person's without taking their focus. A place is where a window goes, never that there is a
    /// second one: a launch of an app the shell already shows raises that window, whatever place it
    /// was asked at, which is the answer [`Instance::answer`] gives every launch.
    fn start_at_place(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        instance: Option<u64>,
        place: Option<&LaunchPlace>,
    ) -> Result<bool, ApiError> {
        self.admitted(&workspace.id)?;
        // A file of an app whose windows each show one item of its library is that item: its
        // window opens once the app's action for the file says which, and no tab waits for it.
        if let Some(opened) = self.opens_file_item(launch, workspace) {
            return opened.map(|()| false);
        }
        // A file of the person's is the content a hosted window reads, kept once here: the same
        // file opened again while its window is open or on its way, as a press and an Enter on
        // one row or a double click open it, brings that window forward.
        let hosted = launch.package().is_some() && self.runs_in_process(launch.app());
        let opens = self
            .hosted_or_borrowed(launch, hosted, workspace)
            .map_err(ApiError::Failed)?;
        let opens = opens.as_ref();
        if self.raised_window_on(opens, workspace) {
            if let Some(theirs) = instance {
                self.release_tab(Some(theirs));
            }
            return Ok(false);
        }
        match self.starting(launch, workspace, instance, place) {
            Beginning::Raised => Ok(false),
            Beginning::Start { new_window } => {
                self.start_window(opens, workspace, new_window, instance, None)
            }
            Beginning::StartIn { tab } => {
                let started = self.start_window(opens, workspace, false, Some(tab), None);
                // The shell's own tab for this launch holds the place of the
                // window that now fills the tab a saved window waited in: it
                // goes, so the app is not left showing twice.
                if started.is_ok()
                    && let Some(theirs) = instance
                    && theirs != tab
                {
                    let desktop = self.desktop.borrow().clone();
                    if let Some(desktop) = desktop {
                        desktop.with_policy(|policy| policy.release_tab(theirs));
                    }
                }
                started
            }
        }
    }

    /// Bring forward the window `launch`'s file is open in, or on its way to, when it opens the
    /// content of one in `workspace`: whether there was one. A window that closed since is
    /// forgotten, and the file opens again.
    fn raised_window_on(&self, launch: &Launch, workspace: &Workspace) -> bool {
        let Launch::Content { app, .. } = launch else {
            return false;
        };
        let front = self.active_workspace().id;
        let on_its_way = {
            let state = self.state.borrow();
            state.planned.get(app).is_some_and(|asks| {
                asks.iter().any(|ask| {
                    ask.launch == *launch
                        && ask.workspace.as_deref().unwrap_or(&front) == workspace.id
                })
            }) || state.deferred.iter().any(|pending| {
                let tab = pending.asked.tab;
                pending.plan.as_ref().is_some_and(|ask| {
                    ask.launch == *launch
                        && !tab.is_some_and(|tab| self.launch_tab_gone(tab))
                        && ask.workspace.as_deref().map_or_else(
                            || self.workspace_of(tab).id == workspace.id,
                            |destination| destination == workspace.id,
                        )
                })
            })
        };
        if on_its_way {
            tracing::info!(%app, "the file is already opening; its window is on its way");
            return true;
        }
        let key = (workspace.id.clone(), launch.id());
        let Some(tab) = self.state.borrow().content_tabs.get(&key).copied() else {
            return false;
        };
        let desktop = self.desktop.borrow().clone();
        if let Some(desktop) = desktop
            && desktop.with_policy(|policy| policy.focus_tab(tab))
        {
            desktop.ask();
            tracing::info!(%app, tab, "raised the window the file is open in");
            return true;
        }
        self.state.borrow_mut().content_tabs.remove(&key);
        false
    }

    /// Keep the tab `instance` a window opening the content `launch` names stands in, which the
    /// same file opened again comes back to ([`Self::raised_window_on`]).
    fn keep_content_tab(&self, instance: Option<u64>, launch: &Launch, workspace: &Workspace) {
        if let (Some(tab), Launch::Content { .. }) = (instance, launch) {
            self.state
                .borrow_mut()
                .content_tabs
                .insert((workspace.id.clone(), launch.id()), tab);
        }
    }

    /// Forget the tab of each file whose window is gone, so a file opened again opens a window
    /// rather than bringing back a tab the shell no longer holds.
    fn forget_closed_content(&self) {
        if self.state.borrow().content_tabs.is_empty() {
            return;
        }
        let Some(desktop) = self.desktop.borrow().clone() else {
            return;
        };
        let live: std::collections::BTreeSet<u64> = desktop.with_policy(|policy| {
            policy.handle().read(|tree| {
                tree.workspaces
                    .iter()
                    .flat_map(|workspace| &workspace.strips)
                    .flat_map(|strip| &strip.window_groups)
                    .flat_map(|group| &group.tabs)
                    .map(|tab| tab.id)
                    .collect()
            })
        });
        self.state
            .borrow_mut()
            .content_tabs
            .retain(|_, tab| live.contains(tab));
    }

    /// What a launch does about the app maybe already showing in `workspace`: start it,
    /// start it into the tab a saved window of it waits in, or raise the window it has or
    /// the place one is on its way to. A launch is decided against the tabs the shell has
    /// on the workspace in front, less `instance` — the tab this launch itself holds. A
    /// launch into another workspace starts its own process. `place` is the place a service,
    /// an app or an agent asked the launch at: it says where the window this launch starts
    /// stands when the app shows nothing yet, and never that an app showing something gets a
    /// second window — raising the one it has is the whole answer there.
    fn starting(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        instance: Option<u64>,
        place: Option<&LaunchPlace>,
    ) -> Beginning {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return Beginning::Start { new_window: false };
        };
        if workspace.is_workspace() && self.active_workspace().id != workspace.id {
            return Beginning::Start { new_window: false };
        }
        let Some(app) = Instance::of(
            launch,
            &desktop_entry::cache::cached_scan(&crate::app_names::entry_locales()),
        ) else {
            return Beginning::Start { new_window: false };
        };
        let shown = Shown::new(
            desktop
                .with_policy(|policy| policy.app_tabs_in_front())
                .into_iter()
                .filter(|(tab, _)| Some(*tab) != instance),
        );
        let answer = app.answer(launch, &shown);
        if let Answer::Raise { tab } = answer
            && desktop.with_policy(|policy| policy.focus_tab(tab))
        {
            desktop.ask();
            tracing::info!(
                app = %app.id,
                tab,
                "raised the window the app already has, or the place one is on its way to"
            );
            return Beginning::Raised;
        }
        // A window the person left open waits in its own tab for the app, and nothing has asked for
        // it yet: this launch starts the app into that tab — the way the restore opens a saved
        // window — instead of beside it, so one window of the app comes and not two.
        if let Some(tab) = desktop.with_policy(|policy| policy.waiting_tab(&app.id))
            && desktop.with_policy(|policy| policy.adopt_tab(tab, false))
        {
            return Beginning::StartIn { tab };
        }
        let new_window = matches!(answer, Answer::Start { new_window: true })
            // A place of its own — one an app or an agent asked for, never the person's own
            // (`Focus`) — starts the window beside the view it was asked by, so the person's
            // window keeps its place.
            || place.is_some_and(|place| !matches!(place, LaunchPlace::Focus));
        Beginning::Start { new_window }
    }

    /// The workspace a launch that names none belongs to: the one in front, with what the person
    /// granted apps in it and the policy that decides what they may do in them, or a launch into no
    /// workspace at all when the shell shows none.
    fn active_workspace(&self) -> Workspace {
        let front = self.desktop.borrow().clone().and_then(|desktop| {
            let handle = desktop.with_policy(|policy| policy.handle().clone());
            handle.read(|tree| {
                tree.active_workspace()
                    .map(|workspace| workspace.id().to_string())
            })
        });
        front.map_or_else(
            || Workspace::under(&runtime_dir(), String::new()),
            |workspace| self.workspace_named(&workspace),
        )
    }

    /// The workspace the window in `tab` belongs to: the one the shell made its tab in, with what
    /// the person granted apps there. A window's tab is its place, so where the shell stands now is
    /// no part of the answer — a workspace that arrived, or a switch made while the shell was on its
    /// way, would otherwise start the app in another workspace's records and grants, and the shell
    /// would carry the window out of the workspace the person opened it in. The workspace in front
    /// answers only for a window the shell holds no tab for.
    pub(crate) fn workspace_of(&self, tab: Option<u64>) -> Workspace {
        tab.and_then(|tab| {
            let desktop = self.desktop.borrow().clone()?;
            let handle = desktop.with_policy(|policy| policy.handle().clone());
            handle.read(|tree| {
                tree.workspaces
                    .iter()
                    .find(|held| held.tabs().any(|shown| shown.id == tab))
                    .map(|held| held.id().to_string())
            })
        })
        .map_or_else(
            || self.active_workspace(),
            |workspace| self.workspace_named(&workspace),
        )
    }

    /// The workspace named `workspace` , with its grants when the desktop holds it and none when it
    /// does not: a launch into a workspace this device does not show gets the app's manifest
    /// permissions alone.
    #[must_use]
    pub fn workspace_named(&self, workspace: &str) -> Workspace {
        let person = self.state.borrow().person.clone();
        let Some(desktop) = self.desktop.borrow().clone() else {
            return Workspace::under(&runtime_dir(), workspace.to_owned());
        };
        let handle = desktop.with_policy(|policy| policy.handle().clone());
        let mut launched = handle.read(|tree| {
            tree.workspaces
                .iter()
                .find(|held| held.id().to_string() == workspace)
                .map_or_else(
                    || Workspace::under(&runtime_dir(), workspace.to_owned()),
                    Self::launching_into,
                )
        });
        launched.person = person;
        launched.devices = self
            .device_answers
            .borrow()
            .as_ref()
            .map(tilo_capabilities::device_answers::DeviceGrants::allowed_here)
            .unwrap_or_default();
        launched
    }

    /// Hand the apps this session starts the devices the person allowed them through `grants`.
    pub fn answer_devices_with(&self, grants: tilo_capabilities::device_answers::DeviceGrants) {
        self.device_answers.replace(Some(grants));
    }

    /// `shown` as a launch into it is planned: what the person granted apps there.
    fn launching_into(shown: &tilo_desktop_model::Workspace) -> Workspace {
        let mut launched = Workspace::under(&runtime_dir(), shown.id().to_string());
        launched.grants = tilo_capabilities::LaunchGrants {
            sandbox: shown.sandbox.clone(),
        };
        launched
    }

    /// What a search row names, run as the person's own choice runs it: an app in the workspace it
    /// was published in, and the action to run there. `place` is where they asked the window of an
    /// `open` to go.
    fn invoke_at(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
        place: OpenPlace,
    ) -> Result<(), ApiError> {
        // A row is published in one of two shapes: a workspace's `open` of an app
        // (`workspace:<workspace>`, what `application_open_target` builds) and an app's own action
        // (`application:<workspace>:<app>`). Read both, or every app row answers that apps cannot be
        // started.
        let workspace = match application_provider(&target.provider) {
            Some((workspace, _)) => workspace.to_owned(),
            None => provider_workspace(&target.provider)
                .ok_or_else(no_action_provider)?
                .to_owned(),
        };
        let app = target
            .address
            .resource
            .strip_prefix(APPLICATION_RESOURCE_PREFIX)
            .map(str::to_owned);
        let open = target.address.action == APPLICATION_OPEN_ACTION && arguments.is_empty();
        if open && let Some(app) = app {
            let workspace = self.workspace_named(&workspace);
            let launch = Launch::Package { app, open: None };
            return match place {
                // A tab of the window in front is the shell's to arrange: the session opens the
                // app the way it opens, and the shell puts the tab where the person asked.
                OpenPlace::Focus | OpenPlace::TabHere => self.start(&launch, &workspace),
                OpenPlace::Beside => self.start_beside(&launch, &workspace, None, None),
            };
        }
        if let Some(opened) = self.opens_item(&target, &arguments, &workspace) {
            return opened;
        }
        // The person's own action that takes them somewhere in an app (a conversation, a page, a
        // message) shows them where it took them: the app's window comes forward here, as its
        // `open` brings it, and the keyboard with it. A closed app starts for the action in front
        // already.
        if let Some(app) = self.navigates(&target)
            && self.active_workspace().id == workspace
            && let Some(desktop) = self.desktop.borrow().clone()
            && desktop.with_policy(|policy| {
                let shown = policy.app_tabs_in_front();
                (shown.into_iter().find(|(_, shows)| *shows == app))
                    .is_some_and(|(tab, _)| policy.focus_tab(tab))
            })
        {
            desktop.ask();
        }
        self.deliver(target, arguments, &workspace)
    }

    /// Keep the workspaces the shell holds, by the ids the device's dispatch names them by.
    fn follow_workspaces(&self) {
        let Some(desktop) = self.desktop.borrow().clone() else {
            return;
        };
        let handle = desktop.with_policy(|policy| policy.handle().clone());
        let workspaces = handle.read(|tree| {
            tree.workspaces
                .iter()
                .map(tilo_desktop_model::Workspace::id)
                .filter(|id| !id.is_nil())
                .map(|id| id.to_string())
                .collect()
        });
        *self.shown_workspaces.borrow_mut() = workspaces;
    }

    /// What the apps publish on the device's dispatch in each of the shell's workspaces, as last
    /// read: read again on the dispatch's runtime once it is older than [`PUBLISHED_FRESH`] or the
    /// shell's workspaces changed, waking the loop when the answer lands, so a search shows what
    /// was read and is shown again with what changed. Each row's provider names the workspace it
    /// is published in.
    pub(crate) fn published_rows(&self) -> Vec<tilo_actions::remote::CatalogueRow> {
        let (dispatch, wake) = {
            let state = self.state.borrow();
            (state.dispatch.clone(), state.wake.clone())
        };
        let workspaces = self.shown_workspaces.borrow().clone();
        let mut held = self
            .published
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let stale = held.workspaces != workspaces
            || held
                .read_at
                .is_none_or(|read| read.elapsed() >= PUBLISHED_FRESH);
        let rows = held.rows.clone();
        if let Some(dispatch) = dispatch
            && stale
            && !held.reading
        {
            held.reading = true;
            held.workspaces.clone_from(&workspaces);
            // The answer may land before it is waited on, and is then taken on this thread.
            drop(held);
            let published = Arc::clone(&self.published);
            dispatch.app_actions(workspaces).then(move |answer| {
                let mut held = published
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                held.reading = false;
                held.read_at = Some(std::time::Instant::now());
                match answer {
                    Some(Ok(rows)) => {
                        let changed = rows != held.rows;
                        held.rows = rows;
                        drop(held);
                        if changed && let Some(wake) = &wake {
                            wake();
                        }
                    }
                    Some(Err(error)) => {
                        tracing::warn!(%error, "what the apps publish could not be read");
                    }
                    None => {}
                }
            });
        }
        rows
    }

    /// The app whose own view `target` changes, when it is one: an action of the
    /// [`tilo_actions::OperationKind::View`] kind, as the app published it (a live surface's word
    /// before the one kept from before the app closed).
    ///
    /// The system's `open` is a view of the item it shows by definition
    /// (`collab_types::app_actions::AppOpen`): a search row's open brings the app's window
    /// forward even where the catalogue read before it does not name that item's action yet.
    fn navigates(&self, target: &RemoteActionTarget) -> Option<String> {
        let (workspace, app) = application_provider(&target.provider)?;
        let address = &target.address;
        if address.action == tilo_desktop_search::OPEN_ACTION {
            return Some(app.to_owned());
        }
        let kind = self
            .published_rows()
            .into_iter()
            .filter(|row| application_provider(&row.provider) == Some((workspace, app)))
            .filter_map(|row| row.action)
            .find(|action| action.address == *address)?
            .kind;
        (kind == tilo_actions::OperationKind::View).then(|| app.to_owned())
    }

    /// Start `launch` in `workspace`, unless the app already has a window there: that
    /// one is raised and nothing starts.
    /// # Errors
    /// The launch starts nothing, or the process could not be started.
    pub fn start(&self, launch: &Launch, workspace: &Workspace) -> Result<(), ApiError> {
        self.start_at(launch, workspace, None).map(|_| ())
    }

    /// Start `launch` as a window of its own, beside the tab its app already has: what
    /// the app's own ask for another window does, and the person's own ask from search
    /// for a window of its own. It is the one way to another window of an app showing
    /// one: a launch at a place, an agent's or a service's, raises that window instead
    /// ([`Self::start_at_place`]). `instance` is the tab the window takes, which the app
    /// is told, and `reveal` the item it opens on, when the launch names none: the
    /// conversation a send landed in.
    /// # Errors
    /// The launch starts nothing, or the process could not be started.
    pub fn start_beside(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        instance: Option<u64>,
        reveal: Option<&str>,
    ) -> Result<(), ApiError> {
        self.start_window(launch, workspace, true, instance, reveal)
            .map(|_| ())
    }

    /// Start `launch` in `workspace` : in the process the app already runs there when that one
    /// opens the app's windows, and otherwise in a process of its own, which holds the app's link
    /// for its workspace until it ends. Whether a window comes for the tab held for this launch.
    fn start_window(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        reveal: Option<&str>,
    ) -> Result<bool, ApiError> {
        self.admitted(&workspace.id)?;
        if self.held_for_reach(launch, workspace, new_window, instance, reveal) {
            return Ok(true);
        }
        self.start_launched_window(launch, workspace, new_window, instance, reveal)
    }

    fn start_launched_window(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        reveal: Option<&str>,
    ) -> Result<bool, ApiError> {
        // The open is timed from here to the app's first presented frame: everything this session
        // does for it is in the launch's share, and the phases below say where that share went.
        let asked_launch = launch;
        let app = launch.app();
        // A tilolang app's window holds none of its data: its instance runs in the tilolang
        // process of its workspace and app, and every window of it opens in a window process
        // bound to the app there, which names the instance the window draws.
        let links = self.state.borrow().links.clone();
        let hosted = launch.package().is_some() && self.runs_in_process(app);
        // An ask naming its instance is the shell's, for the window of an open it placed.
        let timed = if instance.is_some() {
            tilo_startup_metrics::launch_continued(app)
        } else {
            tilo_startup_metrics::launch_requested(app)
        };
        let failed = |error: String| {
            tilo_startup_metrics::launch_failed(timed);
            ApiError::Failed(error)
        };
        // A file of the person's is content to a hosted app, which has no path of theirs to read.
        let launch = self
            .hosted_or_borrowed(launch, hosted, workspace)
            .map_err(failed)?;
        let launch = launch.as_ref();
        self.keep_content_tab(instance, launch, workspace);
        if instance.is_none()
            && self.ask_shell_window(launch, workspace, new_window, reveal, hosted)?
        {
            // The shell places the window and asks for it again with its instance: that ask is
            // this open, timed from here.
            tilo_startup_metrics::launch_handed_on(timed);
            return Ok(true);
        }
        let chosen = self.state.borrow().chosen.clone();
        let launch = handed(launch, workspace, chosen.as_ref())
            .map_err(|error| failed(error.to_string()))?;
        let launch = launch.as_ref();
        // The window opens on its item, at the place inside it a search hit named.
        let first = self.shown_first(reveal);
        let opens = window_opens(launch, first.as_deref(), hosted).map_err(failed)?;
        #[cfg(target_os = "linux")]
        if hosted && let Some(links) = &links {
            // The tab is the window's instance; a session with no shell behind it names one
            // itself.
            let instance = instance.unwrap_or_else(|| links.next_instance());
            let opened =
                self.open_tilolang_window(launch, workspace, instance, &opens, timed, links)?;
            self.open_native_part(app, workspace);
            return Ok(opened);
        }
        let (mut planned, bound) = match self
            .planned_or_failed(launch, workspace, new_window, instance, timed)?
        {
            Planning::Planned(planned, bound) => (planned, bound),
            Planning::Deciding(id) => {
                // The open is made again once the daemon decided its launch.
                tilo_startup_metrics::launch_handed_on(timed);
                self.window_once_decided(id, asked_launch, workspace, new_window, instance, reveal);
                return Ok(true);
            }
        };
        tilo_startup_metrics::launch_phase(app, "planned");
        self.told_what_to_show(&mut planned, first.as_deref());
        let asked = launch.id();
        // The launch starts the same way with the app's link and without one: a window the shell
        // already serves starts the app alone, as a routed one does when no process of it runs.
        let spawn = |bound: Vec<Folder>, link: Option<HeldLink>| {
            self.spawn(
                &planned,
                bound,
                Some(&asked),
                &workspace.id,
                instance,
                link,
                Some(timed),
            )
        };
        let Some(links) = links else {
            return spawn(bound, None).map(|_| true);
        };
        // The app's own window, on nothing or on a file or a link, is one its running process
        // opens itself, as it opens any later one.
        let routable = planned.kind == Kind::Package && matches!(launch, Launch::Package { .. });
        let alone = self.start_alone(
            &planned,
            bound.clone(),
            &asked,
            &workspace.id,
            instance,
            timed,
        );
        let reserved = links.route_or_reserve(
            &planned.app,
            &workspace.id,
            routable,
            &opens,
            &alone,
            instance,
        );
        drop(alone);
        let reservation = match reserved {
            // The process running the app opens this window itself: nothing starts.
            Err(Routed::Opened) => {
                tilo_startup_metrics::launch_failed(timed);
                tracing::info!(app = %planned.app, "the app's running process opens the window");
                return Ok(true);
            }
            // No process of the app serves the workspace: this launch starts one.
            Err(Routed::NotRunning) | Ok(None) => None,
            Ok(reservation) => reservation,
        };
        tilo_startup_metrics::launch_phase(app, "routed");
        let started = spawn(bound, links.hold(&planned.app, &workspace.id));
        if started.is_ok()
            && let Some(reservation) = reservation
        {
            // The launch holds its link from its start: the reservation is spent, not given up.
            reservation.launched();
        }
        started.map(|_| true)
    }

    /// `launch` as a hosted window takes it: a file of the person's becomes the content it is
    /// where the app runs in its host, and every other launch is left as it is.
    fn hosted_or_borrowed<'a>(
        &self,
        launch: &'a Launch,
        hosted: bool,
        workspace: &Workspace,
    ) -> Result<std::borrow::Cow<'a, Launch>, String> {
        #[cfg(target_os = "linux")]
        if hosted {
            return self
                .hosted_launch(launch, &workspace.id)
                .map_err(|error| error.to_string());
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (hosted, workspace);
        Ok(std::borrow::Cow::Borrowed(launch))
    }

    /// Ask the shell for `launch`'s window where this session has one: whether the shell took it
    /// and the window opens there rather than here.
    fn ask_shell_window(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        reveal: Option<&str>,
        hosted: bool,
    ) -> Result<bool, ApiError> {
        window_opens(launch, reveal, hosted).map_err(ApiError::Failed)?;
        self.ask_shell(launch, workspace, new_window, reveal, None)
    }

    /// `launch` as a hosted window takes it: a file of the person's becomes the content it is,
    /// kept in the device's store under `app`'s scope in `workspace`, since the app's process is
    /// a sandbox with no path of theirs to read. A launch naming no file, or a folder, is left as
    /// it is.
    #[cfg(target_os = "linux")]
    fn hosted_launch<'a>(
        &self,
        launch: &'a Launch,
        workspace: &str,
    ) -> Result<std::borrow::Cow<'a, Launch>, tilo_app_launch::PlanError> {
        let Launch::Package {
            app,
            open: Some(tilo_app_launch::Open::File(path)),
        } = launch
        else {
            return Ok(std::borrow::Cow::Borrowed(launch));
        };
        if path.is_dir() {
            return Ok(std::borrow::Cow::Borrowed(launch));
        }
        let refused = |reason: String| tilo_app_launch::PlanError::Grants {
            app: app.clone(),
            source: std::io::Error::other(reason),
        };
        let content = self
            .state
            .borrow()
            .content
            .clone()
            .ok_or_else(|| refused("this device keeps no content for its apps".into()))?;
        let hash = content
            .keep_file_under(workspace, app, path)
            .map_err(refused)?;
        let name = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .map(str::to_owned);
        Ok(std::borrow::Cow::Owned(Launch::Content {
            app: app.clone(),
            hash,
            name,
        }))
    }

    /// Tell the process `planned` starts what its window shows: the item the shell asked for, and
    /// the tool a service asked it to open.
    fn told_what_to_show(&self, planned: &mut Planned, reveal: Option<&str>) {
        // The window this launch starts is the one the shell asked for: a process has no link
        // open to it yet, so its launch says which item it opens (`ui::window_link::REVEAL_ENV`).
        if let Some(reveal) = reveal {
            planned
                .env
                .insert(ui::window_link::REVEAL_ENV.to_owned(), reveal.to_owned());
        }
        // The tool this launch opens is told what to show: only a package is given it.
        if let (Some(context), Kind::Package) =
            (self.state.borrow().tool_context.clone(), planned.kind)
        {
            planned.env.insert(
                runtime_interface::tools::TOOL_CONTEXT_ENV.to_owned(),
                context,
            );
        }
    }

    /// How `launch` starts in `workspace`: a window of its own when `new_window`, in the tab
    /// `instance` when the shell holds one.
    fn plan(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
    ) -> Result<Planning, tilo_app_launch::PlanError> {
        // Nothing the daemon decides: a window already arriving, a notice, content no plan opens
        // here, a record id that names no record.
        if let Some(refused) = tilo_app_launch::plan::starts_nothing(launch) {
            return Err(refused);
        }
        // The folders this launch's sandbox binds are read here, from the grants planning writes
        // its capability file with, so they are known before the process starts: a grant the
        // workspace takes back in between is still one the launch was bound with
        // ([`super::folders`]).
        let bound = workspace.granted_folders(launch.app(), Some(tilo_clock::unix_now()));
        // The launch made again once the daemon decided it starts by the order it decided.
        let order = self.state.borrow_mut().decided_order.take();
        if let Some(order) = order {
            return self
                .with_plan_context(
                    Some(&launch.id()),
                    workspace,
                    new_window,
                    instance,
                    |context| ordered(&order, context),
                )
                .map(|planned| Planning::Planned(planned, bound));
        }
        let decided = self
            .state
            .borrow()
            .launches
            .as_ref()
            .filter(|launches| launches.decided_by_the_daemon())
            .cloned();
        // A session with no link to the device's daemon starts what is installed here.
        let order = match decided {
            Some(launches) => {
                let ask = asked_of(launch, workspace, new_window, instance).ok_or_else(|| {
                    tilo_app_launch::PlanError::NothingToStart(format!("{launch:?}"))
                })?;
                match launches
                    .order(ask)
                    .map_err(tilo_app_launch::PlanError::Refused)?
                {
                    crate::launches::Decision::Ordered(order) => Some(order),
                    crate::launches::Decision::Deciding(id) => return Ok(Planning::Deciding(id)),
                }
            }
            None => None,
        };
        self.with_plan_context(
            Some(&launch.id()),
            workspace,
            new_window,
            instance,
            |context| match &order {
                Some(order) => ordered(order, context),
                None => Planned::of(launch, context),
            },
        )
        .map(|planned| Planning::Planned(planned, bound))
    }

    /// `plan` with what a launch in `workspace` is planned against: the files the person granted
    /// `granted_to` (a spare is no app yet and holds none), a window of its own when
    /// `new_window`, in the tab `instance` when the shell holds one.
    fn with_plan_context<T>(
        &self,
        granted_to: Option<&str>,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        plan: impl FnOnce(&PlanContext<'_>) -> T,
    ) -> T {
        let state = self.state.borrow();
        // The workspace's own X11 display: an app started there connects to a server no other
        // workspace's apps share.
        let mut environment = state.environment.clone();
        environment.x11_display = state
            .x11
            .as_ref()
            .filter(|_| workspace.is_workspace())
            .and_then(|x11| x11.display_for(&workspace.id))
            .map(|number| format!(":{number}"));
        let granted = granted_to
            .map(|app| Self::granted_for(&state, app, workspace))
            .unwrap_or_default();
        let context = PlanContext {
            environment: &environment,
            workspace,
            launcher: state.launcher.clone(),
            identity: state.identity.clone(),
            render_node: state.render_node.clone(),
            granted: &granted,
            new_window,
            continuity_instance: instance,
            connector: None,
        };
        plan(&context)
    }

    /// Plan `launch` against `workspace`, reporting the launch's failure for the timing it was
    /// opened for when it cannot be planned.
    fn planned_or_failed(
        &self,
        launch: &Launch,
        workspace: &Workspace,
        new_window: bool,
        instance: Option<u64>,
        timed: u64,
    ) -> Result<Planning, ApiError> {
        self.plan(launch, workspace, new_window, instance)
            .map_err(|error| {
                tilo_startup_metrics::launch_failed(timed);
                ApiError::Failed(refusal_said(&error))
            })
    }

    /// Start package `app` in `workspace` with no window, for an action that shows nothing: its
    /// process takes the app's actions on its records and makes a window only when the shell
    /// asks it for one, through the link it holds as every launch of the app does. A process of
    /// the app running there already takes the action instead, and nothing starts.
    ///
    /// An app whose windows' instances run in a tilolang host runs its code with no view there
    /// ([`Self::start_with_no_view`]): the app's calls are its own, and no process of its own
    /// runs.
    fn start_windowless(&self, launch: &Launch, workspace: &Workspace) -> Result<(), ApiError> {
        if self.runs_in_process(launch.app()) {
            return self.start_with_no_view(launch.app(), workspace);
        }
        self.start_launched_windowless(launch, workspace)
    }

    /// A collaboration connection the device's daemon vouches for as `app` in `workspace`,
    /// attested windowless, handed to `connected`: what the session's own services call other
    /// apps over as that app, so the dispatch decides their calls as it decides the app's
    /// window's. No process of the session's is that app, so the daemon decides the call that
    /// shows nothing first ([`Self::no_view_decision`]) and its ticket vouches for the
    /// connection; while it decides, `connected` waits for its answer. It is told why when the
    /// session reaches no workspace for its apps, or the daemon refused.
    pub(crate) fn connection_as(&self, app: &str, workspace: &str, connected: Connected) {
        let links = self.state.borrow().links.clone();
        let Some(links) = links else {
            return connected(Err(format!("{app} reaches no workspace from this session")));
        };
        let ticket = match self.no_view_decision(app, workspace) {
            Err(why) => return connected(Err(why)),
            Ok(Some(crate::launches::Decision::Deciding(id))) => {
                let (again, workspace) = (app.to_owned(), workspace.to_owned());
                self.when_decided(
                    id,
                    app.to_owned(),
                    None,
                    Box::new(move |apps| {
                        apps.connection_as(&again, &workspace, connected);
                        Ok(true)
                    }),
                );
                return;
            }
            Ok(Some(crate::launches::Decision::Ordered(order))) => Some(order.ticket),
            Ok(None) => None,
        };
        connected(
            Self::no_view_connection(&links, app, workspace, ticket)
                .map(|(_, connection)| connection)
                .inspect_err(|why| self.launch_never_started(ticket, why)),
        );
    }

    /// A new instance of `app` in `workspace`, and its collaboration connection attested
    /// windowless, vouched for with the daemon's `ticket` of the call when it decided one.
    fn no_view_connection(
        links: &Links,
        app: &str,
        workspace: &str,
        ticket: Option<u64>,
    ) -> Result<(u64, std::os::fd::OwnedFd), String> {
        let instance = links.next_instance();
        links
            .connections()
            .collaboration_with_no_view(app, workspace, instance, ticket)
            .map(|connection| (instance, connection))
            .ok_or_else(|| format!("{app} could not reach its workspace with no window"))
    }

    /// The device's daemon decides the call that shows nothing of `app` in `workspace` before a
    /// run of it starts: no process of this session's runs it, so the daemon's ticket of the call
    /// is what its connection is vouched for with. `None` for a session no daemon decides, whose
    /// apps reach no socket of one.
    ///
    /// # Errors
    /// The session could not ask the daemon.
    fn no_view_decision(
        &self,
        app: &str,
        workspace: &str,
    ) -> Result<Option<crate::launches::Decision>, String> {
        let Some(launches) = self.state.borrow().launches.clone() else {
            return Ok(None);
        };
        if !launches.decided_by_the_daemon() {
            return Ok(None);
        }
        // The start made again once the daemon decided it is that decision's.
        let decided = self.state.borrow_mut().decided_order.take();
        if let Some(order) = decided {
            return Ok(Some(crate::launches::Decision::Ordered(order)));
        }
        let mut ask = runtime_collab::wire::shell::LaunchAsk::package(app, workspace);
        ask.kind = runtime_collab::wire::shell::LaunchKind::Hosted;
        ask.windowless = true;
        launches.order(ask).map(Some)
    }

    /// Start an instance of `app` in `workspace` in its tilolang host with no window: what an
    /// action that shows nothing runs in, whether an agent invokes it or the workspace starts the
    /// app. The instance gets the connections and grants a window's instance gets, and its
    /// collaboration connection is attested windowless, so the broker never hands it an `open`.
    /// The device's daemon decides the call first; while it decides, the start waits for its
    /// answer and is made again then.
    fn start_with_no_view(&self, app: &str, workspace: &Workspace) -> Result<(), ApiError> {
        let links = self.state.borrow().links.clone();
        let (Ok(processes), Some(links)) = (self.device_processes(), links) else {
            return Err(ApiError::Failed(format!(
                "{app}'s instance runs in no tilolang host here"
            )));
        };
        let ticket = match self
            .no_view_decision(app, &workspace.id)
            .map_err(ApiError::Failed)?
        {
            Some(crate::launches::Decision::Deciding(id)) => {
                let (again, workspace) = (app.to_owned(), workspace.clone());
                self.when_decided(
                    id,
                    app.to_owned(),
                    None,
                    Box::new(move |apps| {
                        apps.start_with_no_view(&again, &workspace).map(|()| true)
                    }),
                );
                return Ok(());
            }
            Some(crate::launches::Decision::Ordered(order)) => Some(order.ticket),
            None => None,
        };
        let failed = |why: String| {
            self.launch_never_started(ticket, &why);
            ApiError::Failed(why)
        };
        let resources = self.app_connections(app, &workspace.id).map_err(failed)?;
        let (instance, collaboration) =
            Self::no_view_connection(&links, app, &workspace.id, ticket).map_err(failed)?;
        #[cfg(feature = "test-support")]
        let host = self.state.borrow().run_host.clone();
        Self::hand_run(
            &processes,
            #[cfg(feature = "test-support")]
            host.as_ref(),
            HandedInstance {
                // What the person may do in the app is the device's to decide when the action
                // reaches it, so the instance is handed no policy to decide with.
                app: app.to_owned(),
                workspace: workspace.id.clone(),
                instance,
                person: resources.person,
                document: None,
                reveal: None,
                open: None,
                locale: Self::person_locale(),
                link_home: self.link_home(&workspace.id),
            },
            HandedFds {
                patch: None,
                collaboration,
                identity: resources.identity,
                content: resources.content,
                chooser: resources.chooser,
                clipboard: resources.clipboard,
                tools: resources.tools,
                presses: None,
            },
        )
        .map_err(|error| ApiError::Failed(error.to_string()))?;
        Ok(())
    }

    fn start_launched_windowless(
        &self,
        launch: &Launch,
        workspace: &Workspace,
    ) -> Result<(), ApiError> {
        let Some(links) = self.state.borrow().links.clone() else {
            return Err(ApiError::Failed(
                "this session starts no app without a window".into(),
            ));
        };
        let (mut planned, bound) = match self
            .plan(launch, workspace, false, None)
            .map_err(|error| ApiError::Failed(refusal_said(&error)))?
        {
            Planning::Planned(planned, bound) => (planned, bound),
            Planning::Deciding(id) => {
                // The app starts once the daemon decided its launch.
                let (again, workspace) = (launch.clone(), workspace.clone());
                self.when_decided(
                    id,
                    launch.app().to_owned(),
                    None,
                    Box::new(move |apps| {
                        apps.start_launched_windowless(&again, &workspace)
                            .map(|()| true)
                    }),
                );
                return Ok(());
            }
        };
        planned
            .env
            .insert(ui::window_link::NO_WINDOW_ENV.to_owned(), "1".to_owned());
        let Some(reservation) = links
            .reserve_unless_running(&planned.app, &workspace.id)
            .map_err(ApiError::Failed)?
        else {
            return Ok(());
        };
        let link = links.hold(&planned.app, &workspace.id);
        self.spawn(
            &planned,
            bound,
            Some(&launch.id()),
            &workspace.id,
            None,
            link,
            None,
        )?;
        // The launch holds its link from its start: the reservation is spent, not given up.
        reservation.launched();
        Ok(())
    }

    /// How a window that must start a process of its own starts it: what a window asked of a
    /// process gone to sleep or built before the link does.
    fn start_alone(
        &self,
        planned: &Planned,
        bound: Vec<Folder>,
        asked: &str,
        workspace: &str,
        instance: Option<u64>,
        timed: u64,
    ) -> impl Fn() -> StartAlone {
        let me = self.state.borrow().me.clone();
        let (planned, asked, workspace) = (planned.clone(), asked.to_owned(), workspace.to_owned());
        move || {
            let (me, planned, asked, workspace, bound) = (
                me.clone(),
                planned.clone(),
                asked.clone(),
                workspace.clone(),
                bound.clone(),
            );
            Box::new(move || {
                let Some(apps) = me.upgrade() else {
                    return;
                };
                if let Err(error) = apps.spawn(
                    &planned,
                    bound,
                    Some(&asked),
                    &workspace,
                    instance,
                    None,
                    Some(timed),
                ) {
                    tracing::warn!(%error, app = %planned.app, "an app did not start");
                }
            })
        }
    }
}

/// What the window `launch` starts shows: the record it names, the item it opens on (`reveal`),
/// and the file it opens. A hosted window's instance is handed all three, the first window's as
/// every later one's: a file it opens is the content the app's process reads, never a path it has
/// none of, so a `hosted` launch naming a path is refused.
fn window_opens(
    launch: &Launch,
    reveal: Option<&str>,
    hosted: bool,
) -> Result<tilo_app_launch::Opens, String> {
    if hosted
        && matches!(
            launch,
            Launch::Package {
                open: Some(tilo_app_launch::Open::File(_)),
                ..
            }
        )
    {
        return Err(format!(
            "{} opens no file of this device's: its windows show its records and their content",
            launch.app()
        ));
    }
    Ok(tilo_app_launch::Opens {
        record: match launch {
            #[cfg(target_os = "linux")]
            _ if hosted && crate::hosted_browser::opens_placement(launch) => None,
            Launch::Record { record, .. } => Some(record.clone()),
            _ => None,
        },
        reveal: reveal.map(str::to_owned),
        open: match launch {
            Launch::Package {
                open: Some(tilo_app_launch::Open::File(path)),
                ..
            } => Some(path.display().to_string()),
            // A hosted window is handed a link as the text its `open-link` shows; a native app
            // takes it as the one argument its window opens with.
            Launch::Package {
                open: Some(tilo_app_launch::Open::Uri(uri)),
                ..
            } if !hosted => Some(uri.clone()),
            _ => None,
        },
        link: match launch {
            Launch::Package {
                open: Some(tilo_app_launch::Open::Uri(uri)),
                ..
            } if hosted => Some(uri.clone()),
            _ => None,
        },
        content: match launch {
            Launch::Content { hash, name, .. } if hosted => Some(tilo_app_launch::ContentOpen {
                hash: hash.clone(),
                name: name.clone(),
            }),
            _ => None,
        },
        // A window opened for whoever works the record, not for the person, browses as a
        // visitor, whichever process it opens in.
        visitor: matches!(launch, Launch::Record { visitor: true, .. }),
    })
}

impl AppActions for Apps {
    /// What the apps publish, read from the device's dispatch: the one host every app publishes
    /// on, whatever it is built with. It keeps the last surface an app published after it closes,
    /// which is why a closed app's actions are offered too: choosing one starts the app and
    /// delivers the call there.
    fn published(&self, workspace: &str) -> Vec<PublishedActions> {
        // By app, workspace and address: the dispatch lists a surface per record, and an action
        // two of them carry is still the one action that workspace addresses.
        let mut listed: BTreeMap<(String, String), BTreeMap<(String, String), ActionDescriptor>> =
            BTreeMap::new();
        for row in self.published_rows() {
            let Some((published_in, app)) = application_provider(&row.provider) else {
                continue;
            };
            if !workspace.is_empty() && published_in != workspace {
                continue;
            }
            let Some(mut action) = row.action else {
                continue;
            };
            action.locus = ExecutionLocus::ClientLocal;
            listed
                .entry((app.to_owned(), published_in.to_owned()))
                .or_default()
                .entry((
                    action.address.resource.clone(),
                    action.address.action.clone(),
                ))
                .or_insert(action);
        }
        listed
            .into_iter()
            .map(|((app, workspace), actions)| PublishedActions {
                app,
                workspace,
                actions: actions.into_values().collect(),
                // An exported action names its resource's kind but not what the resource is to a
                // person ([`PublishedActions::types`]): that stays with the app's own host.
                types: BTreeMap::new(),
            })
            .collect()
    }

    /// The dispatch follows each invocation it delivered, but offers no listing that names the app,
    /// workspace and action label a job's row reads, so there is nothing to list here yet.
    fn jobs(&self) -> Vec<JobEntry> {
        Vec::new()
    }

    /// The workspace's `open` of an app is the app's own action on its own resource, and is carried
    /// out here. Every other action goes to the device's dispatch, which starts the app when it is
    /// closed, waits for it to publish the action and delivers the call there.
    fn invoke(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), ApiError> {
        self.invoke_at(target, arguments, OpenPlace::Focus)
    }

    /// An app's own action, its answer told to `answered`: the dispatch delivers it as
    /// [`Self::invoke`] does.
    fn invoke_answered(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
        answered: crate::search::Answered,
    ) -> Result<(), ApiError> {
        let workspace = match application_provider(&target.provider) {
            Some((workspace, _)) => workspace.to_owned(),
            None => provider_workspace(&target.provider)
                .ok_or_else(no_action_provider)?
                .to_owned(),
        };
        self.deliver_answered(target, arguments, &workspace, Some(answered))
    }

    /// Open `app` where the person asked it, through the same run of the workspace's `open`
    /// as [`Self::invoke`]: `place` is what the modifier they held over the row asked of the window.
    fn open_application(
        &self,
        workspace: &str,
        app: &str,
        place: OpenPlace,
    ) -> Result<(), ApiError> {
        self.invoke_at(
            application_open_target(workspace, app),
            serde_json::Map::new(),
            place,
        )
    }

    /// A window of the app's own, beside the one it has, opening on `item`: the shell holds its
    /// tab, as for the app's own ask for another window. An app with no window to open beside
    /// opens the item where its `open` does, which starts it.
    fn open_beside(
        &self,
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
        item: &str,
    ) -> Result<(), ApiError> {
        if let Some(workspace) = application_provider(&target.provider).map(|(at, _)| at.to_owned())
            && let Some(opened) = self.opens_item(&target, &arguments, &workspace)
        {
            return opened;
        }
        if let Some((_, app)) = application_provider(&target.provider) {
            let launch = Launch::Package {
                app: app.to_owned(),
                open: None,
            };
            if self.ask_window(&launch, None, false, false, Some(item)) {
                return Ok(());
            }
        }
        self.invoke(target, arguments)
    }

    fn cancel(&self, _app: &str, _workspace: &str, _invocation: &str) -> Result<(), ApiError> {
        // A job's row carries the invocation the dispatch follows, and no row is listed yet
        // ([`Self::jobs`]), so nothing names one to stop.
        Err(no_action_provider())
    }

    /// Open `uri` in the app that takes it: the app this workspace's defaults, the person's own or
    /// this machine's open a file with, or the app that claims the scheme of a link.
    fn open_uri(&self, workspace: &str, uri: &str) -> Result<(), ApiError> {
        self.open_claimed(workspace, uri)?
            .ok_or_else(|| ApiError::Failed(format!("nothing on this device opens {uri}")))
    }

    fn start_host_app(&self, desktop_id: &str) -> Result<(), ApiError> {
        // One of the machine's own apps runs unconfined, so it is launched into no workspace: it is
        // told nothing of Tilo's authority.
        self.start(
            &Launch::Host {
                desktop_id: desktop_id.to_owned(),
                open: None,
            },
            &Workspace::under(&runtime_dir(), String::new()),
        )
    }
}

impl Apps {
    /// Open `reference`, which `app` keeps in `record` (`None`: the app's own record of the
    /// workspace), as a link into it opens it: the app shows the resource, started first when no
    /// window of it does. What a `tilo://open#…` link asks, and what a search row opens.
    ///
    /// # Errors
    /// No app answers here, or the app that keeps the resource could not be reached.
    pub(crate) fn open_reference(
        &self,
        workspace: &str,
        app: &str,
        record: Option<&str>,
        reference: &tilo_reference::ResourceRef,
    ) -> Result<(), ApiError> {
        let target = reference.open_target(workspace, app, record);
        let arguments = serde_json::Map::new();
        if let Some(opened) = self.opens_item(&target, &arguments, workspace) {
            return opened;
        }
        self.deliver(target, arguments, workspace)
    }

    /// Open `uri` in `workspace` in the app that takes it, as [`AppActions::open_uri`] does: the
    /// app this workspace's defaults, the person's own or this machine's open a file with, or the
    /// app that claims the scheme of a link. `None` when nothing here takes it, which an app asking
    /// is told so it can hand the link on.
    ///
    /// # Errors
    /// The app that takes it did not start, or was not reached.
    pub(crate) fn open_claimed(&self, workspace: &str, uri: &str) -> Result<Option<()>, ApiError> {
        let person = self.state.borrow().person.clone();
        let shell = self
            .desktop
            .borrow()
            .clone()
            .map(|desktop| desktop.with_policy(|policy| policy.handle().clone()));
        let defaults = crate::documents::workspace_defaults(shell.as_ref(), workspace);
        let launch = match uri.strip_prefix("file://") {
            // A file URI is percent-encoded; the path it names is not.
            Some(path) => crate::documents::openers(
                defaults.as_ref(),
                &person,
                Path::new(&tilo_ui_base::uri::decode(path)),
            )
            .into_iter()
            .next(),
            None => crate::documents::opener(defaults.as_ref(), &person, uri),
        };
        let Some(launch) = launch else {
            return Ok(None);
        };
        // A Tilo app shows a link through its `open-link`, in the window it has or one the
        // delivery starts: the same action the page hands a link to.
        if let Some((target, arguments)) = crate::documents::link_delivery(workspace, &launch) {
            return self.deliver(target, arguments, workspace).map(Some);
        }
        let workspace = self.workspace_named(workspace);
        self.start(&launch, &workspace).map(Some)
    }
}

/// `launch` as this machine can start it: a bare name is the app as a window
/// announced it — an X11 client's class, a desktop entry's `StartupWMClass`,
/// a package's own identity — so it starts the way a saved window starts, as
/// an installed package or as the machine's app that opens windows under it.
fn as_this_machine_knows_it(launch: Launch) -> Launch {
    if let Launch::Package { app, open: None } = &launch
        && let Some(started) = launch_of(app)
    {
        return started;
    }
    launch
}

/// How `app` starts again here: an installed Tilo package through the launcher, or one of the
/// machine's own applications through the entry whose identities hold the name its window
/// announced. `None` when this machine has neither.
pub(crate) fn launch_of(app: &str) -> Option<Launch> {
    if let Some(package) = installed_package(app) {
        return Some(Launch::Package {
            app: package,
            open: None,
        });
    }
    let scan = desktop_entry::cache::cached_scan(&crate::app_names::entry_locales());
    let entry = scan.entries.iter().find(|entry| {
        entry.id.eq_ignore_ascii_case(app)
            || entry
                .window_identities()
                .iter()
                .any(|identity| identity.eq_ignore_ascii_case(app))
    })?;
    Some(Launch::Host {
        desktop_id: entry.id.clone(),
        open: None,
    })
}

/// The package id `app` is installed under: the id itself, or the package whose short name it is.
fn installed_package(app: &str) -> Option<String> {
    installed(app).map(|package| package.app_id.to_string())
}

/// The package `app` is installed as: the one under that id, or the one whose short name it is.
fn installed(app: &str) -> Option<app_catalogue::apps::InstalledApp> {
    if let Ok(Some(installed)) = app_catalogue::apps::read_one_from_env(app) {
        return Some(installed);
    }
    if app.contains('.') {
        return None;
    }
    let installed = app_catalogue::apps::read_from_env().ok()?;
    installed.into_iter().find(|package| {
        tilo_app_launch::package_identities(&package.app_id)
            .iter()
            .any(|identity| identity.eq_ignore_ascii_case(app))
    })
}

/// Whether a window of `app` runs only on the device that opened it, as the app's installed
/// package says of its windows (`[entrypoint] window = "device"`): what it shows lives in its
/// process here, so the workspace's other devices hold it as this device's window and open no
/// instance of the app for it. An app this machine holds no package of says nothing.
pub(crate) fn runs_on_its_device(app: &str) -> bool {
    installed(app).is_some_and(|package| package.manifest.window_runs_on_its_device())
}

/// Whether every device of a workspace opens a window of `app` on its own, on the record it shows:
/// the app's installed package does not keep its windows on the device that opened them. Such a
/// window is the workspace's already. An app this machine holds no package of says nothing.
pub(crate) fn opens_on_every_device(app: &str) -> bool {
    installed(app).is_some_and(|package| !package.manifest.window_runs_on_its_device())
}

/// Whether a window of `app` is its page, as the app's installed package says: its windows run
/// only on their device (`[entrypoint] window = "device"`) and the app requires a page engine
/// (`[capabilities] required` names `webview`), so what a window of it shows is the page its
/// engine draws. Such a window is shared as that page and never as pictures of it, from before
/// its app said anything to the session ([`crate::window_share`]). An app this machine holds no
/// package of says nothing.
pub(crate) fn window_is_its_page(app: &str) -> bool {
    installed(app).is_some_and(|package| {
        package.manifest.window_runs_on_its_device()
            && package
                .manifest
                .capabilities
                .required
                .iter()
                .any(|capability| capability == "webview")
    })
}

/// Why an action an app publishes cannot be run here: the provider an app's resources arrive on
/// is not mounted in this session.
fn no_action_provider() -> ApiError {
    ApiError::Unavailable {
        code: "action_provider_unavailable".into(),
        reason: "The session runs without an action provider".into(),
    }
}

/// Where a launch's private files live: the per-user runtime directory.
fn runtime_dir() -> PathBuf {
    tilo_paths::xdg::runtime_dir_or_default()
}

/// `launch` as its package can open it: a file of the person's is granted to the app in
/// `workspace` as one of its choices, and the app opens the reference that answer names. A package
/// cannot reach the device's own paths, so a launch naming one would start an app that fails on its
/// first read. A folder is Files' to show where it is.
fn handed<'a>(
    launch: &'a Launch,
    workspace: &Workspace,
    chosen: Option<&Arc<tilo_dialogs::chosen::ChosenTable>>,
) -> Result<std::borrow::Cow<'a, Launch>, tilo_app_launch::PlanError> {
    let Launch::Package {
        app,
        open: Some(tilo_app_launch::Open::File(path)),
    } = launch
    else {
        return Ok(std::borrow::Cow::Borrowed(launch));
    };
    if path.is_dir() {
        return Ok(std::borrow::Cow::Borrowed(launch));
    }
    let refused = |reason: String| tilo_app_launch::PlanError::Grants {
        app: app.clone(),
        source: std::io::Error::other(reason),
    };
    let chosen = chosen
        .ok_or_else(|| refused("this device does not keep the files its apps open".into()))?;
    let key = tilo_dialogs::chosen::AppKey::new(&workspace.id, app)
        .ok_or_else(|| refused("a file is opened in a workspace's app".into()))?;
    if chosen.looked_up(&key, path).is_some() {
        // Already one of the app's choices: what its record or history names it by.
        return Ok(std::borrow::Cow::Borrowed(launch));
    }
    let opened = chosen
        .grant(&key, path, tilo_dialogs::chosen::Kind::Save)
        .map_err(|error| refused(error.to_string()))?;
    Ok(std::borrow::Cow::Owned(Launch::Package {
        app: app.clone(),
        open: Some(tilo_app_launch::Open::File(opened.reference)),
    }))
}

#[cfg(test)]
mod tests;

/// The launch the device's daemon is asked to adopt for the kept app `kept` this run took back:
/// one of the machine's own apps, by the entry it was asked for.
#[cfg(target_os = "linux")]
fn adopted_launch(kept: &tilo_app_launch::kept::KeptLaunch) -> runtime_collab::wire::shell::Adopt {
    use runtime_collab::wire::shell::{Adopt, HostEntry, HostKind, LaunchKind};
    Adopt {
        app: kept.app.clone(),
        workspace: kept.workspace.clone(),
        kind: LaunchKind::Host {
            kind: HostKind::System,
            entry: HostEntry::Desktop {
                id: kept.app.clone(),
                files: Vec::new(),
                urls: Vec::new(),
                new_window: false,
            },
        },
        window: None,
        windowless: false,
        pid: 0,
        process: 0,
    }
}

/// What the device's daemon is asked to decide for `launch` in `workspace`: a package, a record
/// of one, or one of the machine's own apps, with the tab the shell holds for its window. `None`
/// for a launch that starts nothing ([`tilo_app_launch::plan::starts_nothing`]).
fn asked_of(
    launch: &Launch,
    workspace: &Workspace,
    new_window: bool,
    instance: Option<u64>,
) -> Option<runtime_collab::wire::shell::LaunchAsk> {
    use runtime_collab::wire::shell::{HostEntry, HostKind, LaunchAsk};
    let into = if workspace.is_workspace() {
        workspace.id.clone()
    } else {
        String::new()
    };
    let opened = |open: Option<&tilo_app_launch::Open>| {
        open.map(|open| match open {
            tilo_app_launch::Open::File(path) => path.display().to_string(),
            tilo_app_launch::Open::Uri(uri) => uri.clone(),
        })
    };
    let mut ask = match launch {
        Launch::Package { app, open } => {
            let mut ask = LaunchAsk::package(app.clone(), into);
            ask.open = opened(open.as_ref());
            ask
        }
        // The VM's placement opens the package's own root. Its window still has to be
        // decided as a visitor's, including when this app has an ordinary launch ready.
        #[cfg(target_os = "linux")]
        Launch::Record { app, .. } if crate::hosted_browser::opens_placement(launch) => {
            let mut ask = LaunchAsk::package(app.clone(), into);
            ask.visitor = true;
            ask
        }
        Launch::Record {
            app,
            record,
            visitor,
        } => {
            let opens = tilo_app_launch::routing::record(record)?;
            let mut ask = LaunchAsk::package(app.clone(), into);
            ask.open = opened(Some(&opens));
            ask.visitor = *visitor;
            ask
        }
        Launch::Host { desktop_id, open } => {
            let scan =
                desktop_entry::cache::cached_scan(&desktop_entry::locale::language_candidates(
                    tilo_ui_base::i18n::preferred_language().as_deref(),
                ));
            let kind = match scan.find(desktop_id).map(Kind::of_entry) {
                Some(Kind::Flatpak) => HostKind::Flatpak,
                Some(Kind::AppImage) => HostKind::AppImage,
                Some(Kind::Program) => HostKind::Program,
                // An entry the scan does not know is planned, and refused, as the system's.
                Some(Kind::System | Kind::Package) | None => HostKind::System,
            };
            let (files, urls) = match open {
                Some(tilo_app_launch::Open::File(path)) => {
                    (vec![path.display().to_string()], Vec::new())
                }
                Some(tilo_app_launch::Open::Uri(uri)) => (Vec::new(), vec![uri.clone()]),
                None => (Vec::new(), Vec::new()),
            };
            LaunchAsk::host(
                kind,
                HostEntry::Desktop {
                    id: desktop_id.clone(),
                    files,
                    urls,
                    new_window,
                },
                into,
            )
        }
        Launch::Content { .. } | Launch::Window { .. } | Launch::Crashed { .. } => return None,
    };
    ask.window = instance;
    Some(ask)
}

/// The process the device's daemon ordered by `order`, planned in this session's display and
/// environment: a package's exact command as the daemon built it, or the machine's own app from
/// the entry the daemon let start.
///
/// # Errors
/// No launcher is installed, the grants cannot be written, or the entry does not run.
fn ordered(
    order: &runtime_collab::wire::shell::LaunchOrder,
    context: &PlanContext<'_>,
) -> Result<Planned, tilo_app_launch::PlanError> {
    use runtime_collab::wire::shell::{HostEntry, OrderCommand};
    let mut planned = match &order.command {
        OrderCommand::Package(command) => {
            let open = command.open.as_ref().map(|open| {
                if std::path::Path::new(open).is_absolute() {
                    tilo_app_launch::Open::File(std::path::PathBuf::from(open))
                } else {
                    tilo_app_launch::Open::Uri(open.clone())
                }
            });
            return Planned::ordered_package(
                &tilo_app_launch::plan::OrderedPackage {
                    ticket: order.ticket,
                    app: &order.app,
                    title: &order.title,
                    manifest: &command.manifest,
                    payload_root: &command.payload_root,
                    package_hash: &command.package_hash,
                    open: open.as_ref(),
                    visitor: command.visitor,
                },
                context,
            );
        }
        OrderCommand::Host {
            entry: HostEntry::Desktop {
                id, files, urls, ..
            },
            ..
        } => {
            let open = files
                .first()
                .map(|file| tilo_app_launch::Open::File(std::path::PathBuf::from(file)))
                .or_else(|| {
                    urls.first()
                        .map(|url| tilo_app_launch::Open::Uri(url.clone()))
                });
            Planned::host(id, open.as_ref(), context)?
        }
        OrderCommand::Host {
            entry: HostEntry::Program { path },
            ..
        } => Planned::program(path, context)?,
        OrderCommand::Hosted => {
            return Err(tilo_app_launch::PlanError::NothingToStart(
                order.app.clone(),
            ));
        }
    };
    planned.ticket = Some(order.ticket);
    Ok(planned)
}
