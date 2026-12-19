//! The phone's window: the shell's `phone` view, run in an instance in this process over what the
//! phone's device reads ([`PhoneOrigin`]), with what it asks carried out by that device
//! ([`PhoneInvoker`]). An app the person opens takes the window, in tilolang-process's in-process
//! window, as `tilolang dev` runs one; Back returns to the shell.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use tilo_app_window::AppWindow;
use tilo_render_protocol::patch::local::pair;
use tilolang_tilo::background::Waker;
use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Locale, Mode, Platform};
use tilolang_tilo::origin::{Origin, OriginCx, Polled};
use tilolang_tilo::resources::{LocalPort, ResourceStore};
use tilolang_tilo::runtime::ResourceRef;
use tilolang_tilo::runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_tilo::runtime::value::Value;
use tilolang_tilo::tilolang::Compiled;
use tilolang_window::Packages;
use ui::widget::{AppModel, DrawChild as _, ModelPath, Widget};

use crate::worker::{Ask, Seen, Worker};

/// How often the window and its instance may answer each other in one frame: a press, the action
/// it ran, the reading that moved, what that shows.
const EXCHANGES: usize = 8;

ui::embedded_catalog!(static CATALOG, ["en-US", "de-DE"]);

/// The person at the phone, as the shell's instance names whoever holds the device.
const ME: &str = "me";

/// What the shell's view reads of the device, by the id the session publishes each under.
const DEVICES: &str = "session:devices";
const APPS: &str = "session:apps";

/// The window. See the module docs.
pub struct PhoneView {
    instance: Instance,
    shell: AppWindow,
    origin: Rc<RefCell<PhoneOrigin>>,
    /// The app the person opened, running in this process, and its id.
    opened: Option<(String, tilolang_process::window::hosted::HostedWindow)>,
    worker: Worker,
    /// What the invoker asked to open, taken on the next frame.
    to_open: Rc<RefCell<Option<String>>>,
    /// Where the apps' documents are kept on this device.
    storage: Option<PathBuf>,
    /// The workspace the window joined, which the launch installed: `None` before anyone signed
    /// in.
    joined: Option<String>,
    /// Whether the window asked to join another workspace, and gives its place.
    rejoining: bool,
    /// The window's place as what the device wakes.
    _woken: crate::WindowWake,
    /// Whether the shell's view has been laid out and drawn its first frame: each is said once,
    /// as a step of the launch ([`crate::launch`]).
    laid_out: bool,
    drew: bool,
}

impl PhoneView {
    /// The shell's `phone` view over `worker`'s device, run from the shell's packages
    /// `compiled` ([`shell_packages`]), opening the apps this device holds a verified install of,
    /// and keeping their documents under `storage`.
    ///
    /// # Errors
    /// The shell's view does not start.
    pub fn new(
        worker: Worker,
        storage: Option<PathBuf>,
        waker: Waker,
        woken: crate::WindowWake,
        compiled: Vec<Compiled>,
    ) -> Result<Self, String> {
        let platform = tilolang_tilo::platform::platform_packages()?;
        let to_open = Rc::new(RefCell::new(None));
        let (app_end, window_end) = pair();
        let mut instance = Instance::new(
            Config {
                app: tilolang_tilo::shell::SHELL_APP.to_owned(),
                me: ME.into(),
                mode: Mode::Live,
                device: None,
                store: ResourceStore::new(Rc::new(LocalPort::in_memory())),
                root: RootView {
                    root: None,
                    view: Some("phone".to_owned()),
                },
                sink: None,
                // A phone serves no web page of the workspace to link to.
                link_home: None,
            },
            Rc::new(PhonePlatform {
                packages: Packages::new(Rc::new(compiled), platform),
                invoker: PhoneInvoker {
                    worker: worker.clone(),
                    to_open: Rc::clone(&to_open),
                },
                waker,
            }),
            Rc::new(tilolang_tilo::names::Installed),
            Box::new(app_end),
        );
        let origin = Rc::new(RefCell::new(PhoneOrigin {
            worker: worker.clone(),
            written: None,
            unopened: None,
        }));
        instance.add_origin(origin.clone());
        instance.sync();
        let mut shell = AppWindow::new(Box::new(window_end), Vec::new());
        shell.receive();
        if let Some(why) = shell.failed() {
            return Err(format!("the shell's window refused what it sent: {why}"));
        }
        let mut view = Self {
            instance,
            shell,
            origin,
            opened: None,
            worker,
            to_open,
            storage,
            joined: tilo_process_services::process::environment()
                .identity
                .workspace_id
                .clone(),
            rejoining: false,
            _woken: woken,
            laid_out: false,
            drew: false,
        };
        view.exchange();
        tilo_startup_metrics::mark("view-built");
        Ok(view)
    }

    /// Let the shell's window and its instance answer each other until neither has more to say.
    fn exchange(&mut self) -> bool {
        let mut any = false;
        for _ in 0..EXCHANGES {
            self.instance.settle_pending();
            self.shell.flush();
            let moved = self.instance.update();
            let received = self.shell.receive();
            any |= moved || received;
            if !moved && !received && !self.shell.owes() && !self.instance.pending() {
                break;
            }
        }
        any
    }

    /// Join the workspace the phone is in, once it holds it: when the person picked another, or signed in, the device
    /// makes the window's connection to it and the window is built again, joined there
    /// ([`ui::launch::rejoin`]), so what it keeps and the history it shows are that workspace's.
    fn follow_workspace(&mut self) {
        if self.rejoining {
            return;
        }
        let Seen {
            workspace, devices, ..
        } = self.worker.seen();
        let Some(workspace) = workspace.filter(|_| devices.signed_in) else {
            return;
        };
        // A workspace the phone does not hold yet is joined once it arrives: its join would be
        // refused now.
        if self.joined.as_deref() == Some(workspace.as_str()) || !crate::holds(&devices, &workspace)
        {
            return;
        }
        self.rejoining = true;
        let made = self
            .worker
            .files()
            .ask(move |device| crate::window_connection(device, &workspace))
            .and_then(|made| made);
        ui::launch::rejoin(made.map_err(|why| crate::unkept(&why)));
    }

    /// Open what the shell asked to open, in the workspace the phone is in.
    fn open_asked(&mut self) -> bool {
        let Some(app) = self.to_open.borrow_mut().take() else {
            return false;
        };
        let Seen {
            workspace,
            devices,
            generation,
            ..
        } = self.worker.seen();
        // Once a person's identity has the device, what an app keeps is the workspace's the phone
        // is in: its window joins it over the connection the device's daemon makes for it.
        // Before that nothing is anyone's, there is no workspace, and the app's records stay on
        // the phone.
        let (workspace, records) = if devices.signed_in {
            let Some(workspace) = workspace else {
                tracing::error!(app, "the phone is in no workspace of the person's");
                return false;
            };
            let (asked, wanted) = (app.clone(), workspace.clone());
            match self
                .worker
                .files()
                .ask(move |device| device.window_connection(&asked, &wanted))
                .and_then(|made| made.map_err(|error| format!("{error:#}")))
            {
                Ok(connection) => (workspace, Records::Workspace(connection)),
                Err(error) => {
                    tracing::error!(app, %error, "the app's window has no connection to its workspace");
                    return self.show_unopened(generation, app);
                }
            }
        } else {
            (String::new(), Records::Here(self.storage.clone()))
        };
        match open(&app, &workspace, records) {
            Ok(window) => {
                self.origin.borrow_mut().written = None;
                self.opened = Some((app, window));
                true
            }
            Err(error) => {
                tracing::error!(app, %error, "the app did not start");
                self.show_unopened(generation, app)
            }
        }
    }

    // Only the row carries feedback. No launch request survives the tap.
    fn show_unopened(&mut self, generation: u64, app: String) -> bool {
        {
            let mut origin = self.origin.borrow_mut();
            origin.unopened = Some((generation, app));
            origin.written = None;
        }
        self.instance.sync();
        self.exchange();
        true
    }

    /// Whether an app is open over the shell.
    #[must_use]
    pub fn opened(&self) -> Option<&str> {
        self.opened.as_ref().map(|(app, _)| app.as_str())
    }

    /// Back: close the app shown, and show the shell again.
    pub fn back(&mut self) -> bool {
        self.opened.take().is_some()
    }
}

impl ui::widget::Decorator for PhoneView {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        match &self.opened {
            Some((_, window)) => window,
            None => &self.shell,
        }
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        match &mut self.opened {
            Some((_, window)) => window,
            None => &mut self.shell,
        }
    }

    fn name(&self) -> &'static str {
        "PhoneView"
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        if !self.laid_out {
            self.laid_out = true;
            tilo_startup_metrics::mark("first-layout");
        }
        self.instance.sync();
        let exchanged = self.exchange();
        // A tap on one of the phone's notifications opens what the thing it is about is in.
        if let Some(app) = self.worker.take_open(self.joined.as_deref()) {
            *self.to_open.borrow_mut() = Some(app);
        }
        self.follow_workspace();
        let opened = self.open_asked();
        let child = self.inner_mut().update(state, path);
        exchanged || opened || child || self.shell.owes()
    }

    /// Android's Back, which nothing in the app shown over the shell took, closes that app.
    fn on_nav_gesture(
        &mut self,
        dir: ui::gesture::NavDirection,
        state: &AppModel,
        path: &ModelPath,
    ) -> bool {
        self.inner_mut().on_nav_gesture(dir, state, path)
            || (dir == ui::gesture::NavDirection::Back && self.back())
    }

    fn handle_event(
        &mut self,
        event: &ui::winit::event::WindowEvent,
        ctx: &mut ui::widget::EventCtx<'_>,
    ) {
        self.inner_mut().handle_event(event, ctx);
        if self.opened.is_none() {
            self.shell.flush();
        }
    }

    fn draw(&mut self, ctx: &mut ui::DrawCtx<'_>) {
        if !self.drew {
            self.drew = true;
            tilo_startup_metrics::mark("first-frame");
            crate::launch::shell_drew_first_frame();
        }
        let (scene, transform, text, theme, env) = ctx.parts();
        self.inner_mut()
            .draw_child(scene, transform, text, theme, &env);
    }

    fn needs_idle_sync(&self) -> bool {
        self.instance.pending() || self.inner().needs_idle_sync()
    }

    fn next_wake_deadline(&self) -> Option<tilo_process_services::time::Instant> {
        let instance = self
            .instance
            .wakes_in()
            .and_then(|wait| tilo_process_services::time::now().checked_add(wait));
        match (instance, self.inner().next_wake_deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// The shell the phone's window runs: the installed `so.tilo.shell`, which the APK carries
/// compiled and its first start installs, or this build's own copy, compiled here, where the
/// device holds none (a developer's build, a test).
///
/// # Errors
/// Neither the installed shell reads nor this build's copy compiles.
pub fn shell_packages() -> Result<Vec<Compiled>, String> {
    match bundle_of(tilolang_tilo::shell::SHELL_APP) {
        Ok(bundle) => tilolang_tilo::shell::installed(&bundle),
        Err(why) => {
            tracing::info!(
                why,
                "this device holds no shell; this build's own is compiled"
            );
            tilolang_tilo::shell::compile()
        }
    }
}

/// The shell's packages, once they are read: one read for the process, on a thread of its own.
static SHELL: std::sync::OnceLock<Result<Arc<Vec<Compiled>>, String>> = std::sync::OnceLock::new();

/// Who waits for [`SHELL`]: each is called once it is read.
static WAITING: std::sync::Mutex<Vec<Waker>> = std::sync::Mutex::new(Vec::new());

/// Start reading the shell's packages off the window's thread, once for the process: the launch
/// starts it before its window, so a window rarely waits for it.
pub fn read_shell() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let reading = std::thread::Builder::new()
            .name("tilo-phone-shell".into())
            .spawn(|| {
                // A read that panics still ends the wait: the window shows why, never a
                // loading state that does not end. A panic boundary, since a release
                // build aborts on a panic outside one.
                let read = tilo_rt::panic_boundary::isolate(shell_packages).unwrap_or_else(|_| {
                    Err("reading the shell stopped on an internal failure".to_owned())
                });
                let _ = SHELL.set(read.map(Arc::new));
                tilo_startup_metrics::mark("shell-read");
                let waiting = std::mem::take(
                    &mut *WAITING
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                for wake in waiting {
                    wake();
                }
            });
        if let Err(error) = reading {
            let _ = SHELL.set(Err(format!("the shell could not be read: {error}")));
        }
    });
}

/// The shell's packages if they are read; else `wake` is called once they are.
fn shell_read(wake: &Waker) -> Option<Result<Arc<Vec<Compiled>>, String>> {
    if let Some(read) = SHELL.get() {
        return Some(read.clone());
    }
    read_shell();
    WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(Arc::clone(wake));
    // Read between the look above and the wait: nothing will call it.
    SHELL.get().cloned()
}

/// The phone's window: the platform's loading state while the shell's packages are read, then
/// the shell's view ([`PhoneView`]). The window's thread never waits for the read, so a first
/// start that has to read a large shell draws and answers from its first frame.
pub struct PhoneWindow {
    shown: Shown,
}

enum Shown {
    /// What the view is made with once the shell is read, and what stands in meanwhile.
    Reading {
        made: Option<(Worker, Option<PathBuf>, Waker, crate::WindowWake)>,
        waiting: ui::widget::Element,
    },
    View(Box<PhoneView>),
    /// The shell did not read or its view did not start: why, in words.
    Failed(ui::widget::Element),
}

impl PhoneWindow {
    /// The window over `worker`'s device: see [`PhoneView::new`] for the rest.
    #[must_use]
    pub fn new(
        worker: Worker,
        storage: Option<PathBuf>,
        waker: Waker,
        woken: crate::WindowWake,
    ) -> Self {
        let mut window = Self {
            shown: Shown::Reading {
                made: Some((worker, storage, waker, woken)),
                waiting: Box::new(ui::widget::Spinner::new()),
            },
        };
        window.show_read();
        window
    }

    /// The shell's view, once the shell is read: `None` while it is read.
    #[must_use]
    pub fn view(&self) -> Option<&PhoneView> {
        match &self.shown {
            Shown::View(view) => Some(view),
            _ => None,
        }
    }

    /// The shell's view, once the shell is read.
    pub fn view_mut(&mut self) -> Option<&mut PhoneView> {
        match &mut self.shown {
            Shown::View(view) => Some(view),
            _ => None,
        }
    }

    /// Show the shell's view if the shell is read.
    fn show_read(&mut self) -> bool {
        let Shown::Reading { made, .. } = &mut self.shown else {
            return false;
        };
        let Some((_, _, waker, _)) = made.as_ref() else {
            return false;
        };
        let Some(read) = shell_read(waker) else {
            return false;
        };
        let Some((worker, storage, waker, woken)) = made.take() else {
            return false;
        };
        let opened = read.and_then(|compiled| {
            PhoneView::new(worker, storage, waker, woken, compiled.as_ref().clone())
        });
        self.shown = match opened {
            Ok(view) => Shown::View(Box::new(view)),
            Err(why) => {
                tracing::error!(why, "the phone's view did not open");
                Shown::Failed(Box::new(ui::widget::EmptyState::new(why)))
            }
        };
        true
    }
}

impl ui::widget::Decorator for PhoneWindow {
    type Inner = dyn Widget;

    fn inner(&self) -> &(dyn Widget + 'static) {
        match &self.shown {
            Shown::Reading { waiting, .. } => waiting.as_ref(),
            Shown::View(view) => view.as_ref(),
            Shown::Failed(why) => why.as_ref(),
        }
    }

    fn inner_mut(&mut self) -> &mut (dyn Widget + 'static) {
        match &mut self.shown {
            Shown::Reading { waiting, .. } => waiting.as_mut(),
            Shown::View(view) => view.as_mut(),
            Shown::Failed(why) => why.as_mut(),
        }
    }

    fn name(&self) -> &'static str {
        "PhoneWindow"
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        let shown = self.show_read();
        self.inner_mut().update(state, path) || shown
    }
}

/// Where an app the phone opens keeps its records.
pub enum Records {
    /// On the phone, under the path given (in memory without one): only before a person's
    /// identity has the device, when there is no workspace for them to be in.
    Here(Option<PathBuf>),
    /// In the workspace, over the connection the device's daemon made for the app's window
    /// ([`tilo_runtime::in_process::Device::window_connection`]): kept in its one store and
    /// synced to the person's other devices, as any device's window keeps them.
    Workspace(tilo_runtime::in_process::WindowConnection),
}

/// The app `app` of `workspace`, run in this process from the tilolang package this device
/// installed and verified as a launch of it verifies it, shown in tilolang-process's in-process
/// window, keeping its records where `records` says: the phone starts no process, and a carried
/// app is as much the app's own threads as a fetched one.
///
/// # Errors
/// The phone holds no verified install of the app, or the app's instance does not start or join
/// its workspace.
pub fn open(
    app: &str,
    workspace: &str,
    records: Records,
) -> Result<tilolang_process::window::hosted::HostedWindow, String> {
    let bundle = bundle_of(app)?;
    let id = workspace_id(workspace);
    let opened = match records {
        Records::Here(storage) => {
            let route = tilolang_process::route_of(&bundle.meta, id, ME);
            let spec =
                tilolang_process::hosted::Spec::new(bundle.meta.app.clone(), workspace, 1, ME);
            tilolang_process::window::hosted::HostedWindow::in_process(spec, route, bundle, storage)
        }
        Records::Workspace(connection) => {
            // The person at the window is the one the device acts for: who their records and
            // their own workspace's documents are kept as.
            let person = connection.person;
            let route = tilolang_process::route_of(&bundle.meta, id, &person);
            let mut spec = tilolang_process::hosted::Spec::new(
                bundle.meta.app.clone(),
                workspace,
                connection.instance,
                &person,
            );
            // What the device said of the app's actions opens with the window, as with a launch:
            // what opening it runs (Files reading its folder) is decided from its first frame.
            spec.verdicts = connection.verdicts;
            tilolang_process::window::hosted::HostedWindow::in_process_joined(
                spec,
                route,
                bundle,
                (connection.collaboration, connection.identity),
            )
        }
    };
    opened.map_err(|error| format!("{app} did not start: {error}"))
}

/// The package `app` runs from: the tilolang package this device installed and verified as a
/// launch of it verifies it — the one its APK carried, installed at first start.
///
/// # Errors
/// The phone holds no verified install of the app.
pub fn bundle_of(app: &str) -> Result<Arc<Bundle>, String> {
    let payload = tilo_runtime::device::package_runs::verified_payload(app)?;
    Ok(Arc::new(
        Bundle::read(&payload).map_err(|error| format!("{app}: {error}"))?,
    ))
}

/// The workspace `workspace` names, as every route of it names it.
pub(crate) fn workspace_id(workspace: &str) -> uuid::Uuid {
    uuid::Uuid::parse_str(workspace)
        .unwrap_or_else(|_| uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, workspace.as_bytes()))
}

/// The phone's device as the origin of what the shell's view reads of it.
struct PhoneOrigin {
    worker: Worker,
    /// The generation of what it last wrote.
    written: Option<u64>,
    unopened: Option<(u64, String)>,
}

fn row_to_open(seen: &Seen, app: String) -> Option<String> {
    seen.apps
        .iter()
        .any(|row| row.key == app && row.pending.is_none())
        .then_some(app)
}

fn describe_unopened(seen: &mut Seen, unopened: Option<(u64, String)>) {
    // Preserve the workspace's own pending explanation. Never carry a local
    // refusal into another reading of the device or another workspace.
    if let Some((generation, app)) = unopened
        && generation == seen.generation
        && let Some(row) = seen.apps.iter_mut().find(|row| row.key == app)
        && row.pending.is_none()
    {
        row.pending = Some(CATALOG.t("phone-app-unavailable"));
    }
}

impl Origin for PhoneOrigin {
    fn name(&self) -> &'static str {
        "phone"
    }

    fn serves(&self, _capability: &str) -> bool {
        false
    }

    fn due(&self) -> bool {
        self.written != Some(self.worker.seen().generation)
    }

    fn poll(&mut self, cx: &OriginCx<'_>) -> Polled {
        let mut seen = self.worker.seen();
        if self.written == Some(seen.generation) {
            return Polled::default();
        }
        describe_unopened(&mut seen, self.unopened.take());
        // The workspace the phone is in, while it does not hold it yet: the window waits for it,
        // or says why its host did not let the phone in.
        let waiting = seen
            .workspace
            .as_deref()
            .filter(|workspace| seen.devices.signed_in && !crate::holds(&seen.devices, workspace));
        let held_back = waiting
            .filter(|workspace| seen.devices.own.as_deref() == Some(*workspace))
            .and_then(|_| seen.devices.own_refused.clone());
        let (held_back_title, held_back) = held_back
            .map(|refused| {
                let refused = refused.worded(tilo_runtime::in_process::DeviceKind::Phone);
                (refused.title, refused.words)
            })
            .unwrap_or_default();
        let devices = serde_json::json!({
            "signed_in": seen.devices.signed_in,
            "workspaces": seen.devices.workspaces,
            "workspace": seen.workspace.clone().unwrap_or_default(),
            "picked": seen.picked,
            "waiting": waiting.is_some(),
            "held_back": held_back,
            "held_back_title": held_back_title,
            "refused": seen.refused.unwrap_or_default(),
        });
        let apps = serde_json::json!({
            "installed": seen.apps,
            "refused": seen.apps_refused.unwrap_or_default(),
        });
        for (id, ty, reading) in [(DEVICES, "Devices", devices), (APPS, "Apps", apps)] {
            let ty = format!("{}#{ty}", tilolang_tilo::platform::DEVICE_APP);
            let Some(target) = ResourceRef::parse_id(id, &ty) else {
                tracing::error!(id, "the phone's reading names no resource");
                continue;
            };
            if let Err(error) = cx.host.runtime().set_reading(&target, &reading.to_string()) {
                tracing::error!(id, %error, "the phone's reading was not taken");
            }
        }
        self.written = Some(seen.generation);
        (cx.waker)();
        Polled::default()
    }

    fn deliver(
        &mut self,
        capability: &str,
        _payload: &serde_json::Value,
    ) -> tilolang_tilo::runtime::Delivery {
        tilolang_tilo::runtime::Delivery::Rejected(format!("the phone serves no `{capability}`"))
    }
}

/// What the shell's view asks on a phone, carried out by its device: a login, the workspace the
/// person chose, and the app they open. Nothing else is the phone's to do: anything else is
/// refused in words, never dropped.
struct PhoneInvoker {
    worker: Worker,
    to_open: Rc<RefCell<Option<String>>>,
}

impl PhoneInvoker {
    fn argument(invocation: &Invocation, name: &str) -> Option<String> {
        invocation
            .api_arguments()
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }
}

impl Invoker for PhoneInvoker {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let Invocation::Action { name, .. } = invocation else {
            return Invoked::Failed(
                "a phone's shell keeps no record of its own to change".to_owned(),
            );
        };
        let asked = |field: &str| {
            Self::argument(invocation, field)
                .ok_or_else(|| format!("`{name}` was asked without its `{field}`"))
        };
        let answer = match name.as_str() {
            "log-in" => asked("ticket").map(|ticket| self.worker.ask(Ask::LogIn(ticket))),
            "found" => {
                self.worker.ask(Ask::Found);
                Ok(())
            }
            "switch-workspace" => {
                asked("workspace").map(|workspace| self.worker.ask(Ask::Workspace(workspace)))
            }
            "open-app" => asked("app").map(|app| {
                *self.to_open.borrow_mut() = row_to_open(&self.worker.seen(), app);
            }),
            other => Err(format!("`{other}` is not something a phone does")),
        };
        match answer {
            Ok(()) => Invoked::Done(Value::Unit),
            Err(why) => Invoked::Failed(why),
        }
    }
}

/// The shell's packages and the platform's, as a page loads them, with the phone's invoker: what
/// the shell's view asks goes to the phone's device.
struct PhonePlatform {
    packages: Packages,
    invoker: PhoneInvoker,
    waker: Waker,
}

impl Platform for PhonePlatform {
    fn load(&self, host: &Host) -> u64 {
        let loaded = self.packages.load(host);
        host.runtime().set_invoker(PhoneInvoker {
            worker: self.invoker.worker.clone(),
            to_open: Rc::clone(&self.invoker.to_open),
        });
        loaded
    }

    fn locale(&self) -> Option<&dyn Locale> {
        self.packages.locale()
    }

    fn phrase(&self, id: &str, args: &[(String, String)]) -> String {
        self.packages.phrase(id, args)
    }

    fn phrase_in(&self, language: &str, id: &str, args: &[(String, String)]) -> String {
        self.packages.phrase_in(language, id, args)
    }

    fn now(&self) -> String {
        self.packages.now()
    }

    fn moment(&self) -> tilolang_tilo::instance::Zoned {
        self.packages.moment()
    }

    fn waker(&self) -> Waker {
        Arc::clone(&self.waker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_tap_cannot_replace_a_refusal_or_survive_a_changed_listing() {
        let app = "so.example.studio".to_owned();
        let mut seen = Seen {
            apps: vec![tilo_runtime::in_process::App {
                key: app.clone(),
                name: "Studio".to_owned(),
                icon: String::new(),
                category: String::new(),
                pending: Some("No source offers this app.".to_owned()),
            }],
            ..Seen::default()
        };
        let failed = Some((seen.generation, app.clone()));
        describe_unopened(&mut seen, failed.clone());
        assert_eq!(
            seen.apps[0].pending.as_deref(),
            Some("No source offers this app.")
        );
        assert!(row_to_open(&seen, app.clone()).is_none());
        seen.generation += 1;
        seen.apps[0].pending = None;
        describe_unopened(&mut seen, failed);
        assert!(seen.apps[0].pending.is_none());
        assert_eq!(row_to_open(&seen, app.clone()), Some(app.clone()));
        seen.apps.clear();
        describe_unopened(&mut seen, Some((1, app.clone())));
        assert!(seen.apps.is_empty());
        assert!(row_to_open(&seen, app).is_none());
    }
}
