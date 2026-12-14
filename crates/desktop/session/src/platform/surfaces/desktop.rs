//! The desktop under the windows.
//!
//! [`desktop`] makes the [`ShellDesktop`] a session runs the desktop on: the policy that keeps its
//! windows as tabs of the desktop's workspaces ([`tilo_desktop_policy`]), the desktop's pass, and
//! the shell's published side. The tilolang shell draws the desktop and its wells place the windows
//! ([`super::WellPolicy`]), reading the same desktop; nothing of it is drawn here. A floating
//! window carried by its bar, or by a press made with Super held anywhere on it, is the desktop's
//! to move and put down.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tilo_compositor::LayoutRect;
use tilo_compositor::gestures::GestureConfig;
use tilo_session_core::surface::{ShellSurface, SurfaceLayer};

use tilo_desktop_policy::DesktopPolicy;
use tilo_desktop_policy::displays::Output;

use super::gestures::ShellGesture;

/// What wakes the session's loop when the desktop's handle queues a command for its next pass:
/// set once the session's loop is up ([`ShellDesktop::wake_loop_with`]).
type LoopWake = Arc<std::sync::Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

/// The desktop every clone shares.
struct Desktop {
    policy: DesktopPolicy,
    /// Where the desktop begins in the logical layout: the top-left of the outputs' bounding box.
    origin: (i32, i32),
    /// How wide the outputs' bounding box is, as the policy was last told it.
    width: u32,
    /// Something asked for the desktop's next pass: a command queued on its handle, or a change
    /// to its windows the policy made.
    asked: Arc<AtomicBool>,
    /// The session's own wake, once the session has one: a command queued on the handle waits for
    /// the desktop's next pass, which only a pass of the session's loop runs, so the handle wakes
    /// that loop as well and the command is not left for an unrelated event.
    loop_wake: LoopWake,
    /// Moves with every pass the desktop ran and every action run on it.
    revision: u64,
    /// A pass since the last frame changed what the shell shows: the next frame is drawn for it.
    /// A pass that changed nothing (most of them: every wake of the session's loop asks for one)
    /// draws no frame, so a still desktop presents none.
    shown_changed: bool,
    /// What the gestures the desktop took asked, for the session to carry out.
    gestures: Vec<ShellGesture>,
    /// How the desktop reads touchpad gestures; `None` leaves every one to the clients.
    gesture_config: Option<GestureConfig>,
    /// The monitor on each output, as the compositor knows it.
    monitors: Vec<(LayoutRect, String)>,
    /// The monitor the person made primary, while it is lit.
    primary: Option<String>,
    /// The shell's published side ([`ShellDesktop::run_desktop`]).
    verbs: Option<tilo_session_core::desktop::shell_verbs::ShellVerbs>,
}

impl Desktop {
    /// The monitors the compositor holds, and the one the person made primary: told before any
    /// window is placed, so the desktop knows how many displays it spreads over (and its strips
    /// which display each is shown on) even while there is no window to place.
    fn set_monitors(&mut self, monitors: &[(LayoutRect, String)], primary: Option<&str>) {
        monitors.clone_into(&mut self.monitors);
        self.primary = primary.map(str::to_owned);
        let Some(bounds) = monitors
            .iter()
            .map(|(rect, _)| *rect)
            .reduce(LayoutRect::merge)
        else {
            return;
        };
        let displays: Vec<Output> = monitors
            .iter()
            .map(|(rect, monitor)| Output {
                primary: primary == Some(monitor.as_str()),
                monitor: monitor.clone(),
                rect: ui::kurbo::Rect::new(
                    f64::from(rect.loc.x.saturating_sub(bounds.loc.x)),
                    f64::from(rect.loc.y.saturating_sub(bounds.loc.y)),
                    f64::from(rect.loc.x.saturating_sub(bounds.loc.x)) + f64::from(rect.size.w),
                    f64::from(rect.loc.y.saturating_sub(bounds.loc.y)) + f64::from(rect.size.h),
                ),
            })
            .collect();
        if self.policy.set_displays(&displays) {
            self.ask();
        }
    }

    /// Stand over `outputs`' bounding box: the policy lays the workspaces out against it.
    fn cover(&mut self, outputs: &[LayoutRect]) {
        let Some(bounds) = outputs.iter().copied().reduce(LayoutRect::merge) else {
            return;
        };
        let Ok(width) = u32::try_from(bounds.size.w) else {
            return;
        };
        self.origin = (bounds.loc.x, bounds.loc.y);
        let width = width.max(1);
        if width != self.width {
            self.width = width;
            self.policy.set_viewport_width(f64::from(width));
        }
        // Each display holds its own windows. A monitor is known by where
        // it sits, as the policy is told it, and the primary one is the
        // display the person chose for their bar, windows and sheets.
        let primary = self.primary.clone();
        let displays: Vec<Output> = outputs
            .iter()
            .map(|output| {
                let x = f64::from(output.loc.x.saturating_sub(bounds.loc.x));
                let y = f64::from(output.loc.y.saturating_sub(bounds.loc.y));
                let monitor = self
                    .monitors
                    .iter()
                    .find(|(rect, _)| rect == output)
                    .map_or_else(
                        || format!("output:{},{}", output.loc.x, output.loc.y),
                        |(_, monitor)| monitor.clone(),
                    );
                Output {
                    primary: primary.as_deref() == Some(monitor.as_str()),
                    monitor,
                    rect: ui::kurbo::Rect::new(
                        x,
                        y,
                        x + f64::from(output.size.w),
                        y + f64::from(output.size.h),
                    ),
                }
            })
            .collect();
        if self.policy.set_displays(&displays) {
            self.ask();
        }
    }

    /// Ask for the desktop's next pass.
    fn ask(&self) {
        self.asked.store(true, Ordering::Release);
    }

    /// The logical point `(x, y)` in the desktop's own coordinates.
    fn point(&self, x: f64, y: f64) -> ui::kurbo::Point {
        let (ox, oy) = self.origin;
        ui::kurbo::Point::new(x - f64::from(ox), y - f64::from(oy))
    }
}

/// [`ShellDesktop::waking`]: asks for the desktop's pass, then wakes the loop that runs it.
struct Asking {
    asked: Arc<AtomicBool>,
    loop_waker: std::task::Waker,
}

impl std::task::Wake for Asking {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.asked.store(true, Ordering::Release);
        self.loop_waker.wake_by_ref();
    }
}

/// The desktop under every window; a clone is the same desktop.
#[derive(Clone)]
pub struct ShellDesktop {
    desktop: Rc<RefCell<Desktop>>,
}

/// A desktop of the person's own workspace `workspace` with one empty strip (`salt` seeds its
/// ids): what the session runs the desktop on and the shell's wells place the windows from
/// ([`ShellDesktop::well_policy`]).
#[must_use]
pub fn desktop(workspace: tilo_desktop_model::WorkspaceId, salt: u16) -> ShellDesktop {
    shelled(DesktopPolicy::new(workspace, salt))
}

/// A desktop with no workspace yet: what a session starts with, showing the workspaces its
/// device's daemon says it holds and none of its own making.
#[must_use]
pub fn empty_desktop(salt: u16) -> ShellDesktop {
    shelled(DesktopPolicy::empty(salt))
}

/// The session's shell over `policy`, and the loop its windows' asks wake.
fn shelled(policy: DesktopPolicy) -> ShellDesktop {
    let handle = policy.handle().clone();
    let asked = Arc::new(AtomicBool::new(true));
    // What another surface commands of the desktop — the chrome's own actions, an agent's — is
    // queued on its handle and taken up by the desktop's next pass: the handle asks for it, so the
    // desktop keeps its windows where the person put them.
    let loop_wake: LoopWake = Arc::new(std::sync::Mutex::new(None));
    let waking = Arc::clone(&asked);
    let waking_loop = Arc::clone(&loop_wake);
    handle.set_wake(Arc::new(move || {
        waking.store(true, Ordering::Release);
        let wake = waking_loop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(wake) = wake {
            wake();
        }
    }));
    ShellDesktop {
        desktop: Rc::new(RefCell::new(Desktop {
            policy,
            origin: (0, 0),
            width: 0,
            asked,
            loop_wake,
            revision: 0,
            shown_changed: false,
            gestures: Vec::new(),
            gesture_config: Some(GestureConfig::default()),
            monitors: Vec::new(),
            primary: None,
            verbs: None,
        })),
    }
}

impl ShellDesktop {
    /// Wake `wake` whenever the desktop's handle queues a command for its next pass: the session's
    /// loop is what runs that pass, and what an open or a command asked of the desktop must not
    /// wait on an unrelated event to be taken up.
    pub fn wake_loop_with(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *self
            .desktop
            .borrow()
            .loop_wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wake);
    }

    /// The session's one wake: `loop_waker` woken, and the desktop's next pass asked for. What
    /// wakes the loop has something for it — a search source's answer, a setting, a control
    /// socket's ask, an app's answer — and the desktop's pass is where the shell takes most of it
    /// up (the palette merging an answer among them), so a wake that only woke the loop left it
    /// for whichever command asked for the desktop next.
    #[must_use]
    pub fn waking(&self, loop_waker: std::task::Waker) -> std::task::Waker {
        std::task::Waker::from(Arc::new(Asking {
            asked: Arc::clone(&self.desktop.borrow().asked),
            loop_waker,
        }))
    }

    /// The desktop's policy, for everything else a session drives on it
    /// (strips and workspaces, the tree it keeps).
    pub fn with_policy<R>(&self, read: impl FnOnce(&mut DesktopPolicy) -> R) -> R {
        read(&mut self.desktop.borrow_mut().policy)
    }

    /// The tab of the window `window` draws once it mapped, which a press in it belongs to; `None`
    /// for a window the layout holds no tab of (a layer, a dialog).
    #[must_use]
    pub fn tab_of(&self, window: u64) -> Option<tilo_desktop_model::TabId> {
        self.desktop.borrow().policy.tab_of(window)
    }

    /// The desktop's policy, held: what the window policy placing its windows changes.
    pub(super) fn policy(&self) -> std::cell::RefMut<'_, DesktopPolicy> {
        std::cell::RefMut::map(self.desktop.borrow_mut(), |desktop| &mut desktop.policy)
    }

    /// Where the desktop begins in the logical layout: what the shell's own layers and the windows'
    /// controls are placed from.
    #[must_use]
    pub fn origin(&self) -> (i32, i32) {
        self.desktop.borrow().origin
    }

    /// Stand over `outputs`, as the compositor lists them now.
    pub fn cover(&self, outputs: &[LayoutRect]) {
        self.desktop.borrow_mut().cover(outputs);
    }

    /// The monitors the compositor holds and the one made primary: the desktop reconciles its
    /// partition from them, so its strips know their display before a window is placed.
    pub(super) fn monitors(&self, monitors: &[(LayoutRect, String)], primary: Option<&str>) {
        self.desktop.borrow_mut().set_monitors(monitors, primary);
    }

    /// Ask for the desktop's next pass: its model changed, or something queued on its handle
    /// waits for it.
    pub fn ask(&self) {
        self.desktop.borrow().ask();
    }

    /// Run the desktop's pass now ([`DesktopPolicy::step`]): the verbs queued since the last, its
    /// search, the activity the windows are served and the notifications, and the tree saved and
    /// shared.
    pub fn pass(&self) {
        let mut desktop = self.desktop.borrow_mut();
        desktop.asked.store(false, Ordering::Release);
        desktop.revision = desktop.revision.wrapping_add(1);
        let changed = desktop.policy.step();
        desktop.shown_changed |= changed;
    }

    /// Run the desktop's pass now when something asked for one ([`Self::pass`]): what a press
    /// asked of it (a row the search chose) is carried out in the turn that served the press,
    /// rather than in the next frame's.
    pub fn pass_if_asked(&self) {
        let asked = self.desktop.borrow().asked.load(Ordering::Acquire);
        if asked {
            self.pass();
        }
    }

    /// Apply the verbs the desktop queued since its last pass, and nothing else: the place a shell
    /// held for a launch in the turn it served the person's press stands before this turn's frame.
    pub fn apply_queued(&self) {
        self.desktop.borrow_mut().policy.apply_queued();
    }

    /// The apps whose windows keep what they show to themselves, as the
    /// session last learnt them: nothing the desktop names for the
    /// compositor to draw shows one of their windows.
    pub fn set_withheld_windows(&self, windows: Vec<(String, Option<u64>)>) {
        self.desktop
            .borrow()
            .policy
            .handle()
            .set_withheld_windows(windows);
    }

    /// Answer `look` and `read` of a window this session does not run, which
    /// the desktop publishes on the window's own resource: the tree holds what
    /// they say, and the session's [`tilo_session_core::surfaces::Look`] makes the picture. `None`
    /// for any other address.
    fn read_window(
        &self,
        address: &ui::tilo_actions::ActionAddress,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<
        Option<tilo_ui_base::host_operation::ResourceOperationStart>,
        ui::tilo_actions::ApiError,
    > {
        use tilo_session_core::desktop::window;
        let reads = address.action == "look" || address.action == "read";
        let Some(tab) = window::resource_tab(&address.resource).filter(|_| reads) else {
            return Ok(None);
        };
        let desktop = self.desktop.borrow();
        let handle = desktop.policy.handle();
        let Some(shown) = handle.read(|tree| window::shown(tree, tab)) else {
            // Not a window this session does not run: the tree publishes no
            // read action of it, so the address names nothing.
            return Err(ui::tilo_actions::ApiError::Unknown(address.clone()));
        };
        if address.action == "look" {
            // A window whose app keeps what it shows to itself is never
            // pictured, however it was asked: the address is not offered
            // while it is withheld, and a catalogue read before then does not
            // outlive it.
            if handle.withholds(&shown.app_id) {
                return Err(ui::tilo_actions::ApiError::Unavailable {
                    code: "withheld".into(),
                    reason: "this app's window keeps what it shows to itself".into(),
                });
            }
            let shot = look
                .window(shown.window, &shown.workspace)
                .map_err(|reason| ui::tilo_actions::ApiError::Unavailable {
                    code: "no_picture".into(),
                    reason,
                })?;
            return Ok(Some(
                tilo_ui_base::host_operation::ResourceOperationStart::Completed(
                    ui::tilo_actions::ActionOutput {
                        value: Some(serde_json::json!({
                            "title": shown.title,
                            "app": shown.app_id,
                            "width": shot.width,
                            "height": shot.height,
                            "content": shot.content,
                        })),
                        resources: vec![shot.content],
                    },
                ),
            ));
        }
        Ok(Some(
            tilo_ui_base::host_operation::ResourceOperationStart::Completed(
                ui::tilo_actions::ActionOutput {
                    value: Some(serde_json::json!({
                        "title": shown.title,
                        "app": shown.app_id,
                    })),
                    resources: Vec::new(),
                },
            ),
        ))
    }

    /// Carry out the shell's own verb at `address` ([`Self::run_desktop`]).
    fn invoke_verb(
        &self,
        address: &ui::tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<
        Option<tilo_ui_base::host_operation::ResourceOperationStart>,
        ui::tilo_actions::ApiError,
    > {
        let desktop = self.desktop.borrow();
        let Some(verbs) = desktop.verbs.as_ref() else {
            return Ok(None);
        };
        Ok(verbs
            .invoke(address, arguments)?
            .map(tilo_ui_base::host_operation::ResourceOperationStart::Completed))
    }

    /// Answer the platform search API's `open` with the desktop's own search: a window's search
    /// control, its toolbar's magnifier, Ctrl+K and an agent all ask the platform to search, and
    /// the platform's search is the one that knows the person's apps, their files, what apps hold
    /// and the desktop's windows. Opening it here means the same search every way into search
    /// reaches.
    ///
    /// `None` when `address` is not the platform search API.
    fn open_platform_search(
        &self,
        address: &ui::tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Option<tilo_ui_base::host_operation::ResourceOperationStart> {
        if !ui::widget::search_request::is_search_address(address) {
            return None;
        }
        let request = ui::widget::search_request::SearchRequest::from_arguments(arguments);
        let handle = self.desktop.borrow().policy.handle().clone();
        handle.open_search(ui::search::Scope::Workspace, request.query);
        Some(
            tilo_ui_base::host_operation::ResourceOperationStart::Completed(
                ui::tilo_actions::ActionOutput::default(),
            ),
        )
    }

    /// Publish the shell's own verbs `verbs` on this desktop.
    pub fn run_desktop(&self, verbs: tilo_session_core::desktop::shell_verbs::ShellVerbs) {
        self.desktop.borrow_mut().verbs = Some(verbs);
    }

    /// The action a row chosen in search runs, for the session's action API to run as the app's
    /// own control would.
    pub fn take_unrouted_control(&self) -> Option<ui::tilo_actions::ControlInvocation> {
        self.desktop
            .borrow_mut()
            .policy
            .pass_mut()
            .take_unrouted_control()
    }

    /// Read touchpad gestures by `config` from the next one on; `None`
    /// leaves them all to the clients.
    pub fn set_gestures(&self, config: Option<GestureConfig>) {
        self.desktop.borrow_mut().gesture_config = config;
    }

    /// How the desktop reads touchpad gestures.
    pub(super) fn gesture_config(&self) -> Option<GestureConfig> {
        self.desktop.borrow().gesture_config
    }

    /// The desktop took a gesture, and it asked `gesture` of it.
    pub(super) fn took_gesture(&self, gesture: ShellGesture) {
        self.desktop.borrow_mut().gestures.push(gesture);
    }

    /// The policy that places this desktop's windows where a tilolang shell's wells stand
    /// (`docs/designs/app-language/shell.md` §8.3). The windows keep their tabs in this
    /// desktop, so a place in the person's placement names the window's well.
    #[must_use]
    pub fn well_policy(&self) -> super::WellPolicy {
        super::WellPolicy::over(self.clone())
    }

    /// What the touchpad gestures the desktop took asked since the last
    /// call, oldest first.
    pub fn take_gestures(&self) -> Vec<ShellGesture> {
        std::mem::take(&mut self.desktop.borrow_mut().gestures)
    }

    /// What the desktop asked to open since the last call, oldest first:
    /// the apps the session plans and starts, and the tab each window the
    /// desktop held for them will take.
    pub fn take_launches(&self) -> Vec<tilo_desktop_policy::LaunchAsk> {
        self.with_policy(DesktopPolicy::take_launches)
    }

    /// The controls the windows' own content offers, each where it stands on
    /// the desktop ([`ui::window_targets`]): what an app describes of its
    /// window, moved from the window's place to where the desktop shows it.
    #[must_use]
    pub fn window_controls(&self) -> Vec<ui::window_targets::WindowControl> {
        let desktop = self.desktop.borrow();
        let (ox, oy) = desktop.origin;
        desktop
            .policy
            .handle()
            .window_controls()
            .into_iter()
            .map(|mut control| {
                control.rect.0 += f64::from(ox);
                control.rect.1 += f64::from(oy);
                control
            })
            .collect()
    }
}

impl tilo_session_core::surfaces::Published for ShellDesktop {
    fn resources(&mut self) -> Vec<ui::tilo_actions::ResourceSpec> {
        let desktop = self.desktop.borrow();
        let mut resources = desktop
            .verbs
            .as_ref()
            .map(tilo_session_core::desktop::shell_verbs::ShellVerbs::resources)
            .unwrap_or_default();
        resources.push(ui::widget::search_request::search_resource());
        resources
    }

    /// A window's own address is the shell's to answer, whether or not the window it names is on
    /// the desktop now: one that is gone is refused by name, never as an address nobody knows.
    fn claims(&self, address: &ui::tilo_actions::ActionAddress) -> bool {
        tilo_session_core::desktop::window::resource_tab(&address.resource).is_some()
    }

    fn revision(&self) -> Option<u64> {
        // What the desktop publishes moves with its passes and with its search, which the bar
        // above the windows moves as the person types there and the rows come in; and the shell's
        // own rows name the windows that stopped answering.
        let desktop = self.desktop.borrow();
        let handle = desktop.policy.handle();
        let unresponsive = handle.shared.borrow().unresponsive_revision;
        Some(
            desktop
                .revision
                .wrapping_add(handle.navigation_revision())
                .wrapping_add(handle.search_revision())
                .wrapping_add(unresponsive),
        )
    }

    fn invoke(
        &mut self,
        address: &ui::tilo_actions::ActionAddress,
        arguments: &serde_json::Map<String, serde_json::Value>,
        look: &mut tilo_session_core::surfaces::Look<'_>,
    ) -> Result<tilo_ui_base::host_operation::ResourceOperationStart, ui::tilo_actions::ApiError>
    {
        // What it publishes may move with any action run on it.
        {
            let mut desktop = self.desktop.borrow_mut();
            desktop.revision = desktop.revision.wrapping_add(1);
        }
        if let Some(answered) = self.read_window(address, look)? {
            return Ok(answered);
        }
        if let Some(answered) = self.open_platform_search(address, arguments) {
            return Ok(answered);
        }
        if let Some(answered) = self.invoke_verb(address, arguments)? {
            return Ok(answered);
        }
        Err(ui::tilo_actions::ApiError::Unknown(address.clone()))
    }

    fn accessible_labels(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// The controls the apps that draw the windows describe of their own content
    /// ([`ui::window_targets`]): a window's app keeps its widget tree to itself, so this is the
    /// one place they are named.
    fn controls(&mut self) -> Vec<ui::window_targets::WindowControl> {
        self.window_controls()
    }

    fn press(&mut self, name: &str) -> Result<(), String> {
        self.press_action(
            name,
            ui::window_targets::TargetAction::Activate,
            tilo_session_core::surfaces::PressBy::Caller,
        )
    }

    /// Act on the control that does `identity`, in whichever window draws it: the one the desktop
    /// lists, so what the window composed around the control and what the person's language
    /// calls it are not in the way.
    fn press_identity(
        &mut self,
        identity: &str,
        action: ui::window_targets::TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        let desktop = self.desktop.borrow();
        // The window in front answers first, where it draws the control: a person pointing at it
        // presses that window's, never one behind it.
        desktop
            .policy
            .handle()
            .press_window_control_doing(identity, action, by)
    }

    /// A window whose dialog is open is what the person works in: a press by name reaches the
    /// control the dialog answers with before the shell's chrome, which may go by the same words.
    fn stands_in_front_of(&self, name: &str) -> bool {
        let desktop = self.desktop.borrow();
        desktop
            .policy
            .handle()
            .modal_window_offering(name)
            .is_some()
    }

    /// Whether a window in front whose app describes its own content answers a press by name
    /// itself, where no window lists the control yet: the app holds the press until the frame
    /// that draws the control, so the words are the window's before the chrome behind it — whose
    /// Close may go by the same ones.
    fn answers_by_holding(&self, name: &str) -> bool {
        let desktop = self.desktop.borrow();
        let handle = desktop.policy.handle();
        handle.front_window_speaking().is_some()
            && !handle
                .window_controls()
                .iter()
                .any(|control| control.name == name)
    }

    fn press_action(
        &mut self,
        name: &str,
        action: ui::window_targets::TargetAction,
        by: tilo_session_core::surfaces::PressBy,
    ) -> Result<(), String> {
        let desktop = self.desktop.borrow();
        let handle = desktop.policy.handle();
        // A window whose dialog stands open answers by what the dialog holds, before any window
        // behind it and before the shell's chrome that goes by the same words.
        if let Some(modal) = handle.modal_window_offering(name) {
            return handle.press_window_control_in(modal, name, action, by);
        }
        // The window in front answers for its own content: a person pointing at a control there
        // presses that window's, never one behind it that goes by the same name — another
        // window's sidebar toggle.
        if let Some(front) = handle
            .window_in_front()
            .filter(|tab| handle.window_offers(*tab, name))
        {
            return handle.press_window_control_in(front, name, action, by);
        }
        // The control is one another window's app draws: the press reaches it as its own
        // assistive technology's activation does.
        if handle
            .window_controls()
            .iter()
            .any(|control| control.name == name)
        {
            return handle.press_window_control(name, action, by);
        }
        // A window in front whose app describes its own content answers by holding the press
        // until the frame that draws the control: the app's answer to the press before it may
        // still be on its way, and what that answer draws (a sheet) may be where this name is.
        // The chrome behind the window never takes words the window may show.
        if let Some(front) = handle.front_window_speaking() {
            return handle.press_window_by_holding(front, name, action, by);
        }
        Err(format!("no control named {name}"))
    }

    fn wants_keyboard(&self) -> bool {
        self.desktop.borrow().policy.handle().wants_keyboard()
    }
}

/// The desktop as the compositor holds it: the tilolang shell draws the strips, their frames and the
/// places in them, around the wells the windows stand in, so the desktop draws nothing and takes
/// no key, and no pointer but a press made with Super held that carries a floating window. Each
/// frame it takes up its own pass when something asked for one, so a workspace switched or a
/// window closed is the shell's to draw.
impl ShellSurface for ShellDesktop {
    fn layers(&self) -> Vec<SurfaceLayer> {
        Vec::new()
    }

    fn below_windows(&self) -> bool {
        true
    }

    fn accepts_pointer(&self, _x: f64, _y: f64) -> bool {
        false
    }

    /// A press made with Super held anywhere on a floating window carries it.
    fn carries_window_at(&mut self, x: f64, y: f64) -> bool {
        let desktop = self.desktop.borrow();
        desktop.policy.handle().carry_float_at(desktop.point(x, y))
    }

    /// The carried window follows the hand.
    fn pointer_motion(&mut self, x: f64, y: f64) {
        let desktop = self.desktop.borrow();
        desktop.policy.handle().carry_to(desktop.point(x, y));
    }

    fn pointer_button(&mut self, _button: u32, _pressed: bool) {}

    /// The carried window is let go where the hand is: in a gap of its strip it snaps back there,
    /// anywhere else it floats there. A window carried by its bar's lift lands nowhere else.
    fn press_ended(&mut self, x: f64, y: f64) {
        let desktop = self.desktop.borrow();
        if desktop.policy.handle().put_down(desktop.point(x, y)) {
            ui::widget::drag_bus::carry_away();
        }
    }

    fn phase(&self) -> &'static str {
        "the desktop surface"
    }

    /// Only what is asked of it brings it a pass: a command queued on its handle, or a change
    /// to its windows. Whether a pass since the last frame changed what the shell shows, so the
    /// frame shows what it settled; a pass that changed nothing draws no frame.
    fn prepare_frame(&mut self) -> bool {
        self.pass_if_asked();
        std::mem::take(&mut self.desktop.borrow_mut().shown_changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_session_core::surface::{KeyClaim, KeyModifiers, SurfaceKey};

    /// The tilolang shell draws the desktop and answers the keys, so the desktop under the
    /// windows draws nothing and takes no pointer and no key.
    #[test]
    fn the_desktop_draws_and_takes_nothing() {
        let mut desktop = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
        let key = SurfaceKey {
            keycode: 0,
            at: std::time::Instant::now(),
            pressed: true,
            repeat: false,
            keysym: 0xff1b,
            unmodified_keysym: 0xff1b,
            latin_keysym: 0xff1b,
            text: None,
            modifiers: KeyModifiers::default(),
        };
        assert_eq!(
            desktop.claim_key(&key, false, false),
            KeyClaim::Pass,
            "the shell answers the keys"
        );
        assert!(desktop.layers().is_empty(), "it draws nothing");
        assert!(!desktop.accepts_pointer(1.0, 1.0), "it takes no pointer");
    }

    /// What another surface commands of the desktop is queued on its handle, and the desktop's
    /// own pass carries it out in the next frame; a frame nothing asked for runs no pass.
    #[test]
    fn a_command_queued_on_the_handle_is_carried_out_in_the_next_frame() {
        let mut desktop = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
        assert!(
            desktop.prepare_frame(),
            "the first frame runs the first pass"
        );
        // A pass that changed the tree asks for one more, which changes nothing.
        let settled = (0..4).any(|_| !desktop.prepare_frame());
        assert!(settled, "with nothing asked, a frame runs no pass");
        let handle = desktop.with_policy(|policy| policy.handle().clone());
        handle.open_search(ui::search::Scope::Workspace, None);
        assert!(!handle.search_open(), "the command waits for the pass");
        assert!(desktop.prepare_frame(), "the command asked for a pass");
        assert!(handle.search_open(), "the pass opened search");
    }

    /// Every wake of the session's loop asks for the desktop's pass (a control socket's question,
    /// an app's answer, a search source's rows), and most change nothing the shell shows: those
    /// draw no frame. A still desktop presents none, so a tool waiting for the screen to come to
    /// rest after its input sees it rest, however often it asks.
    #[test]
    fn a_wake_that_changes_nothing_draws_no_frame() {
        let mut desktop = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
        let settled = (0..4).any(|_| !desktop.prepare_frame());
        assert!(settled, "the first passes settle");
        let wake = desktop.waking(std::task::Waker::noop().clone());
        for _ in 0..3 {
            wake.wake_by_ref();
            assert!(
                !desktop.prepare_frame(),
                "a wake that queued nothing draws no frame"
            );
        }
        let handle = desktop.with_policy(|policy| policy.handle().clone());
        handle.open_search(ui::search::Scope::Workspace, None);
        assert!(
            desktop.prepare_frame(),
            "a command that changed the shell draws"
        );
        assert!(handle.search_open(), "the pass opened search");
    }

    /// A command queued on the desktop's handle is carried out on the session's next pass, so the
    /// handle wakes the session's loop as well as its own pass: an open asked of the desktop is
    /// not left for whichever unrelated event happens to wake the loop next.
    #[test]
    fn a_command_queued_on_the_handle_wakes_the_session_loop() {
        let desktop = desktop(tilo_desktop_model::WorkspaceId::new(), 7);
        let woke = Arc::new(AtomicBool::new(false));
        let waking = Arc::clone(&woke);
        desktop.wake_loop_with(Arc::new(move || waking.store(true, Ordering::Release)));
        let handle = desktop.with_policy(|policy| policy.handle().clone());
        handle.open_search(ui::search::Scope::Workspace, None);
        assert!(
            woke.load(Ordering::Acquire),
            "the command queued on the handle asked for a pass of the session's loop"
        );
    }
}
