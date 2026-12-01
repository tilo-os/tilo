//! The one mount: a window that shows a view and keeps no record of its own.
//!
//! A tl window and the Phone mount the view of their app instance directly: the app's id, title,
//! icon and behaviour, the capture scenarios it stages, and the widget it shows. Nothing of a
//! workspace record is opened or kept — the instance keeps its own state — so the launch has no
//! [`ApplicationDefinition`](crate::application::ApplicationDefinition) and no
//! [`ProcessContext`](crate::application::ProcessContext).
//!
//! What a mounted window still has is everything around the view: the launch's identity (who the
//! window is for, in which workspace, keeping its files where), its save status, the items a
//! search hit or an agent opens, the capture's staged scene, and the presentation an agent reads
//! (`render`, `outline`) or asks for (`activate`). A mount builds the root the window's
//! [`App`](crate::App) shows; the toolkit half of that root is the mount implementation's (a tl
//! window's is `tilo-app`'s, over [`HostedWindow`]).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use tilo_ui_base::i18n::EmbeddedCatalog;
use tilo_ui_base::permissions::MemberId;

use crate::application::{ComponentBehaviour, ComponentRunnerInputs, LaunchOption, MountIdentity};
use crate::headless::Driver;
use crate::launch::{LaunchArgs, LaunchError};
use crate::storage::AppFiles;
use crate::widget::{AppWidget, IconDescriptor};

mod save_notice;
mod saves;
pub use saves::Saves;

/// What a view is built for. Only a [`Live`](RunMode::Live) view starts work that reaches outside
/// the process; a screenshot ([`Capture`](RunMode::Capture)) must come out the same on every
/// machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMode {
    /// A window someone uses: real sources, and the work that keeps them current.
    Live,
    /// A screenshot (`--shots`, `--shots-dir`, `--responsive-matrix`) or a drive built from a
    /// scenario's fixtures: the fixtures instead of devices, networks and clocks, and nothing that
    /// reaches outside the process.
    Capture,
}

impl RunMode {
    /// Whether the view may start work that reaches outside the process.
    #[must_use]
    pub fn is_live(self) -> bool {
        self == Self::Live
    }
}

/// A view a capture stages in its own state: what a scenario's selection, open menu or drag is,
/// once the window is laid out. A view that stages nothing answers none.
pub trait Staged: 'static {
    /// Stage `scenario` in this view's own state.
    fn stage(&mut self, scenario: Option<&str>);

    /// Present the window's saves as the captured scene leaves them, forgetting the wall time
    /// staging spent: the frame shows the save, not how fast the machine was.
    fn settle_saves_for_capture(&mut self) {}
}

type Stage = Box<dyn FnMut(Option<&str>)>;
type StageList = Vec<(Weak<()>, Stage)>;
type Opener = Box<dyn FnMut(&str) -> Result<(), String>>;
type OpenerList = Vec<(Weak<()>, Opener)>;

/// The view-state callbacks of one window: how it stages a capture, and how it shows the item a
/// search hit or an agent's `open` names, tied to the window's scope (a row of an `Each` drops its
/// callbacks with the row).
#[derive(Default)]
pub struct Stages {
    stages: Rc<RefCell<StageList>>,
    openers: Rc<RefCell<OpenerList>>,
}

impl Clone for Stages {
    fn clone(&self) -> Self {
        Self {
            stages: Rc::clone(&self.stages),
            openers: Rc::clone(&self.openers),
        }
    }
}

/// Run every live callback of `list`, in registration order. The list is taken first so a callback
/// may register another without a reentrant borrow.
fn run_live<F: ?Sized>(
    list: &RefCell<Vec<(Weak<()>, Box<F>)>>,
    mut call: impl FnMut(&mut F),
) -> bool {
    let mut current = std::mem::take(&mut *list.borrow_mut());
    let mut ran = false;
    current.retain_mut(|(alive, callback)| {
        if alive.strong_count() == 0 {
            return false;
        }
        call(callback);
        ran = true;
        true
    });
    let mut kept = list.borrow_mut();
    current.append(&mut kept);
    *kept = current;
    ran
}

impl Stages {
    /// A window's stages, with nothing staged yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&self, alive: Weak<()>, stage: Stage) {
        self.stages.borrow_mut().push((alive, stage));
    }

    /// Run every live stage callback for `scenario`, in registration order.
    pub fn run(&self, scenario: Option<&str>) {
        run_live(&self.stages, |stage| stage(scenario));
    }

    fn push_opener(&self, alive: Weak<()>, opener: Opener) {
        self.openers.borrow_mut().push((alive, opener));
    }

    /// Whether any live view shows the items search hits open.
    #[must_use]
    pub fn opens(&self) -> bool {
        self.openers
            .borrow()
            .iter()
            .any(|(alive, _)| alive.strong_count() > 0)
    }

    /// Show the item at `anchor` in every view that opens items.
    ///
    /// # Errors
    /// No live view opens items, or the one that does refused the anchor.
    pub fn open(&self, anchor: &str) -> Result<(), String> {
        let mut opened = false;
        let mut refusal = None;
        let ran = run_live(&self.openers, |open| match open(anchor) {
            Ok(()) => opened = true,
            Err(reason) => refusal = Some(reason),
        });
        match (ran, opened, refusal) {
            (false, ..) => Err("this app does not open items".into()),
            (true, true, _) | (true, false, None) => Ok(()),
            (true, false, Some(reason)) => Err(reason),
        }
    }
}

/// What a mounted window is: a window-only app.
pub trait Mounted: Sync {
    /// The application id, e.g. `"so.tilo.lang"` or the package's signed id.
    fn app_id(&self) -> &'static str;
    /// What the window is called.
    fn title(&self) -> &'static str;
    /// The named icon its window's bar and the desktop show; `None` for the id's last segment.
    fn icon(&self) -> Option<&'static str>;
    /// The resource kind the window publishes itself as: what an agent's `render` or `outline`
    /// names.
    fn kind(&self) -> &'static str;
    /// What the window calls that resource in the palette and History.
    fn label(&self) -> &'static str;
    /// How every window hosting the app treats it.
    fn behaviour(&self) -> ComponentBehaviour {
        ComponentBehaviour::DEFAULT
    }
    /// The app's message catalogue, loaded before the root is built.
    fn catalog(&self) -> Option<&'static EmbeddedCatalog> {
        None
    }
    /// Named screenshot scenarios for `--shots --scenario NAME`.
    fn scenarios(&self) -> &'static [&'static str] {
        &[]
    }
    /// The viewport a capture of `scenario` is drawn at, unless `--viewport` names one.
    fn shot_viewport(&self, _scenario: Option<&str>) -> (u32, u32) {
        crate::launch::DEFAULT_VIEWPORT
    }
    /// What a person does in a scenario's scene that its actions and staged state cannot show.
    ///
    /// # Errors
    /// The scene did not run whole, in the words of the step that failed and why.
    fn scenario_input(&self, scenario: Option<&str>, driver: &mut Driver) -> Result<(), String> {
        let _ = (scenario, driver);
        Ok(())
    }
    /// Build the window's root: the view it shows, wrapped in the mount's presentation, saves and
    /// publication.
    fn build_root(&self, cx: &MountCx<'_>) -> Box<dyn AppWidget>;
    /// What this process's launch of the window is: its identity, the profile it keeps its files
    /// in, and the presentation it draws with.
    ///
    /// # Errors
    /// The launch names a package this process is not, or its profile cannot be made.
    #[cfg(not(target_arch = "wasm32"))]
    fn prepare(&self, args: &LaunchArgs) -> Result<PreparedMount, LaunchError>;
}

/// What a root is built with: who the window is for, what the launch handed it, and the hooks the
/// view registers.
pub struct MountCx<'a> {
    mount: &'static dyn Mounted,
    plan: &'a WindowPlan,
}

impl MountCx<'_> {
    /// The app this window shows.
    #[must_use]
    pub fn mount(&self) -> &'static dyn Mounted {
        self.mount
    }

    /// Who the window is for.
    #[must_use]
    pub fn me(&self) -> &MemberId {
        &self.plan.identity.author
    }

    /// The workspace the launch names, when it names one.
    #[must_use]
    pub fn workspace(&self) -> Option<&str> {
        self.plan.identity.workspace.as_deref()
    }

    /// The app's private file areas on this profile.
    #[must_use]
    pub fn files(&self) -> AppFiles {
        self.plan.files.clone()
    }

    /// The content store the window writes pictures and files into.
    #[must_use]
    pub fn content(&self) -> Option<&tilo_content::ContentStore> {
        self.plan.content.as_ref()
    }

    /// What the app's own saves are reported into: the window's one save status.
    #[must_use]
    pub fn saves(&self) -> Saves {
        self.plan.saves.clone()
    }

    /// What the profile this window keeps its files in holds, for the root to keep alive: the
    /// directory of a private or `--data-dir` profile, removed with the window.
    #[must_use]
    pub fn keep(&self) -> Option<Rc<dyn std::any::Any>> {
        self.plan.keep.clone()
    }

    /// The callbacks the window registered for staging and opening, for the root that keeps them.
    #[must_use]
    pub fn stages(&self) -> Stages {
        self.plan.stages.clone()
    }

    /// The scope the window's registered callbacks live in, for the root to hold.
    #[must_use]
    pub fn alive(&self) -> Rc<()> {
        Rc::clone(&self.plan.alive)
    }

    /// What the view is built for.
    #[must_use]
    pub fn mode(&self) -> RunMode {
        self.plan.mode
    }

    /// The arguments the launch named.
    #[must_use]
    pub fn arguments(&self) -> &[String] {
        &self.plan.arguments
    }

    /// The value of the app's own option `name`, when the launch named it.
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&str> {
        self.plan
            .options
            .iter()
            .find(|option| option.name == name)
            .and_then(|option| option.value.as_deref())
    }

    /// Whether the launch named the app's own switch `name`.
    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        self.plan.launch_flags.contains(&name)
    }

    /// The item the launch asked to show, until a view that opens items has shown it.
    #[must_use]
    pub fn reveal(&self) -> Option<&str> {
        self.plan.reveal.as_deref()
    }

    /// Show what a search hit or an agent's `open` names: `open` runs with its anchor and may
    /// refuse it by returning `Err`.
    pub fn on_open<O: tilo_resource::Outcome>(&self, mut open: impl FnMut(&str) -> O + 'static) {
        self.plan.stages.push_opener(
            Rc::downgrade(&self.plan.alive),
            Box::new(move |anchor| {
                open(anchor)
                    .into_result()
                    .map_err(|refusal| refusal.reason().to_owned())
            }),
        );
    }

    /// Stage the screenshot scenario in the view's own state, once the window is laid out.
    pub fn on_stage(&self, stage: impl FnMut(Option<&str>) + 'static) {
        self.plan
            .stages
            .push(Rc::downgrade(&self.plan.alive), Box::new(stage));
    }
}

/// What one window's launch prepared, before and after its root was built: the identity, profile
/// and presentation, the save status and stages the root answers through, and the root itself.
pub struct PreparedMount {
    pub mount: &'static dyn Mounted,
    pub plan: WindowPlan,
    pub root: Box<dyn AppWidget>,
    pub runner_inputs: ComponentRunnerInputs,
}

/// What a window is built with, filled by the mount's [`Mounted::prepare`]: kept after the launch
/// so the root answers through it for as long as the window runs.
pub struct WindowPlan {
    pub identity: MountIdentity,
    pub files: AppFiles,
    pub content: Option<tilo_content::ContentStore>,
    pub saves: Saves,
    pub stages: Stages,
    /// Held by the window's root as long as the callbacks registered through a [`MountCx`] live.
    pub alive: Rc<()>,
    pub mode: RunMode,
    pub arguments: Vec<String>,
    pub options: Vec<LaunchOption>,
    pub launch_flags: &'static [&'static str],
    /// The item the launch asked to show.
    pub reveal: Option<String>,
    /// A private or `--data-dir` profile the window keeps its files in, held with the root so the
    /// directory lives as long as the window does.
    pub keep: Option<Rc<dyn std::any::Any>>,
}

impl WindowPlan {
    /// A fresh plan for one window, holding no callbacks and no saves.
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "a window's whole launch, said once where it is prepared"
    )]
    pub fn new(
        identity: MountIdentity,
        files: AppFiles,
        content: Option<tilo_content::ContentStore>,
        mode: RunMode,
        arguments: Vec<String>,
        options: Vec<LaunchOption>,
        launch_flags: &'static [&'static str],
        reveal: Option<String>,
        keep: Option<Rc<dyn std::any::Any>>,
    ) -> Self {
        Self {
            identity,
            files,
            content,
            saves: Saves::default(),
            stages: Stages::new(),
            alive: Rc::new(()),
            mode,
            arguments,
            options,
            launch_flags,
            reveal,
            keep,
        }
    }

    /// The context the mount's root is built with.
    #[must_use]
    pub fn cx(&self, mount: &'static dyn Mounted) -> MountCx<'_> {
        MountCx { mount, plan: self }
    }

    /// The root for this window: `mount`'s view, built through [`Mounted::build_root`].
    #[must_use]
    pub fn build(
        self,
        mount: &'static dyn Mounted,
        runner_inputs: ComponentRunnerInputs,
    ) -> PreparedMount {
        if let Some(catalog) = mount.catalog() {
            catalog.ensure();
        } else {
            // A window with no catalogue of its own still speaks the person's language: the
            // toolkit's own labels are part of every window.
            tilo_ui_base::i18n::I18nManager::register_widget_messages();
        }
        let root = {
            let cx = self.cx(mount);
            mount.build_root(&cx)
        };
        PreparedMount {
            mount,
            plan: self,
            root,
            runner_inputs,
        }
    }
}

/// The window's own window: the named icon, or the id's last segment as the framework named it.
#[must_use]
pub fn icon(mount: &dyn Mounted) -> IconDescriptor {
    IconDescriptor::Named(
        mount
            .icon()
            .unwrap_or_else(|| {
                mount
                    .app_id()
                    .rsplit('.')
                    .next()
                    .unwrap_or_else(|| mount.app_id())
            })
            .to_owned(),
    )
}

/// Run the launch of `mount`: the live window, or `--shots` and the other standard launch modes.
#[cfg(feature = "host")]
pub fn run(mount: &'static dyn Mounted) {
    crate::launch::run_or_exit(&spec(mount));
}

/// The launch specification of a mounted window: the standard launch modes, `--data-dir`, and the
/// connection a process that is its own launcher hands its window.
#[cfg(feature = "host")]
#[must_use]
pub fn spec(mount: &'static dyn Mounted) -> crate::launch::LaunchSpec {
    crate::launch::LaunchSpec::mounted(mount)
        .native_services()
        .allowed_options(&["--data-dir"])
        .allowed_live_options(&["--data-dir"])
        // A mounted window holds no record, so it attaches to no runtime beside it; a process that
        // is its own launcher (the Phone) hands its window the connection it made for it.
        .runtime_attachment(|_| crate::launch::connection_handed())
}

/// The window's save status: the one surface its bar says, fed by the app's own [`Saves`].
pub use saves::SaveIndicator;

/// Stage `scenario` (`None` for a plain `--shots`) in the window `driver` shows: the mount's
/// view-state callbacks, the view's own staged state, then the person's input and the frame that
/// settles. A scenario that did not run whole fails here, in the words of the step that failed.
///
/// # Errors
/// The scenario's input could not be driven, or the window's staged scene never settled.
#[cfg(feature = "host")]
pub(crate) fn stage(
    driver: &mut Driver,
    mount: &'static dyn Mounted,
    scenario: Option<&str>,
) -> Result<(), LaunchError> {
    // The launch's own frame settles first: the staged scene meets the window it is staged in.
    driver.wait_until(tilo_process_services::time::Duration::ZERO, |_| true);
    driver.relayout();
    if let Some(staged) =
        tilo_ui_base::widget::capability::capability_mut::<dyn Staged>(driver.root_widget_mut())
    {
        staged.stage(scenario);
    }
    driver.relayout();
    mount.scenario_input(scenario, driver).map_err(|error| {
        LaunchError::Operation(format!(
            "{} scenario {:?} failed: {error}",
            mount.title(),
            scenario.unwrap_or("default")
        ))
    })?;
    driver
        .wait_for_visuals(settle_bound())
        .map_err(|error| match scenario {
            Some(name) => LaunchError::Operation(format!(
                "{} scenario {name:?} did not settle: {error}",
                mount.title()
            )),
            None => LaunchError::Operation(format!("{} did not settle: {error}", mount.title())),
        })?;
    if let Some(staged) =
        tilo_ui_base::widget::capability::capability_mut::<dyn Staged>(driver.root_widget_mut())
    {
        staged.settle_saves_for_capture();
    }
    driver.relayout();
    Ok(())
}

/// How long a capture waits for its view's asynchronous work (a page render, a decode, a fixture
/// read) before refusing to capture a placeholder. `TILO_CAPTURE_SETTLE_MS` shortens it.
#[cfg(feature = "host")]
fn settle_bound() -> tilo_process_services::time::Duration {
    const SETTLE: tilo_process_services::time::Duration =
        tilo_process_services::time::Duration::from_secs(30);
    std::env::var("TILO_CAPTURE_SETTLE_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|millis| *millis > 0)
        .map_or(SETTLE, tilo_process_services::time::Duration::from_millis)
}
