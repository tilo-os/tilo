//! Starting the desktop's surface apps as processes of their own.
//! The bar, the shell, the panels and the sheets are ordinary apps, and the session runs each in a
//! process of its own: it hands the app one end of a socket it trusts
//! ([`Compositor::connect_trusted_client`]) and names the layer surface its window is to become in
//! its environment. What the app draws reaches the compositor as a client's buffer, shown and given
//! input like any other client's; nothing of the app runs in the session.
//! A surface is still an app that does things, so it is also handed one end of an actions socket:
//! on it the session answers the actions it publishes ([`ActionApi`]) and asks the surface to run
//! one of its own, both as [`RemoteActionMessage`]s of the protocol every app speaks to its host.
//! Beside them go the two a desktop window says and hears on its `shell-ui` connection about the
//! controls it shows by name, which a surface app's window, placed by the session itself, has no
//! such connection for: the app lists its window's controls
//! ([`FloatingSurfaceClientMessage::WindowTargets`]) and the session presses one
//! ([`FloatingSurfaceHostMessage::PressTarget`]), so its window is published as every other window
//! is ([`SurfaceWindow`]). Those are the only messages: what a surface shows it reads from the
//! resources it holds, and what was done is said in actions.
//!
//! [`Compositor::connect_trusted_client`]: tilo_compositor::Compositor::connect_trusted_client

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Instant;

use ::collaboration::ActionDescriptor;
use tilo_actions::InvocationUpdate;
use tilo_actions::outcome::InvocationId;
use tilo_actions::remote::{
    ActionCallError, CataloguePage, CatalogueQuery, CatalogueRow, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, ReceiptStatus, RemoteActionFrame,
    RemoteActionMessage, RemoteActionTarget,
};
use tilo_compositor::Compositor;
use tilo_session_core::surface::handled_press;
use tilo_session_core::surfaces::{Look, Published};
use tilo_ui_base::host_operation::ResourceOperationStart;
use tilo_ui_base::{
    surface_services::ACTIONS_FD_ENV, surface_services::APP_ID_ENV, surface_services::SOCKET_ENV,
    surface_services::WORKSPACE_ENV,
};
use ui::floating_surface::{FloatingSurfaceClientMessage, FloatingSurfaceHostMessage};
use ui::surface_peer::FRAMING;
use ui::window_targets::{TargetAction, WindowControl, WindowTarget};

/// Where on an output a surface app's window stands, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// Below the shell's own content: a wallpaper or a stand-in background.
    Background,
    /// Below every window, above the background.
    Bottom,
    /// Above the windows, below the overlays.
    Top,
    /// Above everything, including a fullscreen window.
    Overlay,
}

impl Layer {
    const fn name(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Overlay => "overlay",
        }
    }
}

/// Which edges of the output a surface app's window is pinned to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Anchor(u8);

impl Anchor {
    /// The top edge.
    pub const TOP: Self = Self(1);
    /// The bottom edge.
    pub const BOTTOM: Self = Self(1 << 1);
    /// The left edge.
    pub const LEFT: Self = Self(1 << 2);
    /// The right edge.
    pub const RIGHT: Self = Self(1 << 3);

    /// Whether none of the edges is pinned: the surface says its own size and place itself.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The edges, as the app reads them.
    #[must_use]
    pub fn names(self) -> String {
        const ALL: [(Anchor, &str); 4] = [
            (Anchor::TOP, "top"),
            (Anchor::BOTTOM, "bottom"),
            (Anchor::LEFT, "left"),
            (Anchor::RIGHT, "right"),
        ];
        let names: Vec<&str> = ALL
            .into_iter()
            .filter(|(edge, _)| self.0 & edge.0 != 0)
            .map(|(_, name)| name)
            .collect();
        if names.is_empty() {
            String::from("none")
        } else {
            names.join(",")
        }
    }
}

impl std::ops::BitOr for Anchor {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Whether a surface app's window takes the keyboard, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keyboard {
    /// Never: the window takes the pointer only (the bar, the shell).
    #[default]
    None,
    /// When the person clicks it (a panel with a field in it).
    OnDemand,
    /// Always: the surface is the session's keyboard focus.
    Exclusive,
}

impl Keyboard {
    const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::OnDemand => "on-demand",
            Self::Exclusive => "exclusive",
        }
    }
}

/// One surface app, and the layer surface the session makes its window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surface {
    /// What the session calls it: its name in logs and its key when it stops.
    pub name: String,
    /// The app it is started as: what the broker admits its connection to the session's services
    /// by, and what its own actions are published under.
    pub app_id: String,
    /// The program to start.
    pub program: PathBuf,
    /// Where its window stands on the output.
    pub layer: Layer,
    /// The kind of surface it is, as the compositor and a person's tools name it (`tilo-bar`,
    /// `tilo-shell` , …).
    pub namespace: String,
    /// The edges it is pinned to.
    pub anchor: Anchor,
    /// Its size in logical pixels; a side pinned to two edges takes the room between them, so 0
    /// means "all of it".
    pub size: (u32, u32),
    /// The margin from each edge it is pinned to, in logical pixels: top, right, bottom, left.
    pub margin: (i32, i32, i32, i32),
    /// The band along the output edge the desktop leaves free for it;
    /// 0 reserves nothing.
    pub exclusive: i32,
    /// How it takes the keyboard.
    pub keyboard: Keyboard,
    /// The output it stands on when its window names none of its own: the display its client is
    /// connected for, and any output otherwise.
    pub output: Option<String>,
}

impl Surface {
    /// A surface app named `name` and started from `program` .
    #[must_use]
    pub fn new(name: impl Into<String>, program: impl Into<PathBuf>) -> Self {
        let name = name.into();
        Self {
            app_id: format!("{}.{name}", tilo_desktop_model::APP_ID_PREFIX),
            program: program.into(),
            namespace: namespace(&name),
            name,
            layer: Layer::Top,
            anchor: Anchor::default(),
            size: (0, 0),
            margin: (0, 0, 0, 0),
            exclusive: 0,
            keyboard: Keyboard::None,
            output: None,
        }
    }

    /// The surface app `name` installed beside the session (or named by
    /// `TILO_SURFACE_<NAME>`, or found on `PATH`).
    ///
    /// # Errors
    /// No program of that name was found.
    pub fn locate(name: &str) -> Result<Self, StartError> {
        Ok(Self::new(name, program_path(name)?))
    }

    /// Pin the window to `edges` .
    #[must_use]
    pub fn anchor(mut self, edges: Anchor) -> Self {
        self.anchor = edges;
        self
    }

    /// Stand on `layer` .
    #[must_use]
    pub fn layer(mut self, layer: Layer) -> Self {
        self.layer = layer;
        self
    }

    /// Take `size` logical pixels; 0 along an axis fits its anchors.
    #[must_use]
    pub fn size(mut self, size: (u32, u32)) -> Self {
        self.size = size;
        self
    }

    /// Stand `margin` (top, right, bottom, left) logical pixels from the edges it is pinned to.
    #[must_use]
    pub fn margin(mut self, margin: (i32, i32, i32, i32)) -> Self {
        self.margin = margin;
        self
    }

    /// Reserve a band of `pixels` along the pinned edge.
    #[must_use]
    pub fn exclusive(mut self, pixels: i32) -> Self {
        self.exclusive = pixels;
        self
    }

    /// Name the kind of surface, for the compositor and a person's tools.
    #[must_use]
    pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    /// Start it as the app `app_id` instead of [`Self::new`]'s first-party id for its name.
    #[must_use]
    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = app_id.into();
        self
    }

    /// Let the window take the keyboard `how` .
    #[must_use]
    pub fn keyboard(mut self, how: Keyboard) -> Self {
        self.keyboard = how;
        self
    }

    /// Stand on the display named `output` , for a window that names no output of its own: the
    /// person's keyboard goes on the display they type on.
    #[must_use]
    pub fn on(mut self, output: impl Into<String>) -> Self {
        self.output = Some(output.into());
        self
    }

    /// What the app reads of the surface it is to become and of the desktop it runs on, beside the
    /// `WAYLAND_SOCKET` it is handed.
    #[must_use]
    pub fn environment(&self) -> Vec<(String, String)> {
        let mut environment = vec![
            (
                String::from("TILO_SURFACE_LAYER"),
                self.layer.name().to_owned(),
            ),
            (
                String::from("TILO_SURFACE_NAMESPACE"),
                self.namespace.clone(),
            ),
            (String::from("TILO_SURFACE_ANCHOR"), self.anchor.names()),
            (
                String::from("TILO_SURFACE_SIZE"),
                format!("{}x{}", self.size.0, self.size.1),
            ),
            (
                String::from("TILO_SURFACE_MARGIN"),
                format!(
                    "{},{},{},{}",
                    self.margin.0, self.margin.1, self.margin.2, self.margin.3
                ),
            ),
            (
                String::from("TILO_SURFACE_EXCLUSIVE"),
                self.exclusive.to_string(),
            ),
            (
                String::from("TILO_SURFACE_KEYBOARD"),
                self.keyboard.name().to_owned(),
            ),
        ];
        // A surface app is Tilo's own app, whatever desktop this session was started inside: its
        // appearance and its menu entries come from the session's settings, never from a host
        // desktop around it.
        environment.extend(
            tilo_app_launch::env::desktop_variables()
                .map(|(name, value)| (name.to_owned(), value.to_owned())),
        );
        environment
    }
}

/// A display of `surface`'s own, beside the connection its window is drawn on, or `None` (logged)
/// where the compositor could make none.
fn own_display(
    compositor: &mut Compositor,
    surface: &Surface,
) -> Option<tilo_compositor::BoundDisplay> {
    match compositor.bind_surface_display() {
        Ok(display) => Some(display),
        Err(error) => {
            tracing::warn!(
                surface = %surface.name,
                %error,
                "a surface app has no display of its own: it cannot speak the input protocols"
            );
            None
        }
    }
}

/// The descriptor an app's end of the trusted socket is handed as.
const SOCKET_DESCRIPTOR: i32 = 3;

/// The descriptor an app's end of the actions socket is handed as: the number [`ACTIONS_FD_ENV`]
/// names in the app's environment.
const ACTIONS_DESCRIPTOR: i32 = 4;

/// How many invocations' outcomes one surface's connection remembers, so an answer asked after it
/// ended is still given.
const ANSWERED_KEPT: usize = 256;

/// How often a surface that has listed nothing yet is asked again.
const LISTING_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// What the session answers its surface apps' actions from: the published side every caller of the
/// desktop reaches, so a surface invokes what a person's palette or an agent invokes.
pub trait ActionApi {
    /// What the desktop publishes now: its resources, each with its actions.
    fn resources(&mut self) -> Vec<tilo_actions::ResourceSpec>;

    /// Run the published action `address` with `arguments`.
    ///
    /// # Errors
    /// Nothing publishes it, or the surface publishing it refused.
    fn invoke(
        &mut self,
        address: &tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ResourceOperationStart, tilo_actions::ApiError>;
}

/// Why a surface app did not start.
#[derive(Debug)]
pub enum StartError {
    /// No program by that name is installed beside the session or on `PATH` .
    NotFound {
        /// The name asked for.
        name: String,
    },
    /// The session could not make the socket it trusts the app over.
    Socket(tilo_compositor::Error),
    /// The process could not be started.
    Spawn {
        /// The program that failed to start.
        program: PathBuf,
        /// The system's refusal.
        source: std::io::Error,
    },
    /// The hold that keeps the app back until the session recorded its launch could not be made: without
    /// it the app could reach the session ahead of its record, so it is not started at all.
    Hold(std::io::Error),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound { name } => write!(formatter, "no surface app named {name} installed"),
            Self::Socket(error) => write!(formatter, "the trusted socket: {error}"),
            Self::Spawn { program, source } => {
                write!(formatter, "{} did not start: {source}", program.display())
            }
            Self::Hold(error) => write!(
                formatter,
                "the hold keeping the app back until its launch is recorded: {error}"
            ),
        }
    }
}

impl std::error::Error for StartError {}

/// The name a surface app of `name` asks the compositor for, which is what the session shows and
/// hides it by.
#[must_use]
pub fn namespace(name: &str) -> String {
    format!("tilo-{name}")
}

/// The program a surface app of `name` runs: the one
/// `TILO_SURFACE_<NAME>` names, else the one in `TILO_SURFACE_PROGRAMS`,
/// else the one beside the session, else the one on `PATH`.
///
/// # Errors
/// None of them is there.
pub fn program_path(name: &str) -> Result<PathBuf, StartError> {
    let variable = format!(
        "TILO_SURFACE_{}",
        name.to_ascii_uppercase().replace('-', "_")
    );
    if let Some(program) = std::env::var_os(&variable) {
        return Ok(PathBuf::from(program));
    }
    let mut directories: Vec<PathBuf> = Vec::new();
    if let Some(directory) = std::env::var_os("TILO_SURFACE_PROGRAMS") {
        directories.push(PathBuf::from(directory));
    }
    if let Some(beside) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        directories.push(beside);
    }
    directories.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    for directory in directories {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err(StartError::NotFound {
        name: name.to_owned(),
    })
}

/// A surface app the session started.
struct Running {
    name: String,
    child: Child,
    started: Instant,
    /// The actions socket to it: what it asks, what it reports, and the invocations the session
    /// asked it to run.
    actions: Connection,
    /// The display of the app's own, while it listens: what the app reaches the compositor on
    /// beside its window's connection. It listens until the app is gone, and nothing else reads it.
    _display: Option<tilo_compositor::SurfaceDisplay>,
    /// Its window as the session publishes it: what it shows by name, and where.
    window: Rc<RefCell<SurfaceWindow>>,
}

/// What the session says to a surface app on its actions socket: the action protocol every app
/// speaks to its host, or a press on a control its window shows by name, as the shell says one to a
/// window on its `shell-ui` connection.
#[expect(
    clippy::large_enum_variant,
    reason = "a message is made, sent once and dropped; boxing only adds noise to each one"
)]
enum Told {
    Action(RemoteActionMessage),
    Window(FloatingSurfaceHostMessage),
}

/// What a surface app says on its actions socket: the action protocol, or the controls its window
/// shows by name now ([`FloatingSurfaceClientMessage::WindowTargets`]).
#[expect(
    clippy::large_enum_variant,
    reason = "a message is read, taken in once and dropped; boxing only adds noise to each one"
)]
enum Heard {
    Action(RemoteActionMessage),
    Targets(Vec<WindowTarget>),
}

/// A surface app's window, published as every window the session shows is
/// ([`tilo_session_core::surfaces::Surfaces::controls`]): the controls its app says the window
/// shows by name, where the compositor stands the window, and the app a press on one goes to. The
/// on-screen keyboard's keys, quick settings' switches and a lock screen's field are found and
/// pressed by a person's tools, an agent or a test as a desktop window's buttons are.
///
/// It is one surface of the session's API like the others, under their rules: a locked session
/// offers only the lock's own API, and a surface app's window is never that, so nothing of it is
/// reached through the API while the session is locked.
pub struct SurfaceWindow {
    /// The surface app it is the window of, as the session names it.
    name: String,
    /// The app it runs as.
    app_id: String,
    /// The layer surface it is, as the compositor names it.
    namespace: String,
    /// The layer it stands on.
    layer: Layer,
    /// The controls its app last said the window shows, in the window's own logical coordinates.
    targets: Vec<WindowTarget>,
    /// Where the window stands on the desktop now (`x, y, w, h`, logical), while the person sees
    /// it; `None` while it is hidden or stands nowhere yet.
    rect: Option<(i32, i32, i32, i32)>,
    /// The app's actions socket while it runs: where a press goes.
    outgoing: Option<mpsc::Sender<Told>>,
}

impl SurfaceWindow {
    fn of(surface: &Surface) -> Self {
        Self {
            name: surface.name.clone(),
            app_id: surface.app_id.clone(),
            namespace: surface.namespace.clone(),
            layer: surface.layer,
            targets: Vec::new(),
            rect: None,
            outgoing: None,
        }
    }

    /// Its app ended: the window shows nothing until the app is started again.
    fn ended(&mut self) {
        self.targets.clear();
        self.rect = None;
        self.outgoing = None;
    }

    /// Ask the app to act on `target` as `action` says, as the shell asks a window, with the
    /// press the person handled when it is theirs: what the input typed straight after it waits
    /// for, and what a call the control makes names.
    fn send_press(
        &self,
        target: &WindowTarget,
        action: TargetAction,
        press: Option<u32>,
    ) -> Result<(), String> {
        let outgoing = self
            .outgoing
            .as_ref()
            .ok_or_else(|| format!("{} is not running", self.name))?;
        outgoing
            .send(Told::Window(FloatingSurfaceHostMessage::PressTarget {
                name: target.name.clone(),
                role: target.role.clone(),
                identity: target.identity.clone(),
                action,
                // A surface app's input reaches it on this same connection, so what came
                // before the press is already in order.
                after_input: None,
                press,
            }))
            .map_err(|_| format!("{} is not running", self.name))
    }
}

/// The serial of the person's press the session's own surfaces act on, when `by` says the press is
/// theirs ([`tilo_session_core::surface::handling_press`]): the call the surface app's control
/// makes is theirs, and the input typed straight after the press follows what it opened.
pub(crate) fn persons_press(by: tilo_session_core::surfaces::PressBy) -> Option<u32> {
    (by == tilo_session_core::surfaces::PressBy::Person)
        .then(tilo_session_core::surface::handled_press)
        .flatten()
}

impl Published for SurfaceWindow {
    /// Its app publishes its actions on its own socket: the window adds none.
    fn resources(&mut self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn invoke(
        &mut self,
        address: &tilo_actions::ActionAddress,
        _arguments: &serde_json::Map<String, serde_json::Value>,
        _look: &mut Look<'_>,
    ) -> Result<ResourceOperationStart, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unknown(address.clone()))
    }

    /// Its app's own process exports its accessibility tree.
    fn accessible_labels(&mut self) -> Vec<String> {
        Vec::new()
    }

    fn controls(&mut self) -> Vec<WindowControl> {
        let Some((x, y, _, _)) = self.rect else {
            return Vec::new();
        };
        self.targets
            .iter()
            .map(|target| {
                let [x0, y0, x1, y1] = target.rect;
                WindowControl {
                    name: target.name.clone(),
                    identity: target.identity.clone(),
                    rect: (f64::from(x) + x0, f64::from(y) + y0, x1 - x0, y1 - y0),
                    shown: target.shown.map(|[sx0, sy0, sx1, sy1]| {
                        (f64::from(x) + sx0, f64::from(y) + sy0, sx1 - sx0, sy1 - sy0)
                    }),
                    level: target.level,
                    selected: target.selected,
                    pressable: target.pressable(),
                }
            })
            .collect()
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.press_action(
            name,
            TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
    }

    fn press_inside(&mut self, name: &str, area: (f64, f64, f64, f64)) -> Result<(), String> {
        // The target among those of the name that stands inside `area`, where it is drawn on the
        // desktop: what tells one window's control from another's of the same words.
        let (ox, oy) = match self.rect {
            Some((x, y, _, _)) => (f64::from(x), f64::from(y)),
            None => return Err(format!("no control named {name} stands there")),
        };
        let stands = |[x0, y0, x1, y1]: [f64; 4]| {
            let (across, down) = (ox + x0 + (x1 - x0) / 2.0, oy + y0 + (y1 - y0) / 2.0);
            across >= area.0
                && across <= area.0 + area.2
                && down >= area.1
                && down <= area.1 + area.3
        };
        let target = self
            .targets
            .iter()
            .find(|target| {
                target.name == name
                    && target.actions.contains(&TargetAction::Activate)
                    && target.shown.is_some_and(stands)
            })
            .cloned()
            .ok_or_else(|| format!("no control named {name} stands there"))?;
        // A press by the person's place is the press the session handles for them, when it
        // handles one: a program's press inside no such handling names none.
        self.send_press(&target, TargetAction::Activate, handled_press())
    }

    fn press_action(
        &mut self,
        name: &str,
        action: TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        let target = self
            .targets
            .iter()
            .find(|target| target.name == name && target.actions.contains(&action))
            .ok_or_else(|| format!("{} shows no control named {name}", self.name))?;
        self.send_press(target, action, persons_press(by))
    }

    fn press_identity(
        &mut self,
        identity: &str,
        action: TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        let target = self
            .targets
            .iter()
            .find(|target| {
                target.identity.as_deref() == Some(identity) && target.actions.contains(&action)
            })
            .ok_or_else(|| format!("{} shows no control doing {identity}", self.name))?;
        self.send_press(target, action, persons_press(by))
    }

    /// The surface app and the layer its window stands on.
    fn a11y_name(&self) -> Option<String> {
        Some(format!(
            "{} ({}, {} layer)",
            self.app_id,
            self.namespace,
            self.layer.name()
        ))
    }

    /// Only while the person sees it: a hidden keyboard has no keys to press.
    fn offered(&self) -> bool {
        self.rect.is_some() && self.outgoing.is_some()
    }
}

/// The session's end of a surface app's actions socket.
struct Connection {
    outgoing: mpsc::Sender<Told>,
    incoming: mpsc::Receiver<Heard>,
    /// How each invocation the session asked the surface to run stands.
    asked: HashMap<u64, InvocationState>,
    /// The invocation id the app named each ask with, back to the session's id for it: an answer
    /// names the invocation, never the ask.
    by_invocation: HashMap<InvocationId, u64>,
    /// The provider the surface answers its actions under.
    provider: String,
    /// The correlation the next catalogue request is sent under.
    listing: u64,
    /// The correlation of the request whose page is due, if one is: a page that answers any other
    /// request is a listing the session has given up on, and reading it into this one would repeat
    /// rows.
    awaited: Option<u64>,
    /// When the last catalogue request went out, so a surface that has published nothing yet is
    /// asked again rather than never.
    listed_at: Option<Instant>,
    /// What the surface offers: the actions its catalogue lists.
    published: Vec<ActionDescriptor>,
    /// The rows of the listing being read, page by page, before they are what the session answers
    /// from. A listing is paged: a surface with more rows than fit says so, and the pages are
    /// followed until the last is in.
    reading: Vec<CatalogueRow>,
    /// How the last invocations its app run ended, newest last, so one the session answered as
    /// accepted can be asked after.
    answered: VecDeque<(InvocationId, InvocationUpdate)>,
}

impl Connection {
    /// The socket pair `stream` is one end of, with a reader and a writer thread: neither side's
    /// news waits on the other's writing. The reader wakes the loop as each message lands.
    fn of(stream: UnixStream, wake: Option<tilo_service::Wake>) -> Self {
        let (outgoing, writes) = mpsc::channel();
        let (incoming_sender, incoming) = mpsc::channel();
        match stream.try_clone() {
            Ok(reader) => {
                if let Err(error) = std::thread::Builder::new()
                    .name("surface-actions".into())
                    .spawn(move || read_messages(reader, &incoming_sender, wake.as_ref()))
                {
                    tracing::warn!(%error, "a surface's news is not read");
                }
                if let Err(error) = std::thread::Builder::new()
                    .name("surface-actions-writes".into())
                    .spawn(move || write_messages(stream, &writes))
                {
                    tracing::warn!(%error, "a surface's news is not sent");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "a surface's connection could not be split; nothing is sent to or heard from it");
            }
        }
        Self {
            outgoing,
            incoming,
            asked: HashMap::new(),
            by_invocation: HashMap::new(),
            provider: String::new(),
            listing: 0,
            awaited: None,
            listed_at: None,
            published: Vec::new(),
            reading: Vec::new(),
            answered: VecDeque::new(),
        }
    }

    /// What the surface offers now, as it last listed it: the rows it offers, and the provider it
    /// offers them under.
    /// A page the surface has more after is followed by the next one; the copy the session answers
    /// from moves once the last page is in.
    /// Only the page the session is waiting for continues the listing: a listing the session gave
    /// up on is asked for again, and its pages arrive beside the new one's. Reading those would
    /// repeat rows, and a listing that never runs out.
    fn listed(&mut self, correlation: u64, page: CataloguePage) {
        if self.awaited != Some(correlation) {
            return;
        }
        self.awaited = None;
        self.read_page(page);
    }

    /// The page the session is waiting for, into the listing being read.
    fn read_page(&mut self, page: CataloguePage) {
        // A cursor from another revision is the surface saying to start over: these rows do not
        // continue what was read before them.
        if page.stale_cursor {
            self.list();
            return;
        }
        if let Some(row) = page.rows.first() {
            self.provider.clone_from(&row.provider);
        }
        let more = !page.exhausted && !page.next_cursor.is_empty();
        self.reading.extend(page.rows);
        if more {
            let correlation = self.next_listing();
            self.send(RemoteActionMessage::CatalogueRequest {
                correlation,
                query: CatalogueQuery {
                    revision: Some(page.revision),
                    cursor: page.next_cursor,
                    ..CatalogueQuery::default()
                },
            });
            return;
        }
        self.published = std::mem::take(&mut self.reading)
            .iter()
            .filter_map(|row| row.action.clone())
            .collect();
    }

    /// What the surface offers changed, so its listing is read from the start again: whatever the
    /// session was part way through is superseded.
    fn relisted(&mut self, page: CataloguePage) {
        self.reading.clear();
        self.awaited = None;
        self.read_page(page);
    }

    /// Ask the surface what it offers now, from the start.
    fn list(&mut self) {
        self.reading.clear();
        let correlation = self.next_listing();
        self.send(RemoteActionMessage::CatalogueRequest {
            correlation,
            query: CatalogueQuery::default(),
        });
    }

    /// The correlation the next catalogue request is sent under, and when it went out: its page is
    /// the one the listing waits for.
    fn next_listing(&mut self) -> u64 {
        let correlation = self.listing;
        self.listing = self.listing.wrapping_add(1);
        self.awaited = Some(correlation);
        self.listed_at = Some(Instant::now());
        correlation
    }

    /// When this surface is asked to list itself again, while it has published nothing yet or its
    /// listing is part way through.
    fn next_deadline(&self) -> Option<Instant> {
        if !self.published.is_empty() && self.reading.is_empty() {
            return None;
        }
        Some(
            self.listed_at
                .and_then(|asked| asked.checked_add(LISTING_INTERVAL))
                .unwrap_or_else(Instant::now),
        )
    }

    /// Ask again when the surface has listed nothing yet and the last ask is old enough: an app
    /// that mounts late is still heard.
    fn list_if_silent(&mut self) {
        // A whole listing with nothing being read is what the surface offers, and it asks again
        // only when it says its offer moved. One part way through whose next page has not come for
        // a listing interval is asked for again from the start, and the pages of the one given up
        // on are then ignored.
        if !self.published.is_empty() && self.reading.is_empty() {
            return;
        }
        let due = self
            .listed_at
            .is_none_or(|asked| asked.elapsed() >= LISTING_INTERVAL);
        if due {
            self.list();
        }
    }

    /// Record that the invocation the app named has `update` as its state.
    fn settle(&mut self, invocation: InvocationId, update: &InvocationUpdate) {
        let Some(id) = self.by_invocation.get(&invocation).copied() else {
            return;
        };
        if let Some(state) = self.asked.get_mut(&id) {
            state.update = update.clone();
        }
        if update.is_terminal() {
            self.by_invocation.remove(&invocation);
        }
    }

    fn send(&self, message: RemoteActionMessage) {
        if self.outgoing.send(Told::Action(message)).is_err() {
            // The app went away: its exit is reported by the process side.
            tracing::debug!("a surface app's actions socket is closed");
        }
    }
}

/// Read messages from the surface off `stream` until it closes, waking the session's loop for each.
fn read_messages(
    mut stream: UnixStream,
    incoming: &mpsc::Sender<Heard>,
    wake: Option<&tilo_service::Wake>,
) {
    loop {
        let Some(body) = FRAMING.read(&mut stream).ok().flatten() else {
            return;
        };
        let heard = if let Ok(frame) = RemoteActionFrame::decode(&body) {
            Heard::Action(frame.message)
        } else if let Ok(FloatingSurfaceClientMessage::WindowTargets { mut targets, .. }) =
            serde_json::from_slice(&body)
        {
            targets.truncate(ui::window_targets::MAX_TARGETS);
            Heard::Targets(targets)
        } else {
            tracing::warn!("a surface app sent a message that is not one");
            return;
        };
        if incoming.send(heard).is_err() {
            return;
        }
        if let Some(wake) = wake {
            wake();
        }
    }
}

/// Write messages for the surface to `stream` until the session closes it.
fn write_messages(mut stream: UnixStream, outgoing: &mpsc::Receiver<Told>) {
    while let Ok(told) = outgoing.recv() {
        let body = match told {
            Told::Action(message) => RemoteActionFrame::new(message)
                .encode()
                .map_err(|error| error.to_string()),
            Told::Window(message) => {
                serde_json::to_vec(&message).map_err(|error| error.to_string())
            }
        };
        let Ok(body) = body else {
            tracing::warn!("a message to a surface app did not encode");
            return;
        };
        if FRAMING.write(&mut stream, &body).is_err() {
            return;
        }
    }
}

/// The surface apps the session runs, each in a process of its own.
#[derive(Default)]
pub struct Surfaces {
    running: Vec<Running>,
    /// The id the next invocation asked of a surface app is named by.
    asked: u64,
    /// The session's launch records, once it has lent them: each surface it starts is written into
    /// them, so its connection to the session's services is admitted for the launch that made it.
    /// `None` before the session lends them, and in a session that serves no services.
    launches: Option<std::sync::Arc<crate::Launches>>,
    /// The socket the session serves its services on, once it has lent it: what a surface app
    /// connects to read and change what the session publishes, as any app of the session does.
    services: Option<PathBuf>,
    /// What wakes the session's loop when a surface app says something, so an app's answer is taken
    /// the instant it arrives.
    wake: Option<tilo_service::Wake>,
    /// Each surface app's window as the session publishes it, by the app's name: one for the
    /// session's life, which shows what the app's latest start says.
    windows: Vec<Rc<RefCell<SurfaceWindow>>>,
    /// The windows made since the session last took them, for its API to publish.
    unpublished: Vec<Rc<RefCell<SurfaceWindow>>>,
}

/// The launch the device's daemon decides for the surface `surface` in `workspace`: the image's
/// own app it is, which its shell runs as a surface of its own.
fn surface_launch(surface: &Surface, workspace: &str) -> runtime_collab::wire::shell::Adopt {
    runtime_collab::wire::shell::Adopt {
        app: surface.app_id.clone(),
        workspace: workspace.to_owned(),
        kind: runtime_collab::wire::shell::LaunchKind::Session,
        window: None,
        windowless: false,
        pid: 0,
        process: 0,
    }
}

impl Surfaces {
    /// The windows of the surface apps started since the last call, which the session's API
    /// publishes from now on beside every other surface's ([`SurfaceWindow`]).
    pub fn take_unpublished(&mut self) -> Vec<Rc<RefCell<SurfaceWindow>>> {
        std::mem::take(&mut self.unpublished)
    }

    /// Read where the compositor stands each surface app's window now, and whether the person
    /// sees it: what a caller of the session's API finds its controls by.
    pub fn place(&self, compositor: &Compositor) {
        for app in &self.running {
            let mut window = app.window.borrow_mut();
            window.rect = compositor
                .layer_visible(&window.namespace)
                .then(|| compositor.layer_rect(&window.namespace))
                .flatten();
        }
    }

    /// The window of `surface`, made the first time it starts.
    fn window_of(&mut self, surface: &Surface) -> Rc<RefCell<SurfaceWindow>> {
        if let Some(window) = self
            .windows
            .iter()
            .find(|window| window.borrow().name == surface.name)
        {
            *window.borrow_mut() = SurfaceWindow::of(surface);
            return Rc::clone(window);
        }
        let window = Rc::new(RefCell::new(SurfaceWindow::of(surface)));
        self.windows.push(Rc::clone(&window));
        self.unpublished.push(Rc::clone(&window));
        window
    }

    /// The session's launch records and the socket it serves its services on, which every surface
    /// app started from here on is told of. Without a socket, a surface reads nothing of the
    /// session: it is a window only. `wake` ends the loop's wait when a surface says something.
    pub fn lend(
        &mut self,
        launches: std::sync::Arc<crate::Launches>,
        services: Option<PathBuf>,
        wake: tilo_service::Wake,
    ) {
        self.launches = Some(launches);
        self.services = services;
        self.wake = Some(wake);
    }

    /// Start `surface` as a trusted client of `compositor`, on the layer
    /// surface it names, as the app it runs for in `workspace`.
    ///
    /// # Errors
    /// The socket or the process could not be made.
    pub fn start(
        &mut self,
        compositor: &mut Compositor,
        surface: &Surface,
        workspace: &str,
    ) -> Result<(), StartError> {
        let socket = match &surface.output {
            Some(output) => compositor.connect_trusted_client_on(output),
            None => compositor.connect_trusted_client(),
        }
        .map_err(StartError::Socket)?;
        let descriptor = socket.as_raw_fd();
        let (ours, theirs) = UnixStream::pair().map_err(|source| StartError::Spawn {
            program: surface.program.clone(),
            source,
        })?;
        let actions = theirs.as_raw_fd();
        // A display of the app's own, beside the connection its window is drawn on: what speaks the
        // compositor's input protocols — the on-screen keyboard's input method — reaches it there,
        // as the app the session started.
        let display = own_display(compositor, surface);
        let mut command = Command::new(&surface.program);
        // A session embedded in another process starts its apps from that process, whose
        // environment the session's start never took the development socket's path out of: the
        // app reads no path to the socket that drives the session. Only tests embed one; no
        // release build does.
        command.env_remove(crate::test_control::ENV);
        command
            .envs(surface.environment())
            // The loader pin the launcher gives the apps it starts, for the same GPU.
            .envs(
                launcher::gpu::LoaderPin::for_render_node(compositor.render_node().as_deref())
                    .env(),
            )
            // What the app is of this session: the launch the session records for the process it
            // starts here, and the connection to the session's services it makes for itself, as any
            // app of the session does.
            .env(APP_ID_ENV, &surface.app_id);
        // A surface the session starts with no workspace in front — its own view before one is
        // there — belongs to none: it is told so by naming none, and connects as the session's
        // view rather than as an app of a workspace id that is no workspace.
        if !workspace.is_empty() {
            command.env(WORKSPACE_ENV, workspace);
        }
        if let Some(display) = &display {
            command.env("WAYLAND_DISPLAY", display.path());
        }
        if let Some(services) = &self.services {
            command.env(SOCKET_ENV, services);
        }
        command
            // The app's end of the socket becomes a fixed descriptor in its process; the compositor
            // answers on the other end here.
            .env("WAYLAND_SOCKET", SOCKET_DESCRIPTOR.to_string())
            // The other end of the actions socket, beside it.
            .env(ACTIONS_FD_ENV, ACTIONS_DESCRIPTOR.to_string())
            // A surface app shows on this session's displays only: an X display of the desktop
            // around a nested session is not one.
            .env_remove("DISPLAY")
            .stdin(Stdio::null());
        // The launch is recorded once the process exists, and the app must not reach the session
        // before it is: this holds it at its stdin until then, as the launcher is held for an app
        // the session opens.
        let registration =
            launcher::launch_hold::install(&mut command).map_err(StartError::Hold)?;
        let handed = vec![
            (descriptor, SOCKET_DESCRIPTOR),
            (actions, ACTIONS_DESCRIPTOR),
        ];
        launcher::inherit::hand_down(&mut command, handed, false);
        let child = command.spawn().map_err(|source| StartError::Spawn {
            program: surface.program.clone(),
            source,
        })?;
        // The app is known now: what connects to its display from here on is the app and what it
        // runs, and is trusted as the surface it is.
        let display = display.and_then(|display| {
            compositor
                .accept_surface_clients(display, child.id(), surface.output.clone())
                .map_err(|error| {
                    tracing::warn!(
                        surface = %surface.name,
                        %error,
                        "a surface app's own display did not listen"
                    );
                })
                .ok()
        });
        // The process that will connect the session's services is the one started here: its launch
        // is written before the app has anything to say, as it is for any app the session starts.
        let mut held = Some(registration);
        if let Some(launches) = &self.launches {
            // A surface app is the session's own program, run in its own place: it is no package
            // in the launcher's sandbox.
            launches.started_surface(child.id(), &surface.app_id, workspace);
            // The daemon decides every launch this session starts, a surface's too: it records
            // the surface as the system image's app it is, and the app stays held until then.
            if self.services.is_some() && launches.decided_by_the_daemon() {
                launches.adopt_holding(surface_launch(surface, workspace), child.id(), held.take());
            }
        }
        // No daemon decided this one: the session's record alone admits the app, and it may reach
        // what it published now.
        if let Some(registration) = held
            && let Err(error) = registration.release()
        {
            tracing::warn!(
                surface = %surface.name,
                %error,
                "a surface app was not released to its session"
            );
        }
        // The child has its own copies: these would only keep the connections' other ends open
        // after the app is gone.
        drop(socket);
        drop(theirs);
        tracing::info!(
            surface = %surface.name,
            program = %surface.program.display(),
            "started a surface app"
        );
        let mut actions = Connection::of(ours, self.wake.clone());
        // What the surface offers the desktop is what it lists when asked,
        // as any host asks a directory it serves.
        actions.list();
        let window = self.window_of(surface);
        window.borrow_mut().outgoing = Some(actions.outgoing.clone());
        self.running.push(Running {
            name: surface.name.clone(),
            child,
            started: Instant::now(),
            actions,
            _display: display,
            window,
        });
        Ok(())
    }

    /// Start `surface` if the session can, and say so in the log if not: a missing surface app
    /// loses its surface, never the session.
    pub fn start_or_log(
        &mut self,
        compositor: &mut Compositor,
        surface: &Surface,
        workspace: &str,
    ) {
        if let Err(error) = self.start(compositor, surface, workspace) {
            tracing::warn!(surface = %surface.name, %error, "a surface app did not start");
        }
    }

    /// Whether a surface app named `name` is running now.
    #[must_use]
    pub fn running(&self, name: &str) -> bool {
        self.running.iter().any(|running| running.name == name)
    }

    /// The names of the surface apps running now.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.running
            .iter()
            .map(|running| running.name.as_str())
            .collect()
    }

    /// When a surface app that published nothing yet is asked to list itself again, so an app that
    /// mounts late is still heard.
    pub fn next_deadline(&self) -> Option<Instant> {
        self.running
            .iter()
            .filter_map(|app| app.actions.next_deadline())
            .min()
    }

    /// Take in the surface apps that exited, and give the session their names. A surface app is
    /// meant to outlive the session's run: one that exited is reported, never restarted on the
    /// session's behalf.
    pub fn poll(&mut self) -> Vec<String> {
        let mut exited = Vec::new();
        let mut running = Vec::with_capacity(self.running.len());
        for mut app in self.running.drain(..) {
            match app.child.try_wait() {
                Ok(Some(status)) => {
                    tracing::warn!(
                        surface = %app.name,
                        %status,
                        lived = ?app.started.elapsed(),
                        "a surface app exited"
                    );
                    app.window.borrow_mut().ended();
                    exited.push(app.name);
                }
                Ok(None) => running.push(app),
                Err(error) => {
                    tracing::warn!(surface = %app.name, %error, "a surface app could not be waited for");
                    running.push(app);
                }
            }
        }
        self.running = running;
        exited
    }

    /// Answer what the surface apps asked since the last turn, and take in how the invocations they
    /// were asked to run stand.
    pub fn serve(&mut self, api: &mut dyn ActionApi) {
        for app in &mut self.running {
            // A surface publishes its actions once it has mounted: until it has listed them, the
            // session asks again.
            app.actions.list_if_silent();
            while let Ok(heard) = app.actions.incoming.try_recv() {
                let message = match heard {
                    Heard::Action(message) => message,
                    // What the window shows by name now: what the session's API lists of it.
                    Heard::Targets(targets) => {
                        app.window.borrow_mut().targets = targets;
                        continue;
                    }
                };
                match message {
                    // What the surface offers: the session asked for it.
                    RemoteActionMessage::CatalogueResponse {
                        correlation,
                        result,
                    } => {
                        let Ok(page) = result else {
                            continue;
                        };
                        app.actions.listed(correlation, page);
                    }
                    // What the surface offers changed, and it says so as it does: a panel's
                    // controls are there while the device can do them, which the session reads as
                    // it moves.
                    RemoteActionMessage::CatalogueChanged { page } => {
                        app.actions.relisted(page);
                    }
                    // How an invocation the session asked for stands.
                    RemoteActionMessage::Receipt(receipt) => {
                        if let Some(update) = outcome(receipt.invocation, &receipt.status) {
                            app.actions.settle(receipt.invocation, &update);
                        }
                    }
                    RemoteActionMessage::Update {
                        invocation, state, ..
                    } => {
                        if let Some(state) = state {
                            app.actions.settle(invocation, &state.update);
                        }
                    }
                    // The app runs what it publishes: what it asks of its own actions comes back
                    // over the same socket, as the broker hands a provider the invocation of its
                    // own actions, and nothing of it is the session's.
                    RemoteActionMessage::Invoke(request)
                        if request.target.provider == tilo_actions::remote::OWN_PROVIDER =>
                    {
                        let invocation = request.invocation;
                        app.actions.send(RemoteActionMessage::Invoke(request));
                        app.actions
                            .send(RemoteActionMessage::Receipt(InvocationReceipt {
                                invocation,
                                status: ReceiptStatus::Accepted,
                            }));
                    }
                    request => {
                        if let Some(answer) = answer(api, &mut app.actions.answered, request) {
                            app.actions.send(answer);
                        }
                    }
                }
            }
        }
    }

    /// Ask the surface app `name` to run `action` of `resource` , as one of the actions it
    /// publishes, with `argument` , and name the invocation `id` ; `None` when no such app runs.
    pub fn ask(
        &mut self,
        name: &str,
        resource: &str,
        action: &str,
        argument: InvokeArgument,
    ) -> Option<u64> {
        let id = self.asked;
        let invocation = InvocationId::new();
        self.asked = self.asked.wrapping_add(1);
        let app = self
            .running
            .iter_mut()
            .find(|running| running.name == name)?;
        app.actions.asked.insert(
            id,
            InvocationState::new(invocation, InvocationUpdate::Accepted { invocation }),
        );
        app.actions.by_invocation.insert(invocation, id);
        app.actions.send(RemoteActionMessage::Invoke(InvokeRequest {
            asks: false,
            invocation,
            target: RemoteActionTarget {
                provider: app.actions.provider.clone(),
                address: tilo_actions::ActionAddress::new(resource, action),
            },
            argument,
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        }));
        Some(id)
    }

    /// The actions the surface app `name` offers the desktop now.
    #[must_use]
    pub fn published(&self, name: &str) -> Vec<ActionDescriptor> {
        self.running
            .iter()
            .find(|running| running.name == name)
            .map(|running| running.actions.published.clone())
            .unwrap_or_default()
    }

    /// How the invocation asked for as `id` stands now.
    #[must_use]
    pub fn outcome(&self, id: u64) -> Option<&InvocationState> {
        self.running
            .iter()
            .find_map(|running| running.actions.asked.get(&id))
    }

    /// Stop `name` , if it runs, and wait for it: its socket closes and the compositor forgets its
    /// Stop `name` , if it runs: its socket closes and the compositor forgets its surfaces. The
    /// process is signalled now and reaped on a thread of its own, never waited for here, which
    /// runs on the loop's pass (a keyboard change, the lock screen): a killed process can take a
    /// moment to end, and the loop draws every window in the meantime.
    pub fn stop(&mut self, name: &str) {
        let Some(place) = self.running.iter().position(|running| running.name == name) else {
            return;
        };
        let mut app = self.running.remove(place);
        app.window.borrow_mut().ended();
        let _ = app.child.kill();
        reap(app.child);
        tracing::info!(surface = %app.name, "stopped a surface app");
    }

    /// Stop every surface app the session runs.
    pub fn stop_all(&mut self) {
        for mut app in self.running.drain(..) {
            app.window.borrow_mut().ended();
            let _ = app.child.kill();
            reap(app.child);
        }
    }
}

impl Drop for Surfaces {
    fn drop(&mut self) {
        self.stop_all();
    }
}

/// The session's answer to one message from a surface app: `None` for a message no host answers (an
/// answer arriving at the host, and anything the desktop does not offer).
fn answer(
    api: &mut dyn ActionApi,
    answered: &mut VecDeque<(InvocationId, InvocationUpdate)>,
    message: RemoteActionMessage,
) -> Option<RemoteActionMessage> {
    match message {
        RemoteActionMessage::CatalogueRequest {
            correlation,
            ref query,
        } => {
            let resources = api.resources();
            let revision = revision(&resources);
            let rows: Vec<CatalogueRow> = tilo_actions::api::survey_placed(&resources)
                .into_iter()
                .map(|placed| {
                    CatalogueRow::for_placed_action(
                        tilo_action_services::session_actions::PROVIDER,
                        tilo_action_services::session_actions::PROVIDER,
                        placed,
                    )
                })
                .collect();
            Some(RemoteActionMessage::CatalogueResponse {
                correlation,
                result: Ok(CataloguePage::from_rows(revision, rows, query)),
            })
        }
        RemoteActionMessage::Invoke(request) => {
            let invocation = request.invocation;
            let status = if request.target.provider
                == tilo_action_services::session_actions::PROVIDER
            {
                let arguments = match request.argument {
                    InvokeArgument::Json(arguments) => arguments,
                    InvokeArgument::Text(_) | InvokeArgument::None => serde_json::Map::default(),
                };
                match api.invoke(&request.target.address, &arguments) {
                    Ok(ResourceOperationStart::Completed(output)) => {
                        ReceiptStatus::Completed { output }
                    }
                    Ok(ResourceOperationStart::Accepted) => ReceiptStatus::Accepted,
                    Err(error) => ReceiptStatus::Rejected {
                        error: ActionCallError::from_api(&error),
                    },
                }
            } else {
                ReceiptStatus::Rejected {
                    error: ActionCallError::UnknownAction,
                }
            };
            if let Some(update) = outcome(invocation, &status) {
                if answered.len() >= ANSWERED_KEPT {
                    answered.pop_front();
                }
                answered.push_back((invocation, update));
            }
            Some(RemoteActionMessage::Receipt(InvocationReceipt {
                invocation,
                status,
            }))
        }
        // The desktop runs every action it offers to its end, so an invocation stands where its
        // receipt left it.
        RemoteActionMessage::Observe {
            correlation,
            invocation,
            ..
        } => Some(RemoteActionMessage::Update {
            invocation,
            state: answered
                .iter()
                .rev()
                .find(|(id, _)| *id == invocation)
                .map(|(_, update)| InvocationState::new(invocation, update.clone())),
            correlation: Some(correlation),
        }),
        RemoteActionMessage::Cancel { invocation } => Some(RemoteActionMessage::CancelResponse {
            invocation,
            result: Err(ActionCallError::UnknownInvocation),
        }),
        _ => None,
    }
}

/// Where what `resources` publishes stands: equal revisions publish the same actions.
fn revision(resources: &[tilo_actions::ResourceSpec]) -> String {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for descriptor in tilo_actions::api::survey(resources) {
        descriptor.address.resource.hash(&mut hasher);
        descriptor.address.action.hash(&mut hasher);
    }
    format!("{:x}", hasher.finish())
}

/// The latest update of an invocation whose receipt is `status` ; `None` for a receipt that left it
/// running and so has nothing new to say.
pub(crate) fn outcome(
    invocation: InvocationId,
    status: &ReceiptStatus,
) -> Option<InvocationUpdate> {
    match status {
        ReceiptStatus::Accepted => None,
        ReceiptStatus::Completed { output } => Some(InvocationUpdate::Succeeded {
            invocation,
            output: output.clone(),
        }),
        ReceiptStatus::Failed { error } => Some(InvocationUpdate::Failed {
            invocation,
            error: error.clone(),
        }),
        ReceiptStatus::Rejected { error } => Some(InvocationUpdate::Failed {
            invocation,
            error: match error {
                // An action that waits for the person's word is told apart from one that ran
                // and was refused, and carries what they are shown: what a person reads is that
                // their answer is missing, not that it failed.
                ActionCallError::ConfirmationRequired(facts) => {
                    tilo_actions::ActionFailure::asks(error.to_string(), facts)
                }
                _ => tilo_actions::ActionFailure {
                    code: String::from("refused"),
                    message: error.to_string(),
                    details: None,
                    retryable: false,
                },
            },
        }),
        ReceiptStatus::Cancelled { message } => Some(InvocationUpdate::Cancelled {
            invocation,
            message: message.clone(),
        }),
    }
}

/// Reap `child` on a thread of its own: the session's loop never waits for a process to end, which
/// a killed one can take a moment to do. A thread that cannot start reaps it here, where the
/// caller is already past its wait: a leaked zombie is better than a stop that fails.
fn reap(child: Child) {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
    let theirs = std::sync::Arc::clone(&slot);
    let spawn = std::thread::Builder::new()
        .name("tilo-reaper".to_owned())
        .spawn(move || {
            let child = theirs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(mut child) = child {
                let _ = child.wait();
            }
        });
    if spawn.is_err() {
        let taken = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(mut child) = taken {
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press on the control a surface app shows by name carries the press the session handles
    /// for the person when the press is theirs: the call the control makes is theirs, and the
    /// input typed straight after the press follows what it opened. A program's press names none.
    #[test]
    fn a_persons_press_on_a_surface_app_carries_the_press_the_session_handles() {
        fn window() -> (SurfaceWindow, mpsc::Receiver<Told>) {
            let (outgoing, told) = mpsc::channel();
            let mut window = SurfaceWindow::of(
                &Surface::new("topbar", "/usr/bin/tilo-bar").namespace("tilo-bar"),
            );
            window.outgoing = Some(outgoing);
            window.targets = vec![WindowTarget {
                role: "Button".to_owned(),
                name: "Quick settings".to_owned(),
                identity: None,
                rect: [0.0, 0.0, 24.0, 24.0],
                actions: vec![TargetAction::Activate],
                level: None,
                shown: Some([0.0, 0.0, 24.0, 24.0]),
                selected: false,
            }];
            (window, told)
        }
        fn press(told: &mpsc::Receiver<Told>) -> Option<u32> {
            match told.try_recv() {
                Ok(Told::Window(FloatingSurfaceHostMessage::PressTarget { press, .. })) => press,
                _ => panic!("the press reaches the app"),
            }
        }
        let (mut person, told) = window();
        tilo_session_core::surface::handling_press(Some(7), || {
            person
                .press_action(
                    "Quick settings",
                    TargetAction::Activate,
                    tilo_session_core::surfaces::PressBy::Person,
                )
                .expect("the surface app shows the control");
        });
        assert_eq!(
            press(&told),
            Some(7),
            "the person's press carries the serial the session handles for them"
        );

        let (mut caller, told) = window();
        tilo_session_core::surface::handling_press(Some(7), || {
            caller
                .press_action(
                    "Quick settings",
                    TargetAction::Activate,
                    tilo_session_core::surfaces::PressBy::Caller,
                )
                .expect("the surface app shows the control");
        });
        assert_eq!(
            press(&told),
            None,
            "a program's press names no press of the person's"
        );
    }

    /// A call refused for want of the person's yes reaches whoever waits on it with what the
    /// person is shown, and reads back as that refusal.
    #[test]
    fn a_refusal_for_the_persons_yes_keeps_what_they_are_shown() {
        let facts = tilo_actions::remote::asked::AskedFacts {
            words: "Send the release notes to the list".into(),
            on: Some("notes:release".into()),
            ..tilo_actions::remote::asked::AskedFacts::by(
                tilo_actions::remote::asked::AskedBy::Agent(tilo_actions::remote::asked::Named {
                    id: "alpha".into(),
                    name: "Alpha".into(),
                }),
            )
        }
        .with_fact("To", "release@example.org");
        let invocation = InvocationId::new();
        let refused = ReceiptStatus::Rejected {
            error: ActionCallError::ConfirmationRequired(Box::new(facts.clone())),
        };
        let Some(InvocationUpdate::Failed { error, .. }) = outcome(invocation, &refused) else {
            panic!("a refusal ends the call");
        };
        assert_eq!(error.code, tilo_actions::remote::CONFIRMATION_REQUIRED_CODE);
        assert_eq!(
            tilo_actions::remote::asked::AskedFacts::from_details(error.details.as_ref()),
            facts
        );
    }

    tilo_test_env::scenario! {
        fn a_surface_app_is_started_and_told_where_it_stands;

        phase a_bar_tells_the_app_where_its_window_goes;
        {
            let bar = Surface::new("topbar", "/usr/bin/tilo-bar")
                .layer(Layer::Top)
                .namespace("tilo-bar")
                .anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT)
                .size((0, 32))
                .exclusive(32)
                .keyboard(Keyboard::None);
            let environment: std::collections::BTreeMap<String, String> =
                bar.environment().into_iter().collect();
            let expected = [
                ("TILO_SURFACE_LAYER", "top"),
                ("TILO_SURFACE_NAMESPACE", "tilo-bar"),
                ("TILO_SURFACE_ANCHOR", "top,left,right"),
                ("TILO_SURFACE_SIZE", "0x32"),
                ("TILO_SURFACE_MARGIN", "0,0,0,0"),
                ("TILO_SURFACE_EXCLUSIVE", "32"),
                ("TILO_SURFACE_KEYBOARD", "none"),
            ];
            for (name, value) in expected {
                assert_eq!(
                    environment.get(name).map(String::as_str),
                    Some(value),
                    "{name}"
                );
            }
            assert!(
                !environment.contains_key("TILO_SURFACE_LOCK"),
                "the bar is no lock screen"
            );
        }

        phase a_surface_app_starts_as_an_app_of_this_desktop;
        {
            // A surface reads its appearance and its menu entries from the session's settings: told
            // nothing of the desktop, it would take them from a host desktop the session happens to run
            // inside.
            let environment: std::collections::BTreeMap<String, String> =
                Surface::new("launcher", "/usr/bin/tilo-launcher")
                    .environment()
                    .into_iter()
                    .collect();
            for (name, value) in tilo_app_launch::env::desktop_variables() {
                assert_eq!(
                    environment.get(name).map(String::as_str),
                    Some(value),
                    "{name}"
                );
            }
        }

        phase a_covering_surface_takes_the_keyboard;
        {
            let covering = Surface::new("cover", "/usr/bin/tilo-cover")
                .keyboard(Keyboard::Exclusive)
                .anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            let environment: std::collections::BTreeMap<String, String> =
                covering.environment().into_iter().collect();
            assert_eq!(
                environment.get("TILO_SURFACE_KEYBOARD").map(String::as_str),
                Some("exclusive")
            );
            assert_eq!(
                environment.get("TILO_SURFACE_ANCHOR").map(String::as_str),
                Some("top,bottom,left,right")
            );
        }

        phase no_anchor_is_said_as_none;
        {
            assert_eq!(Anchor::default().names(), "none");
            assert!(Anchor::default().is_empty());
            assert!(!(Anchor::TOP | Anchor::BOTTOM).is_empty());
        }
    }

    /// One row of a surface's listing, offering `action` : enough for a page without a surface app
    /// to answer.
    fn row(action: &str) -> CatalogueRow {
        let resource = tilo_actions::ResourceSpec::new(
            "quick-settings.panel",
            "quick-settings.panel",
            "Quick Settings",
        )
        .with_action(tilo_actions::ActionSpec::immediate_encoded(
            action,
            action,
            tilo_actions::ExecutionLocus::ClientLocal,
            tilo_actions::EncodedAction {
                type_id: "quick-settings.panel".into(),
                payload: Vec::new(),
            },
        ));
        let descriptor = tilo_actions::api::survey(&[resource])
            .into_iter()
            .next()
            .expect("an action");
        CatalogueRow::for_action(
            "so.tilo.quick-settings",
            "so.tilo.quick-settings",
            descriptor,
        )
    }

    /// The message the session sent the surface off `session` .
    fn told(session: &mut UnixStream) -> RemoteActionMessage {
        let body = FRAMING.read(session).expect("a read").expect("a message");
        RemoteActionFrame::decode(&body).expect("a frame").message
    }

    tilo_test_env::scenario! {
        fn a_listing_is_the_offer_only_once_it_is_read_whole;

        phase a_listing_is_read_to_its_last_page_before_it_is_the_offer;
        {
            let (app, mut session) = UnixStream::pair().expect("a socket");
            let mut connection = Connection::of(app, None);
            connection.list();
            let RemoteActionMessage::CatalogueRequest { correlation, query } = told(&mut session)
            else {
                panic!("the first page is asked for");
            };
            assert!(query.cursor.is_empty(), "from the start");
            connection.listed(
                correlation,
                CataloguePage {
                    revision: "v1:so.tilo.quick-settings".into(),
                    rows: vec![row("toggle-wifi"), row("set-volume")],
                    next_cursor: vec![2],
                    ..CataloguePage::default()
                },
            );
            assert!(
                connection.published.is_empty(),
                "half a listing is not what the surface offers"
            );
            let RemoteActionMessage::CatalogueRequest { correlation, query } = told(&mut session)
            else {
                panic!("the next page is asked for");
            };
            assert_eq!(query.cursor, vec![2]);
            assert_eq!(query.revision.as_deref(), Some("v1:so.tilo.quick-settings"));
            connection.listed(
                correlation,
                CataloguePage {
                    revision: "v1:so.tilo.quick-settings".into(),
                    rows: vec![row("play-pause")],
                    exhausted: true,
                    ..CataloguePage::default()
                },
            );
            assert_eq!(connection.published.len(), 3, "every page, once");
            assert!(connection.reading.is_empty());
        }

        phase a_page_of_a_listing_the_session_gave_up_on_is_ignored;
        // A listing the session asked for again supersedes the one it was part
        // way through: the pages of the old one arrive beside the new one's,
        // and reading them would repeat rows for ever.
        {
            let (app, mut session) = UnixStream::pair().expect("a socket");
            let mut connection = Connection::of(app, None);
            connection.list();
            let RemoteActionMessage::CatalogueRequest {
                correlation: given_up,
                ..
            } = told(&mut session)
            else {
                panic!("the first page is asked for");
            };
            connection.list();
            let RemoteActionMessage::CatalogueRequest { correlation, .. } = told(&mut session) else {
                panic!("the listing is asked for again");
            };
            connection.listed(
                given_up,
                CataloguePage {
                    revision: "v1:so.tilo.quick-settings".into(),
                    rows: vec![row("toggle-wifi")],
                    exhausted: true,
                    ..CataloguePage::default()
                },
            );
            assert!(
                connection.published.is_empty(),
                "the page of a listing given up on is not what the surface offers"
            );
            assert!(connection.reading.is_empty(), "and it continues nothing");
            connection.listed(
                correlation,
                CataloguePage {
                    revision: "v1:so.tilo.quick-settings".into(),
                    rows: vec![row("set-volume")],
                    exhausted: true,
                    ..CataloguePage::default()
                },
            );
            assert_eq!(
                connection.published.len(),
                1,
                "the listing it waits for is what it reads"
            );
        }

        phase a_page_from_another_revision_is_read_from_the_start_again;
        {
            let (app, mut session) = UnixStream::pair().expect("a socket");
            let mut connection = Connection::of(app, None);
            connection.published = vec![row("toggle-wifi").action.expect("an action")];
            connection.list();
            let RemoteActionMessage::CatalogueRequest { correlation, .. } = told(&mut session) else {
                panic!("the first page is asked for");
            };
            connection.listed(
                correlation,
                CataloguePage {
                    revision: "v2:so.tilo.quick-settings".into(),
                    stale_cursor: true,
                    ..CataloguePage::default()
                },
            );
            assert!(connection.reading.is_empty(), "the old pages are dropped");
            assert_eq!(
                connection.published.len(),
                1,
                "what it offered before stays until the new listing is whole"
            );
            let RemoteActionMessage::CatalogueRequest { query, .. } = told(&mut session) else {
                panic!("the listing is asked for again");
            };
            assert!(query.cursor.is_empty());
            assert!(query.revision.is_none());
        }
    }
}
