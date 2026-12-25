//! The tilolang app process, the one sandbox for app code. Its binary is the tilolang runtime
//! bundle's only one, started in one of these roles:
//!
//! - **the host** of a workspace's instances of an app (this module), started by the device as
//!   the launch kind "tilolang process";
//! - **an app's windows** and **its origin connectors** ([`window`], with `app-launch`), started
//!   by the launcher for an app's launch, as every tilolang package's entrypoint;
//! - **a task's programs** ([`task`]), started beside `tilo` for one task.
//!
//! The host has no app identity. The session starts it as the launch kind "tilolang process", keyed by
//! the workspace and the author as the launcher attributes it, in a sandbox narrower than any
//! app's: it holds only its api and its storage. Everything an instance is arrives over the API
//! from the session (`runtime_portal::process_link`): its broker connection and its
//! identity-service connection, which the session opened and attested as that app's launch, its
//! verified module, and — for an instance that shows a window — its window's patch connection. The
//! broker attributes everything the instance says to the app from the session's own document of
//! the connection, never from the process.
//!
//! Each instance ([`hosted::Hosted`]) reads and writes the app's resources in the workspace's one
//! store over its connection ([`connection`]), publishes the app's actions and runs what the
//! broker delivers, all on that connection. A window's instance drives its window with component
//! patches, and the window sends back what the person did; an instance that shows nothing
//! ([`Shows::Nothing`]) runs the app's actions for whoever invokes them and draws nothing.
//!
//! **Storage.** One directory per workspace and author, granted to the process at its start: it
//! keeps the modules the process compiled, so a later start does not compile them again. The
//! apps' resources are the store's, never the process's.
#![cfg(any(unix, windows))]

pub mod approved_checks;
pub mod call;
pub mod canvas;
/// What a device kept of its apps before anyone signed in, carried into the workspace at sign-in.
/// It joins each app's window connection, so it is built with the windows.
#[cfg(feature = "app-launch")]
pub mod carry;
pub mod connection;
#[cfg(feature = "app-launch")]
pub mod containers_engine;
pub mod daemon_line;
#[cfg(feature = "app-launch")]
pub mod db_engine;
pub mod engines;
#[cfg(all(
    feature = "app-launch",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
pub mod feed_engine;
pub mod files;
#[cfg(feature = "app-launch")]
pub mod files_engine;
pub mod hosted;
pub mod invocations;
/// The engines this process opens from its runtime bundle the first time an app asks one.
#[cfg(feature = "app-launch")]
pub mod loaded_engines;
/// `outline`: a window read as the lines an agent reads.
pub mod outline;
pub mod page_prompts;
/// Passwords' secrets, carried between the system's card, chosen files and the workspace's vault.
#[cfg(all(
    feature = "app-launch",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
mod passwords_vault;
pub mod pdf;
pub mod personal;
#[cfg(feature = "app-launch")]
pub mod photos_engine;
pub mod phrases;
pub mod presence;
#[cfg(all(
    feature = "app-launch",
    any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64"))
))]
pub mod print_centre_engine;
pub mod session_readings;
pub mod shell_page;
pub mod stop;
pub mod task;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod wait;
pub mod web;
#[cfg(feature = "app-launch")]
pub mod window;
/// The workspace's emoji, read on an instance's connection for its window.
mod workspace_emoji;

/// The shared toolkit and `libstd`: a thin build links both dynamically so the window's process
/// can map a new build of this crate.
#[cfg(feature = "thin")]
extern crate runtime_dylib;

/// The symbols `tilolang dev` reloads the window's code through. The process that owns the
/// window keeps it and maps a new build of this library, which builds the app's root again over
/// the state the running code wrote.
#[cfg(feature = "thin")]
mod reload_in_place {
    /// Hand one window's state back to the process that owns it.
    ///
    /// # Safety
    /// `state` points at `state_len` readable bytes, `out` at `out_cap` writable ones, both
    /// live for this call.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn tilo_dev_apply(
        id: *const u8,
        id_len: usize,
        state: *const u8,
        state_len: usize,
        out: *mut u8,
        out_cap: usize,
    ) -> isize {
        let _ = (id, id_len);
        unsafe { ui::framework::dev_reload::copy_window_state(state, state_len, out, out_cap) }
    }

    /// The address of the toolkit this library linked, which the process must share.
    #[unsafe(no_mangle)]
    pub extern "C" fn tilo_dev_linked_ui() -> *const () {
        ui::framework::dev_reload::linked_ui()
    }

    /// Build the app's root again, for the process's window to take.
    #[unsafe(no_mangle)]
    pub extern "C" fn tilo_dev_publish_root() -> i32 {
        // This library holds its own copy of everything static in this crate: the package the
        // process runs, and the build it shows. Take both before the window asks for them.
        if let Err(error) = crate::window::install_from_env() {
            eprintln!("tilolang: the new runtime cannot run the package it was built for: {error}");
            return 0;
        }
        if let Some(bundle) = crate::window::installed_bundle() {
            // The window showed the latest of the package's builds: the new root shows that
            // one, and follows the ones after it.
            crate::window::updates::catch_up(&bundle.meta.app);
            crate::window::updates::start(&bundle.meta.app);
        }
        ui::framework::dev_reload::publish_root(crate::window::mount::mount())
    }
}

use std::rc::Rc;
use std::sync::Arc;

use std::sync::mpsc::{Receiver, TryRecvError};

use runtime_portal::packet::Descriptor;
/// The person's formats and language, as the session says them on the API
/// ([`TilolangProcess::set_locale`]).
pub use runtime_portal::process_link::Locale;
use runtime_portal::process_link::{
    AppBuild, InstanceFds, InstanceRequest, Module, OpenRequest, Shows,
};
use tilolang_tilo::background::Waker;
use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::meta::MetaExt as _;

use hosted::{Hosted, Kept, Spec};
use phrases::Phrases;
use tilolang_tilo::instance::LaterBuilds;

/// The route an instance of `meta`'s package for `person` in `workspace` joins: the person's own
/// document of the workspace for an app whose documents are each member's own (`documents: .own`),
/// which only their devices are admitted to, else the workspace's document of the app.
#[must_use]
pub fn route_of(
    meta: &tilolang_tilo::tilolang::PackageMeta,
    workspace: uuid::Uuid,
    person: &str,
) -> collaboration::RouteSpec {
    match tilolang_tilo::dispatched::app_record(meta, workspace, person) {
        (cluster, Some(document)) => {
            collaboration::RouteSpec::document(&meta.app, cluster, document)
        }
        (cluster, None) => collaboration::RouteSpec::app(meta.app.clone(), cluster),
    }
}

/// Whether an instance joining `route` opens the document `asked`, as a launch names it: a member's
/// own, by its id. The workspace's document of the app is no document a launch names.
fn opens_document(route: &collaboration::RouteSpec, asked: &str) -> bool {
    collab_types::document::DocumentId::parse(asked)
        .is_some_and(|asked| asked.route() == route.document.as_deref().unwrap_or_default())
}

/// A handover identifies one retained engine. It has neither a new launch
/// document nor a choice of what to open if that item has disappeared.
fn check_page_resume(
    request: &InstanceRequest,
    meta: &tilolang_tilo::tilolang::PackageMeta,
) -> Result<(), AdmitError> {
    let Some(OpenRequest::ResumePage { item }) = &request.open else {
        return Ok(());
    };
    if request.shows != Shows::View
        || request.instance == 0
        || request.person.is_empty()
        || request.carried
        || request.document.is_some()
        || meta.keeps_own_resources()
        || tilolang_tilo::meta::window_page(meta).is_none()
        || !runtime_portal::process_link::page_item(item)
        || request
            .reveal
            .as_deref()
            .and_then(tilolang_tilo::publish::split_published)
            != Some((request.app.as_str(), item.as_str()))
    {
        return Err(AdmitError::Open(
            "the handover does not identify this window's page".into(),
        ));
    }
    Ok(())
}

/// Why an instance the session handed over does not run.
#[derive(Debug, thiserror::Error)]
pub enum AdmitError {
    #[error("the instance's module could not be read: {0}")]
    Module(String),
    #[error(
        "the module declares the app `{declared}`, but the session launched `{launched}`; an \
         instance runs a module only under the id it was launched as"
    )]
    IdMismatch { launched: String, declared: String },
    #[error("the workspace `{0}` is no workspace id")]
    Workspace(String),
    #[error(
        "the window was asked to open the document `{asked}`, but an instance of `{app}` opens \
         only its own document of the workspace"
    )]
    OtherResource { app: String, asked: String },
    #[error("the instance's connection could not join its workspace: {0}")]
    Join(String),
    #[error("the instance did not open: {0}")]
    Open(String),
    #[error("the window's connection is unusable: {0}")]
    Window(std::io::Error),
}

/// A connection the session handed, to read and write: a Unix socket.
#[cfg(unix)]
pub(crate) fn stream_of(handed: Descriptor) -> tilo_socket::Stream {
    handed.into()
}

/// A connection the session handed, to read and write: a pipe on Windows.
///
/// # Errors
/// A handle that is no pipe.
#[cfg(windows)]
pub(crate) fn stream_of(handed: Descriptor) -> std::io::Result<tilo_socket::Stream> {
    handed.into_stream()
}

/// [`stream_of`] for a connection an instance runs without when it is unusable: said, and none.
fn usable(handed: Option<Descriptor>, what: &str) -> Option<tilo_socket::Stream> {
    let handed = handed?;
    #[cfg(unix)]
    {
        let _ = what;
        Some(stream_of(handed))
    }
    #[cfg(windows)]
    {
        stream_of(handed)
            .inspect_err(
                |error| tracing::warn!(%error, "the instance's {what} connection is unusable"),
            )
            .ok()
    }
}

/// A window's end of its instance's patch connection, or the instance's: a packet socket on Unix,
/// a pipe on Windows.
#[cfg(unix)]
pub type PatchConnection = tilo_render_protocol::channel::Channel;
/// A window's end of its instance's patch connection, or the instance's: a packet socket on Unix,
/// a pipe on Windows.
#[cfg(windows)]
pub type PatchConnection = tilo_socket::Stream;

/// The patch connection `handed` names, as the session handed it.
///
/// # Errors
/// It is no packet socket (on Windows, no pipe).
pub fn patch_connection(handed: Descriptor) -> std::io::Result<PatchConnection> {
    #[cfg(unix)]
    {
        tilo_render_protocol::channel::Channel::from_socket(handed)
    }
    #[cfg(windows)]
    {
        handed.into_stream()
    }
}

#[cfg(feature = "app-launch")]
/// A patch connection's two ends: a window's and its instance's.
///
/// # Errors
/// The system could not make the pair.
pub(crate) fn patch_pair() -> std::io::Result<(PatchConnection, PatchConnection)> {
    #[cfg(unix)]
    {
        tilo_render_protocol::channel::Channel::pair()
    }
    #[cfg(windows)]
    {
        tilo_socket::pair()
    }
}

/// The transport over `connection`, and a second handle on it to watch for what arrives and for
/// its other end going.
///
/// # Errors
/// The connection could not be duplicated or set up.
pub(crate) fn patch_transport(
    connection: PatchConnection,
) -> std::io::Result<(Box<dyn tilo_render_protocol::patch::Transport>, Descriptor)> {
    #[cfg(unix)]
    {
        let watched = std::os::fd::AsFd::as_fd(&connection).try_clone_to_owned()?;
        let transport = tilo_render_protocol::patch::unix::ChannelTransport::new(connection)?;
        Ok((Box::new(transport), watched))
    }
    #[cfg(windows)]
    {
        let watched = Descriptor::new(connection.try_clone()?);
        Ok((
            Box::new(tilo_render_protocol::patch::pipe::PipeTransport::new(
                connection,
            )),
            watched,
        ))
    }
}

/// Tell the window at the far end of `window` that its instance did not start, and `why`, before
/// the connection closes: it says so at once instead of waiting for a view that never comes.
fn not_started(window: PatchConnection, why: String) {
    let told = patch_transport(window)
        .map_err(|error| error.to_string())
        .and_then(|(mut transport, _)| {
            tilo_render_protocol::patch::encode_batch(&[
                tilo_render_protocol::patch::ToUi::NotStarted(why),
            ])
            .and_then(|batch| transport.send(batch))
            .map_err(|error| error.to_string())
        });
    if let Err(error) = told {
        tracing::debug!(%error, "a window was not told its instance did not start");
    }
}

/// The device content store over the connection the session opened for this instance: the app's
/// in its workspace, which the launcher never started the process with. A connection that does
/// not hold leaves the instance running without one, as a launched app runs without media.
fn store_of(fd: Option<Descriptor>) -> Option<tilo_content::ContentStore> {
    tilo_content_device::for_connection(usable(fd, "content")?)
        .inspect_err(|error| tracing::warn!(%error, "the instance's content store is unusable"))
        .ok()
}

/// The content store an instance keeps what it makes in: its workspace's, as a session lends it,
/// so its engine reads back what it keeps; a process the device hands no such store keeps its
/// own, where its window's files live and no other's.
fn instance_content(kept: &Kept, workspace: &str) -> tilo_content::ContentStore {
    kept.content
        .clone()
        .or_else(|| tilo_content_device::session(workspace))
        .unwrap_or_else(tilo_content_device::for_app)
}

/// The person's chooser over the connection the session opened for this instance, over the
/// chooser the launch brought for what nobody is at the computer to answer.
pub(crate) fn chooser_of(fd: Option<Descriptor>) -> Option<Arc<dyn tilo_dialogs::FilePicker>> {
    let stream = usable(fd, "chooser")?;
    let elsewhere = std::env::var_os(tilo_dialogs::portal::SAVE_DIRECTORY_ENV)
        .filter(|directory| !directory.is_empty())
        .and_then(|directory| tilo_dialogs::unattended_picker(directory.into()))
        .unwrap_or_else(tilo_dialogs::unavailable_picker);
    tilo_dialogs::shell::picker(stream, elsewhere)
        .inspect_err(|error| tracing::warn!(%error, "the person's chooser is unusable"))
        .ok()
}

/// The person's clipboard over the connection the session opened for this instance: what
/// `clipboard.copy` and `clipboard.paste` reach, since an instance's process holds no display to
/// offer or read a selection on.
fn clipboard_of(fd: Option<Descriptor>) -> Option<Arc<tilo_clipboard::service::Connected>> {
    let stream = usable(fd, "clipboard")?;
    let Some(connected) = tilo_clipboard::service::Connected::connect(stream) else {
        tracing::warn!("the person's clipboard is unusable");
        return None;
    };
    Some(Arc::new(connected))
}

/// The session's tools service over the connection it made for this instance, for the app's
/// workspace: what `File.open` asks which app opens a file and starts it. The session fixed who
/// asks when it made the connection, so the requests on it name no app.
fn tools_of(
    fd: Option<Descriptor>,
    workspace: &str,
) -> Option<Arc<runtime_interface::tools::Service>> {
    let stream = usable(fd, "tools")?;
    Some(Arc::new(runtime_interface::tools::Service::connect(
        stream, workspace,
    )))
}

/// One running instance and its window's connection, watched for the window closing.
struct Running {
    hosted: Hosted,
    window: Option<Descriptor>,
    /// Its window closed while a run of it waited on a call: it runs on without one until those
    /// calls end, so what the person started there finishes.
    closed: bool,
    /// Its first [`EARLY_TURNS`] turns, each with when it ran, what it took and where that went:
    /// logged on one line once they ran, so an open's timeline says what its first frames
    /// waited on. A line each would be dropped as often as not by the relay of a spare's
    /// output, which keeps a few lines a second.
    turns: Vec<String>,
}

impl Running {
    /// A stop queued during the last batch belongs before the next one. Give input
    /// one turn first, then let one batch run even under continuous input. Most turns
    /// only carry record notifications, which the batch's frame can take as usual.
    fn turn(&mut self) -> bool {
        if !self.hosted.step_jobs_waiting() {
            return self.hosted.turn();
        }
        let input =
            self.window.as_ref().is_some_and(wait::api_ready) || self.hosted.has_queued_calls();
        let mut changed = input && self.hosted.turn();
        let ran = self.hosted.pump_step_job();
        if ran || !input {
            changed |= self.hosted.turn();
        }
        changed || ran
    }
}

/// The turns of each instance logged as it starts ([`Running::turns`]).
const EARLY_TURNS: usize = 6;

/// An instance being opened: its module read and its connection joining its workspace's route,
/// each waited for off the host's loop, so the instances running meanwhile keep producing frames.
struct Opening {
    app: String,
    /// The window's instance.
    instance: u64,
    stage: Stage,
    /// The window's connection, until the instance runs: `None` for an instance that shows
    /// nothing ([`Shows::Nothing`]).
    window: Option<PatchConnection>,
    identity: Option<Descriptor>,
    /// The connection to the app's origin connector, for an app whose types hold an outside
    /// service's resources.
    origin: Option<Descriptor>,
    /// The device content store of the app in its workspace, over the connection the session
    /// opened for this instance.
    content: Option<tilo_content::ContentStore>,
    /// The person's chooser, over the connection the session opened for this instance.
    chooser: Option<Arc<dyn tilo_dialogs::FilePicker>>,
    /// The person's clipboard, over the connection the session opened for this instance.
    clipboard: Option<Arc<tilo_clipboard::service::Connected>>,
    /// The session's tools service, over the connection it made for this instance.
    tools: Option<Arc<runtime_interface::tools::Service>>,
    /// When the host was handed the instance, and the stages it reached since, with how long
    /// after: what an instance's launch spends in the host.
    received: std::time::Instant,
    /// [`Self::received`] on the device's clock, which the session's launch lines read by.
    received_epoch_us: u64,
    reached: Vec<(&'static str, std::time::Duration)>,
    /// The person's environment changed while it opened — their formats, or the name the window
    /// calls someone: its first frame shows what only the window knows again.
    person_changed: bool,
    /// The language the person chose while it opened: its window reads in it from its first
    /// frame.
    language: Option<String>,
    /// The item its window was asked to open on ([`InstanceRequest::reveal`]).
    reveal: Option<String>,
    /// What the app was opened with ([`InstanceRequest::open`]): a file, which the instance runs
    /// its package's action for, or a link, which it hands its `open-link`, once its surface is
    /// published.
    open: Option<OpenRequest>,
    /// What its connection delivered while the route joined that the instance takes once it
    /// runs: the workspace's member list, which the broker hands a connection once.
    early: Vec<collaboration::CollabEvent>,
}

impl Opening {
    /// The instance reached the stage `stage` now.
    fn reached(&mut self, stage: &'static str) {
        self.reached.push((stage, self.received.elapsed()));
    }

    /// Say that the instance opened, with the stages it reached and the steps its connection's
    /// join went through, each after the instance was received.
    fn say_opened(&self) {
        let stages: Vec<String> = self
            .reached
            .iter()
            .map(|(stage, after)| format!("{stage}={}", after.as_micros()))
            .collect();
        // The join's steps are marked in a host, which keeps its marks for this
        // ([`tilo_startup_metrics::init_in_memory`]).
        let join: Vec<String> =
            tilo_startup_metrics::take_marks_since(self.received_epoch_us, "collab-")
                .into_iter()
                .map(|(step, at)| format!("{step}={}", at.saturating_sub(self.received_epoch_us)))
                .collect();
        tracing::info!(
            target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
            app = self.app,
            instance = self.instance,
            stages_us = stages.join(","),
            join_us = join.join(","),
            received_epoch_us = self.received_epoch_us,
            "tilolang instance opened"
        );
    }
}

/// What the device sealed beside an instance, read off the descriptors its request points at:
/// the answers it decided for the app's actions, the packages the providers it uses publish, the
/// apps installed here and the workspace's content. Each travels beside the packet, as the module
/// does, since it grows with the workspace or the device's apps.
struct Sealed {
    /// What the device said of the app's declared actions, handed with the instance.
    verdicts: Vec<tilo_actions::shown::ActionDecision>,
    /// What the providers the device registered publish, handed with the instance.
    provided: Vec<tilo_actions::remote::ProvidedPackage>,
    /// The tilolang apps installed here, by id, each with the id its documents are kept under.
    installed: std::collections::BTreeMap<String, String>,
    /// The workspace's content as this window reads it, none where the device reads no service.
    content: Option<tilolang_tilo::content::WorkspaceContent>,
}

enum Stage {
    /// The module, decoded on a thread of its own.
    Module {
        request: InstanceRequest,
        broker: Descriptor,
        decoded: Receiver<Result<Bundle, AdmitError>>,
        /// What the device sealed beside the instance for its opening.
        sealed: Sealed,
    },
    /// The connection joining the route, in the background of its manager.
    Joining {
        spec: Spec,
        bundle: Arc<Bundle>,
        manager: Box<collaboration::CollaborationManager>,
    },
    /// An instance that shows a person their own records on another member's computer, which
    /// joins nothing: it runs over `line`, its line to the device that serves its page.
    Carried {
        spec: Spec,
        bundle: Arc<Bundle>,
        line: Descriptor,
    },
    /// Taken out for a step.
    Moved,
}

/// What an instance runs over: the route its connection joined, or a carried instance's line.
enum Joined {
    Broker(Box<collaboration::CollaborationManager>),
    Carried(Descriptor),
}

/// What an instance runs over, made: its connection, its store, and for a carried instance its
/// line with the store in memory its answers are taken into.
type Connected = (
    connection::Connection,
    tilolang_tilo::resources::ResourceStore,
    Option<(shell_page::Line, Rc<tilolang_tilo::resources::LocalPort>)>,
);

/// What became of an opening after a step.
enum Step {
    Waiting,
    /// It runs, its window's connection watched by the second (none for an instance that shows
    /// nothing).
    Open(Box<Hosted>, Option<Descriptor>),
}

/// The host: what wakes it, and its instances.
pub struct TilolangProcess {
    /// The words this host's own process speaks, which dates and clocks read in where a session
    /// names no language for a window: every window's words are chosen from it and the languages
    /// its package ships ([`hosted::Spec::language`]).
    phrases: Rc<Phrases>,
    /// The person's formats, which every instance's clock and dates read by: the session hands
    /// them over the API, and says again when they change in Settings.
    formats: hosted::Formats,
    wake: Waker,
    scope: tilo_wake::WakeScope,
    running: Vec<Running>,
    opening: Vec<Opening>,
    /// Written whenever an instance's connection has something new: what a resource command
    /// waits on for its answer ([`connection::CallPort`]).
    arrived: Option<Rc<wait::Wake>>,
    /// The windows whose instances ended since the session was last told.
    ended: Vec<u64>,
    /// The agent task whose programs this host runs, when its author is a task.
    task: Option<task::Task>,
    /// The later builds of each app it runs, which its instances of the app follow.
    builds: std::collections::HashMap<String, Arc<LaterBuilds>>,
    /// The device's preview cache, opened the first time a preview is asked for and then shared
    /// by every instance of this host: what `File.thumbnail` answers, so work is done once
    /// across windows.
    thumbnails: Arc<std::sync::OnceLock<Arc<thumbnail::ThumbnailService>>>,
}

/// Have this process reach the connector of each origin its build links through that origin's
/// own client, once: an instance is handed the connector of the service its types hold, and the
/// platform finds a client only where its crate registered one
/// ([`tilolang_tilo::origin::connected_origin`]). All but the mail's client come with the app
/// launches they are part of.
fn register_origins() {
    #[cfg(any(unix, windows))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            tilolang_mail::register();
            #[cfg(feature = "app-launch")]
            {
                tilolang_calendar::register();
                tilolang_youtube::register();
                tilolang_music::register();
            }
        });
    }
}

impl TilolangProcess {
    /// A host woken by `wake` whenever an instance's connection or work off the frame has
    /// something for it.
    #[must_use]
    pub fn new(wake: Waker) -> Self {
        register_origins();
        let mut scope = tilo_wake::WakeScope::new();
        let arrived = wait::Wake::new()
            .inspect_err(|error| tracing::warn!(%error, "the host's store wake did not open"))
            .ok()
            .map(Rc::new);
        let sink = Arc::clone(&wake);
        let also = arrived.as_ref().map(|arrived| arrived.waker());
        if let Err(error) = scope.bind(move |_| {
            sink();
            if let Some(also) = &also {
                also();
            }
        }) {
            tracing::warn!(?error, "the host's wake scope did not bind");
        }
        Self {
            phrases: Rc::new(Phrases::from_env()),
            formats: hosted::Formats::default(),
            wake,
            scope,
            running: Vec::new(),
            opening: Vec::new(),
            arrived,
            ended: Vec::new(),
            task: None,
            builds: std::collections::HashMap::new(),
            thumbnails: Arc::new(std::sync::OnceLock::new()),
        }
    }

    /// Run the programs of the task the session handed over, until the API closes it.
    pub fn begin_task(
        &mut self,
        request: &runtime_portal::process_link::TaskRequest,
        fds: runtime_portal::process_link::TaskFds,
    ) -> Result<(), String> {
        self.task = Some(task::Task::open(request, fds)?);
        Ok(())
    }

    /// The task's program connection, to wait on.
    pub fn task_link(&self) -> Option<&tilo_socket::Stream> {
        self.task.as_ref().map(task::Task::link)
    }

    /// The task's further connections, to wait on: the person's lines in its run's
    /// conversation, each a connection of its own into the same session.
    pub fn task_guests(&self) -> Vec<tilo_socket::Stream> {
        self.task
            .as_ref()
            .map(task::Task::guests)
            .unwrap_or_default()
    }

    /// Answer what the task's API sent, and every guest connection with something; the task
    /// ends when the API closed it.
    pub fn serve_task(&mut self) {
        if self.task.as_ref().is_some_and(|task| !task.serve_all()) {
            tracing::info!("task ended: the API closed it");
            self.task = None;
        }
    }

    /// The person's formats, as the session set them: what an instance opened here writes its
    /// times and days by.
    #[must_use]
    pub fn formats(&self) -> &hosted::Formats {
        &self.formats
    }

    /// The person's formats changed (they set another clock or date style in Settings): the
    /// instances write their times again in it and show what they wrote. Whether it was a change:
    /// the same formats said again are nothing to do.
    pub fn set_formats(&mut self, formats: tilo_formats::RegionFormats) -> bool {
        if self.formats.get() == formats {
            return false;
        }
        self.formats.set(formats);
        for running in &mut self.running {
            running.hosted.person_changed();
        }
        for opening in &mut self.opening {
            // An instance still opening reads them when it runs: what it already wrote is
            // written again on its first frame.
            opening.person_changed = true;
        }
        true
    }

    /// The person's zone changed (they chose another one in Region & Formats, or their browser
    /// moved): the instances write their dates and clocks again in it. Whether it was a change.
    pub fn set_zone(&mut self, name: Option<&str>) -> bool {
        if !self.formats.set_zone(name) {
            return false;
        }
        for running in &mut self.running {
            running.hosted.person_changed();
        }
        for opening in &mut self.opening {
            opening.person_changed = true;
        }
        true
    }

    /// The person's formats, zone or language changed in Settings ([`Locale`]): the instances
    /// write their times again in the formats and on their clock, and their windows read their
    /// words in the language, where they stand. Whether anything changed.
    pub fn set_locale(&mut self, locale: &Locale) -> bool {
        let mut changed = self.set_zone(locale.zone.as_deref());
        changed |= self.set_formats(locale.formats);
        if locale.language.is_empty() {
            return changed;
        }
        self.phrases.speak(&locale.language);
        for running in &mut self.running {
            changed |= running.hosted.speak(&locale.language);
        }
        for opening in &mut self.opening {
            // An instance still opening speaks it on its first frame.
            opening.language = Some(locale.language.clone());
        }
        changed
    }

    /// The workspace `workspace`'s content moved, as this device's person reads it: the windows
    /// already running there serve the new reading on their next frame, and those still opening
    /// run with it from theirs. Whether any running instance changed.
    pub fn set_content(
        &mut self,
        workspace: &str,
        content: Option<&tilolang_tilo::content::WorkspaceContent>,
    ) -> bool {
        let mut changed = false;
        for running in &mut self.running {
            if running.hosted.spec().workspace != workspace {
                continue;
            }
            changed |= running.hosted.set_content(content.cloned());
        }
        for opening in &mut self.opening {
            match &mut opening.stage {
                Stage::Module {
                    request, sealed, ..
                } if request.workspace == workspace => {
                    sealed.content = content.cloned();
                }
                Stage::Joining { spec, .. } | Stage::Carried { spec, .. }
                    if spec.workspace == workspace =>
                {
                    spec.content = content.cloned();
                }
                Stage::Module { .. }
                | Stage::Joining { .. }
                | Stage::Carried { .. }
                | Stage::Moved => {}
            }
        }
        changed
    }

    /// The workspace `workspace`'s members moved: the windows already running there read them
    /// again through the store, and the views that name people run. Whether any instance runs
    /// there.
    pub fn members_moved(&mut self, workspace: &str) -> bool {
        let mut any = false;
        for running in &mut self.running {
            if running.hosted.spec().workspace != workspace {
                continue;
            }
            running.hosted.members_moved();
            any = true;
        }
        any
    }

    /// The instances running.
    pub fn instances(&self) -> impl Iterator<Item = &Hosted> {
        self.running.iter().map(|running| &running.hosted)
    }

    /// The instances running, to drive one.
    pub fn instances_mut(&mut self) -> impl Iterator<Item = &mut Hosted> {
        self.running.iter_mut().map(|running| &mut running.hosted)
    }

    /// How many instances are being opened.
    #[must_use]
    pub fn opening(&self) -> usize {
        self.opening.len()
    }

    /// Run `hosted`, until its window closes (`window` hangs up) or the host ends. It takes over
    /// each later build of its app as it arrives ([`Self::take_build`]).
    pub fn add(&mut self, hosted: Hosted, window: Option<Descriptor>) {
        let builds = self.builds.entry(hosted.spec().app.clone()).or_default();
        hosted.follow_builds(Arc::clone(builds));
        tracing::info!(
            app = hosted.spec().app,
            instance = hosted.spec().instance,
            "instance started"
        );
        self.running.push(Running {
            hosted,
            window,
            closed: false,
            turns: Vec::new(),
        });
    }

    /// The later builds of `app` its instances follow are `builds`: those `tilolang dev` publishes
    /// for a window without a session, which runs its instance in its own process.
    pub fn follow_builds(&mut self, app: &str, builds: Arc<LaterBuilds>) {
        self.builds.insert(app.to_owned(), builds);
    }

    /// A development session verified a later build of an app this host runs, and handed its
    /// module over the API in the immutable shared buffer `module`: every instance of the app
    /// takes it over, in place when it reads the state the one before wrote, else starting over
    /// on its data.
    ///
    /// # Errors
    /// The module does not read, or it is another app's.
    pub fn take_build(&mut self, build: &AppBuild, module: &Descriptor) -> Result<(), AdmitError> {
        let bundle = module_bundle(module, build.module_len)?;
        if bundle.meta.app != build.app {
            return Err(AdmitError::IdMismatch {
                launched: build.app.clone(),
                declared: bundle.meta.app,
            });
        }
        self.builds
            .entry(build.app.clone())
            .or_default()
            .hand_over(bundle);
        Ok(())
    }

    /// Open the instance the session handed over on the API: its module is read, its
    /// connection joins and its document is read off the host's loop, and it runs once all three
    /// are done ([`Self::turn`]).
    pub fn admit(&mut self, request: InstanceRequest, fds: InstanceFds) -> Result<(), AdmitError> {
        let window = match (request.shows, fds.window) {
            (Shows::View, Some(window)) => {
                Some(patch_connection(window).map_err(AdmitError::Window)?)
            }
            // The session draws nothing for it: it has no window to hand, and none to expect.
            (Shows::Nothing, _) => None,
            (Shows::View, None) => {
                return Err(AdmitError::Window(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "a window's instance arrived with no window connection",
                )));
            }
        };
        // The formats the session hands with any instance are the person's: the same for all of
        // them, so the last one said holds for the host, and the instances already running
        // write their times again if they changed.
        self.set_formats(request.formats);
        self.set_zone(request.zone.as_deref());
        let (sender, decoded) = std::sync::mpsc::channel();
        let (module, len, wake) = (fds.module, request.module_len, Arc::clone(&self.wake));
        let verdicts = match &fds.verdicts {
            None => Vec::new(),
            Some(fd) => sealed_json(fd, request.verdicts_len, "the device's verdicts")?,
        };
        let provided = match &fds.provided {
            None => Vec::new(),
            Some(fd) => sealed_json(fd, request.provided_len, "the provided packages")?,
        };
        let installed = match &fds.installed {
            None => std::collections::BTreeMap::new(),
            Some(fd) => sealed_json(fd, request.installed_len, "the installed apps")?,
        };
        let content = match &fds.workspace_content {
            None => None,
            Some(fd) => {
                let reading = sealed_bytes(fd, request.content_len, "the workspace's content")?;
                match serde_json::from_slice(&reading) {
                    Ok(content) => Some(content),
                    Err(error) => {
                        // The daemon made this JSON from its workspaces; one that does not read
                        // leaves the root as no limit and no refusal, and says why.
                        tracing::warn!(
                            %error,
                            "a workspace's content the daemon named does not read: this window \
                             reads no limit and no refusal"
                        );
                        None
                    }
                }
            }
        };
        let sealed = Sealed {
            verdicts,
            provided,
            installed,
            content,
        };
        let (app, instance) = (request.app.clone(), request.instance);
        let reveal = request.reveal.clone();
        let open = request.open.clone();
        let tools = tools_of(fds.tools, &request.workspace);
        std::thread::Builder::new()
            .name("tilolang-module".into())
            .spawn(move || {
                // Only an opening that already ended dropped the receiver: nobody waits on it.
                let _ = sender.send(module_bundle(&module, len));
                wake();
            })
            .map_err(AdmitError::Window)?;
        let chooser = chooser_of(fds.chooser);
        // The window that shows this instance answers its page's file inputs with this chooser;
        // the instance is named before its window connects, so it is kept by that name.
        #[cfg(feature = "app-launch")]
        if let Some(picker) = &chooser {
            crate::window::hosted::keep_page_picker(
                instance,
                std::sync::Arc::new(crate::window::hosted::SessionPicker(std::sync::Arc::clone(
                    picker,
                ))),
            );
        }
        self.opening.push(Opening {
            app,
            instance,
            stage: Stage::Module {
                request,
                broker: fds.broker,
                decoded,
                sealed,
            },
            window,
            identity: Some(fds.identity),
            origin: fds.origin,
            content: store_of(fds.content),
            chooser,
            clipboard: clipboard_of(fds.clipboard),
            tools,
            received: std::time::Instant::now(),
            received_epoch_us: tilo_clock::unix_now_ns() / 1_000,
            reached: Vec::new(),
            person_changed: false,
            language: None,
            reveal,
            open,
            early: Vec::new(),
        });
        Ok(())
    }

    /// Open the instance `spec` of `bundle` on `manager`, whose route it joins (or joined), with
    /// its window at the far end of `window`: it runs once the route is joined, waited for off
    /// the host's loop.
    pub fn open(
        &mut self,
        spec: Spec,
        bundle: Arc<Bundle>,
        manager: collaboration::CollaborationManager,
        window: PatchConnection,
    ) {
        self.opening.push(Opening {
            app: spec.app.clone(),
            instance: spec.instance,
            stage: Stage::Joining {
                spec,
                bundle,
                manager: Box::new(manager),
            },
            window: Some(window),
            identity: None,
            origin: None,
            content: None,
            chooser: None,
            clipboard: None,
            tools: None,
            received: std::time::Instant::now(),
            received_epoch_us: tilo_clock::unix_now_ns() / 1_000,
            reached: Vec::new(),
            person_changed: false,
            language: None,
            reveal: None,
            open: None,
            early: Vec::new(),
        });
    }

    /// The next step of `opening`, without waiting for anything.
    fn step(&self, opening: &mut Opening) -> Result<Step, AdmitError> {
        loop {
            match std::mem::replace(&mut opening.stage, Stage::Moved) {
                Stage::Module {
                    request,
                    broker,
                    decoded,
                    sealed,
                } => {
                    let bundle = match decoded.try_recv() {
                        Ok(bundle) => bundle?,
                        Err(TryRecvError::Empty) => {
                            opening.stage = Stage::Module {
                                request,
                                broker,
                                decoded,
                                sealed,
                            };
                            return Ok(Step::Waiting);
                        }
                        Err(TryRecvError::Disconnected) => {
                            return Err(AdmitError::Module("its reader ended".to_owned()));
                        }
                    };
                    opening.reached("module");
                    opening.stage =
                        self.join(request, broker, opening.identity.as_ref(), bundle, sealed)?;
                    opening.reached("joining");
                }
                Stage::Joining {
                    spec,
                    bundle,
                    mut manager,
                } => {
                    // Nothing is delivered on a route before it is joined: a request that does
                    // come is said, as nothing answers it. The rest waits for the instance.
                    arrived_early(&spec.app, manager.poll(), &mut opening.early);
                    if let Some(refused) = manager.join_refusal() {
                        return Err(AdmitError::Join(refused.to_owned()));
                    }
                    if manager.primary_route().is_none() {
                        if let collaboration::CollaborationState::Offline(reason) = manager.state()
                        {
                            return Err(AdmitError::Join(reason));
                        }
                        opening.stage = Stage::Joining {
                            spec,
                            bundle,
                            manager,
                        };
                        return Ok(Step::Waiting);
                    }
                    opening.reached("joined");
                    return self.run(opening, spec, bundle, Joined::Broker(manager));
                }
                Stage::Carried { spec, bundle, line } => {
                    return self.run(opening, spec, bundle, Joined::Carried(line));
                }
                Stage::Moved => return Ok(Step::Waiting),
            }
        }
    }

    /// Join the route of the instance `request` on its connection `broker`: the manager joins in
    /// its background, and the host is woken as it does.
    fn join(
        &self,
        request: InstanceRequest,
        broker: Descriptor,
        identity: Option<&Descriptor>,
        bundle: Bundle,
        Sealed {
            verdicts,
            provided,
            installed,
            content,
        }: Sealed,
    ) -> Result<Stage, AdmitError> {
        if bundle.meta.app != request.app {
            return Err(AdmitError::IdMismatch {
                launched: request.app,
                declared: bundle.meta.app,
            });
        }
        check_page_resume(&request, &bundle.meta)?;
        let workspace = uuid::Uuid::parse_str(&request.workspace)
            .map_err(|_| AdmitError::Workspace(request.workspace.clone()))?;
        let identity =
            identity.ok_or_else(|| AdmitError::Join("no identity connection".to_owned()))?;
        if bundle.meta.keeps_own_resources()
            && collab_types::person_workspace_of(&request.person).is_none()
        {
            return Err(AdmitError::Join(
                "this app keeps its records in the person's own workspace".into(),
            ));
        }
        let route = route_of(&bundle.meta, workspace, &request.person);
        // A window asked for a document: its instance opens the one its route names, and only that
        // one is what it was asked for.
        if let Some(asked) = request.document.as_deref()
            && !opens_document(&route, asked)
        {
            return Err(AdmitError::OtherResource {
                app: request.app,
                asked: asked.to_owned(),
            });
        }
        let carried = request.carried;
        if carried && !bundle.meta.keeps_own_resources() {
            return Err(AdmitError::Join(
                "only an app that keeps its records in the person's own workspace runs carried"
                    .into(),
            ));
        }
        let spec = Spec {
            installed,
            provided,
            verdicts,
            language: request.language,
            content,
            shows: request.shows,
            page: request.page,
            link_home: request.link_home.as_deref().and_then(|home| {
                match serde_json::from_str(home) {
                    Ok(home) => Some(home),
                    Err(error) => {
                        // The session made this JSON; one that does not read leaves the
                        // window's links refused, which the session's log says why.
                        tracing::warn!(
                            %error,
                            "a workspace's page the session named does not read: this \
                             window's resources have no link"
                        );
                        None
                    }
                }
            }),
            ..Spec::new(
                request.app,
                request.workspace,
                request.instance,
                request.person,
            )
        };
        let bundle = Arc::new(bundle);
        if carried {
            return Ok(Stage::Carried {
                spec,
                bundle,
                line: broker,
            });
        }
        let _scope = self.scope.enter();
        let manager = collaboration::CollaborationManager::join_instance(
            &collab_types::document::ResourceType::new(bundle.meta.resource_type()),
            broker,
            identity,
            route,
        )
        .map_err(|error| AdmitError::Join(format!("{error:?}")))?;
        Ok(Stage::Joining {
            spec,
            bundle,
            manager: Box::new(manager),
        })
    }

    /// The instance, its route joined: run it over the workspace's store. A carried instance
    /// joined nothing: it runs over a store in this process's memory, which its line fills with
    /// what its person's devices answer.
    fn run(
        &self,
        opening: &mut Opening,
        spec: Spec,
        bundle: Arc<Bundle>,
        joined: Joined,
    ) -> Result<Step, AdmitError> {
        // Receivers decide each change against the app's surface: its package's own, as the
        // launcher names it for a launched app.
        let surface = bundle
            .surface()
            .map_err(|error| AdmitError::Module(error.to_string()))?;
        collab_types::app_surface::register_package(&bundle.meta.app, &surface);
        opening.reached("surface");
        // The documents the route names: the app's own, or those of the id it had before, kept
        // where that app kept them. The changes made there name the app's surface too.
        let route = match &joined {
            Joined::Broker(manager) => manager.primary_route().map(|joined| joined.route().clone()),
            Joined::Carried(_) => {
                let workspace = uuid::Uuid::parse_str(&spec.workspace)
                    .map_err(|_| AdmitError::Workspace(spec.workspace.clone()))?;
                Some(route_of(&bundle.meta, workspace, &spec.person))
            }
        };
        let records = route
            .as_ref()
            .map_or_else(|| spec.app.clone(), |route| route.app_id.clone());
        if records != bundle.meta.app {
            collab_types::app_surface::register_package(&records, &surface);
        }
        // The device's files travel with the instance as its own store and the person's chooser,
        // opened by the session for the app in its workspace.
        let kept = Kept {
            content: opening.content.take(),
            chooser: opening.chooser.take(),
            clipboard: opening.clipboard.take(),
            thumbnails: Some(Arc::clone(&self.thumbnails)),
            tools: opening.tools.take(),
            // A launched app asks the process's own engines: the linked ones and those its
            // runtime bundle loads.
            engine: None,
            presence: None,
        };
        let _scope = self.scope.enter();
        let (connection, store, carried) = self.connected(&spec, joined, route)?;
        opening.reached("connection");
        // A window's instance draws and hears its window; one that shows nothing sends its
        // patches nowhere and hears nothing.
        let (transport, watched): (Box<dyn tilo_render_protocol::patch::Transport>, _) = match spec
            .shows
        {
            Shows::View => {
                let window = opening
                    .window
                    .take()
                    .ok_or_else(|| AdmitError::Join("its window is gone".to_owned()))?;
                let (transport, watched) = patch_transport(window).map_err(AdmitError::Window)?;
                (transport, Some(watched))
            }
            Shows::Nothing => (Box::new(hosted::NoView), None),
        };
        opening.reached("transport");
        let content = instance_content(&kept, &spec.workspace);
        let mut hosted = Hosted::new(
            spec,
            connection,
            (store, content),
            bundle,
            &kept,
            transport,
            (&self.phrases, &self.formats),
            Arc::clone(&self.wake),
        );
        opening.reached("hosted");
        hosted.arrived_early(std::mem::take(&mut opening.early));
        if opening.person_changed {
            hosted.person_changed();
            opening.person_changed = false;
        }
        if let Some(language) = opening.language.take() {
            hosted.speak(&language);
        }
        // A carried instance signs nothing here: what it writes goes to its person's devices as
        // calls they sign in their browser.
        let mut hosted = match (opening.identity.take(), carried) {
            (_, Some((line, held))) => hosted.carried_over(line, held),
            (Some(identity), None) => hosted.holding_identity(identity),
            (None, None) => hosted,
        };
        opening.reached("identity");
        // What a window was asked to show: an instance that shows nothing opens on nothing.
        if hosted.spec().shows == Shows::View {
            // A resume's reveal was checked against its item before joining.
            // An ordinary reveal can create a related page, so skip it here.
            if !matches!(opening.open, Some(OpenRequest::ResumePage { .. }))
                && let Some(anchor) = opening.reveal.take()
            {
                hosted.reveal(anchor);
            }
            // What the app was opened with, which its package's actions take once the window's
            // surface is published: a file's action, or `open-link` with the link.
            match opening.open.take() {
                Some(OpenRequest::File(file)) => {
                    hosted.open_file(file);
                }
                Some(OpenRequest::Uri(link)) => {
                    hosted.open_link(link);
                }
                Some(OpenRequest::ResumePage { item }) => hosted.resume_page(item)?,
                None => {}
            }
        }
        opening.reached("opening");
        self.attach_origin(opening, &mut hosted)?;
        opening.reached("opened");
        // A host with nothing to draw is open for its callers the moment it is admitted: it
        // offers what it publishes before its first frame runs, so the call that started it
        // answers as soon as it is open rather than once that frame settles. A window's opener
        // runs the first half of its frame here too, so the actions its open document carries
        // are offered with the window's first frame rather than after it.
        hosted.offer();
        opening.say_opened();
        Ok(Step::Open(Box::new(hosted), watched))
    }

    /// The connection and store an instance runs over, as it `joined`: the route's, or for a
    /// carried instance on `route`, a store in this process's memory and its line.
    fn connected(
        &self,
        spec: &Spec,
        joined: Joined,
        route: Option<collaboration::RouteSpec>,
    ) -> Result<Connected, AdmitError> {
        match joined {
            Joined::Broker(manager) => {
                let connection = connection::Connection::new(*manager).map_err(AdmitError::Open)?;
                let store = tilolang_tilo::resources::ResourceStore::new(Rc::new(
                    connection.port(self.arrived.clone()),
                ));
                Ok((connection, store, None))
            }
            Joined::Carried(line) => {
                let route = route.ok_or_else(|| AdmitError::Workspace(spec.workspace.clone()))?;
                let held = Rc::new(
                    tilolang_tilo::resources::LocalPort::in_memory().named(spec.app.clone()),
                );
                let store = tilolang_tilo::resources::ResourceStore::new(
                    Rc::clone(&held) as Rc<dyn tilolang_tilo::resources::Port>
                );
                #[cfg(unix)]
                let line = stream_of(line);
                #[cfg(windows)]
                let line = stream_of(line).map_err(AdmitError::Window)?;
                let line = shell_page::Line::over(line, Arc::clone(&self.wake))
                    .map_err(AdmitError::Window)?;
                Ok((
                    connection::Connection::local(route),
                    store,
                    Some((line, held)),
                ))
            }
        }
    }

    fn attach_origin(&self, opening: &mut Opening, hosted: &mut Hosted) -> Result<(), AdmitError> {
        // Its types with an outside service's resources as origin are kept in step through the
        // app's connector, which holds the network and the credentials this process has none of.
        // Which service is the package's own: a type names it (`origin: imap.message`), and the
        // service's crate registered the client of its connector.
        let Some(origin) = opening.origin.take() else {
            return Ok(());
        };
        let meta = &hosted.bundle().meta;
        if let Some(name) = tilolang_tilo::origin::connected_origin(meta) {
            #[cfg(unix)]
            let origin =
                tilolang_tilo::origin::remote(&name, stream_of(origin), Arc::clone(&self.wake));
            #[cfg(windows)]
            let origin = stream_of(origin)
                .map_err(|error| error.to_string())
                .and_then(|origin| {
                    tilolang_tilo::origin::remote(&name, origin, Arc::clone(&self.wake))
                });
            let origin = origin
                .map_err(|error| AdmitError::Join(format!("its {name} connector: {error}")))?;
            hosted.add_origin(origin);
            return Ok(());
        }
        if meta.connections.is_empty() {
            // Handed a connector, yet its types hold no service this build reaches and it keeps
            // no held connections: say which service it holds rather than take it for either.
            let held: Vec<&str> = meta
                .types
                .iter()
                .filter_map(|t| t.origin.as_deref()?.split('.').next())
                .collect();
            return Err(AdmitError::Join(format!(
                "this build reaches no connector of the services its types hold ({})",
                held.join(", ")
            )));
        }
        // A package whose types hold no outside service's records keeps held connections there
        // instead (`connections: ["lsp"]`): its `connection.*` reach them, and what they say is
        // pushed to the instance.
        #[cfg(unix)]
        let stream = Ok::<_, String>(stream_of(origin));
        #[cfg(windows)]
        let stream = stream_of(origin).map_err(|error| error.to_string());
        let client = stream
            .and_then(|stream| {
                tilolang_tilo::held::Client::over(stream).map_err(|error| error.to_string())
            })
            .map_err(|error| AdmitError::Join(format!("its held connections: {error}")))?;
        hosted.hold(tilolang_tilo::held::Connections {
            client,
            wake: Arc::clone(&self.wake),
        });
        Ok(())
    }

    /// Take the openings a step further: those done run, those that failed end, and those whose
    /// window closed meanwhile end too.
    fn advance(&mut self) -> bool {
        if self.opening.is_empty() {
            return false;
        }
        let mut changed = false;
        let mut opening = std::mem::take(&mut self.opening);
        let mut started = Vec::new();
        let mut ended = Vec::new();
        opening.retain_mut(|open| {
            if open.window.as_ref().is_some_and(opening_closed) {
                tracing::info!(
                    app = open.app,
                    "an instance's window closed before it opened"
                );
                ended.push(open.instance);
                changed = true;
                return false;
            }
            match self.step(open) {
                Ok(Step::Waiting) => true,
                Ok(Step::Open(hosted, watched)) => {
                    started.push((*hosted, watched));
                    false
                }
                Err(error) => {
                    tracing::error!(app = open.app, %error, "an instance did not start");
                    if let Some(window) = open.window.take() {
                        not_started(window, error.to_string());
                    }
                    ended.push(open.instance);
                    changed = true;
                    false
                }
            }
        });
        self.opening = opening;
        self.ended.extend(ended);
        for (hosted, watched) in started {
            changed = true;
            self.add(hosted, watched);
        }
        changed
    }

    /// Stop the job `job` if it is one whose work is an app's own action, run here: it ends after
    /// the batch it runs now. False when no instance here runs it, and the job is an engine's.
    pub fn cancel_step_job(&mut self, job: &str) -> bool {
        self.running
            .iter()
            .any(|running| running.hosted.cancel_step_job(job))
    }

    /// The running instances' window connections, to wait on: what one sends is its instance's
    /// next frame's, and one closing ends its instance. An instance that shows nothing has none.
    pub fn windows(&self) -> impl Iterator<Item = &Descriptor> {
        self.running
            .iter()
            .filter_map(|running| running.window.as_ref())
    }

    /// The window connections of the instances being opened, to wait on for closing only: what
    /// one sends stays in it until its instance runs, and one closing ends its opening.
    pub fn opening_windows(&self) -> impl Iterator<Item = &PatchConnection> {
        self.opening.iter().filter_map(|open| open.window.as_ref())
    }

    /// A new window on an item a live engine already serves asks for another document
    /// of that page. Resolve it here, where the identity, the actual engine and the
    /// window connection are all known. Recheck it while the device's answer is pending.
    fn resolve_page_sources(&mut self) {
        let mut starts = Vec::new();
        for (index, window) in self.running.iter().enumerate() {
            let Some(item) = window.hosted.opening_page() else {
                continue;
            };
            let spec = window.hosted.spec();
            let source = self.running.iter().find(|other| {
                let from = other.hosted.spec();
                from.instance != spec.instance
                    && from.app == spec.app
                    && from.workspace == spec.workspace
                    && from.person == spec.person
                    && other.hosted.instance().page_resource().as_deref() == Some(item)
            });
            let state = match source {
                None => hosted::PageSource::Unopened,
                Some(other)
                    if other.closed
                        || other.hosted.page_connection_ended()
                        || other.hosted.instance().resuming_page()
                        || other.window.as_ref().is_none_or(window_closed) =>
                {
                    hosted::PageSource::Closed
                }
                Some(_) => hosted::PageSource::Live,
            };
            starts.push((index, state));
        }
        for (index, state) in starts {
            if let Some(window) = self.running.get_mut(index) {
                window.hosted.page_source(state);
            }
        }
    }

    /// One frame of every instance; an instance whose window closed ends, its document written
    /// first; an instance being opened goes as far as it can without waiting. Whether anything
    /// changed.
    pub fn turn(&mut self) -> bool {
        let mut changed = self.advance();
        self.resolve_page_sources();
        let _scope = self.scope.enter();
        for running in &mut self.running {
            // A pending handover that already hung up never owned the page.
            // Discard any acknowledgment and input still queued on that socket.
            if running.hosted.instance().resuming_page()
                && running.window.as_ref().is_some_and(window_closed)
            {
                continue;
            }
            let early = running.turns.len() < EARLY_TURNS;
            let (began_epoch_us, began) =
                (tilo_clock::unix_now_ns() / 1_000, std::time::Instant::now());
            // An early turn's named scopes are observed too, so its line says which of the
            // app's own steps (a view opened, a read answered) its time went to.
            let observed = early && tilo_actions::profiling::begin_live();
            let turned = running.turn();
            changed |= turned;
            if early {
                let mut scopes = if observed {
                    tilo_actions::profiling::take_live()
                } else {
                    Vec::new()
                };
                scopes.sort_by_key(|scope| std::cmp::Reverse(scope.elapsed_ns));
                let scopes: Vec<String> = scopes
                    .iter()
                    .take(10)
                    .map(|scope| {
                        format!(
                            "{}={}x{}",
                            scope.phase,
                            scope.elapsed_ns / 1_000,
                            scope.calls
                        )
                    })
                    .collect();
                // `began@took:changed[steps|scopes]`, in microseconds.
                running.turns.push(format!(
                    "{began_epoch_us}@{}:{turned}[{}|{}]",
                    began.elapsed().as_micros(),
                    running.hosted.turn_steps(),
                    scopes.join(","),
                ));
                // Said again as each turn that changed something ends, the turns so far: an open
                // whose view is drawn by its second turn may run no sixth before it is looked at.
                if turned || running.turns.len() == EARLY_TURNS {
                    tracing::info!(
                        target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
                        app = running.hosted.spec().app,
                        instance = running.hosted.spec().instance,
                        turns = running.turns.join(";"),
                        "a tilolang instance ran its first turns"
                    );
                }
            }
        }
        let before = self.running.len();
        let ended = &mut self.ended;
        self.running.retain_mut(|running| {
            // The broker cannot reconnect this instance. Drop both patch
            // descriptors so the retained window can take a new connection.
            // The window itself is still open, so no closed action runs.
            if running.hosted.page_connection_ended() {
                ended.push(running.hosted.spec().instance);
                return false;
            }
            // A required package did not load or the retained page could not be verified.
            let refused = running.hosted.instance().refused();
            if let Some(refused) = &refused
                && !running.closed
            {
                tracing::error!(
                    app = running.hosted.spec().app,
                    instance = running.hosted.spec().instance,
                    %refused,
                    "instance ended: its opening was refused"
                );
                running.hosted.window_closed();
                running.hosted.flush();
                running.window = None;
                running.closed = true;
            }
            if running.window.as_ref().is_some_and(window_closed) {
                running.hosted.window_closed();
                running.hosted.flush();
                running.window = None;
                running.closed = true;
            }
            // A press the person made there may still wait on a call it made (another app's
            // action, a device's step they are asked about): its run goes on to the end, as it
            // would with the window open. The same holds for the app's own batches and their
            // final callback. A refused instance has no run to wait for.
            let ends = running.closed && (refused.is_some() || !running.hosted.waits_on_calls());
            if ends {
                if refused.is_none() {
                    tracing::info!(
                        app = running.hosted.spec().app,
                        instance = running.hosted.spec().instance,
                        "instance ended: its window closed"
                    );
                }
                ended.push(running.hosted.spec().instance);
            }
            !ends
        });
        changed || self.running.len() != before
    }

    /// The host checks its other sources of work between batches, even when no view rests.
    #[must_use]
    pub fn step_jobs_waiting(&self) -> bool {
        self.instances().any(Hosted::step_jobs_waiting)
    }

    /// How long until some instance shows something else with nothing arriving
    /// ([`Hosted::wakes_in`]): the host's wait ends then, and that turn runs the views again.
    /// `None` when none waits: the host waits for nothing but its descriptors.
    #[must_use]
    pub fn wakes_in(&self) -> Option<std::time::Duration> {
        self.instances().filter_map(Hosted::wakes_in).min()
    }

    /// The windows whose instances ended since this was last asked: closed, or never opened.
    pub fn take_ended(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.ended)
    }

    /// What each instance plays now, when it moved since the last turn said it: the system's
    /// media controls show it, and a media key reaches it. `None` for an instance that plays
    /// nothing.
    pub fn take_media(&mut self) -> Vec<(u64, Option<runtime_portal::process_link::MediaView>)> {
        let mut said = Vec::new();
        for running in &mut self.running {
            if let Some(view) = running.hosted.media() {
                said.push((running.hosted.spec().instance, view));
            }
        }
        said
    }

    /// Run the media control `command` as the Playback's own action on the instance `instance`:
    /// what the desktop's media keys, its now-playing surface and a script ask.
    pub fn media_command(
        &mut self,
        instance: u64,
        command: runtime_portal::process_link::MediaCommand,
    ) {
        let Some(running) = self
            .running
            .iter_mut()
            .find(|running| running.hosted.spec().instance == instance)
        else {
            tracing::warn!(instance, "a media control reached no instance");
            return;
        };
        if let Err(error) = running.hosted.run_media_command(command) {
            tracing::warn!(instance, %error, "a media control did not run");
        }
    }

    /// Show `anchor` in the window `instance`, as a search hit's `open` shows it: the place in
    /// its document a hit inside it names.
    pub fn reveal(&mut self, instance: u64, anchor: String) {
        let Some(running) = self
            .running
            .iter_mut()
            .find(|running| running.hosted.spec().instance == instance)
        else {
            tracing::warn!(instance, "a reveal reached no instance");
            return;
        };
        running.hosted.reveal(anchor);
    }

    /// Whether the host runs no instance and opens none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.running.is_empty() && self.opening.is_empty() && self.task.is_none()
    }

    /// Whether the host owes work of its own: an instance being opened, or a window with a frame
    /// coming. A host that owes none draws nothing more until something reaches it — its api, a
    /// window, or a wake — so a frame taken then is the same frame the next one would be.
    #[must_use]
    pub fn owes_work(&self) -> bool {
        !self.opening.is_empty()
            || self
                .running
                .iter()
                .any(|running| running.hosted.owes_a_frame())
    }

    /// What [`Self::owes_work`] owes, in words: each app whose instance is opening, and each
    /// window whose frame is coming. What a caller that waited longer than it may says of the
    /// host it left.
    #[must_use]
    pub fn owed(&self) -> Vec<String> {
        let mut owed: Vec<String> = self
            .opening
            .iter()
            .map(|opening| format!("{} opening", opening.app))
            .collect();
        for running in &self.running {
            if running.hosted.owes_a_frame() {
                owed.push(format!(
                    "a frame for {}",
                    running.hosted.connection().route().app_id
                ));
            }
        }
        owed
    }
}

/// Say each request in `events`, which reached the instance of `app` before its route was
/// joined: nothing answers it. The rest is kept in `kept`, for the instance once it runs.
fn arrived_early(
    app: &str,
    events: Vec<collaboration::CollabEvent>,
    kept: &mut Vec<collaboration::CollabEvent>,
) {
    for early in events {
        if matches!(
            early,
            collaboration::CollabEvent::Invocation { .. }
                | collaboration::CollabEvent::Handoff { .. }
        ) {
            tracing::warn!(
                app,
                event = ?early,
                "a request reached an instance before its route was joined"
            );
        } else {
            kept.push(early);
        }
    }
}

/// The JSON `what` the daemon sealed beside the instance in `fd`, `len` bytes of it: made from
/// its own decisions and registry, so one that does not read is a daemon and a process of
/// different builds, which never run together.
fn sealed_json<T: serde::de::DeserializeOwned>(
    fd: &Descriptor,
    len: u64,
    what: &str,
) -> Result<T, AdmitError> {
    let bytes = sealed_bytes(fd, len, what)?;
    serde_json::from_slice(&bytes).map_err(|error| AdmitError::Module(format!("{what}: {error}")))
}

/// The bytes `what` the daemon sealed beside the instance in `fd`, `len` bytes of them: what a
/// reading the daemon made is read as, before it is parsed. The host of an app's own process
/// reads a workspace's content through it too, so it is public to the binary that runs the host.
pub fn sealed_bytes(fd: &Descriptor, len: u64, what: &str) -> Result<Vec<u8>, AdmitError> {
    let error = |error: &dyn std::fmt::Display| AdmitError::Module(format!("{what}: {error}"));
    let len = usize::try_from(len).map_err(|e| error(&e))?;
    let mapping = tilo_shm::Mapping::map_sealed(fd, true, len, len).map_err(|e| error(&e))?;
    mapping
        .get(0, len)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| error(&"shorter than they say"))
}

/// The bundle the immutable shared buffer `fd` holds, `len` bytes of it.
fn module_bundle(fd: &Descriptor, len: u64) -> Result<Bundle, AdmitError> {
    let module_error = |error: &dyn std::fmt::Display| AdmitError::Module(error.to_string());
    let len = usize::try_from(len).map_err(|error| module_error(&error))?;
    let mapping =
        tilo_shm::Mapping::map_sealed(fd, true, len, len).map_err(|error| module_error(&error))?;
    let bytes = mapping
        .get(0, len)
        .ok_or_else(|| AdmitError::Module("the module is shorter than it says".to_owned()))?;
    let module = Module::decode(bytes).map_err(|error| module_error(&error))?;
    adopt_compiled(&module);
    Bundle::from_parts(module.wasm, module.ids, &module.imports)
        .map_err(|error| module_error(&error))
}

/// Take the machine code the device daemon compiled for each part, before the module is
/// loaded: from then on the part runs compiled. An entry that is not the one made for its
/// part, or that this build cannot deserialize, is refused and the part runs on the
/// interpreter; nothing is compiled here.
fn adopt_compiled(module: &Module) {
    let parts = std::iter::once(&module.wasm).chain(module.imports.iter());
    for (part, entry) in parts.zip(&module.compiled) {
        // A part the daemon could not compile has no entry: it runs on the interpreter.
        if entry.is_empty() {
            continue;
        }
        if let Err(why) = tilolang_tilo::runtime::engine::adopt_precompiled(part, entry) {
            tracing::warn!(
                %why,
                "a compiled module the daemon made was not used: the module runs on the interpreter"
            );
        }
    }
}

/// Whether a running instance's window let go of its patch connection.
fn window_closed(window: &Descriptor) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd as _;
        hung_up(window.as_fd())
    }
    #[cfg(windows)]
    {
        window.stream().is_ok_and(tilo_socket::Stream::hung_up)
    }
}

/// Whether the window of an instance being opened let go of its patch connection.
fn opening_closed(window: &PatchConnection) -> bool {
    #[cfg(unix)]
    {
        hung_up(std::os::fd::AsFd::as_fd(window))
    }
    #[cfg(windows)]
    {
        window.hung_up()
    }
}

/// Whether the peer of the socket `fd` hung up.
#[cfg(unix)]
fn hung_up(fd: std::os::fd::BorrowedFd<'_>) -> bool {
    use std::os::fd::AsRawFd as _;
    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: one initialized pollfd naming an owned descriptor; a zero timeout makes it a
    // nonblocking query.
    let ready = unsafe { libc::poll(&raw mut poll, 1, 0) };
    if ready > 0 && poll.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return true;
    }
    // A channel on macOS is a datagram pair, whose peer's close `poll` does not report as a
    // hang-up: the close disconnects it instead.
    #[cfg(not(target_os = "linux"))]
    {
        // SAFETY: zeroed storage is a valid `sockaddr_storage`.
        let mut peer: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
        let mut len = libc::socklen_t::try_from(size_of::<libc::sockaddr_storage>())
            .unwrap_or(libc::socklen_t::MAX);
        // SAFETY: `peer` is writable for `len` bytes, and `len` says so.
        let named = unsafe {
            libc::getpeername(
                fd.as_raw_fd(),
                (&raw mut peer).cast::<libc::sockaddr>(),
                &raw mut len,
            )
        };
        if named != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOTCONN) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A package whose types hold a kind of the service `origin`.
    #[cfg(unix)]
    fn holding(origin: &str) -> tilolang_tilo::tilolang::meta::PackageMeta {
        tilolang_tilo::tilolang::meta::PackageMeta {
            app: "so.tilo.held".into(),
            types: vec![
                tilolang_tilo::tilolang::meta::TypeMeta {
                    origin: Some("file.entry".into()),
                    ..Default::default()
                },
                tilolang_tilo::tilolang::meta::TypeMeta {
                    origin: Some(format!("{origin}.item")),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    /// An instance whose types hold an outside service's resources is handed its app's connector,
    /// and the host makes the service's client of it: any service whose crate registered a client,
    /// one no list in this host names among them, so a hosted Mail, Calendar, Tube or Music opens
    /// rather than taking its connector for held connections.
    #[cfg(unix)]
    #[test]
    fn a_host_reaches_the_connector_of_any_service_an_instance_holds() {
        const CLIENT: &tilolang_tilo::origin::Remote =
            &|_stream, _wake| Err("the far end is this test's".to_owned());
        let wake: Waker = Arc::new(|| {});
        let _host = TilolangProcess::new(Arc::clone(&wake));
        tilolang_tilo::origin::register_remote("elsewhere", CLIENT);
        let mut linked = vec!["imap", "elsewhere"];
        if cfg!(feature = "app-launch") {
            linked.extend(["caldav", "youtube", "music"]);
        }
        for name in linked {
            let meta = holding(name);
            assert_eq!(
                tilolang_tilo::origin::connected_origin(&meta).as_deref(),
                Some(name),
                "the {name} connector is not the one its instance reaches"
            );
            let (ours, _connector) = std::os::unix::net::UnixStream::pair().unwrap();
            let handed: Descriptor = std::os::fd::OwnedFd::from(ours);
            let reached = tilolang_tilo::origin::remote(name, stream_of(handed), Arc::clone(&wake));
            if name == "elsewhere" {
                assert_eq!(reached.err().as_deref(), Some("the far end is this test's"));
            } else if let Err(error) = reached {
                panic!("the {name} origin's connector is not reached: {error}");
            }
        }
        // A service no crate registered a client of has no connector here, and kinds the system
        // writes itself never had one.
        assert_eq!(
            tilolang_tilo::origin::connected_origin(&holding("nowhere")),
            None
        );
    }

    #[test]
    fn views_open_in_the_persons_workspace_with_the_workspace_as_context() {
        let source = r#"
app so.tilo.lang.views "Views" (resources: .own)

type Views { title: Text }
root Views
default view saved_views for Views

view saved_views(v: Views) {
    ui.Text(v.title)
}
"#;
        let ids = tilolang_tilo::tilolang::IdsLock::default();
        let package = tilolang_tilo::tilolang::compile_package(source, &ids, &[])
            .expect("a package with its records in each member's own workspace")
            .meta;
        let a = uuid::Uuid::from_u128(7);
        let b = uuid::Uuid::from_u128(8);
        let ada = "ad".repeat(32);
        let bo = "b0".repeat(32);
        let route = route_of(&package, a, &ada);
        let document = route.document.as_deref().unwrap();
        assert_eq!(
            route.cluster_id,
            collab_types::person_workspace_of(&ada).unwrap()
        );
        assert_ne!(route.cluster_id, a);
        assert_eq!(collab_types::person_document_context(document), Some(a));
        assert_eq!(
            collab_types::person_resource_type(document),
            Some("tl.so.tilo.lang.views")
        );
        assert_eq!(route_of(&package, b, &ada).cluster_id, route.cluster_id);
        assert_ne!(route_of(&package, b, &ada).document, route.document);
        assert_ne!(route_of(&package, a, &bo).cluster_id, route.cluster_id);
    }

    /// A window asked for the workspace's document, or a member's own, opens on an instance whose
    /// route names that document, and on no other.
    #[test]
    fn an_instance_opens_only_the_document_its_route_names() {
        let workspace = uuid::Uuid::from_u128(7);
        let own = collab_types::document::DocumentId::for_file_document(uuid::Uuid::from_u128(9));
        let workspaces = collaboration::RouteSpec::app("so.tilo.notes", workspace);
        let owns = collaboration::RouteSpec::document("so.tilo.notes", workspace, own.route());
        assert!(opens_document(&owns, own.as_str()));
        assert!(
            !opens_document(&workspaces, own.as_str()),
            "the workspace's document is never named: a launch that names one names another"
        );
        let other =
            collab_types::document::DocumentId::for_file_document(uuid::Uuid::from_u128(10));
        assert!(!opens_document(&owns, other.as_str()));
        assert!(!opens_document(&owns, "not a document"));
        // Naming nothing names no document: not the workspace's, whose route names none, by the
        // empty name or by the key its ownership keeps it under, and not a member's own.
        let primary = collab_types::document::DocumentId::package_primary();
        for unnamed in ["", primary.as_str()] {
            assert!(
                !opens_document(&workspaces, unnamed),
                "`{unnamed}` opened the workspace's document"
            );
            assert!(
                !opens_document(&owns, unnamed),
                "`{unnamed}` opened a member's own document"
            );
        }
    }
}
