//! The native event-loop runner: the winit window, render thread, AccessKit adapter and surface
//! host around [`App`]. It lives beside `App` because it drives its private state; application
//! semantics stay on `App`. Compiled with the `native` feature.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tilo_lock::MutexRecover as _;

mod frame_demand;
mod ime;
mod input_backlog;
#[cfg(target_os = "linux")]
mod linux_header;
use super::part_bar;
mod private_text_input;
mod process_windows;
#[cfg(all(any(windows, target_os = "linux"), feature = "host"))]
pub(super) mod startup;

use ime::{
    NativeImeWindowState, PrimaryPreeditUpdate, apply_native_ime, apply_native_ime_content,
    pending_floating_ime_state, preedit_after_event, primary_floating_ime_state,
    primary_ime_state_for_held_child, retained_return_ime_state, routes_to_floating_ime,
    secondary_ime_state,
};

#[cfg(not(target_os = "android"))]
type PrimaryA11yAdapter = accesskit_winit::Adapter;
#[cfg(target_os = "android")]
type PrimaryA11yAdapter = tilo_ui_base::accesskit_android_adapter::Adapter;

#[cfg(not(target_os = "android"))]
fn create_accessibility_adapter(
    event_loop: &ActiveEventLoop,
    window: &Window,
    proxy: EventLoopProxy<UserEvent>,
) -> Option<PrimaryA11yAdapter> {
    Some(PrimaryA11yAdapter::with_event_loop_proxy(
        event_loop, window, proxy,
    ))
}

#[cfg(target_os = "android")]
fn create_accessibility_adapter(
    event_loop: &ActiveEventLoop,
    window: &Window,
    proxy: EventLoopProxy<UserEvent>,
) -> Option<PrimaryA11yAdapter> {
    match PrimaryA11yAdapter::new(event_loop, window, proxy) {
        Ok(adapter) => Some(adapter),
        Err(error) => {
            tilo_ui_base::diag!("tilo: no TalkBack access: {error}");
            None
        }
    }
}

/// wgpu's context, surface and vello renderer live on a dedicated worker thread
/// ([`tilo_ui_render::render_thread`]); this struct keeps only the channel ends that ship frames and recycle
/// scene buffers.
/// Surfaces an Android window may lose in a row, with no frame presented between them, before the
/// app ends: past it the surface Android gives back never presents.
#[cfg(target_os = "android")]
const MAX_SURFACES_LOST: u8 = 3;

struct AppHandler {
    app: App,
    animation_schedule: animation_schedule::AnimationSchedule,
    /// When what widgets paint from presence next changes on its own: a "just
    /// typed" highlight steps down its fade, or a composer gone quiet drops
    /// out of "… is typing" (`PresenceCtx::widgets_change_at`).
    widgets_change_at: Option<tilo_process_services::time::Instant>,
    /// When the next presence step is due: a phase's dwell beginning, or a step
    /// of the fade of the text it wrote (`PresenceCtx::interaction_next_wake_deadline`).
    interaction_step_at: Option<tilo_process_services::time::Instant>,
    /// A frame held for a local read ([`tilo_ui_base::arriving`]): drawn when the
    /// read answers, or at this instant when its frame budget runs out.
    held_frame: Option<tilo_process_services::time::Instant>,
    /// The state passes of the window while it takes no frame.
    undrawn: tilo_ui_render::render_thread::retry::UndrawnTicks,
    /// Debug check that animation frames move something.
    still_animation: animation_schedule::StillAnimation,
    native_scenario: Option<tilo_ui_render::native_scenario::Scenario>,
    native_input_ids: Vec<usize>,
    physical_input_trace: Option<crate::physical_input_trace::Trace>,
    native_input_origin: Option<Instant>,
    native_input_pointer_passthrough: bool,
    native_input_route_isolation: bool,
    /// `None` until the first `resumed` — every modern platform checks window
    /// creation behind an `ActiveEventLoop`.
    window: Option<Arc<Window>>,
    /// `None` again in `exiting`, after the worker is joined, so its surface
    /// drops BEFORE the `Window` arc goes away.
    render: Option<RenderThreadHandle>,
    /// Between `suspended` and the next `resumed` the window has no native
    /// surface to render into, so a redraw must not try to create one.
    surface_suspended: bool,
    /// What `suspended` took back from the render worker, for the next
    /// surface.
    suspended_renderer: Option<PreparedRenderer>,
    /// Surfaces lost in a row with no frame presented between them: Android takes a window's
    /// surface back while its activity lives on, and the window draws again on the one it has
    /// now, until losing it again and again says it never will.
    #[cfg(target_os = "android")]
    surfaces_lost: u8,
    /// A real, separate fullscreen output for a root widget's audience view: not a floating
    /// surface, so it has no desktop-space proxy or compositor handoff, and it is always destroyed
    /// before its renderer and window.
    audience_presentation: Option<AudiencePresentationWindow>,
    floating_windows: Vec<NativeFloatingWindow>,
    /// `None` until `resumed` creates the window (it must be built hidden); lazy, so no screen
    /// reader means no cost.
    a11y_adapter: Option<PrimaryA11yAdapter>,
    /// Also carries host-chrome requests back into the loop.
    a11y_proxy: EventLoopProxy<UserEvent>,
    /// Last text-input-v3 state applied to winit. Edge-triggering this avoids
    /// emitting a protocol commit on every idle loop.
    ime_state: Option<NativeImeWindowState>,
    /// A real preedit belongs to the primary Wayland text-input resource: during an exact Float
    /// handoff keep that resource active and route only its keyboard/IME events to the retained
    /// editor now painted in the secondary surface.
    primary_preedit_active: bool,
    /// Winit emits an empty preedit before a commit from the same Wayland
    /// `done` batch. Retire at loop idle only if no commit followed it.
    primary_preedit_clear_pending: bool,
    floating_ime_continuation: Option<String>,
    /// The reverse: an exactly suspended child keeps the real text-input protocol until its
    /// composition commits, while its keyboard/IME events reach the reattached primary editor.
    floating_ime_return_continuation: Option<String>,
    private_input: private_text_input::Bridge,
    /// Input waiting for the window's next frame, wheel deltas summed ([`input_backlog`]).
    input_backlog: input_backlog::InputBacklog,
    #[cfg(target_os = "android")]
    text_input: super::android_text_input::TextInputSession,
    /// The field with the keyboard was touched since the last IME sync.
    #[cfg(target_os = "android")]
    text_input_touched: bool,
    primary_frames_sent: u64,
    primary_frames_completed: u64,
    /// The last submitted frame painted something over the widgets that
    /// their damage does not describe; the next frame must erase it.
    top_layer_drawn: bool,
    /// A view panned in the last frame: the next is drawn as layers
    /// (`tilo_ui_render::strip_layers`), so its worker pans the view by copying.
    panning: bool,
    /// The generation of the last frame drawn as layers and whether it was the frame submitted just
    /// before: what the next one's chrome damage is measured from.
    layers_drawn: (u64, bool),
    /// The members' marks painted over the widgets, as last submitted,
    /// so a frame damages only the marks that changed.
    presence_layer: tilo_ui_base::presence::PresenceLayer,
    /// Bounds what the presence layer draws outside its parts, so scrolls
    /// beneath peer marks still copy ([`peer_marks`]).
    mark_bounds: tilo_ui_base::scene_parts::DrawBounds,
    last_primary_frame_presented: u64,
    primary_retry: tilo_ui_render::render_thread::retry::RenderRetryState,
    /// `None` waits for the next primary submission; `Some(sequence)` waits
    /// until that exact-or-newer frame is reported Presented by the worker.
    floating_source_clear_frames: std::collections::HashMap<String, Option<u64>>,
    /// Reverse ownership check: a suspended native surface stays covered by its compositor-frozen
    /// final frame until one primary frame with the reattached widget is reported Presented.
    floating_destination_present_frames: std::collections::HashMap<String, Option<u64>>,
    /// Maps one-finger taps onto the existing pointer event contract so every
    /// standard and app-local control gets touch without bespoke branches.
    touch_pointer: tilo_ui_base::interaction::TouchPointerEmulator,
    /// Synthetic mouse events must retain touch modality rather than making
    /// the host immediately classify them as a fine pointer.
    dispatching_touch_pointer: bool,
    /// Per-window state handed to the next in-place reload. Keyed by the
    /// window id that stays for the life of the process.
    dev_window_state: std::collections::HashMap<String, Vec<u8>>,
    /// The reload library this process runs. The dev loop stages the first one
    /// from the build that produced this host, so it starts as the running code.
    dev_loaded_library: Option<std::path::PathBuf>,
    /// The last in-place reload, until its first frame is submitted.
    dev_reload_timing: Option<super::DevReloadTiming>,
    /// The menu bar and title-bar search field, when the host draws them.
    #[cfg(target_os = "macos")]
    host_chrome: Option<crate::host_chrome::macos::MacChrome>,
    /// The menu bar and Jump List, when the host draws them.
    #[cfg(windows)]
    host_chrome: Option<crate::host_chrome::windows::WindowsChrome>,
    /// What the host chrome last presented, to skip unchanged refreshes.
    #[cfg(any(target_os = "macos", windows))]
    host_commands_key: Option<super::host_commands::HostCommandsKey>,
    /// Who decorates the window, and the header bar when the app does.
    #[cfg(target_os = "linux")]
    decorations: linux_header::Decorations,
    /// The app's window-bar parts, drawn here while nothing hosts them.
    part_bar: part_bar::PartBar,
    /// The host OS's appearance, for a standalone app outside Tilo OS.
    host_appearance: Option<tilo_ui_base::host_appearance::Source>,
    /// Settings.json changed while this process was idle. The next
    /// `about_to_wait` skips the 750ms poll debounce and re-reads Theme.
    settings_store_changed: Arc<AtomicBool>,
    /// Lives for the event loop so an idle app still hears a theme change
    /// and compositor appearance writes.
    _settings_watch: Option<SettingsWatch>,
    /// What this window held the launch's place for arrived (its workspace's join): the loop ends
    /// with the window kept for the launch to open the app in.
    handing_over: bool,
    /// The window is done: the last window of the process ends its loop, any
    /// other closes alone ([`process_windows`]).
    closing: std::cell::Cell<bool>,
    /// The session started this app with no window
    /// ([`tilo_process_services::process::NO_WINDOW_ENV`]): it serves its actions and records
    /// and makes no window. The first window the shell asks of the process
    /// takes its place ([`process_windows`]).
    windowless: bool,
    /// How long a process the daemon started with no window runs on with no
    /// call before it ends ([`tilo_process_services::process::NO_WINDOW_IDLE_ENV`]): the
    /// daemon starts it again on the next call. `None` for a process that
    /// stays until it is ended.
    no_window_idle: Option<tilo_process_services::time::Duration>,
    /// When a call last came to this process, which is when the loop last woke.
    no_window_seen: tilo_process_services::time::Instant,
}

#[cfg(test)]
mod floating_source_focus_tests;

#[cfg(target_os = "macos")]
impl AppHandler {
    /// Put History, Search and Undo into the menu bar and title bar.
    fn install_host_chrome(&mut self, window: &Window) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if crate::host_chrome::HostChrome::current(self.app.input.platform)
            != crate::host_chrome::HostChrome::Native
        {
            return;
        }
        let Some(mtm) = objc2::MainThreadMarker::new() else {
            return;
        };
        let proxy = self.a11y_proxy.clone();
        let chrome = crate::host_chrome::macos::MacChrome::new(mtm, move |request| {
            let _ = proxy.send_event(match request {
                crate::host_chrome::macos::ChromeRequest::Command(invocation) => {
                    UserEvent::HostCommand(invocation)
                }
                crate::host_chrome::macos::ChromeRequest::Search(query) => {
                    UserEvent::HostSearch(query)
                }
            });
        });
        chrome.install(&objc2_app_kit::NSApplication::sharedApplication(mtm));
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::AppKit(handle) = handle.as_raw()
        {
            // SAFETY: winit hands out the live NSView of a window it owns, on
            // the main thread, for at least the duration of this call.
            let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
            chrome.attach_toolbar(view);
        }
        self.host_chrome = Some(chrome);
        self.host_commands_key = None;
    }
}

impl AppHandler {
    /// The serial of the input the event loop handed the window with the event now, to run what
    /// the shell wrote after it in its place among the window's own input: only the Wayland host
    /// delivers a serial.
    #[cfg(target_os = "linux")]
    fn input_serial(&self) -> Option<u32> {
        winit::platform::wayland::delivered_input_serial()
    }

    /// Only the Wayland host delivers an input serial, so every other host has handed the app
    /// the whole of its input already; the callers stay the same on every target.
    #[cfg(not(target_os = "linux"))]
    fn input_serial(&self) -> Option<u32> {
        None
    }

    /// The window is about to handle `event`, which it received with `serial`: a press among
    /// them is what an invocation it makes now follows.
    fn note_press_serial(&self, event: &WindowEvent, serial: Option<u32>) {
        if let Some(serial) = serial {
            tilo_ui_base::press::note_event(event, serial);
        }
    }

    /// The input with the shell's `serial` was routed to the window: what the shell pressed
    /// after it runs now, before what the window handles next.
    fn note_input_handled(&mut self, serial: Option<u32>) {
        if let Some(serial) = serial {
            self.app.input_handled(serial);
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
impl AppHandler {
    /// Hand the host chrome fresh commands when anything they show changed.
    fn refresh_host_chrome(&mut self) {
        if let Some(chrome) = &self.host_chrome {
            let key = self.app.host_commands_key();
            if self.host_commands_key != Some(key) {
                self.host_commands_key = Some(key);
                chrome.update(self.app.host_commands(true));
            }
        }
    }
}

#[cfg(windows)]
impl AppHandler {
    /// Put History, Search and Undo into the window's menu bar and the Jump
    /// List, and run the command a Jump List task launched this process with.
    fn install_host_chrome(&mut self, window: &Window) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let proxy = self.a11y_proxy.clone();
        if let Some(invocation) = crate::host_chrome::windows::take_startup_command() {
            let _ = proxy.send_event(UserEvent::HostCommand(invocation));
        }
        if crate::host_chrome::HostChrome::current(self.app.input.platform)
            != crate::host_chrome::HostChrome::Native
        {
            return;
        }
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = windows::Win32::Foundation::HWND(handle.hwnd.get() as *mut std::ffi::c_void);
        self.host_chrome = Some(crate::host_chrome::windows::WindowsChrome::install(
            hwnd,
            move |invocation| {
                let _ = proxy.send_event(UserEvent::HostCommand(invocation));
            },
        ));
        self.host_commands_key = None;
    }
}

/// The reload library the dev session currently points at.
fn dev_reload_library(session: &std::path::Path) -> Option<std::path::PathBuf> {
    std::fs::read_to_string(session.join("reload.path"))
        .ok()
        .map(|text| std::path::PathBuf::from(text.trim()))
        .filter(|path| path.is_file())
}

struct AudiencePresentationWindow {
    monitor: winit::monitor::MonitorHandle,
    window: Arc<Window>,
    render: Option<RenderThreadHandle>,
    render_init: Option<mpsc::Receiver<Result<RenderThreadHandle, String>>>,
}

struct NativeFloatingWindow {
    id: String,
    token: String,
    shell_rect: KurboRect,
    coordinate_offset: Vec2,
    window: Arc<Window>,
    render: Option<RenderThreadHandle>,
    /// Device and surface creation is far slower than a frame on software and headless backends;
    /// off the winit thread, the frozen compositor proxy keeps following the pointer during
    /// handoff.
    render_init: Option<mpsc::Receiver<Result<RenderThreadHandle, String>>>,
    prepared_at: Instant,
    lifecycle: NativeFloatingSurfaceLifecycle,
    a11y_adapter: Option<PrimaryA11yAdapter>,
    ime_state: Option<NativeImeWindowState>,
    preedit_active: bool,
    preedit_clear_pending: bool,
    /// Where the person pressed on the surface, while the press is down, and where the pointer
    /// is now: a drag of a movable surface asks the shell to stand its window elsewhere.
    drag_from: Option<winit::dpi::PhysicalPosition<f64>>,
    drag_at: winit::dpi::PhysicalPosition<f64>,
}

#[derive(Default)]
struct NativeFloatingSurfaceLifecycle {
    adopted: bool,
    suspended: bool,
    focused: bool,
}

impl NativeFloatingSurfaceLifecycle {
    fn suspend(&mut self, root: &mut dyn Widget, id: &str) {
        self.focused = false;
        self.suspended = true;
        self.adopted = false;
        root.on_floating_surface_focus_changed(Some(id), false);
    }

    fn resume(&mut self, root: &mut dyn Widget, id: &str, native_focused: bool) {
        self.adopted = false;
        self.suspended = false;
        // Hiding the surface clears its editor's focus, but the native seat may still own this
        // window, and resuming need not produce another focus edge.
        self.focused = native_focused;
        root.on_floating_surface_focus_changed(Some(id), native_focused);
    }
}

/// Resolve the drawable region inside a transparent native floating allocation: a presentation
/// update and a platform resize can cross for one frame, but neither may paint outside the buffer
/// being submitted.
fn native_floating_window_clip(window: KurboRect, presentation: KurboRect) -> Option<KurboRect> {
    if !window.is_finite() || !presentation.is_finite() {
        return None;
    }
    let clipped = window.intersect(presentation);
    (clipped.width() > 0.0 && clipped.height() > 0.0).then_some(clipped)
}

/// Whether a frame repaints the window for what it paints over the widgets: a layer it draws, or
/// one the last frame drew that it erases. `drawn_last` becomes whether this frame drew one.
fn layer_repaints(drawn_last: &mut bool, drawn_now: bool) -> bool {
    std::mem::replace(drawn_last, drawn_now) || drawn_now
}

#[cfg(test)]
mod layer_repaint_tests;

#[cfg(test)]
mod native_floating_paint_tests;

fn forward_native_surface_focus(root: &mut dyn Widget, surface: Option<&str>, event: &WindowEvent) {
    if let WindowEvent::Focused(focused) = event {
        root.on_floating_surface_focus_changed(surface, *focused);
    }
}

fn dispatch_native_surface_accessibility(
    root: &mut dyn Widget,
    id: &str,
    request: &accesskit::ActionRequest,
    state: &mut tilo_ui_base::widget::Edits<'_>,
    path: &automerge::ObjId,
) -> bool {
    if request.target_tree != accesskit::TreeId::ROOT {
        return false;
    }
    let Some(action) = tilo_ui_base::accesskit_bridge::accesskit_action_to_ours(
        request.action,
        request.data.as_ref(),
    ) else {
        return false;
    };
    let Some(access) = root.floating_surface_accessibility(id) else {
        return false;
    };
    let Some(target) =
        tilo_ui_base::accesskit_bridge::surface_action_target(&access, request.target_node)
    else {
        return false;
    };
    root.perform_floating_surface_accessibility_action(id, target, &action, state, path)
}

/// Keep an app-owned surface's sizing hints on its live rectangle: winit's non-resizable Wayland
/// window captures min/max at creation, so a later `request_inner_size` does not, and the next
/// activation configure would restore the transfer-frame size.
fn resize_native_floating_window(window: &Window, rect: KurboRect) {
    let size = native_floating_logical_size(rect);
    window.set_min_inner_size(Some(size));
    window.set_max_inner_size(Some(size));
    let _ = window.request_inner_size(size);
}

fn draw_debug_outlines(app: &mut App, scene: &mut Scene, transform: Affine) {
    fn draw_debug_recursive(
        widget: &dyn Widget,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        depth: usize,
        cycle: &[Color; 3],
        label_ground: Color,
    ) {
        let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
            return;
        };
        let rect = widget.get_rect();
        let &[a, b, c] = cycle;
        let color = match depth.checked_rem(3).unwrap_or(0) {
            0 => a,
            1 => b,
            _ => c,
        };
        scene.stroke(
            &vello::kurbo::Stroke::new(1.5),
            transform,
            color,
            None,
            &rect,
        );
        let label = format!("{}: {}", widget.name(), depth);
        let text_y = (rect.y0 + 12.0).min(rect.y1);
        let bg_rect = KurboRect::new(rect.x0, rect.y0, rect.x0 + 100.0, rect.y0 + 14.0);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            label_ground,
            None,
            &bg_rect,
        );
        text_renderer.draw_text(
            scene,
            &label,
            10.0,
            color,
            {
                #[allow(clippy::arithmetic_side_effects, reason = "Affine composition/translation is matrix multiplication on f64 fields; it cannot panic or overflow")]
                let label_transform = transform * Affine::translate((rect.x0 + 2.0, text_y));
                label_transform
            },
            None,
        );
        widget.for_each_child(&mut |child| {
            draw_debug_recursive(
                child,
                scene,
                transform,
                text_renderer,
                depth.saturating_add(1),
                cycle,
                label_ground,
            );
        });
    }
    let debug_outline_cycle = [
        app.theme.tokens.colors.semantic.warning,
        app.theme.tokens.colors.semantic.info,
        app.theme.tokens.colors.semantic.success,
    ];
    let label_ground = app
        .theme
        .tokens
        .colors
        .surfaces
        .scrim
        .with_alpha(180.0 / 255.0);
    draw_debug_recursive(
        app.root_widget.as_ref(),
        scene,
        transform,
        &mut app.text_renderer,
        0,
        &debug_outline_cycle,
        label_ground,
    );
}

/// Whether this windowing system shows a window icon the app sets: winit's Wayland backend drops it
/// (`set_window_icon` is empty, compositors use the app id), so decoding one before the first frame
/// would be wasted.
fn takes_window_icon(event_loop: &ActiveEventLoop) -> bool {
    use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    !event_loop
        .display_handle()
        .is_ok_and(|display| matches!(display.as_raw(), RawDisplayHandle::Wayland(_)))
}

/// The slow-event reporting threshold in milliseconds, when the developer
/// overrides it with `TILO_SLOW_EVENT_MS`; see `slow_event`.
pub(super) fn slow_event_threshold_ms() -> Option<u64> {
    std::env::var("TILO_SLOW_EVENT_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
}

/// The Wayland application id (X11 `WM_CLASS`) of the primary window: the app's own `explicit` one,
/// else its package's, so compositor lookups collapse per app.
fn primary_window_app_id(explicit: Option<&str>) -> String {
    let package_id = std::env::var("TILO_PACKAGE_ID").ok();
    resolve_app_id(
        explicit
            .or_else(|| BOUND_APP_ID.get().map(String::as_str))
            .or(package_id.as_deref()),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .as_deref(),
    )
}

/// The app a window process that started for no app was bound to: its windows are that app's.
static BOUND_APP_ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The name of the app [`BOUND_APP_ID`] names: what its windows are called where their content
/// names nothing, instead of the process the spare started as.
static BOUND_APP_TITLE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The instance the first window of a process bound to its app ([`BOUND_APP_ID`]) shows: the
/// window is tagged with it, however it is made, so the compositor gives it the place the shell
/// holds for that instance.
static BOUND_INSTANCE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

/// This process's windows are `app`'s, called `title`, from now on, and its first shows the
/// instance `instance`: a spare window process, bound to an app after it made its first window
/// for none ([`startup::adopt_warm_window`]), or before it makes it.
pub(crate) fn bind_window_app(app: &str, title: &str, instance: u64) {
    if BOUND_APP_ID.set(app.to_owned()).is_err() {
        tracing::error!(app, "a window process was bound to a second app");
        return;
    }
    let _ = BOUND_APP_TITLE.set(title.to_owned());
    let _ = BOUND_INSTANCE.set(instance);
    #[cfg(all(any(windows, target_os = "linux"), feature = "host"))]
    startup::adopt_warm_window(&primary_window_app_id(None), title, instance);
    #[cfg(not(all(any(windows, target_os = "linux"), feature = "host")))]
    let _ = instance;
}

/// The name of the app this process was bound to after it started, once it was.
pub(crate) fn bound_app_title() -> Option<&'static str> {
    BOUND_APP_TITLE.get().map(String::as_str)
}

/// How the primary window is made, whether by `resumed` or before the app
/// is constructed (`startup`). `tag` is the window's instance, which the
/// window is tagged with: the compositor reads it on a connection the
/// session made, and only for an instance the session holds for that app.
fn primary_window_attributes(
    title: String,
    icon: Option<winit::window::Icon>,
    app_id: &str,
    transparent: bool,
    tag: Option<u64>,
) -> winit::window::WindowAttributes {
    let window_attributes = Window::default_attributes()
        .with_title(title)
        .with_window_icon(icon)
        // A window that stands on nothing shows what lies under it wherever its content paints
        // nothing, which the compositor can only blend with alpha on the window's own surface.
        .with_transparent(transparent)
        // Draggable title bar on compositors with no server-side decorations (e.g. GNOME): explicit
        // though it is winit's default, so the intent is unmistakable.
        .with_decorations(true)
        .with_visible(false)
        .with_inner_size(winit::dpi::LogicalSize::new(800.0, 600.0));
    // Optional profiling placement keeps concurrent benchmark windows from
    // completely occluding one another. Platform window managers may ignore it.
    let window_attributes = match std::env::var("TILO_PROFILE_WINDOW_POSITION")
        .ok()
        .and_then(|value| crate::profiling::profile_window_position(&value))
    {
        Some((x, y)) => window_attributes.with_position(winit::dpi::LogicalPosition::new(x, y)),
        None => window_attributes,
    };
    // Benchmarks can keep their own windows above unrelated apps.
    // This does not change normal application window ordering.
    let window_attributes = if std::env::var("TILO_PROFILE_WINDOW_FRONT").as_deref() == Ok("1") {
        window_attributes.with_window_level(winit::window::WindowLevel::AlwaysOnTop)
    } else {
        window_attributes
    };
    #[cfg(target_os = "linux")]
    let window_attributes = {
        use winit::platform::wayland::WindowAttributesExtWayland;
        /// Where a session puts a surface app's window: on a layer of an output, placed by the
        /// app's anchors instead of the shell. The session owns placement, so it says so in the
        /// environment beside the socket it hands the app; without it the app is an ordinary
        /// window.
        fn layer_surface_from_env() -> Option<winit::platform::wayland::LayerSurfaceAttributes> {
            use winit::platform::wayland::{
                Anchor, KeyboardInteractivity, Layer, LayerSurfaceAttributes,
            };

            /// A value the session set, trimmed; empty counts as unset.
            fn value(name: &str) -> Option<String> {
                let value = std::env::var(name).ok()?;
                let value = value.trim();
                (!value.is_empty()).then(|| value.to_owned())
            }

            let layer = match value("TILO_SURFACE_LAYER")?.to_ascii_lowercase().as_str() {
                "background" => Layer::Background,
                "bottom" => Layer::Bottom,
                "top" => Layer::Top,
                "overlay" => Layer::Overlay,
                other => {
                    tracing::warn!(
                        layer = other,
                        "unknown surface layer; leaving the window a toplevel"
                    );
                    return None;
                }
            };

            let mut anchor = Anchor::empty();
            if let Some(edges) = value("TILO_SURFACE_ANCHOR") {
                for edge in edges.split(',').map(str::trim) {
                    anchor |= match edge {
                        "top" => Anchor::TOP,
                        "bottom" => Anchor::BOTTOM,
                        "left" => Anchor::LEFT,
                        "right" => Anchor::RIGHT,
                        "" | "none" => Anchor::empty(),
                        other => {
                            tracing::warn!(edge = other, "unknown surface anchor; ignoring it");
                            Anchor::empty()
                        }
                    };
                }
            }

            let (mut width, mut height) = (0, 0);
            if let Some(size) = value("TILO_SURFACE_SIZE") {
                let (w, h) = size
                    .split_once(['x', 'X', ','])
                    .unwrap_or((size.as_str(), ""));
                width = w.trim().parse().unwrap_or(0);
                height = h.trim().parse().unwrap_or(0);
            }

            let margin = value("TILO_SURFACE_MARGIN").map_or((0, 0, 0, 0), |margin| {
                let mut edges = margin
                    .split(',')
                    .map(|edge| edge.trim().parse().unwrap_or(0));
                (
                    edges.next().unwrap_or(0),
                    edges.next().unwrap_or(0),
                    edges.next().unwrap_or(0),
                    edges.next().unwrap_or(0),
                )
            });

            let keyboard_interactivity = match value("TILO_SURFACE_KEYBOARD")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "" | "none" => KeyboardInteractivity::None,
                "on-demand" | "ondemand" | "on_demand" => KeyboardInteractivity::OnDemand,
                "exclusive" => KeyboardInteractivity::Exclusive,
                other => {
                    tracing::warn!(
                        keyboard = other,
                        "unknown surface keyboard mode; taking none"
                    );
                    KeyboardInteractivity::None
                }
            };

            Some(LayerSurfaceAttributes {
                layer,
                namespace: value("TILO_SURFACE_NAMESPACE")
                    .unwrap_or_else(|| String::from("tilo-surface")),
                anchor,
                size: winit::dpi::LogicalSize::new(width, height),
                exclusive_zone: value("TILO_SURFACE_EXCLUSIVE")
                    .and_then(|zone| zone.parse().ok())
                    .unwrap_or(0),
                margin,
                keyboard_interactivity,
            })
        }

        let window_attributes = match layer_surface_from_env() {
            // A layer surface says where it goes by its anchors, with no title bar of ours; the
            // compositor composites it like any other client.
            Some(placement) => window_attributes
                .with_decorations(false)
                .with_layer_surface(placement),
            None => window_attributes,
        };
        let window_attributes = window_attributes.with_name(app_id, "");
        match tag {
            Some(instance) => window_attributes.with_toplevel_tag(instance.to_string()),
            None => window_attributes,
        }
    };
    #[cfg(not(target_os = "linux"))]
    let _ = tag;
    // `resolve_app_id` falls back to a generic id rather than none; Linux
    // announces it, other platforms name windows by their process.
    debug_assert!(
        !app_id.is_empty(),
        "the primary window always has an app id"
    );
    window_attributes
}

fn create_window_render(
    window: &Arc<Window>,
    transparent: bool,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<RenderThreadHandle, String> {
    // Drawn by the workspace's render service: no device in this process.
    if tilo_ui_render::render_thread::remote::requested() {
        match tilo_ui_render::render_thread::remote::spawn(
            window.clone(),
            transparent,
            render_ready_wake(window.id(), proxy.clone()),
        ) {
            Ok(render) => return Ok(render),
            Err(reason) => {
                tracing::warn!(%reason, "no render service; drawing on this process's own device");
            }
        }
    }
    create_window_render_prepared(window, transparent, None, None, proxy)
}

pub(crate) use tilo_ui_render::render_thread::PreparedRenderer;

/// Something the launch made for the primary window before the app was
/// constructed (`startup`), judged against what the app wants.
#[derive(Debug, PartialEq, Eq)]
enum Early<T> {
    /// It was made for exactly this: use it.
    Kept(T),
    /// It was made for another window (an input surface announces its own
    /// app id): never use it, make the real one.
    Discarded,
    /// Nothing was made early.
    Absent,
}

/// `early` made under `made_for`, kept only when that is `wanted`.
fn early_for<K: PartialEq, T>(early: Option<(K, T)>, wanted: &K) -> Early<T> {
    match early {
        Some((made_for, thing)) if made_for == *wanted => Early::Kept(thing),
        Some(_) => Early::Discarded,
        None => Early::Absent,
    }
}

thread_local! {
    /// The event loop the launch built before constructing the app
    /// (`startup`), until `App::run_with_setup` takes it.
    static EARLY_EVENT_LOOP: std::cell::RefCell<Option<EventLoop<UserEvent>>> =
        const { std::cell::RefCell::new(None) };
    /// The primary window made with it and the app id it announces, until
    /// `resumed` takes it.
    static EARLY_WINDOW: std::cell::RefCell<Option<(String, Arc<Window>)>> =
        const { std::cell::RefCell::new(None) };
    /// The device and renderer a window that gave its place drew with, until the window after it
    /// takes them, so the app drawn in its place starts without making them again.
    static HANDED_RENDERER: std::cell::RefCell<Option<PreparedRenderer>> =
        const { std::cell::RefCell::new(None) };
    /// What was typed in a window that gave its place, until the app drawn in its place takes it.
    static HANDED_INPUT: std::cell::RefCell<
        std::collections::VecDeque<(WindowEvent, winit::event::Modifiers)>,
    > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

fn take_early_event_loop() -> Option<EventLoop<UserEvent>> {
    EARLY_EVENT_LOOP.with(|slot| slot.borrow_mut().take())
}

fn take_early_window() -> Option<(String, Arc<Window>)> {
    EARLY_WINDOW.with(|slot| slot.borrow_mut().take())
}

/// A configured surface for `window` on a device of `render_cx` that can
/// present to it, sized to the window now.
fn window_surface(
    render_cx: &mut RenderContext,
    window: Arc<Window>,
    transparent: bool,
) -> Result<vello::util::RenderSurface<'static>, String> {
    use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    let size = window.inner_size();
    let wayland = window
        .window_handle()
        .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)));
    let mut surface = pollster::block_on(render_cx.create_surface_unconfigured(
        window,
        size.width.max(1),
        size.height.max(1),
        vello::wgpu::PresentMode::AutoVsync,
    ))
    .map_err(|e| format!("could not create a drawing surface: {e}"))?;
    if transparent {
        // `Auto` commonly resolves to Opaque on Wayland even for a transparent window; floating
        // surfaces paint premultiplied vello output, so request the matching alpha mode or the
        // transparent gutter becomes a black box.
        surface.config.alpha_mode = vello::wgpu::CompositeAlphaMode::PreMultiplied;
    }
    let device_handle = render_cx
        .devices
        .get(surface.dev_id)
        .ok_or_else(|| "render device index out of range".to_string())?;
    if wayland {
        // A FIFO swap waits for the last frame's callback by reading the app's Wayland
        // connection on the render thread. A hidden surface hears no callback, so that read never
        // ends, and the event loop, reading the same connection, waits on it before it handles
        // anything. Mailbox presents without waiting and without tearing, as the compositor
        // composes every frame; frames are paced by their callbacks instead
        // (`tilo_presentation::present`).
        let modes = surface
            .surface
            .get_capabilities(&device_handle.adapter)
            .present_modes;
        if let Some(mode) = [
            vello::wgpu::PresentMode::Mailbox,
            vello::wgpu::PresentMode::Immediate,
        ]
        .into_iter()
        .find(|mode| modes.contains(mode))
        {
            surface.config.present_mode = mode;
        }
    }
    // The sRGB suffix would panic on a mismatch with the format `create_surface` chose, and
    // `configure` returns no `Result`: guard it like the worker's reconfigures do, or an
    // already-lost surface hits wgpu's panicking default handler.
    tilo_startup_metrics::mark("window-surface-validation-scope-start");
    let configure_scope = device_handle
        .device
        .push_error_scope(vello::wgpu::ErrorFilter::Validation);
    tilo_startup_metrics::mark("window-surface-checked-configure-start");
    surface
        .surface
        .configure(&device_handle.device, &surface.config);
    tilo_startup_metrics::mark("window-surface-checked-configure-done");
    if let Some(err) = pollster::block_on(configure_scope.pop()) {
        return Err(format!("could not configure the drawing surface: {err}"));
    }
    tilo_startup_metrics::mark("window-surface-validation-scope-done");
    Ok(surface)
}

fn create_window_render_prepared(
    window: &Arc<Window>,
    transparent: bool,
    prepared: Option<PreparedRenderer>,
    prepared_surface: Option<(WindowId, vello::util::RenderSurface<'static>)>,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<RenderThreadHandle, String> {
    let (render_cx, surface, renderer) =
        prepare_window_render(window, transparent, prepared, prepared_surface)?;
    // After this, every GPU call happens on its render worker.
    let render = tilo_ui_render::render_thread::spawn_render_thread_for_window(
        render_cx,
        surface,
        renderer,
        render_ready_wake(window.id(), proxy),
        Some(window.clone()),
    )?;
    Ok(render)
}

/// What wakes `window`'s handler when its render worker has news.
fn render_ready_wake(
    window_id: WindowId,
    proxy: EventLoopProxy<UserEvent>,
) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        // Avoid synchronous macOS main-thread dispatch while the UI waits on submission.
        let _ = proxy.send_event(UserEvent::RenderReady(window_id));
    })
}

/// The device, surface and renderer `window` renders with: what the launch
/// prepared for it where that fits, made now otherwise.
fn prepare_window_render(
    window: &Arc<Window>,
    transparent: bool,
    prepared: Option<PreparedRenderer>,
    prepared_surface: Option<(WindowId, vello::util::RenderSurface<'static>)>,
) -> Result<(RenderContext, vello::util::RenderSurface<'static>, Renderer), String> {
    tilo_startup_metrics::mark("window-render-context-start");
    let (mut render_cx, prepared_renderer) = match prepared {
        Some(prepared) => (
            prepared.context,
            Some((prepared.device_id, prepared.renderer)),
        ),
        None => (RenderContext::new(), None),
    };
    let surface = match early_for(prepared_surface, &window.id()) {
        Early::Kept(surface) => {
            tilo_startup_metrics::mark("window-surface-prepared");
            surface
        }
        early => {
            if matches!(early, Early::Discarded) {
                // Made for an early window this app did not keep; already
                // dropped, before a surface is made for this one.
                tilo_startup_metrics::mark("window-surface-prepared-discarded");
            }
            window_surface(&mut render_cx, window.clone(), transparent)?
        }
    };
    let device_handle = render_cx
        .devices
        .get(surface.dev_id)
        .ok_or_else(|| "render device index out of range".to_string())?;
    // create_surface checks presentation support and selects another device
    // if necessary. Never use pipelines built for a different device.
    let renderer = match prepared_renderer {
        Some((device_id, renderer)) if device_id == surface.dev_id => renderer,
        Some(_) => {
            // The preparation's work is wasted; the startup file says so.
            tilo_startup_metrics::mark("native-render-prepare-discarded");
            create_native_renderer(device_handle)?
        }
        None => create_native_renderer(device_handle)?,
    };
    Ok((render_cx, surface, renderer))
}

fn create_native_renderer(
    device_handle: &tilo_ui_base::gpu::DeviceHandle,
) -> Result<Renderer, String> {
    let plan = NativeRendererPlan::for_device(device_handle);
    let renderer = plan.build(&device_handle.device)?;
    Ok(plan.finish(device_handle, renderer))
}

/// What building vello's renderer for a device takes, decided on the thread that owns the device
/// handle; [`Self::build`] needs only the device, so it can run on another thread.
pub(super) struct NativeRendererPlan {
    options: RendererOptions,
    deferral: vello::PipelineDeferral,
    pipelines: Option<tilo_ui_render::pipeline_cache::AppPipelineCache>,
    software: bool,
}

impl NativeRendererPlan {
    pub(super) fn for_device(device_handle: &tilo_ui_base::gpu::DeviceHandle) -> Self {
        // Vello's default uses every core minus two: on a 16-thread laptop fourteen pipeline
        // compilations per opened app starve the compositor. Two workers keep startup parallel
        // without a system-wide CPU burst.
        let shader_threads = std::env::var("TILO_VELLO_INIT_THREADS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .and_then(std::num::NonZeroUsize::new)
            .unwrap_or(std::num::NonZeroUsize::MIN.saturating_add(1));
        tilo_startup_metrics::mark("window-vello-init-start");
        // This app's own pipelines from its last launch, else the session's.
        let pipelines = tilo_ui_render::pipeline_cache::AppPipelineCache::open(device_handle);
        // The first frame waits for this: build only what it dispatches and let the render worker
        // start the rest after that frame is presented. Nothing is on that path for a software
        // adapter, which rasterizes on the CPU and draws only backdrop blurs.
        let software = tilo_ui_base::gpu::rasterizes_on_cpu(&device_handle.adapter.get_info());
        let deferral = if software {
            vello::PipelineDeferral::All
        } else {
            vello::PipelineDeferral::Unused
        };
        let options = RendererOptions {
            // Diagnostic and low-end fallback: CPU coarse stages with the same GPU fine raster;
            // opt-in until a benchmark proves it faster on a device.
            use_cpu: tilo_process_services::env::var_os("TILO_UI_VELLO_CPU").is_some(),
            // Every frame renders with `AaConfig::Area`; advertising 8x/16x MSAA only compiles and
            // retains variants this framework never selects, costing startup and GPU memory on the
            // devices we target.
            antialiasing_support: vello::AaSupport::area_only(),
            num_init_threads: Some(shader_threads),
            // Pipelines already compiled, so a launch does not compile vello
            // again for its own empty shader cache.
            pipeline_cache: pipelines
                .as_ref()
                .map(|pipelines| pipelines.cache().clone()),
        };
        Self {
            options,
            deferral,
            pipelines,
            software,
        }
    }

    /// Compile the renderer's pipelines on `device`: the slow part.
    pub(super) fn build(&self, device: &vello::wgpu::Device) -> Result<Renderer, String> {
        let options = RendererOptions {
            use_cpu: self.options.use_cpu,
            antialiasing_support: self.options.antialiasing_support,
            num_init_threads: self.options.num_init_threads,
            pipeline_cache: self.options.pipeline_cache.clone(),
        };
        let renderer = Renderer::new_deferring(device, options, self.deferral)
            .map_err(|e| format!("could not create the renderer: {e}"))?;
        tilo_startup_metrics::mark("window-vello-init-done");
        Ok(renderer)
    }

    /// Keep what the build used, on the thread that owns the device's handle.
    pub(super) fn finish(
        self,
        device_handle: &tilo_ui_base::gpu::DeviceHandle,
        mut renderer: Renderer,
    ) -> Renderer {
        // Kept once the deferred pipelines are built too.
        if let Some(pipelines) = self.pipelines {
            pipelines.keep_until_built();
        }
        // An app whose first frame drew a backdrop blur builds at once, default-path pipelines
        // first, so that frame waits on a build under way. A first frame the CPU rasterizes waits
        // on nothing and constructs without LLVM compiling beside it.
        if self.software && tilo_ui_render::pipeline_cache::first_frame_backdrop::expected() {
            renderer.start_deferred_pipelines(
                &device_handle.device,
                tilo_ui_render::pipeline_cache::persist_unsaved,
            );
        }
        #[cfg(all(windows, feature = "dx12-shader-cache"))]
        device_handle.finish_shader_cache();
        renderer
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "native host runner: window render setup probes the GPU on its own thread"
)]
fn begin_window_render_init(
    window: Arc<Window>,
    transparent: bool,
    proxy: EventLoopProxy<UserEvent>,
) -> Result<mpsc::Receiver<Result<RenderThreadHandle, String>>, String> {
    let (result_tx, result_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("floating-render-init".into())
        .spawn(move || {
            let result = create_window_render(&window, transparent, proxy);
            // The surface may have been permanently closed while a slow GPU backend probed: stop
            // the new render worker here so its surface is dropped before `window`.
            if let Err(mpsc::SendError(result)) = result_tx.send(result)
                && let Ok(mut render) = result
            {
                render.shutdown_and_join();
            }
        })
        .map_err(|error| format!("could not start floating renderer setup: {error}"))?;
    Ok(result_rx)
}

impl AppHandler {
    fn handle_routed_window_event(&mut self, window_id: WindowId, event: WindowEvent) {
        let _entry = self.app.enter_wake_scope();
        // A pen's sample is no event of its own: widgets read it while they
        // handle the pointer event it precedes.
        let Some(_pen) = self.app.input.pen.route(&event) else {
            return;
        };
        if render_probe_event(&event) {
            let auxiliary_event = self
                .floating_windows
                .iter()
                .any(|surface| surface.window.id() == window_id)
                || self
                    .audience_presentation
                    .as_ref()
                    .is_some_and(|audience| audience.window.id() == window_id);
            if auxiliary_event
                && self.primary_retry.request_probe()
                && let Some(primary) = &self.window
            {
                primary.request_redraw();
            }

            if self
                .window
                .as_ref()
                .is_some_and(|window| window.id() == window_id)
                && self.primary_retry.request_probe()
                && let Some(window) = &self.window
            {
                window.request_redraw();
            }
            if let Some(surface) = self
                .floating_windows
                .iter_mut()
                .find(|surface| surface.window.id() == window_id)
                && surface
                    .render
                    .as_mut()
                    .is_some_and(|render| render.retry.request_probe())
            {
                surface.window.request_redraw();
            }
            if let Some(audience) = self
                .audience_presentation
                .as_mut()
                .filter(|audience| audience.window.id() == window_id)
                && audience
                    .render
                    .as_mut()
                    .is_some_and(|render| render.retry.request_probe())
            {
                audience.window.request_redraw();
            }
        }

        if self
            .audience_presentation
            .as_ref()
            .is_some_and(|audience| audience.window.id() == window_id)
        {
            self.handle_audience_window_event(event);
            return;
        }
        if let Some(index) = self
            .floating_windows
            .iter()
            .position(|surface| surface.window.id() == window_id)
        {
            self.handle_native_floating_window_event(index, event);
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        if window.id() == window_id {
            self.handle_primary_window_event(&window, event);
        }
    }
    fn visible_auxiliary_needs_shared_root(&self) -> bool {
        self.floating_windows.iter().any(|surface| {
            !surface.lifecycle.suspended
                && surface
                    .render
                    .as_ref()
                    .is_none_or(|render| !render.retry.known_occluded())
        }) || self.audience_presentation.as_ref().is_some_and(|audience| {
            audience
                .render
                .as_ref()
                .is_none_or(|render| !render.retry.known_occluded())
        })
    }
    fn route_window_event(
        &mut self,

        window_id: WindowId,
        event: WindowEvent,
        origin: native_input_isolation::EventOrigin,
    ) -> bool {
        tilo_ui_base::focus_visible::note(&event);
        native_input_isolation::dispatch(
            self.native_input_route_isolation,
            origin,
            event,
            |event| {
                self.handle_routed_window_event(window_id, event);
            },
        )
    }
    /// Called before showing the window on Windows, and from the first `RedrawRequested` elsewhere
    /// so GPU init doesn't starve Wayland's initial focus events; every step can fail when the
    /// compositor exits mid-open, so it returns `Err`.
    fn init_render(&mut self, window: &Arc<Window>) -> Result<(), String> {
        if let Some(retained) = self.suspended_renderer.take()
            && !retained.device_lost()
        {
            match create_window_render_prepared(
                window,
                false,
                Some(retained),
                None,
                self.a11y_proxy.clone(),
            ) {
                Ok(render) => {
                    self.render = Some(render);
                    return Ok(());
                }
                Err(error) => {
                    tracing::warn!(%error, "could not render with the renderer kept over suspend");
                }
            }
        }
        // On Wayland the preparation already made this window's device, pipelines and surface off
        // the main thread, so the worker starts at once and waits itself: this thread syncs, lays
        // out and draws the first frame meanwhile.
        #[cfg(any(windows, target_os = "linux"))]
        {
            // Drawn by the workspace's render service: the launch prepared its
            // connection, not a device (`startup::prepare_native_renderer`).
            if tilo_ui_render::render_thread::remote::requested() {
                #[cfg(feature = "host")]
                {
                    self.app.startup_renderer = None;
                }
                self.render = Some(create_window_render(
                    window,
                    !self.app.root_widget.paints_ground(),
                    self.a11y_proxy.clone(),
                )?);
                return Ok(());
            }
            #[cfg(feature = "host")]
            if let Some(preparation) = self
                .app
                .startup_renderer
                .take_if(|preparation| preparation.made_early_window())
            {
                let worker_window = window.clone();
                let transparent = !self.app.root_widget.paints_ground();
                self.render = Some(tilo_ui_render::render_thread::spawn_render_thread_deferred(
                    move || {
                        let startup =
                            tilo_startup_metrics::span("native-render-prepare-wait", || {
                                preparation.wait()
                            });
                        match startup {
                            // The surface the launch prepared carries no alpha: a window
                            // that stands on nothing is given one that does.
                            Ok(Ok(startup)) => prepare_window_render(
                                &worker_window,
                                transparent,
                                Some(startup.prepared),
                                startup.surface.filter(|_| !transparent),
                            ),
                            Ok(Err(error)) => {
                                tracing::warn!(%error, "renderer preparation failed; selecting device for the actual surface");
                                prepare_window_render(&worker_window, transparent, None, None)
                            }
                            Err(error) => {
                                tracing::warn!(%error, "renderer preparation disconnected; selecting device for the actual surface");
                                prepare_window_render(&worker_window, transparent, None, None)
                            }
                        }
                    },
                    render_ready_wake(window.id(), self.a11y_proxy.clone()),
                    Some(window.clone()),
                )?);
                return Ok(());
            }
            #[cfg(feature = "host")]
            if let Some(preparation) = self.app.startup_renderer.take() {
                // How long the first redraw still waits on the preparation.
                match tilo_startup_metrics::span("native-render-prepare-wait", || {
                    preparation.wait()
                }) {
                    Ok(Ok(startup)) => {
                        self.render = Some(create_window_render_prepared(
                            window,
                            false,
                            Some(startup.prepared),
                            startup.surface,
                            self.a11y_proxy.clone(),
                        )?);
                        return Ok(());
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "renderer preparation failed; selecting device for the actual surface")
                    }
                    Err(error) => {
                        tracing::warn!(%error, "renderer preparation disconnected; selecting device for the actual surface")
                    }
                }
            }
        }
        self.render = Some(create_window_render(
            window,
            !self.app.root_widget.paints_ground(),
            self.a11y_proxy.clone(),
        )?);
        Ok(())
    }

    /// Reconcile the root's optional audience projection with a separate native toplevel; a missing
    /// monitor list, a one-output session or an invalid target leave it `None` and the root's
    /// fullscreen intent supplies the fallback. The chosen output may be the presenter's, so Tilo
    /// pairs `.audience` and moves the presenter view to the other screen.
    fn sync_audience_presentation(
        &mut self,
        event_loop: &ActiveEventLoop,
        presenter: &Arc<Window>,
    ) {
        let _entry = self.app.enter_wake_scope();
        let request = self.app.root_widget.audience_presentation_request();
        let monitors: Vec<winit::monitor::MonitorHandle> = presenter.available_monitors().collect();
        let primary_monitor = presenter.primary_monitor();
        let local_monitor = presenter
            .current_monitor()
            .or_else(|| primary_monitor.clone());
        let presenter_index = local_monitor.as_ref().and_then(|current| {
            monitors
                .iter()
                .position(|monitor| monitor == current)
                .and_then(|index| u32::try_from(index).ok())
        });
        let infos: Vec<tilo_ui_base::fullscreen::MonitorInfo> = monitors
            .iter()
            .enumerate()
            .map(|(index, monitor)| {
                super::monitor_info(index, monitor, primary_monitor.as_ref() == Some(monitor))
            })
            .collect();
        let target = request.and_then(|request| {
            tilo_ui_base::fullscreen::select_audience_output(
                &infos,
                request.target,
                presenter_index,
            )
        });

        if self.audience_presentation.as_ref().is_some_and(|audience| {
            // The same monitor object, not the same index: hotplug reorders the list.
            target.and_then(|index| monitors.get(index as usize)) == Some(&audience.monitor)
        }) {
            return;
        }
        self.close_audience_presentation();
        let Some(index) = target else {
            return;
        };
        let Some(monitor) = monitors.get(index as usize).cloned() else {
            return;
        };

        let attributes = Window::default_attributes()
            .with_title(tilo_ui_base::i18n::widget_format(
                "presentation-window-title",
                &[],
            ))
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(false);
        #[cfg(target_os = "linux")]
        let attributes = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            // The presenter's own id, as its window announced it: the compositor pairs the
            // audience with the window whose id this one's is with the suffix, so a window
            // process bound to its app after it started (a spare) names that app here too.
            let app_id = primary_window_app_id(self.app.window.app_id.as_deref());
            // A role-like suffix keeps a compositor from mistaking the
            // audience output for a duplicate editor surface.
            attributes.with_name(format!("{app_id}.audience"), "")
        };
        let Ok(window) = event_loop.create_window(attributes) else {
            tracing::warn!(
                "could not create separate audience presentation window; using single-output fallback"
            );
            return;
        };
        let window = Arc::new(window);
        window.set_fullscreen(Some(Fullscreen::Borderless(Some(monitor.clone()))));
        window.set_visible(true);
        window.request_redraw();
        self.audience_presentation = Some(AudiencePresentationWindow {
            monitor,
            window,
            render: None,
            render_init: None,
        });
        self.app.root_widget.on_audience_presentation_changed(true);
        self.app.layout.layout_dirty = true;
        presenter.request_redraw();
    }

    /// Drop the render worker before the `Window` arc, as wgpu's surface lifetime requires;
    /// idempotent because hotplug, stop and teardown can race through this transition.
    fn close_audience_presentation(&mut self) {
        let _entry = self.app.enter_wake_scope();
        let Some(mut audience) = self.audience_presentation.take() else {
            return;
        };
        audience.window.set_visible(false);
        if let Some(mut render) = audience.render.take() {
            render.shutdown_and_join();
        }
        self.app.root_widget.on_audience_presentation_changed(false);
        self.app.layout.layout_dirty = true;
    }

    /// Paint one audience frame without a second widget layout or document sync: the root owns a
    /// pure projection of the same model the presenter draws.
    fn handle_audience_redraw(&mut self) -> bool {
        let _entry = self.app.enter_wake_scope();
        let Some(audience) = self.audience_presentation.as_mut() else {
            return false;
        };
        if audience.render.is_none() {
            if audience.render_init.is_none() {
                match begin_window_render_init(
                    audience.window.clone(),
                    false,
                    self.a11y_proxy.clone(),
                ) {
                    Ok(init) => audience.render_init = Some(init),
                    Err(error) => tracing::warn!(%error, "could not start audience renderer"),
                }
            }
            let Some(init) = audience.render_init.as_ref() else {
                return true;
            };
            match init.try_recv() {
                Ok(Ok(render)) => {
                    audience.render = Some(render);
                    audience.render_init = None;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not initialise audience renderer");
                    audience.render_init = None;
                    return false;
                }
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    audience.render_init = None;
                    return false;
                }
            }
        }
        let Some(render) = audience.render.as_mut() else {
            return false;
        };
        while let Ok(outcome) = render.frame_complete.try_recv() {
            self.app
                .capture_auxiliary_completed("audience", outcome == FrameOutcome::Presented);
            match outcome {
                FrameOutcome::Presented
                | FrameOutcome::Reconfigured
                | FrameOutcome::Skipped
                | FrameOutcome::Occluded => {
                    render
                        .retry
                        .observe(outcome, tilo_process_services::time::now());
                }
                FrameOutcome::SurfaceGone => return false,
            }
        }
        match tilo_ui_render::render_thread::prepare_frame(
            &mut render.retry,
            &mut render.buffers,
            tilo_process_services::time::now(),
        ) {
            Ok(true) => {}
            Ok(false) => return true,
            Err(_) => return false,
        }
        let (mut scene, mut damage_regions) = match render.buffers.try_recv() {
            Ok(scene) => scene,
            Err(mpsc::TryRecvError::Empty) => {
                return true;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                tracing::warn!("audience render worker exited");
                return false;
            }
        };
        damage_regions.clear();
        let extent =
            render.frame_extent(audience.window.inner_size(), audience.window.scale_factor());
        let scale = extent.scale;
        let rect = vello::kurbo::Rect::new(
            0.0,
            0.0,
            f64::from(extent.width) / scale,
            f64::from(extent.height) / scale,
        );
        let secrets = tilo_ui_base::secret_paint::SecretPaint::begin();
        let drawn = self.app.root_widget.draw_audience_presentation(
            &mut scene,
            Affine::scale(scale),
            &mut self.app.text_renderer,
            &self.app.theme,
            rect,
        );
        self.app
            .capture_auxiliary_drawn("audience", secrets.finish());
        if !self.app.capture_frame_ready() {
            scene.reset();
            render.buffers.unprepare((scene, damage_regions));
            return true;
        }
        if !drawn {
            return false;
        }
        if render
            .render_tx
            .send(RenderRequest::Frame {
                cpu_frame_id: None,
                on_present: None,
                scene,
                width: extent.width,
                height: extent.height,
                base_color: self.app.theme.tokens.colors.surfaces.content,
                damage_regions,
                scroll_copies: Vec::new(),
                full_redraw: true,
                partial: false,
                backdrop: tilo_ui_base::part_paint::backdrop::BackdropFrame::default(),
                layers: None,
            })
            .is_err()
        {
            tracing::warn!(
                "audience render worker stopped; returning to the single-output fallback"
            );
            return false;
        }
        self.app.capture_auxiliary_submitted("audience");
        true
    }

    /// A touch on the field that has the keyboard, which Android answers by
    /// settling the composition and bringing a dismissed keyboard back.
    #[cfg(target_os = "android")]
    fn touches_focused_field(
        &self,
        window_id: WindowId,
        location: winit::dpi::PhysicalPosition<f64>,
    ) -> bool {
        let Some(window) = self
            .window
            .as_ref()
            .filter(|window| window.id() == window_id)
        else {
            return false;
        };
        let Some(field) = self.app.focused_node else {
            return false;
        };
        let scale = window.scale_factor();
        let point = Point::new(location.x / scale, location.y / scale);
        self.app
            .inspect_node(field, |widget| widget.get_rect().contains(point))
            .unwrap_or(false)
    }

    fn set_floating_ime_continuation(&mut self, next: Option<String>) {
        if self.floating_ime_continuation == next {
            return;
        }
        self.floating_ime_continuation = next;
        let id = self.floating_ime_continuation.clone();
        self.app
            .root_widget
            .on_floating_surface_ime_source_changed(id.as_deref());
    }

    fn sync_ime(&mut self, window: &Window) {
        if self.primary_preedit_active {
            self.app.flush_floating_present_requests_before_ime();
        }
        let _entry = self.app.enter_wake_scope();
        self.private_input.service(
            &self.app,
            window,
            !self
                .floating_windows
                .iter()
                .any(|surface| surface.lifecycle.focused),
        );
        // Return keeps the real composer on its suspended child until the input method finishes;
        // the primary redraw moved the caret, so update that active protocol without waiting for
        // another event on the hidden child.
        if let Some(id) = self.floating_ime_return_continuation.as_deref()
            // The initial Suspended message precedes primary relayout. Its
            // check becomes Some only after that returned frame is submitted.
            && self
                .floating_destination_present_frames
                .get(id)
                .is_none_or(Option::is_some)
            && let Some(surface) = self
                .floating_windows
                .iter_mut()
                .find(|surface| surface.id == id && surface.lifecycle.suspended && surface.preedit_active)
        {
            let next = primary_ime_state_for_held_child(
                self.app.ime_window_state(),
                surface.coordinate_offset,
                surface.shell_rect.origin().to_vec2(),
            );
            let next = retained_return_ime_state(next, surface.ime_state, true);
            apply_native_ime(&surface.window, next, &mut surface.ime_state);
        }
        let continued = self.floating_ime_continuation.as_deref().and_then(|id| {
            let offset = *self.app.floating.coordinate_offsets.get(id)?;
            primary_floating_ime_state(self.app.root_widget.as_ref(), id, offset)
        });
        if self.floating_ime_continuation.is_some() && continued.is_none() {
            // The exact editor or host-provided coordinate binding retired.
            // Never route subsequent source events by a stale surface id.
            self.set_floating_ime_continuation(None);
        }
        let pending =
            pending_floating_ime_state(&self.app, self.primary_preedit_active, self.ime_state);
        let next = if continued.is_some() {
            continued
        } else if pending.is_some() {
            // Present was accepted but Prepare has not arrived: keep the source protocol's caret
            // while the retained editor exports IME intent, and route to the destination only after
            // the host authorises it.
            pending
        } else if self
            .floating_windows
            .iter()
            .any(|surface| surface.lifecycle.focused)
        {
            None
        } else {
            self.app
                .ime_window_state()
                .filter(|_| self.private_input.standard_input_open(&self.app))
                .map(NativeImeWindowState::from)
        };
        #[cfg(target_os = "android")]
        if super::android_text_input::bridge::installed() {
            let field = next.and(self.app.focused_node);
            let restart = self.text_input.refocus(field);
            let touched = std::mem::take(&mut self.text_input_touched);
            if next != self.ime_state || restart || touched {
                let surrounding = field.and_then(|node| {
                    self.app
                        .inspect_node(node, tilo_ui_base::ime::ImeSurroundingText::from_widget)
                        .ok()
                        .flatten()
                });
                super::android_text_input::bridge::update(
                    next.map(ImeWindowState::from).as_ref(),
                    surrounding.as_ref(),
                    window.scale_factor(),
                    restart,
                );
                self.ime_state = next;
            }
            // After the update, so the fresh connection starts from the
            // caret the touch just placed.
            if touched {
                super::android_text_input::bridge::touched();
            }
            return;
        }
        if next == self.ime_state {
            return;
        }
        if let Some(intent) = next {
            // Apply purpose before enabling: winit's Wayland backend commits the enable at once, so
            // the first activation must already carry the right content type. Cursor geometry
            // follows, as winit ignores cursor updates while IME is disabled.
            apply_native_ime_content(window, intent);
            window.set_ime_allowed(true);
            window.set_ime_cursor_area(
                winit::dpi::LogicalPosition::new(intent.x, intent.y),
                winit::dpi::LogicalSize::new(intent.width, intent.height),
            );
        } else {
            window.set_ime_allowed(false);
        }
        self.ime_state = next;
    }

    fn create_native_floating_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: String,
        token: String,
        rect: KurboRect,
        coordinate_offset: Vec2,
    ) -> Result<(), String> {
        let _entry = self.app.enter_wake_scope();
        if let Some(existing) = self
            .floating_windows
            .iter_mut()
            .find(|surface| surface.id == id)
        {
            if existing.token != token {
                return Err("shell changed the token of a live floating surface".into());
            }
            if existing.shell_rect.size() != rect.size() {
                resize_native_floating_window(&existing.window, rect);
            }
            existing.shell_rect = rect;
            existing.coordinate_offset = coordinate_offset;
            existing.prepared_at = tilo_process_services::time::now();
            existing.lifecycle.resume(
                self.app.root_widget.as_mut(),
                &existing.id,
                existing.window.has_focus(),
            );
            existing.window.set_visible(true);
            existing.window.request_redraw();
            return Ok(());
        }
        let logical_size = native_floating_logical_size(rect);
        let attributes = Window::default_attributes()
            .with_title(tilo_ui_base::i18n::widget_format(
                "floating-window-title",
                &[],
            ))
            .with_decorations(false)
            .with_resizable(false)
            .with_transparent(true)
            .with_visible(false)
            .with_inner_size(logical_size);
        #[cfg(target_os = "linux")]
        let attributes = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            attributes.with_name(
                format!(
                    "{}{}",
                    crate::floating_surface::FLOATING_SURFACE_APP_ID_PREFIX,
                    token
                ),
                "",
            )
        };
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|error| format!("create floating surface window: {error}"))?,
        );
        let a11y_adapter =
            create_accessibility_adapter(event_loop, &window, self.a11y_proxy.clone());
        window.set_visible(true);
        window.request_redraw();
        self.floating_windows.push(NativeFloatingWindow {
            id,
            token,
            shell_rect: rect,
            coordinate_offset,
            window,
            render: None,
            render_init: None,
            prepared_at: tilo_process_services::time::now(),
            lifecycle: NativeFloatingSurfaceLifecycle::default(),
            a11y_adapter,
            ime_state: None,
            preedit_active: false,
            preedit_clear_pending: false,
            drag_from: None,
            drag_at: winit::dpi::PhysicalPosition::new(0.0, 0.0),
        });
        Ok(())
    }

    fn suspend_native_floating_window(&mut self, id: &str) -> bool {
        let _entry = self.app.enter_wake_scope();
        let preserve_ime = self.floating_ime_return_continuation.as_deref() == Some(id);
        let Some(surface) = self
            .floating_windows
            .iter_mut()
            .find(|surface| surface.id == id)
        else {
            return false;
        };
        surface.window.set_visible(false);
        if !preserve_ime {
            apply_native_ime(&surface.window, None, &mut surface.ime_state);
        }
        surface.lifecycle.suspend(self.app.root_widget.as_mut(), id);
        true
    }

    fn close_native_floating_window(&mut self, id: &str) -> bool {
        let _entry = self.app.enter_wake_scope();
        let Some(index) = self
            .floating_windows
            .iter()
            .position(|surface| surface.id == id)
        else {
            return false;
        };
        let mut surface = self.floating_windows.remove(index);
        surface.window.set_visible(false);
        apply_native_ime(&surface.window, None, &mut surface.ime_state);
        self.app
            .root_widget
            .on_floating_surface_focus_changed(Some(id), false);
        if let Some(mut render) = surface.render.take() {
            render.shutdown_and_join();
        }
        true
    }

    fn apply_floating_host_messages(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let _entry = self.app.enter_wake_scope();
        let mut changed = false;
        for message in self.app.take_floating_host_messages() {
            match message {
                crate::floating_surface::FloatingSurfaceHostMessage::PrepareSurface {
                    id,
                    token,
                    rect,
                    content_rect: _,
                    transfer_covered,
                    coordinate_offset,
                } => match crate::floating_surface::protocol_rect(rect) {
                    Ok(rect) => {
                        if transfer_covered {
                            self.floating_source_clear_frames.insert(id.clone(), None);
                            if let Some(primary) = self.window.as_ref() {
                                primary.request_redraw();
                            }
                        }
                        let continue_ime = self.primary_preedit_active
                            && primary_floating_ime_state(
                                self.app.root_widget.as_ref(),
                                &id,
                                Vec2::new(coordinate_offset[0], coordinate_offset[1]),
                            )
                            .is_some();
                        match self.create_native_floating_window(
                            event_loop,
                            id.clone(),
                            token,
                            rect,
                            Vec2::new(coordinate_offset[0], coordinate_offset[1]),
                        ) {
                            Ok(()) => {
                                if continue_ime {
                                    self.set_floating_ime_continuation(Some(id));
                                }
                                changed = true;
                            }
                            Err(error) => {
                                tracing::warn!(%error, "could not prepare native floating surface");
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, "shell sent invalid floating surface rect");
                    }
                },
                crate::floating_surface::FloatingSurfaceHostMessage::Adopted { id, rect } => {
                    if crate::floating_surface::protocol_rect(rect).is_ok()
                        && let Some(surface) = self
                            .floating_windows
                            .iter_mut()
                            .find(|surface| surface.id == id)
                    {
                        surface.lifecycle.adopted = true;
                        surface.window.request_redraw();
                        changed = true;
                    }
                }
                crate::floating_surface::FloatingSurfaceHostMessage::Reattach { id }
                | crate::floating_surface::FloatingSurfaceHostMessage::Closed { id } => {
                    if self.floating_ime_continuation.as_deref() == Some(id.as_str()) {
                        self.set_floating_ime_continuation(None);
                    }
                    if self.floating_ime_return_continuation.as_deref() == Some(id.as_str()) {
                        self.floating_ime_return_continuation = None;
                    }
                    self.floating_source_clear_frames.remove(&id);
                    self.floating_destination_present_frames.remove(&id);
                    changed |= self.close_native_floating_window(&id);
                }
                crate::floating_surface::FloatingSurfaceHostMessage::Suspended { id } => {
                    if self.floating_ime_continuation.as_deref() == Some(id.as_str()) {
                        self.set_floating_ime_continuation(None);
                    }
                    if self
                        .floating_windows
                        .iter()
                        .any(|surface| surface.id == id && surface.preedit_active)
                    {
                        self.floating_ime_return_continuation = Some(id.clone());
                    }
                    self.floating_source_clear_frames.remove(&id);
                    self.floating_destination_present_frames
                        .insert(id.clone(), None);
                    changed |= self.suspend_native_floating_window(&id);
                    if let Some(primary) = self.window.as_ref() {
                        primary.request_redraw();
                    }
                }
                crate::floating_surface::FloatingSurfaceHostMessage::CaptureProtectionApplied {
                    ..
                } => {
                    for surface in &self.floating_windows {
                        surface.window.request_redraw();
                    }
                    if let Some(audience) = &self.audience_presentation {
                        audience.window.request_redraw();
                    }
                    changed = true;
                }
                crate::floating_surface::FloatingSurfaceHostMessage::DeviceShellOperation {
                    ..
                }
                | crate::floating_surface::FloatingSurfaceHostMessage::DisplayBounds { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::Appearance { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::PaintKeyframe
                | crate::floating_surface::FloatingSurfaceHostMessage::PaintStop
                | crate::floating_surface::FloatingSurfaceHostMessage::ShareSelection { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::PointAt { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::ActivateTestId { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::PressTarget { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::AccessibilityAction {
                    ..
                }
                | crate::floating_surface::FloatingSurfaceHostMessage::Pick { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::ToolbarEvent { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::HostShellAllowed {
                    ..
                }
                | crate::floating_surface::FloatingSurfaceHostMessage::DrawsEmbeds
                | crate::floating_surface::FloatingSurfaceHostMessage::EmbedStates { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::OpenWindows { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::WindowShareAsk { .. }
                | crate::floating_surface::FloatingSurfaceHostMessage::Unanswered { .. }
                // Never delivered: the client's `pump` ends on it.
                | crate::floating_surface::FloatingSurfaceHostMessage::VersionMismatch {
                    ..
                } => {}
            }
        }
        changed
    }

    /// A prepared surface that never commits must not strand app content half outside the primary
    /// window: poll only while the first buffer is pending, then close the abandoned capability
    /// (`Closed` drives the ordinary animated return).
    fn recover_stalled_floating_windows(&mut self) -> bool {
        // A frozen transfer frame keeps the surface continuous while a cold backend prepares, and a
        // cold secondary surface can spend seconds enumerating fallbacks, so this is a failure
        // bound, not a UX timer.
        const FIRST_BUFFER_DEADLINE: Duration = Duration::from_secs(10);
        let _entry = self.app.enter_wake_scope();
        let stalled = self
            .floating_windows
            .iter()
            .filter(|surface| {
                !surface.lifecycle.suspended
                    && !surface.lifecycle.adopted
                    && surface.prepared_at.elapsed() >= FIRST_BUFFER_DEADLINE
            })
            .map(|surface| surface.id.clone())
            .collect::<Vec<_>>();
        if stalled.is_empty() {
            return false;
        }
        for id in stalled {
            tracing::warn!(%id, "floating surface missed its first-buffer deadline; returning it to the app");
            if let Some(client) = self.app.floating.client.as_mut() {
                let _ = client.send(
                    &crate::floating_surface::FloatingSurfaceClientMessage::Dismiss {
                        id: id.clone(),
                    },
                );
            }
            self.close_native_floating_window(&id);
        }
        true
    }

    fn sync_native_floating_geometry(&mut self) -> bool {
        let _entry = self.app.enter_wake_scope();
        let presentations = self.app.root_widget.floating_surface_presentations();
        let mut changed = false;
        for surface in &mut self.floating_windows {
            if let Some(presentation) = presentations
                .iter()
                .find(|presentation| presentation.id == surface.id)
                && presentation.window_rect != surface.shell_rect
            {
                if presentation.window_rect.size() != surface.shell_rect.size() {
                    // App-owned activities can change silhouette while detached (a call gains
                    // member rows, navigation reveals another instruction, accessibility text
                    // grows), so resize the buffer with the shared presentation rect.
                    resize_native_floating_window(&surface.window, presentation.window_rect);
                }
                surface.shell_rect = presentation.window_rect;
                surface.window.request_redraw();
                changed = true;
            }
        }
        changed
    }

    fn handle_floating_redraw(&mut self, index: usize) -> bool {
        let _entry = self.app.enter_wake_scope();
        let (app, surfaces) = (&mut self.app, &mut self.floating_windows);
        let Some(surface) = surfaces.get_mut(index) else {
            return false;
        };
        let capture_id = format!("floating:{}", surface.id);
        if surface.lifecycle.suspended {
            return true;
        }
        if surface.render.is_none() {
            if surface.render_init.is_none() {
                match begin_window_render_init(
                    surface.window.clone(),
                    true,
                    self.a11y_proxy.clone(),
                ) {
                    Ok(init) => surface.render_init = Some(init),
                    Err(error) => {
                        tracing::warn!(%error, id = %surface.id, "floating surface renderer failed");
                        return false;
                    }
                }
            }
            let Some(init) = surface.render_init.as_ref() else {
                return false;
            };
            match init.try_recv() {
                Ok(Ok(render)) => {
                    surface.render = Some(render);
                    surface.render_init = None;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, id = %surface.id, "floating surface renderer failed");
                    surface.render_init = None;
                    return false;
                }
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    tracing::warn!(id = %surface.id, "floating surface renderer setup stopped");
                    surface.render_init = None;
                    return false;
                }
            }
        }
        let Some(render) = surface.render.as_mut() else {
            return false;
        };
        while let Ok(outcome) = render.frame_complete.try_recv() {
            app.capture_auxiliary_completed(&capture_id, outcome == FrameOutcome::Presented);
            match outcome {
                FrameOutcome::Presented
                | FrameOutcome::Reconfigured
                | FrameOutcome::Skipped
                | FrameOutcome::Occluded => {
                    render
                        .retry
                        .observe(outcome, tilo_process_services::time::now());
                }
                FrameOutcome::SurfaceGone => return false,
            }
        }
        match tilo_ui_render::render_thread::prepare_frame(
            &mut render.retry,
            &mut render.buffers,
            tilo_process_services::time::now(),
        ) {
            Ok(true) => {}
            Ok(false) => return true,
            Err(_) => return false,
        }
        let (mut scene, mut damage_regions) = match render.buffers.try_recv() {
            Ok(buffers) => buffers,
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => return false,
        };
        damage_regions.clear();
        // Every pooled scene is seeded or reset by the worker before recycling; resetting it again
        // here only rewrote all stream lengths every frame.
        let scale = surface.window.scale_factor();
        let extent = render.frame_extent(surface.window.inner_size(), scale);
        let transform = tilo_ui_base::scale::composite_transform(extent.scale)
            .pre_translate((-surface.shell_rect.x0, -surface.shell_rect.y0).into());
        let presentation = app
            .root_widget
            .floating_surface_presentations()
            .into_iter()
            .find(|presentation| presentation.id == surface.id);
        let Some(window_clip) = presentation.and_then(|presentation| {
            native_floating_window_clip(surface.shell_rect, presentation.window_rect)
        }) else {
            tracing::warn!(id = %surface.id, "floating surface has no valid content region");
            return false;
        };
        let secrets = tilo_ui_base::secret_paint::SecretPaint::begin();
        use vello::peniko::{BlendMode, Fill};
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            &window_clip,
        );
        let drawn = app.root_widget.draw_floating_surface(
            &surface.id,
            &mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                transform,
                &mut app.text_renderer,
                &app.theme,
                app.presence_ctx.draw_env(),
            ),
        );
        scene.pop_layer();
        if !drawn {
            tracing::warn!(id = %surface.id, "floating surface content is no longer available");
            return false;
        }
        if let Some(adapter) = surface.a11y_adapter.as_mut() {
            adapter.update_if_active(|| {
                let access = app.root_widget.floating_surface_accessibility(&surface.id);
                tilo_ui_base::accesskit_bridge::native_tree_update(
                    tilo_ui_base::accesskit_bridge::surface_tree_update(
                        access.as_ref(),
                        surface.shell_rect.origin(),
                        scale,
                    ),
                )
            });
        }
        let next = secondary_ime_state(
            app.root_widget.as_ref(),
            &surface.id,
            surface.shell_rect,
            surface.lifecycle.focused,
        );
        apply_native_ime(&surface.window, next, &mut surface.ime_state);
        app.capture_auxiliary_drawn(&capture_id, secrets.finish());
        if !app.capture_frame_ready() {
            scene.reset();
            render.buffers.unprepare((scene, damage_regions));
            return true;
        }
        if render
            .render_tx
            .send(RenderRequest::Frame {
                cpu_frame_id: None,
                on_present: None,
                scene,
                width: extent.width,
                height: extent.height,
                base_color: Color::TRANSPARENT,
                damage_regions,
                scroll_copies: Vec::new(),
                full_redraw: true,
                partial: false,
                // The compositor puts this window over the shell; nothing
                // under its surfaces is in this scene to blur.
                backdrop: tilo_ui_base::part_paint::backdrop::BackdropFrame::default(),
                layers: None,
            })
            .is_err()
        {
            return false;
        }
        app.capture_auxiliary_submitted(&capture_id);
        true
    }

    fn dispatch_floating_event(
        &mut self,
        window: &Arc<Window>,
        shell_rect: KurboRect,
        event: WindowEvent,
    ) {
        let scale = window.scale_factor();
        let event = match event {
            WindowEvent::CursorMoved {
                device_id,
                position,
            } => WindowEvent::CursorMoved {
                device_id,
                position: winit::dpi::PhysicalPosition::new(
                    position.x + shell_rect.x0 * scale,
                    position.y + shell_rect.y0 * scale,
                ),
            },
            WindowEvent::Touch(mut touch) => {
                touch.location = winit::dpi::PhysicalPosition::new(
                    touch.location.x + shell_rect.x0 * scale,
                    touch.location.y + shell_rect.y0 * scale,
                );
                WindowEvent::Touch(touch)
            }
            other => other,
        };
        // A card is the app's own content on another surface: its pointer
        // lands where the app's widget stands in the presented tree, the
        // same node the primary window dispatches at. The source the root
        // was told routes the event to that card's content.
        let handled = self
            .app
            .dispatch_to_card(&event, scale, |root, event, ctx| {
                root.handle_event(event, ctx);
                false
            });
        if handled {
            if let Some(primary) = self.window.as_ref() {
                primary.request_redraw();
            }
            for surface in &self.floating_windows {
                surface.window.request_redraw();
            }
        }
    }

    /// Split out of `window_event`'s `RedrawRequested` arm (`clippy::too_many_lines`).
    /// Body unchanged from the original inline arm — see `window_event` for the
    /// event-loop plumbing this is called from. The layout pass, draw pass
    /// and debug-outline drawing are further split into [`run_layout_pass`],
    /// [`draw_frame_content`] and [`draw_debug_outlines`] respectively; what remains is a single
    /// frame's render-thread handshake (acquire scene, draw, send, log) whose
    /// phases share `render`/`app`/`scene`/timing locals and several early
    /// `return`s — further fragmenting it risks changing frame-timing or
    /// error-path behaviour with no clippy/cargo loop available here to
    /// verify against.
    #[allow(
        clippy::too_many_lines,
        reason = "one frame's render handshake, whose phases share locals and early returns"
    )]
    fn handle_redraw_requested(&mut self, window: &Arc<Window>) {
        let native_redraw_entry = self
            .native_input_origin
            .map(|origin| (origin, tilo_process_services::time::now()));
        // Capture only the initial frame attempts, not steady-state redraws.
        // An early return leaves its final marker absent rather than inventing
        // a completed stage. A later successful submission ends capture.
        let first_primary_frame = self.primary_frames_sent == 0;
        let mark_first_frame = |name| {
            if first_primary_frame {
                tilo_startup_metrics::mark(name);
            }
        };
        mark_first_frame("first-frame-redraw-start");
        self.undrawn.drew();
        // The frame's instant: its update steps its motions to it, as its layout and paint read
        // them, so a glide stands where the frame lays out the rows it shows.
        let _frame = tilo_ui_base::motion::pin_frame();
        let _entry = self.app.enter_wake_scope();
        if self.surface_suspended {
            return;
        }
        // What the shell wrote since the last frame — the window's appearance and the theme every
        // part wears among it — is taken up before this frame draws. A redraw can be dispatched in
        // the same turn of the loop as the shell's own message and before the loop's idle pass
        // reads it, so a window that drew only there showed the appearance before: the shell's
        // word is this frame's, never the next one's.
        if self.app.floating.client.is_some() && self.app.pump_floating_surface_service() {
            self.app.invalidate_widget_resource_cache();
            self.app.layout.layout_dirty = true;
        }
        tilo_ui_base::input_frame::frame_started();
        self.input_backlog
            .frame_started(tilo_process_services::time::now());
        if first_primary_frame {
            // The frame budget local reads get is one refresh of the display
            // the window opens on.
            self.animation_schedule.set_refresh_millihertz(
                window
                    .current_monitor()
                    .and_then(|monitor| monitor.refresh_rate_millihertz()),
            );
            tilo_ui_base::arriving::set_frame_budget(self.animation_schedule.interval());
        }
        // Android may have taken the window's surface back before it says so: the redraw waits
        // for the one `resumed` brings.
        #[cfg(target_os = "android")]
        if self.render.is_none()
            && tilo_ui_base::platform::android::app()
                .is_some_and(|app| app.native_window().is_none())
        {
            return;
        }
        if self.render.is_none() {
            tilo_startup_metrics::mark("first-redraw-init-render-start");
            let render_init = slow_event::phase("render_init");
            let started = self.init_render(window);
            drop(render_init);
            if let Err(reason) = started {
                // Retrying every redraw would only spin.
                tilo_ui_base::diag!("tilo: {reason}");
                stop_abnormally(
                    &self.closing,
                    format!("its renderer could not start: {reason}"),
                );
                return;
            }
            tilo_startup_metrics::mark("first-redraw-init-render-done");
        }
        let visible_sibling = self.visible_auxiliary_needs_shared_root();
        if visible_sibling {
            self.primary_retry
                .keep_shared_cadence(tilo_process_services::time::now());
        }
        let Some(render) = self.render.as_mut() else {
            return;
        };
        // A `Reconfigured` or `Skipped` previous frame re-requests a
        // redraw so the user doesn't see a stale image.
        let mut needs_followup_redraw = false;
        let mut surface_gone = false;
        let admit_phase = slow_event::phase("admit");
        while let Ok(outcome) = render.frame_complete.try_recv() {
            self.primary_frames_completed = self.primary_frames_completed.saturating_add(1);
            if let Some(markers) = self.app.floating.complete_action_marker_frame(
                self.primary_frames_completed,
                outcome == FrameOutcome::Presented,
            ) && let Some(client) = self.app.floating.client.as_mut()
            {
                let _ = client.send(
                    &crate::floating_surface::FloatingSurfaceClientMessage::ActionMarkers {
                        markers,
                    },
                );
            }
            match outcome {
                FrameOutcome::Presented => {
                    #[cfg(target_os = "android")]
                    {
                        self.surfaces_lost = 0;
                    }
                    self.last_primary_frame_presented = self.primary_frames_completed;
                    self.app
                        .capture_frame_presented(self.primary_frames_completed);
                    self.primary_retry.observe_for_shared_root(
                        outcome,
                        tilo_process_services::time::now(),
                        visible_sibling,
                    );
                }
                FrameOutcome::Reconfigured | FrameOutcome::Skipped | FrameOutcome::Occluded => {
                    self.primary_retry.observe_for_shared_root(
                        outcome,
                        tilo_process_services::time::now(),
                        visible_sibling,
                    );
                }
                FrameOutcome::SurfaceGone => {
                    surface_gone = true;
                }
            }
        }
        let cleared = completed_primary_frame_checks(
            &self.floating_source_clear_frames,
            self.last_primary_frame_presented,
        );
        for id in cleared {
            let sent = self.app.floating.client.as_mut().is_some_and(|client| {
                client
                    .send(
                        &crate::floating_surface::FloatingSurfaceClientMessage::SourceCleared {
                            id: id.clone(),
                        },
                    )
                    .is_ok()
            });
            if sent {
                self.floating_source_clear_frames.remove(&id);
            }
        }
        let destinations_presented = completed_primary_frame_checks(
            &self.floating_destination_present_frames,
            self.last_primary_frame_presented,
        );
        for id in destinations_presented {
            let sent = self
                .app
                .floating
                .client
                .as_mut()
                .is_some_and(|client| {
                    client
                        .send(
                            &crate::floating_surface::FloatingSurfaceClientMessage::DestinationPresented {
                                id: id.clone(),
                            },
                        )
                        .is_ok()
                });
            if sent {
                self.floating_destination_present_frames.remove(&id);
            }
        }
        if surface_gone {
            let reason = tilo_ui_render::render_thread::take_surface_loss()
                .unwrap_or_else(|| "its drawing surface was lost".to_owned());
            // The activity lives on while Android replaces its window's surface (a keyboard
            // opening, a resize): the window draws again on the surface it has now, as it does
            // after a suspend.
            #[cfg(target_os = "android")]
            if self.surfaces_lost < MAX_SURFACES_LOST {
                self.surfaces_lost += 1;
                tracing::warn!(%reason, "the window's surface was lost; drawing on its current one");
                if let Some(mut render) = self.render.take() {
                    render.shutdown_and_join();
                }
                self.app.layout.layout_dirty = true;
                window.request_redraw();
                return;
            }
            stop_abnormally(&self.closing, reason);
            return;
        }
        // Do not consume sync/layout/dirty state unless a finite render buffer
        // is available. Worker completion wakes this window if admission defers.
        match tilo_ui_render::render_thread::prepare_frame(
            &mut self.primary_retry,
            &mut render.buffers,
            tilo_process_services::time::now(),
        ) {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => {
                stop_abnormally(&self.closing, "its render thread stopped".to_owned());
                return;
            }
        }
        drop(admit_phase);
        let chrome = slow_event::phase("chrome");
        sync_safe_area(&mut self.app, window);
        // The app's own row of parts, then the frame around it: where the row
        // is the window's bar, the header draws no second one. Only the Linux
        // header asks: elsewhere the host draws the frame.
        let _shown = self.part_bar.refresh(&mut self.app, &**window);
        #[cfg(target_os = "linux")]
        self.decorations.refresh(&mut self.app, window, _shown);
        drop(chrome);
        let app = &mut self.app;

        // Continue one bounded provider page per frame. Re-querying resets the
        // palette generation/cursors, so stale work cannot leak into a newer
        // query. A follow-up redraw is requested only while more pages exist.
        #[cfg(feature = "model")]
        let (search_pending, search_announcement) = app
            .actions
            .action_palette
            .as_deref_mut()
            .map_or((false, None), |palette| {
                let progress = palette.advance_search_page();
                (progress.pending, palette.take_search_announcement())
            });
        #[cfg(not(feature = "model"))]
        let (search_pending, search_announcement): (bool, Option<String>) = (false, None);
        needs_followup_redraw |= search_pending;
        if let (Some(reader), Some(announcement)) = (
            app.accessibility.screen_reader.as_mut(),
            search_announcement,
        ) {
            reader.announce(announcement, tts::Priority::Notification, false);
        }

        let inner = window.inner_size();
        // The frame is drawn at the window's size and scale unless that is
        // past the device's largest texture (a window over several
        // displays): then at the lower scale that fits, which the
        // compositor stretches over the window. Input and accessibility
        // keep the window's own scale; both meet in logical pixels.
        let extent = render.frame_extent(inner, window.scale_factor());
        let width = extent.width;
        let height = extent.height;
        #[allow(
            clippy::cast_possible_truncation,
            reason = "scale factor is intentionally narrowed to f32 for the render pipeline; identical to today's output"
        )]
        let scale_factor = extent.scale as f32;
        let window_scale = window.scale_factor();
        // What the frame builds, it builds for the window's size.
        let _room = super::enter_window_room(width, height, scale_factor);
        app.layout.last_frame_size = Some(inner);
        let mut floating_content_changed =
            app.layout.layout_dirty || app.layout.structure_dirty || app.needs_sync;
        // Model and input changes reach the pixels through the widgets they
        // dirty, whose damage the frame collects below. Only what damage
        // cannot describe repaints the whole window: a rebuilt tree, moved
        // geometry, a resized surface, and layers drawn over the widgets.
        let mut repaint_why = tilo_ui_base::input_frame::RepaintWhy::default();
        let mut full_redraw_required = repaint_why.note("structure", app.layout.structure_dirty);
        // Armed for this frame: each rebuild it does clears it unless the
        // widgets behind it described the change (a long list mounting the
        // rows a scroll brought near).
        app.layout.frame_rebuilds_described = true;

        // The component first: if the root widget opened a different
        // record, sync against that record's document, not the
        // outgoing one's.
        mark_first_frame("first-frame-record-start");
        let document_phase = slow_event::phase("document");
        let resource_changed = app.swap_requested_component();
        drop(document_phase);
        mark_first_frame("first-frame-record-done");
        floating_content_changed |= resource_changed;
        // A different record is a different document under the same tree.
        full_redraw_required |= repaint_why.note("record", resource_changed);

        let __prof_frame_start = app
            .profiler
            .as_ref()
            .map(|_| tilo_process_services::time::now());
        // Drain model notifications and advance update-driven widgets before
        // synchronization. A worker's `Wake` event reaches this pass without
        // requiring the app to own a proxy or poll inside its model.
        mark_first_frame("first-frame-update-start");
        let sync_phase = slow_event::phase("sync");
        if app.update_native_model() {
            floating_content_changed = true;
        }
        mark_first_frame("first-frame-update-done");
        mark_first_frame("first-frame-sync-start");
        if app.sync_model(false) {
            floating_content_changed = true;
        }
        // A control may have asked for larger text or high contrast; both
        // rebuild the tree, so this frame repaints everything in the new look.
        if app.apply_accessibility_request() {
            floating_content_changed = true;
        }
        if crate::component_lifecycle::take_window_close_intent(app.root_widget.as_mut())
            || app.take_close_window_request()
        {
            if app.admit_native_close_request() {
                self.closing.set(true);
                return;
            }
            if let Some(window) = self.window.as_ref() {
                window.request_redraw();
            }
        }
        drop(sync_phase);
        mark_first_frame("first-frame-sync-done");
        // What the window shows names it: the shell reads the title, so its tab, the switcher
        // and assistive technology say the page or record the window is at. Named after the
        // frame took in its changes: a page that came with them names the window in the frame
        // that draws it, not in a next frame an idle window never draws.
        {
            let _title = slow_event::phase("title");
            app.refresh_window_title(window);
        }
        if let Some(p) = app.profiler.as_mut() {
            p.record_since(crate::profiling::Pass::Sync, __prof_frame_start);
        }

        mark_first_frame("first-frame-live-regions-start");
        app.scan_live_regions();
        mark_first_frame("first-frame-live-regions-done");

        // E.g. a tab split inserting a new WindowGroup: rebuild the
        // taffy tree from scratch so new widgets get node ids the
        // layout pass below can see.
        mark_first_frame("first-frame-build-layout-start");
        app.layout.structure_dirty |= app.take_root_structure_dirty();
        // Captured BEFORE `rebuild_structure` clears it — a fresh
        // taffy tree always needs a full solve regardless of the
        // scroll fast path below.
        let structure_rebuilt = app.layout.structure_dirty;
        floating_content_changed |= structure_rebuilt;
        let __prof_build = app
            .profiler
            .as_ref()
            .map(|_| tilo_process_services::time::now());
        if app.layout.structure_dirty {
            let _structure = slow_event::phase("structure");
            app.rebuild_structure();
        }
        if let Some(p) = app.profiler.as_mut() {
            p.record_since(crate::profiling::Pass::BuildLayout, __prof_build);
        }

        mark_first_frame("first-frame-build-layout-done");

        let perf = perf_enabled();
        let t_frame_start = if perf {
            Some(tilo_process_services::time::now())
        } else {
            None
        };
        let Some(root_node) = app.layout.root_node else {
            tracing::error!("root_node unset during a redraw; skipping frame");
            return;
        };
        mark_first_frame("first-frame-layout-start");
        // Every widget's box before a relayout that rebuilds nothing, and
        // what says whether the layout pass rebuilt or resized: a frame
        // whose only moves are scrolls this window copies stays sparse.
        let boxes_before = (!structure_rebuilt
            && app.layout.layout_dirty
            && app.app_live()
            && app.close_admission.dialog.is_none())
        .then(|| tilo_ui_base::damage::widget_boxes(app.root_widget.as_ref()));
        let layout_before = (app.layout.rebuilds, app.layout.last_layout_logical);
        let layout_phase = slow_event::phase("layout");
        let Some((geometry_changed, t_compute_us, t_apply_us)) = run_layout_pass(
            app,
            root_node,
            width,
            height,
            scale_factor,
            structure_rebuilt,
            Some(&tilo_ui_base::widget::NativeViewHost::live(
                window,
                app.input.platform,
            )),
        ) else {
            return;
        };
        drop(layout_phase);
        mark_first_frame("first-frame-layout-done");
        // A window that fits its content asks for the size its layout just measured before this
        // frame is committed: the frame a client sees is at the size its page needs, not one
        // drawn at the size it was given and resized after. Where that size is the compositor's
        // answer (a layer surface), this frame would be at a size the compositor no longer shows
        // and would hold the render thread from the one it will: the configure redraws instead.
        if app.reconcile_minimum_size(window, true) {
            app.layout.structure_dirty = true;
            return;
        }
        // A local read this frame would show has not answered and is still
        // inside its frame budget ([`tilo_ui_base::arriving`]): the frame on screen
        // stays until the data lands (its wake redraws) or the budget runs
        // out (`about_to_wait` redraws then), so a window or a view opens
        // complete. Like an aborted layout, the held frame keeps its render
        // admission; the frame that is drawn rebuilds and repaints in full.
        let now = tilo_process_services::time::now();
        if let Some(until) = app
            .root_widget
            .holds_frame_until(now)
            .filter(|until| *until > now)
        {
            app.layout.structure_dirty = true;
            self.held_frame = Some(until);
            return;
        }
        self.held_frame = None;
        // A relayout that moved widgets and rebuilt or resized nothing may be
        // scrolls this window copies; that is decided with the frame's damage.
        let moved_from = boxes_before.filter(|_| {
            geometry_changed
                && app.layout.last_layout_logical == layout_before.1
                && (app.layout.rebuilds == layout_before.0 || app.layout.frame_rebuilds_described)
        });
        // A tree rebuilt since the last frame — this frame's rebuild, or one
        // a state tick between frames made — is painted new where no widget's
        // damage reaches; a theme made again paints every pixel in colours no
        // widget reports.
        let rebuilt_since_frame = app.rebuilt_since_frame();
        full_redraw_required |= repaint_why
            .note("rebuilt", structure_rebuilt | rebuilt_since_frame)
            | repaint_why.note("moved", geometry_changed && moved_from.is_none())
            | repaint_why.note("theme", app.theme_changed());
        if geometry_changed {
            // A rebuild marks it in `rebuild_structure`; a moved control
            // under a still pointer has not seen it either.
            app.input.pointer_replay.mark_unsettled();
        }
        // Read before `draw_frame_content` drains widget dirty flags via
        // `mark_drawn`. Clean compositor/exposure redraws do not invalidate
        // independent native floating surfaces.
        floating_content_changed |=
            app.root_widget.needs_redraw() || app.root_widget.needs_animation_frame();

        // Admission reserved this pair before state updates. Taking it cannot
        // wait on GPU work; aborted layouts retain it in the handle for retry.
        let __prof_pool_wait = app
            .profiler
            .as_ref()
            .map(|_| tilo_process_services::time::now());
        let Ok((mut scene, mut damage_regions)) = render.buffers.recv() else {
            stop_abnormally(&self.closing, "its render thread stopped".to_owned());
            return;
        };
        if let Some(p) = app.profiler.as_mut() {
            p.record_since(crate::profiling::Pass::ScenePoolWait, __prof_pool_wait);
        }
        damage_regions.clear();
        // Presented pixels lost geometry to a GPU scratch overflow; damage
        // cannot describe where.
        full_redraw_required |= repaint_why.note("render", render.take_full_repaint());
        full_redraw_required |= repaint_why.note(
            "overlay",
            app.debug_mode
                || app.palette_open()
                || app.input.tooltips.needs_frame()
                || app.input.tooltips.visible().is_some()
                || app
                    .profiler
                    .as_ref()
                    .is_some_and(crate::profiling::FrameProfiler::hud_enabled),
        );
        // The worker resets scenes before returning them to this pool; the
        // pre-seeded scenes are empty too.

        let t_draw_start = if perf {
            Some(tilo_process_services::time::now())
        } else {
            None
        };
        #[cfg(feature = "host")]
        tilo_webview::frame_trace::begin_scene();
        // Floating chrome (menus, popovers, sheets, the palette, tooltips)
        // records what lies below it, and the render worker blurs that
        // backdrop under the material before the frame renders.
        let backdrop_recording = tilo_ui_base::part_paint::backdrop::BackdropRecording::begin();
        tilo_ui_base::part_paint::backdrop::layer_scene(&scene, 0);
        // The render worker, local or the workspace's render service, repaints only the damage
        // from each scene, over the pixels it presented last: a frame that repaints neither whole
        // nor under layers the widgets' damage does not describe is drawn only where its damage
        // needs it (`tilo_ui_base::draw_cull`). A worker that would have to draw such a frame
        // whole refuses it, and the next frame is drawn whole.
        let culls =
            !full_redraw_required && !self.top_layer_drawn && app.history_widget().is_none();
        // While a view pans, the frame is drawn as layers instead of culled:
        // its worker copies what the pan keeps of the view and rasterises
        // only what it uncovered, under chrome it keeps too.
        let layer_recording = (culls && std::mem::take(&mut self.panning))
            .then(tilo_ui_render::strip_layers::LayerRecording::begin);
        let mut culling =
            (culls && layer_recording.is_none()).then(|| std::mem::take(&mut app.layout.cull));
        let culled = culling.is_some();
        let cull_frame = culling
            .as_mut()
            .map(tilo_ui_base::draw_cull::Culling::begin);
        let draw_phase = slow_event::phase("draw");
        tilo_ui_base::workspace_sync::frame_drawing();
        let drawn = draw_frame_content_with(
            app,
            &mut scene,
            (width, height),
            scale_factor,
            t_draw_start,
            culling.as_mut().map(|culling| &mut culling.scenes),
        );
        drop(draw_phase);
        // Culled, what paints over the widgets waits with their layers, to
        // be composed over them once the frame knows its damage.
        let over: &mut Scene = match culling.as_mut() {
            Some(culling) => &mut culling.scenes.layers,
            None => &mut scene,
        };
        // An empty state waiting for its workspace's first sync turns a spinner
        // no widget's damage covers (`tilo_ui_base::workspace_sync`): a new pose damages
        // its place, in scene pixels.
        let spinner_damage = tilo_ui_base::workspace_sync::take_spinner_damage();
        let (transform, window_rect, t_draw_us) =
            (drawn.transform, drawn.window_rect, drawn.draw_us);
        // The tooltip's material blurs what is under it, which repaints this
        // window in full on the render worker whatever damage says; until it
        // takes damage there too, a tooltip is a layer like the others here.
        let mut top_layer = drawn.top_layer.is_some() || drawn.tooltip.is_some();
        // What paints over the widgets without moving with a scroll and is no
        // widget the copy planner sees: the header bar another desktop gets.
        let before_decorations = over.encoding().draw_tags.len();
        #[cfg(target_os = "linux")]
        {
            self.decorations.draw(app, over, transform);
            full_redraw_required |=
                repaint_why.note("decorations", self.decorations.take_repaint());
        }
        self.part_bar.rehold(app);
        self.part_bar.draw(app, over, transform);
        full_redraw_required |= repaint_why.note("part-bar", self.part_bar.take_repaint());
        let decorated = over.encoding().draw_tags.len() != before_decorations;
        // Culled, the floating surfaces drawn into the frame's scenes reach
        // its scene once they are composed into it.
        let mut backdrop_recording = Some(backdrop_recording);
        let mut backdrop = if culled {
            tilo_ui_base::part_paint::backdrop::BackdropFrame::default()
        } else {
            backdrop_recording.take().map_or_else(
                tilo_ui_base::part_paint::backdrop::BackdropFrame::default,
                |recording| {
                    tilo_ui_base::part_paint::backdrop::BackdropFrame::from_single_scene(
                        recording.finish(),
                    )
                },
            )
        };
        let __prof_presence = app
            .profiler
            .as_ref()
            .map(|_| tilo_process_services::time::now());
        // Peer pointers, names and activity paint over the widgets and damage
        // only the marks that changed. Carets, selections and marks widgets
        // paint from presence carry no widget damage: a change to them (or
        // unprovable layer damage) repaints the window.
        let presence_damage = draw_presence_layer(
            app,
            &mut self.presence_layer,
            transform,
            window_rect,
            tilo_process_services::time::now(),
        );
        over.append(self.presence_layer.scene(), None);
        full_redraw_required |= repaint_why.note("presence", presence_damage.is_none());
        let content_draw_tags = over.encoding().draw_tags.len();

        if let Some(p) = app.profiler.as_mut() {
            p.record_since(crate::profiling::Pass::PresenceOverlay, __prof_presence);
        }

        let mut native_main_stages =
            tilo_ui_render::render_thread::timing::enabled().then(MainStages::default);
        record_main_stage(&mut native_main_stages, MainStage::BeforeProfilerCommit);

        // Folds in any `handle_event` time banked since last frame.
        if let (Some(p), Some(start)) = (app.profiler.as_mut(), __prof_frame_start) {
            p.commit_frame(u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX));
            record_main_stage(&mut native_main_stages, MainStage::AfterProfilerCommit);
            if !self.native_input_ids.is_empty() {
                let cpu_frame_id = p.history().back().map(|sample| sample.frame);
                tilo_ui_render::native_scenario::log::emit_json(
                    "tilo-native-frame",
                    serde_json::json!({
                        "cpu_frame_id": cpu_frame_id,
                        "input_ids": std::mem::take(&mut self.native_input_ids),
                        "frame_commit_us": self.native_input_origin.map(|origin| origin.elapsed().as_micros()),
                        // Capture after drawing: layout may clamp scroll state.
                        // Input-time effects alone cannot prove the frame used it.
                        "state": self.part_bar.with_search_evidence(app.native_input_snapshot()),
                    }),
                );
            }
        } else {
            record_main_stage(&mut native_main_stages, MainStage::AfterProfilerCommit);
        }
        #[cfg(feature = "host")]
        tilo_webview::frame_trace::finish_scene(
            app.profiler
                .as_ref()
                .and_then(|p| p.history().back())
                .map(|sample| sample.frame),
        );
        record_main_stage(&mut native_main_stages, MainStage::AfterNativeFrameLog);

        if app.debug_mode {
            draw_debug_outlines(app, over, transform);
        }
        record_main_stage(&mut native_main_stages, MainStage::AfterDebugOutlines);

        // Debug outlines paint over the widgets too. A layer drawn this
        // frame, or one erased since the last, covers pixels no widget's
        // damage reports. (The presence layer reports its own.)
        top_layer |= over.encoding().draw_tags.len() != content_draw_tags;
        full_redraw_required |= repaint_why.note(
            "layer",
            layer_repaints(&mut self.top_layer_drawn, top_layer),
        );

        // Animated widgets update their visual bounds while drawing (for
        // example, an indeterminate progress segment records its old and new
        // positions there). Capture damage only after that work, but before
        // `mark_drawn` clears regular dirty flags. This makes the submitted
        // scene and its damage describe the same frame rather than trailing
        // animation by one frame.
        let mut scroll_copies = Vec::new();
        if !full_redraw_required {
            let root = app.root_widget.as_ref();
            // The retained target holds the last presented frame, so a scroll
            // copies what stays on screen (`tilo_ui_base::scroll_copy`).
            let mut offers = tilo_ui_base::scroll_copy::accepting(|| {
                collect_submitted_widget_damage(root, &mut damage_regions);
            });
            // A view drawn whole (a canvas its own closure draws) offers no
            // copy, but says when it panned.
            let panned = tilo_ui_render::strip_layers::take_panned();
            self.panning = panned || !offers.is_empty();
            // Widget damage is logical, like the spinner's slot once the
            // scale is taken out of it; both are scaled back together.
            damage_regions.extend(
                spinner_damage.map(|slot| slot.scale_from_origin(1.0 / f64::from(scale_factor))),
            );
            // Moved geometry with no scroll copying repaints what moved,
            // where it was and where it is, as far as a widget's paint reaches
            // past its box (a row mounted again in place, a field that grew).
            // With a scroll copying, every move must be a scroll's content
            // moving with it, and rows a long list mounted or let go of in
            // it are damage beside the copy; anything else repaints the
            // window.
            if let Some(before) = &moved_from {
                let moves = tilo_ui_base::scroll_copy::moves_besides(
                    before,
                    &tilo_ui_base::damage::widget_boxes(root),
                    &offers,
                );
                if offers.is_empty() {
                    let reach = tilo_ui_base::scroll_copy::EFFECT_REACH;
                    damage_regions.extend(
                        moves
                            .besides
                            .iter()
                            .map(|rect| rect.inflate(reach, reach))
                            .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0),
                    );
                } else if moves.besides.is_empty() {
                    damage_regions.extend(moves.carried);
                } else {
                    full_redraw_required = repaint_why.note("moves", true);
                }
            }
            // Peer marks and a header bar paint over the content without
            // moving with it, where the planner cannot see them. The marks
            // are damage around the copies where they can be bounded; the
            // header bar, or marks that cannot, repaint the scrollers.
            let window = KurboRect::new(0.0, 0.0, f64::from(width), f64::from(height));
            let marks = if offers.is_empty() {
                None
            } else {
                peer_marks(&self.presence_layer, &mut self.mark_bounds, window)
            };
            if !offers.is_empty() && (decorated || marks.is_none()) {
                damage_regions.extend(
                    offers
                        .iter()
                        .map(tilo_ui_base::scroll_copy::ScrollOffer::viewport),
                );
                offers.clear();
            }
            if full_redraw_required {
                offers.clear();
            }
            let history = app.history_widget();
            let planned = tilo_ui_base::scroll_copy::plan(
                &offers,
                &std::iter::once(root).chain(history).collect::<Vec<_>>(),
                f64::from(scale_factor),
                (width, height),
            );
            if full_redraw_required
                || !submit_presence_damage(
                    &mut damage_regions,
                    presence_damage.as_deref().unwrap_or_default(),
                    self.presence_layer.widgets_place_content_marks(),
                    f64::from(scale_factor),
                    window,
                )
            {
                if !full_redraw_required {
                    repaint_why.note("marks", true);
                }
                full_redraw_required = true;
                damage_regions.clear();
            } else {
                // Already in device pixels, and exact: no effect margin. What
                // changed in place where a copy reads it lands one delta
                // away, as do the peer marks the copies took; what the
                // copies exposed is repainted as it is.
                damage_regions.extend(planned.damage);
                tilo_ui_base::scroll_copy::carry(&planned.copies, &mut damage_regions);
                if let Some(marks) = &marks {
                    tilo_ui_base::scroll_copy::marks_over_copies(
                        &planned.copies,
                        &marks.shown,
                        &marks.painted,
                        &mut damage_regions,
                    );
                }
                damage_regions.extend(planned.exposed);
                scroll_copies = planned.copies;
            }
        }
        // A culled frame shows only what it drew: nothing it left out may
        // be repainted, and the worker must be able to repaint its damage
        // alone. Otherwise its widgets are drawn again in full. Then its
        // scenes are composed into the frame's.
        let mut partial = false;
        // Composed where they were drawn: a nested scene is known by its place, so moved it
        // would carry none of the material or parts drawn into it.
        if let Some(culling) = culling.as_mut() {
            let left_out = cull_frame
                .as_ref()
                .is_some_and(tilo_ui_base::draw_cull::Frame::skipped_any);
            let holds = left_out
                && !full_redraw_required
                && tilo_ui_render::render_thread::renders_damage_alone(
                    width,
                    height,
                    &damage_regions,
                )
                && cull_frame
                    .as_ref()
                    .is_some_and(|frame| frame.holds(Some(&damage_regions)));
            drop(cull_frame);
            if left_out && !holds {
                redraw_culled_widgets(app, &mut culling.scenes, &drawn);
            }
            culling.tally(left_out, left_out && !holds);
            partial = left_out && holds;
            let secret = culling.shows_secret(app.floating.secret_on_screen, partial);
            app.set_secret_on_screen(secret);
            compose_culled(&mut scene, &culling.scenes);
            if let Some(recording) = backdrop_recording.take() {
                backdrop = tilo_ui_base::part_paint::backdrop::BackdropFrame::from_single_scene(
                    recording.finish(),
                );
            }
            culling.repainted(&damage_regions, !scroll_copies.is_empty());
        } else if !full_redraw_required {
            app.layout
                .cull
                .repainted(&damage_regions, !scroll_copies.is_empty());
        }
        if let Some(culling) = culling {
            app.layout.cull = culling;
        }
        if !app.capture_frame_ready() {
            scene.reset();
            render.buffers.unprepare((scene, damage_regions));
            // The service socket wakes the event loop when its acknowledgement
            // arrives. Keep dirty flags until that frame can actually be sent.
            return;
        }
        // This must follow damage collection: widget `draw` may update
        // damage geometry and `mark_drawn` consumes persistent dirty flags.
        complete_native_frame_content(app, |app| {
            record_main_stage(&mut native_main_stages, MainStage::AfterDamageMarkDrawn);

            // `update_if_active` only builds + sends when an AT is
            // attached, so this is free on the common no-reader path.
            if let Some(adapter) = self.a11y_adapter.as_mut() {
                let _a11y = slow_event::phase("a11y");
                let app_ref: &mut App = app;
                let scale = window_scale;
                let bar = &self.part_bar;
                adapter.update_if_active(|| part_bar::window_tree_update(app_ref, bar, scale));
            }
            record_main_stage(&mut native_main_stages, MainStage::AfterAccessibility);
        });

        // Painted last, after the frame timing was committed above,
        // so the HUD's own cost never enters its numbers.
        if app
            .profiler
            .as_ref()
            .is_some_and(crate::profiling::FrameProfiler::hud_enabled)
        {
            let (hud_w, hud_h) =
                tilo_ui_base::scale::logical_size((width, height), f64::from(scale_factor));
            if let Some(p) = app.profiler.as_ref() {
                p.draw_hud(
                    &mut scene,
                    transform,
                    &mut app.text_renderer,
                    &app.theme,
                    (hud_w, hud_h),
                );
            }
        }
        let presents = tilo_ui_render::render_thread::retry::submit_redraw_frame(
            full_redraw_required,
            !damage_regions.is_empty() || !scroll_copies.is_empty(),
        );
        // `needs_animation_frame` is for motion: frames that change nothing
        // for a second mean a widget polls through them. Debug builds name it.
        if cfg!(debug_assertions)
            && self
                .still_animation
                .frame(app.root_widget.needs_animation_frame(), presents)
        {
            tilo_ui_base::diag!(
                "tilo-ui: a second of animation frames painted nothing; asked for by {:?}. \
                 Wait on a wake deadline or a waking channel (tilo_process_services::wake::waking_channel) instead.",
                animation_schedule::animating_leaves(app.root_widget.as_ref())
            );
        }
        if presents {
            let cpu_frame_id = app
                .profiler
                .as_ref()
                .and_then(|profiler| profiler.history().back())
                .map(|sample| sample.frame)
                .or_else(|| {
                    self.physical_input_trace
                        .as_ref()
                        .map(|_| self.primary_frames_sent.saturating_add(1))
                });

            if let Some(trace) = self.physical_input_trace.as_mut()
                && trace.has_pending()
                && let Some(row) = trace.drawn(
                    cpu_frame_id,
                    self.part_bar
                        .with_search_evidence(app.native_input_snapshot()),
                )
            {
                tilo_ui_render::native_scenario::log::emit_json("tilo-physical-frame", row);
            }

            let key_resource = tilo_ui_base::input_frame::submitted(if full_redraw_required {
                tilo_ui_base::input_frame::Repaint::Full(repaint_why)
            } else {
                tilo_ui_base::input_frame::Repaint::Damage(&damage_regions)
            });
            let layers = layer_recording.and_then(|recording| {
                let (generation, consecutive) = self.layers_drawn;
                let generation = generation.wrapping_add(1);
                let chrome_damage = (consecutive && !full_redraw_required).then(|| {
                    tilo_ui_render::strip_layers::ChromeDamage {
                        since: generation.wrapping_sub(1),
                        rects: tilo_ui_render::strip_layers::tiles(
                            &damage_regions,
                            (width, height),
                        ),
                    }
                });
                let cache = recording.finish(&mut scene, width, generation, chrome_damage)?;
                self.layers_drawn = (generation, true);
                Some(cache)
            });
            if layers.is_none() {
                self.layers_drawn.1 = false;
            }
            // A floating surface recorded what lay below it in the frame's
            // chrome alone: what is under the chrome goes under that.
            if let Some(cache) = layers.as_ref() {
                tilo_ui_render::strip_layers::put_under(cache, &mut backdrop);
            }
            let req = RenderRequest::Frame {
                cpu_frame_id,
                scene,
                width,
                height,
                // A window that stands on nothing is cleared to transparent:
                // what it does not paint shows what lies under it.
                base_color: if app.root_widget.paints_ground() {
                    app.theme.tokens.colors.surfaces.content
                } else {
                    Color::TRANSPARENT
                },
                damage_regions,
                scroll_copies,
                full_redraw: full_redraw_required,
                partial,
                layers: layers.filter(|_| backdrop.is_empty()),
                backdrop,
                on_present: present_hook(self.dev_reload_timing.take(), key_resource),
            };
            record_main_stage(&mut native_main_stages, MainStage::AfterHudRequest);
            if let Some((origin, entered)) = native_redraw_entry {
                // All three values use the input timeline's monotonic origin.
                // This is a CPU submit attempt, not GPU/display completion.
                tilo_ui_render::native_scenario::log::emit_json(
                    "tilo-native-redraw",
                    serde_json::json!({
                        "cpu_frame_id": app.profiler.as_ref().and_then(|p| p.history().back()).map(|s| s.frame),
                        "redraw_enter_us": entered.duration_since(origin).as_micros(),
                        "timed_build_start_us": __prof_frame_start.map(|start| start.duration_since(origin).as_micros()),
                        "submit_attempt_us": origin.elapsed().as_micros(),
                    }),
                );
            }
            record_main_stage(&mut native_main_stages, MainStage::AfterNativeRedrawLog);
            let send_cpu_frame_id = match &req {
                RenderRequest::Frame { cpu_frame_id, .. } => *cpu_frame_id,
                RenderRequest::Shutdown { .. } => None,
            };
            // A surface this process draws asks for the frame's callback as
            // its render thread commits it (`tilo_presentation::present`),
            // and its next `RedrawRequested` waits for that callback.
            self.undrawn.presented();
            frame_demand::submitted(full_redraw_required.then_some(repaint_why));
            let submit_phase = slow_event::phase("submit");
            let (send_result, send_bounds) = tilo_ui_render::render_thread::timing::around(
                tilo_ui_render::render_thread::timing::enabled(),
                || render.render_tx.send(req),
            );
            drop(submit_phase);
            if let Some(bounds) = send_bounds {
                tilo_ui_render::native_scenario::log::emit_timing_json(
                    "tilo-native-send",
                    serde_json::json!({
                        "cpu_frame_id": send_cpu_frame_id,
                        "host_clock": tilo_ui_render::native_scenario::host_clock::CLOCK_NAME,
                        "before_host_lo_s": bounds.before.map(|b| b.lo_s),
                        "before_host_hi_s": bounds.before.map(|b| b.hi_s),
                        "after_host_lo_s": bounds.after.map(|b| b.lo_s),
                        "after_host_hi_s": bounds.after.map(|b| b.hi_s),
                        "send_ok": send_result.is_ok(),
                    }),
                );
            }
            if let Some(stages) = native_main_stages {
                tilo_ui_render::native_scenario::log::emit_timing_json(
                    "tilo-native-main-stages",
                    stages.row(send_cpu_frame_id),
                );
            }
            if send_result.is_err() {
                let reason = tilo_ui_render::render_thread::take_surface_loss()
                    .unwrap_or_else(|| "its render thread stopped".to_owned());
                stop_abnormally(&self.closing, reason);
                return;
            }
            mark_first_frame("first-frame-submitted");
            self.presence_layer.presented();
            self.primary_frames_sent = self.primary_frames_sent.saturating_add(1);
            let submitted = self.primary_frames_sent;
            app.capture_frame_submitted(submitted);
            app.floating
                .submitted_action_markers
                .push_back((submitted, app.floating.drawn_action_markers.clone()));
            for required in self.floating_source_clear_frames.values_mut() {
                if required.is_none() {
                    *required = Some(submitted);
                }
            }
            for required in self.floating_destination_present_frames.values_mut() {
                if required.is_none() {
                    *required = Some(submitted);
                }
            }

            let t_send_us = t_frame_start.map_or(0, |t| t.elapsed().as_micros());
            if let Some(_start) = t_frame_start {
                // On a static frame this reads `shape=0us hit=N miss=0`.
                let (shape_hits, shape_misses, shape_ns) = app.text_renderer.take_shape_stats();
                tilo_ui_base::diag!(
                    "perf frame: main_total={:>5}us layout={}({}+{}us) draw={:>5}us (shape={:>4}us hit={} miss={}) send_to_worker={:>5}us",
                    t_send_us,
                    if geometry_changed { "Y" } else { "n" },
                    t_compute_us,
                    t_apply_us,
                    t_draw_us,
                    shape_ns.checked_div(1000).unwrap_or(0),
                    shape_hits,
                    shape_misses,
                    t_send_us,
                );
            }
        } else {
            // The callback that woke this redraw changed no pixels. Presenting
            // would commit a new buffer and a new frame callback, and the
            // compositor would paint that echo with nothing changed.
            scene.reset();
            render.buffers.unprepare((scene, damage_regions));
        }
        // The surface a handled input left for this frame, now that its sync
        // ran and the frame's availability refresh built the tree.
        #[cfg(feature = "model")]
        {
            app.publish_owed_action_surface();
            // A surface app's frame also hands the session what the app offers,
            // as a hosted app hands its host: its resources and their actions.
            #[cfg(feature = "local-daemons")]
            crate::surface_peer::publish(&app.collect_resources());
        }

        if needs_followup_redraw {
            window.request_redraw();
        }
        // The secondary surfaces paint the same app-owned state. A primary
        // frame therefore invalidates each of them exactly once; their own
        // presentation never recursively requests another primary frame.
        if floating_content_changed {
            for surface in &self.floating_windows {
                surface.window.request_redraw();
            }
        }
        if let Some(audience) = self.audience_presentation.as_ref() {
            audience.window.request_redraw();
        }
    }

    /// Whether something consumed the event.
    fn handle_other_window_event(&mut self, window: &Arc<Window>, other: WindowEvent) -> bool {
        let synthesized_touch = self.dispatching_touch_pointer;
        let _dispatch = slow_event::phase("dispatch");
        self.app
            .surface_input(window.as_ref(), other, synthesized_touch)
    }
}

impl AppHandler {
    /// `UserEvent` injection keeps the ordinary window dispatch after admission.
    fn injected_window_event(&mut self, window_id: WindowId, event: WindowEvent) {
        self.route_window_event(
            window_id,
            event,
            native_input_isolation::EventOrigin::Injected,
        );
    }
}

impl AppHandler {
    /// Rebuild into the windows this process already owns.
    ///
    /// The primary window, every live floating window, and an audience window
    /// stay. Reload does not call `create_window`.
    fn reload_open_windows_in_place(&mut self) {
        let mut windows = Vec::new();
        if let Some(window) = &self.window {
            windows.push(("primary".to_owned(), window.clone()));
        }
        for surface in &self.floating_windows {
            if !surface.lifecycle.suspended {
                windows.push((surface.id.clone(), surface.window.clone()));
            }
        }
        if self.audience_presentation.is_some() {
            if let Some(audience) = &self.audience_presentation {
                windows.push(("audience".to_owned(), audience.window.clone()));
            }
        }
        let Some(session) = tilo_process_services::process::environment()
            .dev_session
            .clone()
        else {
            return;
        };
        let library = dev_reload_library(&session)
            .filter(|library| self.dev_loaded_library.as_ref() != Some(library));
        let Some(library) = library else {
            // No new library: a build that did not publish one, or a signal for
            // catalogs alone, keeps the code already running. Catalogs on disk
            // still replace the strings baked into this process.
            super::reload_dev_locale_catalogs_from(std::path::Path::new("locales"));
            self.app.needs_sync = true;
            for (_, window) in &windows {
                window.request_redraw();
            }
            return;
        };
        let received = tilo_process_services::time::wall();
        let started = tilo_process_services::time::now();
        let _ = super::write_dev_checkpoint(&self.app, &session);
        let checkpoint = std::fs::read(session.join("checkpoint.bin")).unwrap_or_default();
        let checkpointed = started.elapsed();
        let dev_windows = windows
            .iter()
            .map(|(id, _)| super::DevWindowEntry {
                id: id.clone(),
                state: self
                    .dev_window_state
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| checkpoint.clone()),
            })
            .collect::<Vec<_>>();
        let loading = tilo_process_services::time::now();
        let reloaded = match super::reload_from_library(&library, &dev_windows) {
            Ok(reloaded) => reloaded,
            Err(error) => {
                eprintln!("tilo: reload rejected; keeping the last good app\n{error}");
                return;
            }
        };
        let loaded = loading.elapsed();
        let installing = tilo_process_services::time::now();
        if let Some(root) = reloaded.root {
            if !self.app.install_reloaded_view(root) {
                eprintln!(
                    "tilo: the open windows could not take the new view; keeping the running one"
                );
                return;
            }
            self.app.init_layout();
        }
        self.dev_reload_timing = Some(super::DevReloadTiming {
            library: library.clone(),
            received,
            checkpoint: checkpointed,
            load: reloaded.load,
            handoff: loaded.saturating_sub(reloaded.load),
            install: installing.elapsed(),
        });
        self.dev_loaded_library = Some(library);
        self.dev_window_state = reloaded
            .windows
            .into_iter()
            .map(|window| (window.id, window.state))
            .collect();
        super::reload_dev_locale_catalogs_from(std::path::Path::new("locales"));
        self.app.needs_sync = true;
        let count = dev_windows.len();
        for (_, window) in &windows {
            window.request_redraw();
        }
        eprintln!("tilo: reloaded {count} open window(s) in place");
    }
}

impl AppHandler {
    /// Route waiting input while the frame allows ([`input_backlog`]); with no window, all of it.
    fn route_input_backlog(&mut self, wake_ends: bool) {
        let budget = if self.window.is_some() {
            self.animation_schedule.interval()
        } else {
            Duration::MAX
        };
        let mut backlog = std::mem::take(&mut self.input_backlog);
        backlog.route(
            budget,
            wake_ends,
            tilo_process_services::time::now,
            |window_id, event, serial| {
                // What an invocation the event makes names: the press it is handling, set before
                // the window sees it.
                self.note_press_serial(&event, serial);
                // The input reached the window now, never while it waited: a control the shell
                // pressed after it runs behind what the event did, not behind the queue.
                self.platform_window_event(window_id, event);
                self.note_input_handled(serial);
            },
        );
        self.input_backlog = backlog;
    }

    /// Route one event the platform reported for `window_id` (wheel deltas
    /// already summed, [`input_backlog`]).
    fn platform_window_event(&mut self, window_id: WindowId, event: WindowEvent) {
        let _slow = slow_event::Span::begin("window_event", slow_event::window_event_name(&event));
        // Ctrl+C copies whichever source is typing: name the chord by its
        // Latin key before any handler matches it.
        let event = tilo_ui_base::latin_chord::renamed(&event, self.app.input.modifiers.state())
            .unwrap_or(event);
        // What this event opens or closes follows it (a key lands it at
        // once, a click moves it): `motion::input_source`.
        tilo_ui_base::motion::note_input(&event);
        if let Some(window) = self
            .window
            .clone()
            .filter(|window| window.id() == window_id)
            && self
                .private_input
                .event(&mut self.app, window.as_ref(), &event)
        {
            self.sync_ime(&window);
            return;
        }
        #[cfg(target_os = "android")]
        if let WindowEvent::Touch(touch) = &event
            && touch.phase == winit::event::TouchPhase::Started
            && self.ime_state.is_some()
            && self.touches_focused_field(window_id, touch.location)
        {
            for settled in self.text_input.settle() {
                self.route_window_event(
                    window_id,
                    settled,
                    native_input_isolation::EventOrigin::Platform,
                );
            }
            self.text_input_touched = true;
        }
        let physical_input = if crate::physical_input_trace::Trace::observes(&event)
            && self
                .window
                .as_ref()
                .is_some_and(|window| window.id() == window_id)
        {
            let state = self.physical_input_trace.as_ref().and_then(|_| {
                self.part_bar
                    .with_search_evidence(self.app.native_input_snapshot())
            });
            self.physical_input_trace
                .as_mut()
                .and_then(|trace| trace.begin(&event, state))
        } else {
            None
        };
        self.note_host_appearance_event(&event);
        tilo_ui_base::input_frame::key_dispatched(&event);
        let admitted = self.route_window_event(
            window_id,
            event,
            native_input_isolation::EventOrigin::Platform,
        );
        tilo_ui_base::input_frame::event_handled();
        if let Some(input) = physical_input {
            let mut row = crate::physical_input_trace::Trace::effect(
                input,
                self.part_bar
                    .with_search_evidence(self.app.native_input_snapshot()),
            );
            let modifiers = self.app.input.modifiers.state();
            row["input_route_admitted"] = serde_json::json!(admitted);
            row["modifiers"] = serde_json::json!({
                "shift": modifiers.shift_key(), "control": modifiers.control_key(),
                "alt": modifiers.alt_key(), "super": modifiers.super_key(),
            });
            tilo_ui_render::native_scenario::log::emit_json("tilo-physical-input", row);
        }
    }
}

impl ApplicationHandler<UserEvent> for AppHandler {
    #[allow(
        clippy::too_many_lines,
        reason = "winit requires the complete synthetic event dispatch at this callback boundary"
    )]
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: UserEvent) {
        let _slow = slow_event::Span::begin(
            "user_event",
            match &event {
                UserEvent::AccessKit { .. } => "AccessKit",
                UserEvent::RenderReady(_) => "RenderReady",
                _ => "other",
            },
        );
        let _entry = self.app.enter_wake_scope();
        let event = match event {
            UserEvent::AccessKit { window_id, event }
                if self
                    .floating_windows
                    .iter()
                    .any(|surface| surface.window.id() == window_id) =>
            {
                self.handle_secondary_accessibility_event(window_id, event);
                return;
            }
            UserEvent::AccessKit { window_id, .. }
                if self
                    .window
                    .as_ref()
                    .is_none_or(|window| window.id() != window_id) =>
            {
                // A queued request from a surface that has already closed
                // must not be reinterpreted against the primary tree.
                return;
            }
            UserEvent::RenderReady(id) => {
                if let Some(window) = self.window.as_ref().filter(|window| window.id() == id) {
                    window.request_redraw();
                } else if let Some(surface) = self
                    .floating_windows
                    .iter()
                    .find(|surface| surface.window.id() == id)
                {
                    surface.window.request_redraw();
                } else if let Some(audience) = self
                    .audience_presentation
                    .as_ref()
                    .filter(|audience| audience.window.id() == id)
                {
                    audience.window.request_redraw();
                }
                return;
            }
            UserEvent::Wake(wake) => {
                if self.app.accept_wake(&wake)
                    && wake.requires_sync()
                    && let Some(window) = self.window.as_ref()
                {
                    // The wake may have come from this app's own engine or
                    // worker, which an occluded window still hears. Run the
                    // state passes now; a redraw is the paint's business.
                    self.app.run_state_tick();
                    window.request_redraw();
                }
                return;
            }
            UserEvent::DevSessionStop => {
                self.app.autosave_flush();
                super::write_dev_checkpoint_now(&self.app);
                self.closing.set(true);
                return;
            }
            UserEvent::DevSessionReload => {
                self.reload_open_windows_in_place();
                return;
            }
            // The process opens the window ([`process_windows`]), not one of
            // its windows.
            #[cfg(feature = "local-daemons")]
            UserEvent::OpenWindow(_) => return,
            other => other,
        };
        let Some(window) = self.window.clone() else {
            return;
        };
        let window_id = window.id();
        let event = match event {
            UserEvent::NativeScenarioInput(packet) => {
                if self.native_input_origin.is_none() {
                    let size = window.inner_size();
                    tilo_ui_render::native_scenario::log::emit_json(
                        "tilo-native-window",
                        serde_json::json!({
                            "scale_factor": window.scale_factor(),
                            "physical_width": size.width,
                            "physical_height": size.height,
                            "pointer_passthrough": self.native_input_pointer_passthrough,
                            "input_route_isolation": self.native_input_route_isolation,
                        }),
                    );
                }
                self.native_input_origin.get_or_insert(packet.origin);
                let (now, dispatch_host) = tilo_ui_render::native_scenario::host_clock::sample();
                tilo_ui_render::native_scenario::log::emit_json(
                    "tilo-native-input",
                    serde_json::json!({
                        "id": packet.id,
                        "warmup": packet.warmup,
                        "input": packet.input,
                        "scheduled_us": packet.scheduled_at.duration_since(packet.origin).as_micros(),
                        "sent_us": packet.sent_at.duration_since(packet.origin).as_micros(),
                        "dispatch_start_us": now.duration_since(packet.origin).as_micros(),
                        "host_clock": tilo_ui_render::native_scenario::host_clock::CLOCK_NAME,
                        "sent_host_lo_s": packet.sent_host.map(|bounds| bounds.lo_s),
                        "sent_host_hi_s": packet.sent_host.map(|bounds| bounds.hi_s),
                        "dispatch_host_lo_s": dispatch_host.map(|bounds| bounds.lo_s),
                        "dispatch_host_hi_s": dispatch_host.map(|bounds| bounds.hi_s),
                        "lateness_us": now.saturating_duration_since(packet.scheduled_at).as_micros(),
                    }),
                );
                let before = self
                    .part_bar
                    .with_search_evidence(self.app.native_input_snapshot());
                self.native_input_ids.push(packet.id);
                // Pen steps carry their samples ahead of each pointer event,
                // so a paced stroke reaches widgets as a tablet's would.
                for event in packet.input.window_events() {
                    self.injected_window_event(window_id, event);
                }
                if let Some(before) = before {
                    tilo_ui_render::native_scenario::log::emit_json(
                        "tilo-native-effect",
                        serde_json::json!({
                            "id": packet.id, "before": before, "after": self.part_bar.with_search_evidence(self.app.native_input_snapshot()),
                        }),
                    );
                }
                return;
            }
            other => other,
        };
        match event {
            UserEvent::Hover { x, y } => {
                let ev = tilo_ui_base::synthetic_input::cursor_moved(x, y);
                self.injected_window_event(window_id, ev);
            }
            UserEvent::Click { x, y } => {
                let moved = tilo_ui_base::synthetic_input::cursor_moved(x, y);
                self.injected_window_event(window_id, moved);
                let press = tilo_ui_base::synthetic_input::mouse_press();
                self.injected_window_event(window_id, press);
                let release = tilo_ui_base::synthetic_input::mouse_release();
                self.injected_window_event(window_id, release);
            }
            UserEvent::Key(key) => {
                for state in [ElementState::Pressed, ElementState::Released] {
                    self.injected_window_event(
                        window_id,
                        tilo_ui_base::synthetic_input::key_input(&key, state),
                    );
                }
            }
            UserEvent::Wheel { dx, dy } => {
                let ev = tilo_ui_base::synthetic_input::mouse_wheel(dx, dy);
                self.injected_window_event(window_id, ev);
            }
            UserEvent::External(payload) => {
                let app = &mut self.app;
                app.root_widget.on_external_event(
                    &payload,
                    &mut tilo_ui_base::widget::Edits::lend(&mut app.state.doc),
                    &app.state.root,
                );
                app.needs_sync = true;
                window.request_redraw();
            }
            UserEvent::HostCommand(invocation) => {
                self.app.invoke_host_command(&invocation);
                // The action API is a wake too: what the command started is answered
                // by the state passes even when no frame follows (a window
                // macOS is not drawing, an agent driving it unseen).
                self.app.run_state_tick();
                self.app.needs_sync = true;
                self.app.layout.layout_dirty = true;
                window.request_redraw();
            }
            UserEvent::HostSearch(query) => {
                let opened = self
                    .app
                    .invoke_host_shortcut(tilo_ui_base::platform::HostShortcut::Search);
                // The query carries on in the palette, the model's search.
                #[cfg(feature = "model")]
                if opened && let Some(palette) = self.app.actions.action_palette.as_deref_mut() {
                    palette.set_query(&query);
                }
                #[cfg(not(feature = "model"))]
                let _ = (opened, query);
                self.app.layout.layout_dirty = true;
                window.request_redraw();
            }
            #[cfg(target_os = "android")]
            UserEvent::PlatformTextInput => {
                for op in super::android_text_input::bridge::drain() {
                    for event in self.text_input.events(op) {
                        self.route_window_event(
                            window_id,
                            event,
                            native_input_isolation::EventOrigin::Platform,
                        );
                    }
                }
                window.request_redraw();
            }
            UserEvent::SafeAreaChanged => sync_safe_area(&mut self.app, &window),
            UserEvent::Wake(_)
            | UserEvent::NativeScenarioInput(_)
            | UserEvent::RenderReady(_)
            | UserEvent::DevSessionStop
            | UserEvent::DevSessionReload => {}
            #[cfg(feature = "local-daemons")]
            UserEvent::OpenWindow(_) => {}
            UserEvent::AccessKit {
                event: ak_event, ..
            } => {
                use accesskit_winit::WindowEvent as AkWindowEvent;
                match ak_event {
                    AkWindowEvent::InitialTreeRequested => {
                        if let Some(adapter) = self.a11y_adapter.as_mut() {
                            let scale = window.scale_factor();
                            let app_ref: &mut App = &mut self.app;
                            let bar = &self.part_bar;
                            adapter.update_if_active(|| {
                                part_bar::window_tree_update(app_ref, bar, scale)
                            });
                        }
                        window.request_redraw();
                    }
                    AkWindowEvent::ActionRequested(req) => {
                        // Assistive technology acts like a shortcut: what it
                        // opens lands at once.
                        tilo_ui_base::motion::note_source(
                            tilo_ui_base::tokens::MotionSource::Action,
                        );
                        // `Some((x, y))` means "synthesise a click here".
                        if let Some(action) =
                            tilo_ui_base::accesskit_bridge::accesskit_action_to_ours(
                                req.action,
                                req.data.as_ref(),
                            )
                        {
                            // The window's row of parts is no widget of the
                            // app's: its nodes run their parts.
                            let part_ran = self.part_bar.perform_accessibility(
                                &mut self.app,
                                req.target_node,
                                &action,
                            );
                            let click = if part_ran {
                                None
                            } else {
                                self.app.dispatch_a11y_action(req.target_node, &action)
                            };
                            if let Some((x, y)) = click {
                                let scale = window.scale_factor();
                                let (px, py) = (x * scale, y * scale);
                                let moved = tilo_ui_base::synthetic_input::cursor_moved(px, py);
                                self.injected_window_event(window_id, moved);
                                let press = tilo_ui_base::synthetic_input::mouse_press();
                                self.injected_window_event(window_id, press);
                                let release = tilo_ui_base::synthetic_input::mouse_release();
                                self.injected_window_event(window_id, release);
                            }
                            window.request_redraw();
                        }
                    }
                    AkWindowEvent::AccessibilityDeactivated => {}
                }
            }
        }
    }

    /// Android says `resumed` only when the activity's native window arrives: a loop run again
    /// for the window a previous one gave its place to (a workspace's join arrived, or the
    /// process joined its window to another workspace) finds that window already there, and
    /// takes it up as it starts.
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        #[cfg(target_os = "android")]
        if matches!(cause, winit::event::StartCause::Init)
            && self.window.is_none()
            && tilo_ui_base::platform::android::app()
                .is_some_and(|app| app.native_window().is_some())
        {
            self.resumed(event_loop);
        }
        #[cfg(not(target_os = "android"))]
        let _ = (event_loop, cause);
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let _entry = self.app.enter_wake_scope();
        // Fires again after `suspended` on mobile, where the window survives
        // but its native surface was destroyed: the next redraw rebuilds the
        // renderer against the new surface.
        self.surface_suspended = false;
        if let Some(window) = &self.window {
            self.app.layout.layout_dirty = true;
            window.request_redraw();
            return;
        }
        if self.windowless {
            return;
        }
        // AccessKit's adapter asserts it's created while the window is
        // hidden, so build invisible, create the adapter, show.
        let title = resolve_window_title(self.app.window.title.as_deref());
        self.app.window.shown_title = Some(title.clone());
        let icon = if takes_window_icon(event_loop) {
            crate::window_icon::resolve()
        } else {
            None
        };
        let app_id = primary_window_app_id(self.app.window.app_id.as_deref());
        // The window opens at the content zoom this app had here.
        self.app.restore_content_zoom(&app_id);
        // Its shells take up the sidebar widths the person left them at.
        tilo_ui_nav::remember_sidebar_widths_for_app(&app_id);
        // The window the launch made before constructing the app, when it
        // announces the id this app's window must have. Its surface may
        // already be configured on the renderer-preparation thread.
        // A window that stands on nothing needs a transparent surface, which
        // the launch makes before it knows the app: it gives way to one made
        // for the app below, as an input surface's does.
        // The early window is kept even for an app that stands on nothing: a second window
        // would be refused where the first holds a role of its own (a lock screen's early
        // window already holds its output's lock). It is made to carry alpha instead, and
        // `init_render` gives it a surface that does.
        let stands_on_ground = self.app.root_widget.paints_ground();
        let early = match early_for(take_early_window(), &app_id) {
            Early::Kept(window) => {
                tilo_startup_metrics::mark("startup-window-adopted");
                window.set_title(&title);
                if !stands_on_ground {
                    window.set_transparent(true);
                }
                Some(window)
            }
            Early::Discarded => {
                // Made for another app's id: this app's window is made below,
                // and `init_render` discards the early surface.
                tilo_startup_metrics::mark("startup-window-discarded");
                None
            }
            Early::Absent => None,
        };
        let window = early.unwrap_or_else(|| {
            // A bound spare whose warm window gave way makes its first window here: it shows the
            // instance the spare was bound to, which the shell holds its place for.
            let instance = self
                .app
                .window
                .instance
                .or_else(|| BOUND_INSTANCE.get().copied());
            let window_attributes = primary_window_attributes(
                title,
                icon.clone(),
                &app_id,
                !stands_on_ground,
                instance,
            );
            // `resumed` is a winit `ApplicationHandler` callback returning `()`,
            // so a `create_window` failure (compositor gone) has nowhere to
            // propagate to; there is no window to run without it either way.
            #[allow(
                clippy::unwrap_used,
                reason = "fixed () trait signature; window-creation failure at startup is unrecoverable"
            )]
            Arc::new(event_loop.create_window(window_attributes).unwrap())
        });
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::ActiveEventLoopExtMacOS;
            if let Err(error) = event_loop.set_quit_request_window(Some(window.id())) {
                tilo_ui_base::diag!("tilo: cannot protect application Quit: {error}");
                self.closing.set(true);
                return;
            }
        }
        tilo_startup_metrics::mark("primary-window-created");
        self.native_input_pointer_passthrough = false;
        self.native_input_route_isolation = false;
        if std::env::var("TILO_PROFILE_POINTER_PASSTHROUGH").as_deref() == Ok("1")
            && std::env::var("TILO_PROFILE_WINDOW_NO_ACTIVATE").as_deref() == Ok("1")
            && (self.native_scenario.is_some() || self.native_input_origin.is_some())
        {
            // Physical pointer movement must not replace the scripted hover.
            // Scripted inputs still use the normal UserEvent dispatch route.
            if let Err(error) = window.set_cursor_hittest(false) {
                eprintln!("Native benchmark pointer isolation failed: {error}");
                self.closing.set(true);
                return;
            }
            self.native_input_pointer_passthrough = true;
            self.native_input_route_isolation = true;
        }
        // Some backends only honour the icon post-creation; a no-op on
        // Wayland compositors that source it from the app_id instead.
        window.set_window_icon(icon);

        // Must be created before the window is shown.
        // One provider per view: the previous one must be withdrawn first.
        self.a11y_adapter = None;
        self.a11y_adapter =
            create_accessibility_adapter(event_loop, &window, self.a11y_proxy.clone());
        tilo_ui_base::widget::mount_native_views(
            self.app.root_widget.as_mut(),
            &tilo_ui_base::widget::NativeViewHost::live(&window, self.app.input.platform),
        );
        if let Some(host) = self.host_appearance.as_mut() {
            host.note_window_theme(window.theme());
        }
        self.apply_host_appearance(false);
        #[cfg(windows)]
        if let Err(reason) = self.init_render(&window) {
            tilo_ui_base::diag!("tilo: {reason}");
            self.closing.set(true);
            return;
        }
        #[cfg(any(target_os = "macos", windows))]
        self.install_host_chrome(&window);
        // Honour system/presentation roots before the first visible configure.
        // The normal reconcile path still owns output selection and later changes.
        self.app.reconcile_fullscreen(&window);
        tilo_startup_metrics::mark("primary-window-show-start");
        window.set_visible(true);
        tilo_startup_metrics::mark("primary-window-show-done");

        self.app.layout.layout_dirty = true;
        // GPU init deferred to first `RedrawRequested` (`init_render`): the
        // ~50ms surface+device init here would block `resumed`'s seat
        // wiring — on mutter that intermittently left the toplevel
        // unfocused with dead input on first launch.
        window.request_redraw();
        tilo_startup_metrics::mark("primary-window-redraw-requested");
        tilo_ui_base::dnd::set_drag_window(&window);
        self.window = Some(window);
        tilo_startup_metrics::mark("primary-window-resumed-done");
    }

    /// Android destroys the window's native surface when the activity leaves
    /// the screen and may kill the process any time after. Save the app's
    /// state and drop the surface while it is still valid; the renderer,
    /// window, widget tree and document stay for the next `resumed`.
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        let _entry = self.app.enter_wake_scope();
        self.surface_suspended = true;
        self.app.autosave_flush();
        if let Some(mut render) = self.render.take() {
            self.suspended_renderer = render.shutdown_keeping_renderer();
        }
    }

    /// BEFORE the `Window` arc is dropped — the worker's
    /// `RenderSurface<'static>` references it, and wgpu may panic if the
    /// surface outlives the window.
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // A window that closes while its page is watched hands nothing more over.
        #[cfg(feature = "webview")]
        tilo_ui_webview::paint::forget_share();
        self.app.close_wake_scope();
        let _entry = self.app.enter_wake_scope();
        // The Unix adapter owns an asynchronous AT-SPI provider.  Drop it
        // before the native views and window disappear, so external clients
        // receive the provider's normal unregister/teardown rather than being
        // left with object paths whose backing Wayland surface is already
        // gone.  This also makes the ordering explicit instead of relying on
        // AppHandler field-drop order.
        self.a11y_adapter = None;
        if !self.app.close_admission.admitted {
            self.app.autosave_flush();
        }
        self.app.close_native_content();
        self.close_audience_presentation();
        for surface in &mut self.floating_windows {
            if let Some(mut render) = surface.render.take() {
                render.shutdown_and_join();
            }
        }
        self.floating_windows.clear();
        if let Some(mut render) = self.render.take() {
            if self.handing_over {
                // The app drawn in this window's place draws with them.
                self.suspended_renderer = render.shutdown_keeping_renderer();
            } else {
                render.shutdown_and_join();
            }
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // Input waits in line; anything else goes now, after what may still go first.
        if input_backlog::InputBacklog::waits_in_line(&event) {
            // What the event loop handed the window with this event, routed with it.
            let serial = self.input_serial();
            self.input_backlog.push(window_id, event, serial);
            self.route_input_backlog(false);
        } else {
            self.route_input_backlog(true);
            let serial = self.input_serial();
            self.note_press_serial(&event, serial);
            self.platform_window_event(window_id, event);
            self.note_input_handled(serial);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let _slow = slow_event::Span::begin("about_to_wait", "");
        // The wake's input goes before the loop waits, as far as the frame allows.
        {
            let _input = slow_event::phase("input_backlog");
            self.route_input_backlog(true);
        }
        #[cfg(feature = "model")]
        {
            self.app.service_close_admission();
        }
        if self.app.finish_close_if_ready() {
            self.closing.set(true);
            return;
        }
        // The workspace's join the window showed its loading state for is
        // over: save what it holds and leave the loop, keeping the window, so
        // the launch opens the app in it.
        #[cfg(feature = "host")]
        if !self.handing_over && crate::launch::window_gives_place() {
            self.handing_over = true;
            self.app.autosave_flush();
            self.closing.set(true);
            return;
        }
        let _entry = self.app.enter_wake_scope();
        let Some(window) = self.window.clone() else {
            // With no window to draw, a wake runs the passes a frame runs
            // before it paints: the app takes its actions and publishes.
            if self.windowless {
                let next = self.app.wake_unshown();
                // A process the daemon started with no window ends once no call came for
                // the time it was given, and the daemon starts it again on the next one. One
                // that has a wake of its own scheduled has work, and is never idle: it wakes
                // for that as it always did.
                let idle_until = match next {
                    Some(_) => None,
                    None => self.no_window_idle.map(|idle| self.no_window_seen + idle),
                };
                if idle_until.is_some_and(|until| tilo_process_services::time::now() >= until) {
                    self.closing.set(true);
                    event_loop.exit();
                    return;
                }
                self.no_window_seen = tilo_process_services::time::now();
                event_loop.set_control_flow(match (next, idle_until) {
                    (Some(next), _) => ControlFlow::WaitUntil(next),
                    (None, Some(idle)) => ControlFlow::WaitUntil(idle),
                    (None, None) => ControlFlow::Wait,
                });
            }
            return;
        };
        // Both volume keys have been held long enough, or a finger rested.
        if self
            .app
            .tick_screen_reader(tilo_process_services::time::now())
        {
            window.request_redraw();
        }
        if std::mem::take(&mut self.primary_preedit_clear_pending) {
            self.primary_preedit_active = false;
            self.app.floating.pending_ime_ids.clear();
            self.set_floating_ime_continuation(None);
        }
        let mut cleared_return = false;
        for surface in &mut self.floating_windows {
            if std::mem::take(&mut surface.preedit_clear_pending) {
                surface.preedit_active = false;
                if self.floating_ime_return_continuation.as_deref() == Some(surface.id.as_str()) {
                    apply_native_ime(&surface.window, None, &mut surface.ime_state);
                    cleared_return = true;
                }
            }
        }
        if cleared_return {
            self.floating_ime_return_continuation = None;
        }
        #[cfg(any(target_os = "macos", windows))]
        self.refresh_host_chrome();
        sync_safe_area(&mut self.app, &window);
        self.poll_touch_hold(&window);
        // Conservative shared-root fallback: hidden primary work may stay at
        // 60Hz while a visible auxiliary depends on its update/sync projection.
        // Only all-known-occluded surfaces receive full idle backoff.
        if self.visible_auxiliary_needs_shared_root() {
            self.primary_retry
                .keep_shared_cadence(tilo_process_services::time::now());
        }
        // Once admission defers, periodic animation/startup demand must not
        // spin redraw events against the busy worker. Keep updating dirty state;
        // the worker's armed completion callback requests the next paint.
        let mut auxiliary_retry_at: Option<Instant> = None;
        for (aux_window, render) in self
            .floating_windows
            .iter()
            .filter(|surface| !surface.lifecycle.suspended)
            .map(|surface| (&surface.window, surface.render.as_ref()))
            .chain(
                self.audience_presentation
                    .iter()
                    .map(|audience| (&audience.window, audience.render.as_ref())),
            )
        {
            if let Some(deadline) = render.and_then(|render| render.retry.deadline()) {
                auxiliary_retry_at =
                    Some(auxiliary_retry_at.map_or(deadline, |prior| prior.min(deadline)));
                if deadline <= tilo_process_services::time::now()
                    && auxiliary_redraw_allowed(render)
                {
                    aux_window.request_redraw();
                }
            }
        }
        let auxiliary_retry_due = auxiliary_retry_at
            .is_some_and(|deadline| deadline <= tilo_process_services::time::now());
        let retry_now = tilo_process_services::time::now();
        let primary_blocked_until = self
            .primary_retry
            .occlusion_blocked(retry_now)
            .then(|| self.primary_retry.deadline())
            .flatten();
        let any_render_available = primary_blocked_until.is_none()
            || self.floating_windows.iter().any(|surface| {
                !surface.lifecycle.suspended
                    && surface
                        .render
                        .as_ref()
                        .is_none_or(|render| !render.retry.occlusion_blocked(retry_now))
            })
            || self.audience_presentation.as_ref().is_some_and(|audience| {
                audience
                    .render
                    .as_ref()
                    .is_none_or(|render| !render.retry.occlusion_blocked(retry_now))
            });
        let retry_at = self.primary_retry.deadline();
        let retry_due =
            retry_at.is_some_and(|deadline| deadline <= tilo_process_services::time::now());
        let redraw_deferred = self
            .render
            .as_ref()
            .is_some_and(|render| render.buffers.redraw_deferred())
            || retry_at.is_some_and(|deadline| tilo_process_services::time::now() < deadline);
        let request_primary_redraw = || {
            if !redraw_deferred {
                window.request_redraw();
            }
        };
        if retry_due || self.input_backlog.waiting() {
            request_primary_redraw();
        }
        if self.last_primary_frame_presented > 0
            && let Some(scenario) = self.native_scenario.take()
        {
            tilo_ui_render::native_scenario::log::emit_json(
                "tilo-native-scenario",
                serde_json::json!({
                    "name": scenario.name, "steps": scenario.steps.len(),
                    "warmup_steps": scenario.warmup_steps, "interval_us": scenario.interval_us,
                    "event": "started_after_first_worker_presentation",
                }),
            );
            let proxy = self.a11y_proxy.clone();
            if let Err(error) = tilo_ui_render::native_scenario::spawn(scenario, move |packet| {
                proxy
                    .send_event(UserEvent::NativeScenarioInput(packet))
                    .is_ok()
            }) {
                tilo_ui_render::native_scenario::log::emit_json(
                    "tilo-native-scenario",
                    serde_json::json!({"event":"failed", "error":error}),
                );
                self.closing.set(true);
            }
        }

        // What the session exports of this window is read in physical pixels, as
        // the window reports its scale.
        self.app.set_a11y_export_scale(window.scale_factor());
        if self.app.pump_floating_surface_service() {
            self.app.invalidate_widget_resource_cache();
            self.app.layout.layout_dirty = true;
            request_primary_redraw();
        }
        if self.apply_floating_host_messages(event_loop) {
            self.app.invalidate_widget_resource_cache();
            request_primary_redraw();
        }
        // PrepareSurface moves the same editor's IME intent into its exact
        // source continuation. Apply that host lifecycle before comparing the
        // primary window's intent, so an already-received handoff cannot emit
        // a disable for the intermediate attached-widget projection.
        self.sync_ime(&window);
        if self.private_input.pending() {
            request_primary_redraw();
        }
        self.sync_native_floating_geometry();
        if self.recover_stalled_floating_windows() {
            request_primary_redraw();
        }
        // `RedrawRequested` polls the asynchronous renderer setup. The shell
        // keeps showing its live transfer proxy in the meantime, so these
        // frames are cheap but essential: the first real buffer should take
        // ownership as soon as it is ready, without waiting for fresh input.
        for surface in &self.floating_windows {
            if !surface.lifecycle.suspended
                && !surface.lifecycle.adopted
                && auxiliary_redraw_allowed(surface.render.as_ref())
            {
                surface.window.request_redraw();
            }
        }
        // No redraw is pumped while the first frame is in flight: drawing
        // it again every loop turn spun the main thread through ~50 full
        // draws per launch while the worker rasterized. A first submission
        // that comes back `Reconfigured` or `Skipped` (racing the
        // compositor's first configure) wakes this window by itself
        // (`render_thread::notify_render_completion`).
        // This runs before the ordinary fullscreen reconciliation below. If a
        // real second output appears, the root is notified first and keeps
        // the local window as the presenter dashboard; if it disappears the
        // existing fullscreen path immediately becomes the safe fallback.
        self.sync_audience_presentation(event_loop, &window);
        if let Some(audience) = self.audience_presentation.as_ref()
            && audience.render_init.is_some()
        {
            // Poll the worker result without ever blocking the presenter
            // event loop; this is short-lived only while GPU setup runs.
            audience.window.request_redraw();
        }
        let force_theme = self.settings_store_changed.swap(false, Ordering::AcqRel);
        // A display that has not shown the last frame within a tick is not
        // pacing this window, and a key typed since waits on that callback.
        // Paint the frame that answers it now, so the commit reaches the
        // session with this pass's work rather than one pass later; the
        // callback's own redraw later finds nothing new to show.
        if self.input_backlog.answered_since_frame()
            && self.render.is_some()
            && !self.surface_suspended
            && self.undrawn.owed_past_tick(
                self.primary_retry.known_occluded(),
                tilo_process_services::time::now(),
            )
        {
            let _owed = slow_event::phase("owed_frame");
            self.handle_redraw_requested(&window);
        }
        let app = &mut self.app;
        if force_theme {
            if let Some(due) = tilo_process_services::time::now()
                .checked_sub(std::time::Duration::from_millis(750))
            {
                app.last_theme_store_check = due;
            }
        }

        // Catches a compositor reconfigure that changes `inner_size()`
        // without delivering `Resized`.
        if let Some(prev) = app.layout.last_frame_size
            && window.inner_size() != prev
        {
            app.layout.layout_dirty = true;
            request_primary_redraw();
        }
        {
            let _collab = slow_event::phase("collab");
            #[cfg(feature = "model")]
            if app.pump_collab_presence() {
                request_primary_redraw();
            }
            if app
                .presence_ctx
                .prune_interactions(tilo_process_services::time::now())
            {
                request_primary_redraw();
            }
            if app.poll_model_invocations() {
                request_primary_redraw();
            }
        }
        // Not being drawn is not permission to stall. While the window takes
        // no frame (occluded, or a hidden surface that hears no frame
        // callbacks), the state passes run on the loop's own pace while
        // anything is pending: a frame may never come, and the work an agent,
        // the session or the engine is waiting on is theirs, not the pixels'.
        // Nothing is marked dirty for paint that nobody asks for.
        // A view's own timers wait for a window the person can see.
        tilo_ui_input_widgets::timer::set_window_shown(
            !self.surface_suspended && !self.primary_retry.known_occluded(),
        );
        if self.undrawn.due(
            self.primary_retry.known_occluded(),
            app.needs_sync,
            tilo_process_services::time::now(),
        ) {
            let _tick = slow_event::phase("state_tick");
            app.run_state_tick();
        }
        // Reveal requests must not wait on rendering an occluded/minimized
        // window: consume them as soon as its admitted actions are polled.
        if crate::component_lifecycle::take_window_activation_intent(app.root_widget.as_ref()) {
            window.set_minimized(false);
            window.focus_window();
            window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            tracing::debug!(target: "tilo.app.activation", "existing native window activation requested");
        }

        // A "just typed" highlight fades in steps, and a composer gone quiet
        // drops out of "… is typing", each a wake deadline: one that came due
        // paints once, and the loop sleeps between them instead of repainting
        // the window at every refresh while a peer types.
        let typing_now = tilo_process_services::time::now();
        app.presence_ctx.prune_typing(typing_now);
        app.presence_ctx.prune_composing(typing_now);
        let typing_step_due = self.widgets_change_at.is_some_and(|due| due <= typing_now);
        if typing_step_due {
            request_primary_redraw();
        }
        self.widgets_change_at = app.presence_ctx.widgets_change_at(typing_now);
        let typing_active = typing_step_due;

        // What an action shows steps the same way: the frame a phase's dwell
        // begins on, and each step of the fade of the text it wrote, is a frame
        // in its own right. A deadline pass alone presents no presence-only
        // change, so without this the mark waited for an unrelated expiry two
        // seconds later and then showed whole.
        let interaction_now = tilo_process_services::time::now();
        if self
            .interaction_step_at
            .is_some_and(|due| due <= interaction_now)
        {
            request_primary_redraw();
        }
        self.interaction_step_at = app
            .presence_ctx
            .interaction_next_wake_deadline(interaction_now);

        let idle_model = {
            let _model = slow_event::phase("model");
            app.service_native_idle_model()
        };
        if idle_model.changed {
            // What the app's own work changed is drawn on the next frame.
            slow_event::note_cause("model");
            request_primary_redraw();
        }

        if app.reconcile_fullscreen(&window) {
            request_primary_redraw();
        }

        // Run both: Settings' open Appearance pane may intentionally override
        // the file-level base with its richer live accessibility intent.
        let appearance_phase = slow_event::phase("appearance");
        let configured_changed = app.reconcile_configured_theme();
        // A settings change re-themes from the file; outside Tilo OS the host
        // appearance takes over again.
        let host_changed = self
            .host_appearance
            .as_mut()
            .and_then(|host| host.take_change(configured_changed))
            .is_some_and(|appearance| app.apply_host_appearance(appearance));
        let appearance_changed = app.reconcile_appearance();
        drop(appearance_phase);
        if configured_changed || host_changed || appearance_changed {
            app.needs_sync = true;
            request_primary_redraw();
        }

        // The active page/view can change during `sync` (e.g. the initial
        // auto-select), which the post-event broadcast above wouldn't catch.
        #[cfg(feature = "model")]
        {
            {
                let _broadcast = slow_event::phase("broadcast");
                app.broadcast_location_presence();
                app.broadcast_composing_presence();
                app.broadcast_view_presence();
            }

            // Without this a first peer with no input never re-syncs to seed its
            // doc after the grace window, so a late joiner diverges.
            if app.collaboration.manager.is_connected() && app.root_widget.needs_idle_sync() {
                app.needs_sync = true;
                request_primary_redraw();
            }

            app.broadcast_doc_delta();
        }

        // Polling a view's topology can itself replace its widgets (Switch
        // reconciles here). Retire the old node pointers before another
        // input event can query a cursor or tooltip, even before drawing.
        if app.forget_replaced_widgets() {
            request_primary_redraw();
        }

        #[cfg(feature = "model")]
        {
            app.drain_local_input_capture();
        }
        let scheduled_deadline = crate::close_admission::wake_deadline(
            app.root_widget
                .next_wake_deadline()
                .into_iter()
                .chain(self.touch_pointer.long_press_deadline())
                .chain(app.model_deadline())
                .chain(
                    app.presence_ctx
                        .interaction_next_wake_deadline(tilo_process_services::time::now()),
                )
                .chain(app.accessibility.zoom.deadline())
                .min(),
            app.close_admission.waiting(),
            tilo_process_services::time::now(),
        );
        let scheduled_due = scheduled_deadline
            .is_some_and(|deadline| deadline <= tilo_process_services::time::now());
        if scheduled_due {
            // A due deadline means "run sync" (poll a directory, settle
            // spellcheck), not "commit a buffer". Files' 750ms metadata
            // poll found nothing and still presented at ~2 Hz because
            // `needs_sync` forced a full redraw.
            let updated = app.update_native_model();
            // A deadline of the host's own (a long press, an input capture,
            // presence) syncs; one the widgets asked for syncs only when
            // serving it changed something ([`Widget::serve_deadline`]): a
            // directory poll that found nothing reads nothing again and
            // keeps the published tree.
            let now = tilo_process_services::time::now();
            let host_due = self
                .touch_pointer
                .long_press_deadline()
                .into_iter()
                .chain(app.model_deadline())
                .chain(app.presence_ctx.interaction_next_wake_deadline(now))
                .chain(app.accessibility.zoom.deadline())
                .any(|due| due <= now);
            app.accessibility.zoom.publish();
            let widget_due = app
                .root_widget
                .next_wake_deadline()
                .is_some_and(|due| due <= now);
            // Only when a widget's own deadline is the reason to sync does
            // serving it say whether anything changed; the other reasons
            // already present.
            let served_widget =
                (!updated && !host_due && widget_due).then(|| app.root_widget.serve_deadline(now));
            if updated || host_due || !widget_due || served_widget == Some(true) {
                let _ = app.sync_model(true);
            }
            let structure = app.forget_replaced_widgets();
            // Present when the sync changed the model, the tree or an animation, or when the
            // widget whose deadline came due served work that reaches its drawing (a call's run
            // time). `needs_redraw` is no reason: Files stays `needs_redraw` after `mark_drawn`,
            // so it would recommit every 750ms metadata poll that found nothing.
            if updated
                || structure
                || app.layout.layout_dirty
                || app.root_widget.needs_animation_frame()
                || app.window_box.needs_animation_frame()
                || served_widget == Some(true)
            {
                request_primary_redraw();
                // The frame presents the app, and the app's other surfaces
                // draw the same state: a reading it re-read on this wake (a
                // call's run time) is theirs too, and nothing in the tree
                // reports a model change they would hear about.
                for surface in &self.floating_windows {
                    if auxiliary_redraw_allowed(surface.render.as_ref()) {
                        surface.window.request_redraw();
                    }
                }
            }
        }

        // The poll above already ran. Re-read what it published so a deadline
        // that is still in the past does not schedule a frame-rate follow-up.
        let scheduled_deadline = crate::close_admission::wake_deadline(
            app.root_widget
                .next_wake_deadline()
                .into_iter()
                .chain(self.touch_pointer.long_press_deadline())
                .chain(app.model_deadline())
                .chain(
                    app.presence_ctx
                        .interaction_next_wake_deadline(tilo_process_services::time::now()),
                )
                .chain(app.accessibility.zoom.deadline())
                .min(),
            app.close_admission.waiting(),
            tilo_process_services::time::now(),
        );
        let widget_still_due = !scheduled_due
            && scheduled_deadline
                .is_some_and(|deadline| deadline <= tilo_process_services::time::now());

        // A hover tooltip is not motion, so it reveals even under
        // reduce-motion. Its dwell is a wait: the loop sleeps until the
        // reveal is due (`scheduled_deadline`) and paints once then.
        let tooltip_reveal = app.input.tooltips.reveal_at();
        let tooltip_pending =
            tooltip_reveal.is_some_and(|at| at <= tilo_ui_base::motion::frame_now());
        if tooltip_pending {
            request_primary_redraw();
        }
        // A frame held for a local read is drawn once its budget runs out.
        let held_due = self
            .held_frame
            .is_some_and(|until| until <= tilo_process_services::time::now());
        if held_due {
            self.held_frame = None;
            request_primary_redraw();
        }
        // A turning waiting spinner (`tilo_ui_base::workspace_sync`) takes its next pose:
        // a frame paints it and damages its part alone, with no sync, no
        // layout and no frames between poses.
        let spinner_pose = tilo_ui_base::workspace_sync::next_pose();
        let spinner_due = spinner_pose.is_some_and(|at| at <= tilo_process_services::time::now());
        if spinner_due {
            request_primary_redraw();
        }
        let scheduled_deadline = scheduled_deadline
            .into_iter()
            .chain(spinner_pose.filter(|_| !spinner_due))
            .chain(tooltip_reveal.filter(|_| !tooltip_pending))
            .chain(self.widgets_change_at)
            .chain(self.held_frame)
            .min();

        // A widget asking for a frame is served whatever the motion setting.
        // Reduced motion is applied where motion is decided — each widget
        // reads `Theme::motion()` and settles instead of asking — never by
        // starving the pump: a fade that replaces a slide still needs its
        // frames, and guarding here froze every reduced-motion app that waited
        // on one.
        // A motion started outside the polled tree (a menu its owner draws in
        // its own overlay pass) asks through the motion clock.
        let widget_animation = app.root_widget.needs_animation_frame()
            || app.window_box.needs_animation_frame()
            || self.part_bar.needs_frame()
            || tilo_ui_base::motion::frames_wanted(tilo_process_services::time::now());
        let needs_frame = widget_animation
            || app
                .presence_ctx
                .interaction_animation_demand(tilo_process_services::time::now(), &app.theme);
        let animate = any_render_available && needs_frame;
        if animate && self.animation_schedule.idle() {
            // An animation starts: beat at the refresh of the output the
            // window is on now.
            self.animation_schedule.set_refresh_millihertz(
                window
                    .current_monitor()
                    .and_then(|monitor| monitor.refresh_rate_millihertz()),
            );
        }
        let (animation_due, animation_deadline) = self
            .animation_schedule
            .poll(tilo_process_services::time::now(), animate);
        if animation_due {
            // An animation frame advances what moves in the frame's update
            // (`update_native_model`), which syncs, and drops the published
            // resources, only when a widget reports that its model changed.
            // A glide, a fade or a slide changes nothing the app publishes:
            // forcing a sync here rebuilt and republished the whole resource
            // tree on every frame of every animation. Likewise it lays the
            // window out again only when an animation reports that it moved
            // what it lays out (`widget::note_layout_moved`): a spinner or a
            // fade is only drawn.
            request_primary_redraw();
            for surface in &self.floating_windows {
                if auxiliary_redraw_allowed(surface.render.as_ref()) {
                    surface.window.request_redraw();
                }
            }
            if let Some(audience) = self.audience_presentation.as_ref()
                && auxiliary_redraw_allowed(audience.render.as_ref())
            {
                audience.window.request_redraw();
            }
        }

        // `Wait` sleeps until real input, zero CPU; escalate to a bounded
        // ~60 Hz tick only while a root still wants another frame. A live
        // collaboration connection is not such a reason: its transport wakes
        // this loop for each inbound event, directory request and freed
        // outbound slot.
        let awaiting_floating_pixels = self.floating_windows.iter().any(|surface| {
            !surface.lifecycle.suspended
                && !surface.lifecycle.adopted
                && surface.render.as_ref().is_none_or(|render| {
                    !render
                        .retry
                        .occlusion_blocked(tilo_process_services::time::now())
                })
        });
        let retry_at = retry_at.into_iter().chain(auxiliary_retry_at).min();
        // Widget deadlines are serviced by sync/redraw. While occluded they can
        // be delayed by at most the 250ms probe cap; independent history, record,
        // autosave and collaboration work above continues on its existing APIs.
        let demand = tilo_ui_render::render_thread::retry::WakeDemand {
            typing: typing_active,
            tooltip: tooltip_pending,
            widget_due: widget_still_due,
            animation: needs_frame,
            auxiliary_startup: awaiting_floating_pixels,
            retry_due: retry_due || auxiliary_retry_due,
            frame_interval: self.animation_schedule.interval(),
        };
        let deadline = tilo_ui_render::render_thread::retry::next_wake(
            tilo_process_services::time::now(),
            primary_blocked_until,
            any_render_available,
            demand,
            scheduled_deadline,
            retry_at,
            animation_deadline,
        );
        // A native field lease can retire and become ready during an idle sync.
        // Republish its admission even when no model/layout change needs paint;
        // otherwise a canceled recording's successor waits on a stale stamp.
        if scheduled_due {
            self.sync_ime(&window);
        }
        let deadline = deadline
            .into_iter()
            .chain(
                self.private_input
                    .busy()
                    .then(|| tilo_process_services::time::now() + Duration::from_millis(50)),
            )
            .chain(self.undrawn.deadline())
            .chain(
                self.input_backlog
                    .wake_at(self.animation_schedule.interval()),
            )
            .chain(self.app.screen_reader_deadline())
            // What a shared page has to hand over and the connection had no room for.
            .chain(self.app.share_backlog_at())
            .min();
        if frame_demand::enabled() {
            let mut askers = Vec::new();
            if widget_animation {
                askers.extend(
                    animation_schedule::animating_leaves(self.app.root_widget.as_ref())
                        .into_iter()
                        .map(|leaf| format!("animating:{leaf}")),
                );
                askers.extend(
                    tilo_ui_base::motion::frames_wanted_by(tilo_process_services::time::now())
                        .into_iter()
                        .map(|wish| format!("motion:{wish}")),
                );
                if self.part_bar.needs_frame() {
                    askers.push("part-bar".to_owned());
                }
            }
            if needs_frame && !widget_animation {
                askers.push("presence".to_owned());
            }
            if spinner_due {
                askers.push("workspace-sync-spinner".to_owned());
            }
            if held_due {
                askers.push("held-frame".to_owned());
            }
            if tooltip_pending {
                askers.push("tooltip".to_owned());
            }
            if scheduled_due {
                askers.push(format!(
                    "deadline:{}",
                    animation_schedule::waking_leaves(
                        self.app.root_widget.as_ref(),
                        tilo_process_services::time::now()
                    )
                    .join("+")
                ));
            }
            if retry_due || auxiliary_retry_due {
                askers.push("render-retry".to_owned());
            }
            frame_demand::asked(askers);
        }
        match deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

impl AppHandler {
    fn handle_audience_window_event(&mut self, event: WindowEvent) {
        let Some(audience_window) = self
            .audience_presentation
            .as_ref()
            .map(|audience| audience.window.clone())
        else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => {
                self.app.root_widget.on_audience_presentation_closed();
                self.close_audience_presentation();
                if let Some(primary) = self.window.as_ref() {
                    primary.request_redraw();
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                audience_window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if !self.handle_audience_redraw() {
                    self.close_audience_presentation();
                    if let Some(primary) = self.window.as_ref() {
                        primary.request_redraw();
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.app.input.modifiers = modifiers,
            other => {
                let handled = self.app.root_widget.handle_audience_presentation_event(
                    &other,
                    &mut tilo_ui_base::widget::Edits::lend(&mut self.app.state.doc),
                    &self.app.state.root,
                );
                if handled {
                    self.app.commit_action();
                    self.app.needs_sync = true;
                    self.app.layout.layout_dirty = true;
                    if let Some(primary) = self.window.as_ref() {
                        primary.request_redraw();
                    }
                    audience_window.request_redraw();
                }
            }
        }
    }

    fn handle_secondary_accessibility_event(
        &mut self,
        window_id: winit::window::WindowId,
        event: accesskit_winit::WindowEvent,
    ) {
        let Some(index) = self
            .floating_windows
            .iter()
            .position(|surface| surface.window.id() == window_id)
        else {
            return;
        };
        let Some(surface) = self.floating_windows.get(index) else {
            return;
        };
        if surface.lifecycle.suspended {
            return;
        }
        let id = surface.id.clone();
        let origin = surface.shell_rect.origin();
        let scale = surface.window.scale_factor();
        let access = self.app.root_widget.floating_surface_accessibility(&id);
        match event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                if let Some(surface) = self.floating_windows.get_mut(index) {
                    if let Some(adapter) = surface.a11y_adapter.as_mut() {
                        adapter.update_if_active(|| {
                            tilo_ui_base::accesskit_bridge::native_tree_update(
                                tilo_ui_base::accesskit_bridge::surface_tree_update(
                                    access.as_ref(),
                                    origin,
                                    scale,
                                ),
                            )
                        });
                    }
                    surface.window.request_redraw();
                }
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Action);
                if dispatch_native_surface_accessibility(
                    self.app.root_widget.as_mut(),
                    &id,
                    &request,
                    &mut tilo_ui_base::widget::Edits::lend(&mut self.app.state.doc),
                    &self.app.state.root,
                ) {
                    self.app.invalidate_widget_resource_cache();
                    self.app.commit_action();
                    self.app.needs_sync = true;
                    if let Some(primary) = self.window.as_ref() {
                        primary.request_redraw();
                    }
                    if let Some(surface) = self.floating_windows.get(index) {
                        surface.window.request_redraw();
                    }
                }
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {}
        }
    }

    fn update_floating_preedit(&mut self, index: usize, update: PrimaryPreeditUpdate) {
        let Some(surface) = self.floating_windows.get_mut(index) else {
            return;
        };
        match update {
            PrimaryPreeditUpdate::Active => {
                surface.preedit_active = true;
                surface.preedit_clear_pending = false;
            }
            PrimaryPreeditUpdate::PendingClear => surface.preedit_clear_pending = true,
            PrimaryPreeditUpdate::Finished => {
                surface.preedit_active = false;
                surface.preedit_clear_pending = false;
            }
        }
    }

    /// A drag of a floating surface's body asks the shell to stand its window where the person
    /// lets it go: the window moves on release, so a click still reaches what it presses.
    fn track_floating_drag(&mut self, index: usize, event: &WindowEvent) {
        use winit::event::{ElementState, MouseButton};
        let Some(surface) = self.floating_windows.get(index) else {
            return;
        };
        if !self
            .app
            .root_widget
            .floating_surface_moves_on_drag(&surface.id)
        {
            return;
        }
        let id = surface.id.clone();
        let scale = surface.window.scale_factor();
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(surface) = self.floating_windows.get_mut(index) {
                    surface.drag_from = Some(surface.drag_at);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(surface) = self.floating_windows.get_mut(index) {
                    surface.drag_at = *position;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let Some(surface) = self.floating_windows.get_mut(index) else {
                    return;
                };
                let Some(from) = surface.drag_from.take() else {
                    return;
                };
                let dx = (surface.drag_at.x - from.x) / scale;
                let dy = (surface.drag_at.y - from.y) / scale;
                if dx.abs() < 4.0 && dy.abs() < 4.0 {
                    return;
                }
                let shell = surface.shell_rect;
                let moved =
                    KurboRect::new(shell.x0 + dx, shell.y0 + dy, shell.x1 + dx, shell.y1 + dy);
                let content = self
                    .app
                    .root_widget
                    .floating_surface_presentations()
                    .into_iter()
                    .find(|presentation| presentation.id == id)
                    .map(|presentation| {
                        let content = presentation.content_rect;
                        KurboRect::new(
                            content.x0 + dx,
                            content.y0 + dy,
                            content.x1 + dx,
                            content.y1 + dy,
                        )
                    });
                surface.shell_rect = moved;
                surface.window.request_redraw();
                let Some(content) = content else {
                    return;
                };
                if let Some(client) = self.app.floating.client.as_mut() {
                    let _ = client.send(
                        &crate::floating_surface::FloatingSurfaceClientMessage::SurfaceGeometry {
                            id,
                            rect: crate::floating_surface::protocol_rect_array(moved),
                            content_rect: crate::floating_surface::protocol_rect_array(content),
                            input_rect: None,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    fn handle_native_floating_window_event(&mut self, index: usize, event: WindowEvent) {
        self.app.root_widget.on_floating_surface_event_source(None);
        let Some((surface_id, suspended, reverse)) =
            self.floating_windows.get(index).map(|surface| {
                let reverse = surface.lifecycle.suspended
                    && self.floating_ime_return_continuation.as_deref()
                        == Some(surface.id.as_str());
                (surface.id.clone(), surface.lifecycle.suspended, reverse)
            })
        else {
            return;
        };
        if suspended && !reverse {
            return;
        }
        self.track_floating_drag(index, &event);
        if reverse {
            if matches!(event, WindowEvent::Focused(false)) {
                self.floating_ime_return_continuation = None;
                if let Some(surface) = self.floating_windows.get_mut(index) {
                    surface.preedit_active = false;
                    surface.preedit_clear_pending = false;
                    apply_native_ime(&surface.window, None, &mut surface.ime_state);
                }
                return;
            }
            if !matches!(
                event,
                WindowEvent::KeyboardInput { .. }
                    | WindowEvent::Ime(_)
                    | WindowEvent::ModifiersChanged(_)
            ) {
                return;
            }
            let preedit = preedit_after_event(&event);
            if let Some(primary) = self.window.clone() {
                self.handle_primary_window_event_routed(&primary, event);
            }
            if let Some(update) = preedit {
                self.update_floating_preedit(index, update);
                if matches!(update, PrimaryPreeditUpdate::Finished) {
                    self.floating_ime_return_continuation = None;
                }
            }
            let exact_source_active =
                self.floating_ime_return_continuation
                    .as_deref()
                    .is_some_and(|id| id == surface_id.as_str())
                    && self.floating_windows.get(index).is_some_and(|surface| {
                        surface.lifecycle.suspended && surface.preedit_active
                    });
            let projected = if exact_source_active {
                self.floating_windows.get(index).and_then(|surface| {
                    primary_ime_state_for_held_child(
                        self.app.ime_window_state(),
                        surface.coordinate_offset,
                        surface.shell_rect.origin().to_vec2(),
                    )
                })
            } else {
                None
            };
            if let Some(surface) = self.floating_windows.get_mut(index) {
                let next =
                    retained_return_ime_state(projected, surface.ime_state, exact_source_active);
                apply_native_ime(&surface.window, next, &mut surface.ime_state);
            }
            return;
        }
        let Some(surface) = self.floating_windows.get(index) else {
            return;
        };
        let window = surface.window.clone();
        let shell_rect = surface.shell_rect;
        self.app
            .root_widget
            .on_floating_surface_event_source(Some(&surface_id));
        if let Some(surface) = self.floating_windows.get_mut(index) {
            if let WindowEvent::Focused(focused) = &event {
                surface.lifecycle.focused = *focused;
            }
            if let Some(adapter) = surface.a11y_adapter.as_mut() {
                adapter.process_event(&window, &event);
            }
        }
        forward_native_surface_focus(self.app.root_widget.as_mut(), Some(&surface_id), &event);
        let preedit = preedit_after_event(&event);
        match event {
            WindowEvent::CloseRequested => {
                if let Some(client) = self.app.floating.client.as_mut() {
                    let _ = client.send(
                        &crate::floating_surface::FloatingSurfaceClientMessage::Dismiss {
                            id: surface_id.clone(),
                        },
                    );
                }
                self.close_native_floating_window(&surface_id);
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if !self.handle_floating_redraw(index)
                    && let Some(id) = self
                        .floating_windows
                        .get(index)
                        .map(|surface| surface.id.clone())
                {
                    self.close_native_floating_window(&id);
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.app.input.modifiers = modifiers,
            other => self.dispatch_floating_event(&window, shell_rect, other),
        }
        if let Some(update) = preedit {
            self.update_floating_preedit(index, update);
        }
        self.app.root_widget.on_floating_surface_event_source(None);
        if let Some(surface) = self
            .floating_windows
            .iter_mut()
            .find(|surface| surface.id == surface_id)
        {
            let next = secondary_ime_state(
                self.app.root_widget.as_ref(),
                &surface.id,
                surface.shell_rect,
                surface.lifecycle.focused,
            );
            apply_native_ime(&surface.window, next, &mut surface.ime_state);
        }
    }

    fn handle_primary_window_event(&mut self, window: &Arc<Window>, event: WindowEvent) {
        if matches!(event, WindowEvent::Focused(false)) {
            self.app.floating.pending_ime_ids.clear();
            // The compositor deliberately keeps the source protocol focus
            // only across the exact Float handoff. A real unrelated focus
            // loss retires the local routing proxy immediately; a later IME
            // event must not reach the detached editor by stale surface id.
            self.set_floating_ime_continuation(None);
            self.primary_preedit_active = false;
            self.primary_preedit_clear_pending = false;
        }
        let routed_surface = self
            .floating_ime_continuation
            .as_deref()
            .filter(|_| routes_to_floating_ime(&event))
            .map(str::to_owned);
        self.app
            .root_widget
            .on_floating_surface_event_source(routed_surface.as_deref());
        let preedit = preedit_after_event(&event);
        self.handle_primary_window_event_routed(window, event);
        self.app.root_widget.on_floating_surface_event_source(None);
        if let Some(update) = preedit {
            match update {
                PrimaryPreeditUpdate::Active => {
                    self.primary_preedit_active = true;
                    self.primary_preedit_clear_pending = false;
                }
                PrimaryPreeditUpdate::PendingClear => {
                    self.primary_preedit_clear_pending = true;
                }
                PrimaryPreeditUpdate::Finished => {
                    self.primary_preedit_active = false;
                    self.primary_preedit_clear_pending = false;
                }
            }
            if matches!(update, PrimaryPreeditUpdate::Finished) {
                self.app.floating.pending_ime_ids.clear();
                self.set_floating_ime_continuation(None);
            }
        }
        if let Some(id) = routed_surface
            && let Some(surface) = self
                .floating_windows
                .iter()
                .find(|surface| surface.id == id)
        {
            surface.window.request_redraw();
        }
    }

    fn handle_primary_window_event_routed(&mut self, window: &Arc<Window>, event: WindowEvent) {
        forward_native_surface_focus(self.app.root_widget.as_mut(), None, &event);
        if let Some(adapter) = self.a11y_adapter.as_mut() {
            let _a11y = slow_event::phase("a11y");
            adapter.process_event(window, &event);
        }
        let chrome = slow_event::phase("chrome");
        #[cfg(target_os = "linux")]
        {
            let routed = self.decorations.route(&mut self.app, window, &event);
            if routed.close {
                self.close_primary_window(window);
            }
            if routed.consumed {
                return;
            }
        }
        let parts_took = self.part_bar.route(&mut self.app, &**window, &event);
        drop(chrome);
        if self.part_bar.take_close() {
            self.close_primary_window(window);
            return;
        }
        if parts_took {
            return;
        }
        if self.dispatch_touch_pointer_events(window, &event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => self.close_primary_window(window),
            WindowEvent::Resized(_) => {
                self.app.layout.layout_dirty = true;
                window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                tilo_ui_base::widget::mount_native_views(
                    self.app.root_widget.as_mut(),
                    &tilo_ui_base::widget::NativeViewHost::live(window, self.app.input.platform),
                );
                self.app.layout.layout_dirty = true;
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if tilo_ui_base::gpu::DRAWS_ON_CPU.load(Ordering::Relaxed) {
                    self.app.draw_without_backdrops();
                }
                self.handle_redraw_requested(window);
                // The frame laid out the content keys typed before it arrived waited for.
                self.app.release_held_input(window.as_ref());
                // The frame that laid the window out is its opening, as a hosted frame's is: from
                // now on what a control queued runs after the input that queued it. A window that
                // stayed opening ran no press of a control bound to an action.
                self.app.input.opening = false;
            }
            WindowEvent::ModifiersChanged(modifiers) => self.app.input.modifiers = modifiers,
            other
                if self.app.input.platform.platform()
                    == tilo_ui_base::platform::Platform::Android =>
            {
                if let Some(escape) = tilo_ui_base::interaction::back_key_as_escape(&other) {
                    self.handle_back_key(window, escape);
                } else {
                    self.handle_other_window_event(window, other);
                }
            }
            other => {
                self.handle_other_window_event(window, other);
            }
        }
    }

    fn close_primary_window(&mut self, window: &Arc<Window>) {
        match crate::component_lifecycle::on_window_close_requested(self.app.root_widget.as_mut()) {
            tilo_ui_base::widget::WindowCloseAdmission::Allow => {
                if self.app.admit_native_close_request() {
                    self.closing.set(true);
                } else {
                    window.request_redraw();
                }
            }
            tilo_ui_base::widget::WindowCloseAdmission::Defer => {
                self.app.needs_sync = true;
                self.app.layout.layout_dirty = true;
                window.request_redraw();
            }
        }
    }

    /// Back dismisses what Escape would, then navigates back, and at the root
    /// closes the app; exiting the event loop lets Android finish the activity.
    fn handle_back_key(&mut self, window: &Arc<Window>, escape: WindowEvent) {
        let pressed = matches!(
            &escape,
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed
        );
        if self.handle_other_window_event(window, escape) || !pressed {
            return;
        }
        if self
            .app
            .surface_nav_gesture(tilo_ui_base::gesture::NavDirection::Back)
        {
            window.request_redraw();
            return;
        }
        self.close_primary_window(window);
    }

    /// The pointer events a finger makes, ahead of its own touch events.
    /// `true` when the built-in screen reader took the finger instead
    /// ([`App::explore_by_touch`]): nothing else sees it then.
    fn dispatch_touch_pointer_events(&mut self, window: &Arc<Window>, event: &WindowEvent) -> bool {
        let WindowEvent::Touch(touch) = event else {
            return false;
        };
        let scale = window.scale_factor();
        if self.app.explore_by_touch(touch, scale) {
            window.request_redraw();
            return true;
        }
        let app = &self.app;
        let pointer_events = self.touch_pointer.events_claimed(touch, |position| {
            app.touch_claim_at(vello::kurbo::Point::new(
                position.x / scale,
                position.y / scale,
            ))
        });
        self.dispatch_touch_pointer(window, touch.device_id, pointer_events);
        self.settle_touch_modality();
        false
    }

    /// Lay out for touch once every gesture begun has landed: until then a
    /// touch is hit-tested against the layout the person saw when it
    /// began, not the touch-sized one it brings. A raw contact's own touch
    /// events follow this in the same event, before any frame lays out.
    fn settle_touch_modality(&mut self) {
        if self.touch_pointer.settled() {
            self.app
                .set_interaction_environment(self.app.input.interaction.with_touch_modality());
        }
    }

    fn dispatch_touch_pointer(
        &mut self,
        window: &Arc<Window>,
        device_id: winit::event::DeviceId,
        events: Vec<tilo_ui_base::interaction::TouchPointerEvent>,
    ) {
        self.dispatching_touch_pointer = true;
        for pointer_event in events {
            self.handle_other_window_event(window, pointer_event.window_event(device_id));
        }
        self.dispatching_touch_pointer = false;
    }

    /// A still finger that reached the long-press delay becomes a secondary
    /// click even though no touch event marks the moment.
    fn poll_touch_hold(&mut self, window: &Arc<Window>) {
        if let Some((device_id, events)) =
            self.touch_pointer.poll(tilo_process_services::time::now())
        {
            self.dispatch_touch_pointer(window, device_id, events);
            self.settle_touch_modality();
            window.request_redraw();
        }
    }
}

impl App {
    /// Run this application on the platform event loop.
    pub fn run(self) {
        self.run_with_setup(|_| {});
    }

    #[cfg(all(any(windows, target_os = "linux"), feature = "host"))]
    pub(crate) fn with_startup_renderer(
        mut self,
        renderer: Option<startup::RendererPreparation>,
    ) -> Self {
        self.startup_renderer = renderer;
        self
    }

    /// Like [`App::run`] but exposes the winit [`EventLoopProxy`] before the
    /// loop starts, so callers can spawn threads that inject [`UserEvent`]s.
    ///
    /// # Panics
    ///
    /// Panics if the platform windowing system can't create the event loop.
    /// Once running, a Wayland compositor disconnect is a normal application
    /// shutdown boundary (session logout, compositor restart), so an
    /// `ExitFailure` is logged and returned rather than converted into a panic.
    pub fn run_with_setup<F>(self, setup: F)
    where
        F: FnOnce(EventLoopProxy<UserEvent>),
    {
        #[cfg(feature = "local-daemons")]
        self.run_windows(setup, None);
        #[cfg(not(feature = "local-daemons"))]
        self.run_windows(setup);
    }

    /// [`Self::run_with_setup`], serving the windows the shell opens in this
    /// process later with `open` ([`crate::window_link`]): each becomes one
    /// more window of the loop, and the loop ends with the last.
    #[allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "event-loop creation/run failure is unrecoverable at process startup, as is an Android launch that did not come through ui::android_main! and so has no activity: the public run()/run_with_setup() signature is called from every app's main() and returning Result here would ripple across the whole app surface for a failure with no fallback"
    )]
    pub(crate) fn run_windows<F>(
        mut self,
        setup: F,
        #[cfg(feature = "local-daemons")] open: Option<&mut process_windows::OpenWindow<'_>>,
    ) where
        F: FnOnce(EventLoopProxy<UserEvent>),
    {
        assert!(
            self.wake_scope.is_some(),
            "live App requires from_factory, try_from_factory, or from_scoped_parts"
        );
        // A process the daemon started with no window that nothing can ever ask for a window
        // runs on a loop of its own, which needs no display at all: a server runs the app's
        // code for the calls that reach it.
        if tilo_process_services::process::environment().no_window() {
            // No first frame of this process will come to start the find its construction
            // deferred, and a server app sets text in the system's fonts as it always did.
            tilo_ui_base::font_catalog::find_system_fonts_now();
            return self.run_no_window();
        }
        // Everything from here to the window's creation is marked: Notes spent
        // 259 ms between `app-construct-end` and `primary-window-created`
        // with nothing in the startup file to say where.
        tilo_startup_metrics::mark("run-start");
        self.prepare_native_presentation(crate::host_chrome::HostChrome::current(
            self.input.platform,
        ));
        tilo_startup_metrics::mark("run-presentation-prepared");
        tilo_process_services::process::native::install_default_if_unset(
            self.window.app_id.as_deref(),
        );
        // The event loop never waits on async work: anything that must is
        // spawned onto the app runtime and handed back through the wake scope.
        tilo_rt::mark_ui_thread();
        let mut event_loop_builder = EventLoop::<UserEvent>::with_user_event();
        #[cfg(target_os = "macos")]
        if tilo_process_services::process::environment()
            .diagnostics
            .window_no_activate
        {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            // Native scripted input does not need to take the user's keyboard.
            // Keep normal launches unchanged; this is an opt-in profiling mode.
            event_loop_builder.with_activate_ignoring_other_apps(false);
        }
        #[cfg(target_os = "android")]
        {
            use winit::platform::android::EventLoopBuilderExtAndroid;
            event_loop_builder.with_android_app(
                tilo_ui_base::platform::android::app()
                    .expect("an Android app starts through ui::android_main!")
                    .clone(),
            );
        }
        tilo_startup_metrics::mark("run-event-loop-build");
        // The launch may have built it already, to make the window early.
        let event_loop =
            take_early_event_loop().unwrap_or_else(|| event_loop_builder.build().unwrap());
        tilo_startup_metrics::mark("run-event-loop-built");
        tilo_host_search::forward_to_runtime();
        let proxy = event_loop.create_proxy();
        super::install_dev_session_stop(proxy.clone());
        #[cfg(target_os = "android")]
        {
            super::android_text_input::bridge::install(proxy.clone());
            let insets = proxy.clone();
            crate::launch::android::on_safe_area_changed(Box::new(move || {
                let _ = insets.send_event(UserEvent::SafeAreaChanged);
            }));
        }
        #[allow(
            clippy::panic,
            reason = "invalid explicitly requested benchmark input must stop startup rather than silently run an unmeasured scenario"
        )]
        let native_scenario = tilo_ui_render::native_scenario::load_from_env()
            .unwrap_or_else(|error| panic!("invalid native performance scenario: {error}"));
        assert!(
            native_scenario.is_none() || self.profiler.is_some(),
            "native performance scenarios require TILO_PROFILE_OUT or TILO_PROFILE"
        );
        // The channel is taken before the launch's own window is made: the
        // shell takes a window as it maps as one this process serves, and only
        // a process that said so before that is served more.
        #[cfg(feature = "local-daemons")]
        let open = open.and_then(|open| process_windows::serve_link(&proxy).map(|()| open));
        let mut handler = self.into_handler(&proxy, native_scenario, setup);
        handler.windowless = tilo_process_services::process::environment().windowless;
        handler.no_window_idle = tilo_process_services::process::environment().no_window_idle;
        #[cfg(feature = "local-daemons")]
        let mut handler = process_windows::ProcessWindows::new(handler, proxy, open);
        #[cfg(not(feature = "local-daemons"))]
        let mut handler = process_windows::ProcessWindows::new(handler);
        // Run on demand, so a window that gives its place to the next one
        // (`hand_over`) keeps the loop for that window to run on. On every
        // target winit's `run_app` is this same loop, consuming it.
        let (ended, event_loop) = {
            use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
            let mut event_loop = event_loop;
            (event_loop.run_app_on_demand(&mut handler), event_loop)
        };
        match ended {
            Ok(()) => {}
            Err(winit::error::EventLoopError::ExitFailure(status)) => {
                tracing::debug!(status, "window system disconnected; application exiting");
            }
            Err(error) => {
                tracing::error!(%error, "application event loop failed; application exiting");
            }
        }
        let mut handler = handler.into_first();
        let handing_over = handler.as_ref().is_some_and(|handler| handler.handing_over);
        if handing_over && let Some(handler) = handler.as_mut() {
            hand_over(handler, event_loop);
        }
        // The app and its state are dropped (and saved) before the process
        // reports how its window ended, and so are the settings it changed.
        drop(handler);
        crate::storage::flush_settings_writes();
        if !handing_over && let Some(reason) = take_abnormal_stop() {
            report_window_lost_and_exit(&reason);
        }
    }

    /// Run this application on a loop that never opens a display: the process was started with
    /// no window and nothing can ask it for one, so what wakes it is the app's own wake scope
    /// rather than a window system. Each wake runs the passes a frame runs before it paints (the
    /// app takes its actions and publishes what it offers), and the loop ends once no call came
    /// for the period the launch named ([`tilo_process_services::process::NO_WINDOW_IDLE_ENV`]); the daemon
    /// starts the process again on the next call.
    #[allow(
        clippy::expect_used,
        reason = "a live App's wake scope is open and unbound at native startup; a scope that closed before it bound ends the process"
    )]
    fn run_no_window(mut self) {
        tilo_startup_metrics::mark("run-no-window-start");
        tilo_process_services::process::native::install_default_if_unset(
            self.window.app_id.as_deref(),
        );
        tilo_rt::mark_ui_thread();
        tilo_host_search::forward_to_runtime();
        // What the app's scope signals, this loop waits on: a document change, a call, a
        // permission change or a scheduled wake. Nothing here asks a window system for anything.
        let (wake_tx, wake_rx) =
            std::sync::mpsc::channel::<tilo_process_services::wake::WakeEvent>();
        let bound = self.wake_scope.as_mut().map(|scope| {
            scope.bind(move |event| {
                let _ = wake_tx.send(event);
            })
        });
        if !matches!(bound, Some(Ok(()))) {
            tracing::warn!("a process with no window could not bind its wake scope; it ends");
            crate::storage::flush_settings_writes();
            return;
        }
        #[cfg(feature = "model")]
        if let Some(scope) = self.wake_scope.as_ref() {
            let wake = scope.handle();
            self.collaboration
                .manager
                .set_transport_wake(Box::new(move || wake.wake()));
        }
        // A settings change the app follows wakes it too, as it does a window.
        let settings_store_changed = Arc::new(AtomicBool::new(false));
        let settings_watch = self
            .watch_system_settings
            .then(|| {
                let pending = Arc::clone(&settings_store_changed);
                let wake = tilo_process_services::wake::WakeHandle::new();
                watch_settings(move || {
                    pending.store(true, Ordering::Release);
                    wake.wake();
                })
            })
            .flatten();
        {
            let _entry = self.enter_wake_scope();
            // A change of an outside authority the app's controls follow moves its permissions on
            // and wakes the loop, exactly as it does for a window.
            #[cfg(feature = "model")]
            tilo_ui_base::permissions::wake_loop_on_outside_change(
                tilo_process_services::wake::WakeHandle::new(),
            );
            self.init_layout();
        }
        let idle = tilo_process_services::process::environment().no_window_idle;
        let mut last_call = tilo_process_services::time::now();
        loop {
            let next = {
                let _entry = self.enter_wake_scope();
                self.wake_unshown()
            };
            let now = tilo_process_services::time::now();
            if let Some(idle) = idle
                && now.saturating_duration_since(last_call) >= idle
            {
                break;
            }
            let until = match (next, idle) {
                (Some(next), Some(idle)) => Some(next.min(last_call + idle)),
                (Some(next), None) => Some(next),
                (None, Some(idle)) => Some(last_call + idle),
                (None, None) => None,
            };
            let wait = until.map_or(
                tilo_process_services::time::Duration::from_secs(60),
                |until| until.saturating_duration_since(now),
            );
            match wake_rx.recv_timeout(wait) {
                Ok(_) => {
                    // Every wake is a call or a change: the app was not idle. More waiting ones
                    // are taken by the pass at the top of the loop.
                    last_call = tilo_process_services::time::now();
                    while wake_rx.try_recv().is_ok() {}
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                // The scope closed: nothing runs the app any more.
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        drop(settings_watch);
        #[cfg(feature = "model")]
        {
            self.keep_last_writes(&wake_rx);
        }
        // The app is dropped before the process ends, and the settings it changed are kept.
        drop(self);
        crate::storage::flush_settings_writes();
    }

    #[cfg(feature = "model")]
    /// Wait, as a process with no window ends, until its workspace took what the app wrote:
    /// the workspace keeps the only copy. A window's close waits on the same barrier off its
    /// frame; with no frame to keep, this waits here. It stops once the workspace answered, said
    /// no, or the connection to it is gone.
    pub(super) fn keep_last_writes(
        &mut self,
        wake_rx: &std::sync::mpsc::Receiver<tilo_process_services::wake::WakeEvent>,
    ) {
        self.close_admission.barrier.wanted = true;
        loop {
            {
                let _entry = self.enter_wake_scope();
                self.wake_unshown();
            }
            if let Err(reason) = self.watch_barrier() {
                tracing::warn!(%reason, "the workspace did not take what a process with no window wrote last");
                return;
            }
            let barrier = &self.close_admission.barrier;
            if barrier.pending.is_none() && !barrier.wanted {
                return;
            }
            if !self.collaboration.manager.is_connected() {
                tracing::warn!(
                    "a process with no window ends with its last writes unsent: its workspace is not connected"
                );
                return;
            }
            let _ = wake_rx.recv_timeout(tilo_process_services::time::Duration::from_millis(20));
        }
    }

    /// The window this app is shown in, on the loop `proxy` wakes: its wake
    /// scope bound, its settings watched, `setup` run and its layout
    /// initialised. Its window itself is made when the loop resumes it.
    #[allow(
        clippy::expect_used,
        clippy::unwrap_used,
        reason = "a live App's wake scope is open and unbound until its window takes it"
    )]
    fn into_handler<F>(
        mut self,
        proxy: &EventLoopProxy<UserEvent>,
        native_scenario: Option<tilo_ui_render::native_scenario::Scenario>,
        setup: F,
    ) -> AppHandler
    where
        F: FnOnce(EventLoopProxy<UserEvent>),
    {
        let wake_proxy = proxy.clone();
        self.wake_scope
            .as_mut()
            .unwrap()
            .bind(move |event| {
                let _ = wake_proxy.send_event(UserEvent::Wake(event));
            })
            .expect("App wake scope must be open and unbound at native startup");
        // A transport answered on a socket of its own (a surface's session)
        // wakes the loop: what it carries is applied by a frame that would
        // otherwise never run.
        #[cfg(feature = "model")]
        if let Some(scope) = self.wake_scope.as_ref() {
            let wake = scope.handle();
            self.collaboration
                .manager
                .set_transport_wake(Box::new(move || wake.wake()));
        }
        // The AccessKit adapter routes events back through this as
        // `UserEvent::AccessKit`.
        let a11y_proxy = proxy.clone();
        let settings_store_changed = Arc::new(AtomicBool::new(false));
        let settings_watch = {
            let _entry = self.enter_wake_scope();
            self.watch_system_settings
                .then(|| {
                    let pending = Arc::clone(&settings_store_changed);
                    let wake = tilo_process_services::wake::WakeHandle::new();
                    watch_settings(move || {
                        pending.store(true, Ordering::Release);
                        wake.wake();
                    })
                })
                .flatten()
        };
        tilo_startup_metrics::mark("run-settings-watched");
        #[cfg(feature = "model")]
        {
            // A change of an outside authority the window's permissions
            // follow (the host's view of the app's action authority) moves
            // the permissions' revision on and wakes the loop to show it.
            let _entry = self.enter_wake_scope();
            tilo_ui_base::permissions::wake_loop_on_outside_change(
                tilo_process_services::wake::WakeHandle::new(),
            );
        }
        let host_appearance = {
            let _entry = self.enter_wake_scope();
            setup(proxy.clone());
            tilo_startup_metrics::mark("run-setup-done");
            self.init_layout();
            tilo_startup_metrics::mark("run-init-layout-done");
            self.watch_system_settings
                .then(tilo_ui_base::host_appearance::Source::start)
                .flatten()
        };
        tilo_startup_metrics::mark("run-host-appearance-started");
        // What was typed in the window that held this app's place waits for this app's content.
        self.take_over_held_input(
            HANDED_INPUT.with(|slot| std::mem::take(&mut *slot.borrow_mut())),
        );

        AppHandler {
            app: self,
            window: None,
            render: None,
            surface_suspended: false,
            suspended_renderer: HANDED_RENDERER.with(|slot| slot.borrow_mut().take()),
            #[cfg(target_os = "android")]
            surfaces_lost: 0,
            audience_presentation: None,
            floating_windows: Vec::new(),
            a11y_adapter: None,
            a11y_proxy,
            ime_state: None,
            primary_preedit_active: false,
            primary_preedit_clear_pending: false,
            floating_ime_continuation: None,
            floating_ime_return_continuation: None,
            private_input: private_text_input::Bridge::default(),
            input_backlog: input_backlog::InputBacklog::default(),
            #[cfg(target_os = "android")]
            text_input: super::android_text_input::TextInputSession::default(),
            #[cfg(target_os = "android")]
            text_input_touched: false,
            primary_frames_sent: 0,
            primary_frames_completed: 0,
            top_layer_drawn: false,
            panning: false,
            layers_drawn: (0, false),
            presence_layer: tilo_ui_base::presence::PresenceLayer::new(),
            mark_bounds: tilo_ui_base::scene_parts::DrawBounds::default(),
            last_primary_frame_presented: 0,
            primary_retry: tilo_ui_render::render_thread::retry::RenderRetryState::default(),
            undrawn: tilo_ui_render::render_thread::retry::UndrawnTicks::default(),
            floating_source_clear_frames: std::collections::HashMap::new(),
            floating_destination_present_frames: std::collections::HashMap::new(),
            touch_pointer: tilo_ui_base::interaction::TouchPointerEmulator::default(),
            dispatching_touch_pointer: false,
            native_scenario,
            native_input_ids: Vec::new(),
            physical_input_trace: crate::physical_input_trace::Trace::when_enabled(
                std::env::var("TILO_PROFILE_PRESENTATION").ok().as_deref(),
            ),
            native_input_origin: None,
            native_input_pointer_passthrough: false,
            native_input_route_isolation: false,
            animation_schedule: animation_schedule::AnimationSchedule::default(),
            widgets_change_at: None,
            interaction_step_at: None,
            held_frame: None,
            still_animation: animation_schedule::StillAnimation::default(),
            dev_window_state: std::collections::HashMap::new(),
            dev_loaded_library: tilo_process_services::process::environment()
                .dev_session
                .as_deref()
                .and_then(dev_reload_library),
            dev_reload_timing: None,
            #[cfg(any(target_os = "macos", windows))]
            host_chrome: None,
            #[cfg(any(target_os = "macos", windows))]
            host_commands_key: None,
            #[cfg(target_os = "linux")]
            decorations: linux_header::Decorations::Unsettled,
            part_bar: part_bar::PartBar::new(),
            host_appearance,
            settings_store_changed,
            _settings_watch: settings_watch,
            handing_over: false,
            closing: std::cell::Cell::new(false),
            windowless: false,
            no_window_idle: None,
            no_window_seen: tilo_process_services::time::now(),
        }
    }
}

/// Keep what the next window of this process takes up, as the launch made
/// them before the first: the loop, the window (its `resumed` adopts it, so
/// it never leaves the screen) and the shell-ui connection, which the
/// launcher hands each process once. What the window drew with was shut
/// down when the loop exited; the next window draws anew.
fn hand_over(handler: &mut AppHandler, event_loop: EventLoop<UserEvent>) {
    // A window the platform says is shown (X11) cannot take a new
    // accessibility adapter: the next window is made afresh there. A Wayland
    // window never says, and is kept.
    if let Some(window) = handler
        .window
        .take()
        .filter(|window| window.is_visible() != Some(true))
    {
        let app_id = primary_window_app_id(handler.app.window.app_id.as_deref());
        EARLY_WINDOW.with(|slot| *slot.borrow_mut() = Some((app_id, window)));
    }
    // The shell-ui connection goes to the next window over the window link.
    #[cfg(feature = "local-daemons")]
    if let Some(client) = handler.app.floating.client.take() {
        client.hand_over();
    }
    if let Some(renderer) = handler.suspended_renderer.take() {
        HANDED_RENDERER.with(|slot| *slot.borrow_mut() = Some(renderer));
    }
    let typed = handler.app.hand_on_held_input();
    HANDED_INPUT.with(|slot| *slot.borrow_mut() = typed);
    EARLY_EVENT_LOOP.with(|slot| *slot.borrow_mut() = Some(event_loop));
}

/// Why the window is stopping, when no one asked it to close.
static ABNORMAL_STOP: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Stop the event loop because the window cannot go on, keeping why. The
/// process then exits non-zero instead of looking like a deliberate quit.
fn stop_abnormally(closing: &std::cell::Cell<bool>, reason: String) {
    tracing::error!(%reason, "{}", super::WINDOW_LOST);
    ABNORMAL_STOP.lock_recover().get_or_insert(reason);
    closing.set(true);
}

fn take_abnormal_stop() -> Option<String> {
    ABNORMAL_STOP.lock_recover().take()
}

#[allow(
    clippy::exit,
    reason = "the native app's lifecycle ends here; a window that stopped on \
              its own must not report the clean exit a deliberate quit does"
)]
fn report_window_lost_and_exit(reason: &str) -> ! {
    eprintln!("error: {}: {reason}", super::WINDOW_LOST);
    std::process::exit(super::WINDOW_LOST_EXIT_CODE);
}

impl AppHandler {
    fn note_host_appearance_event(&mut self, event: &WindowEvent) {
        let Some(host) = self.host_appearance.as_mut() else {
            return;
        };
        match event {
            WindowEvent::ThemeChanged(theme) => {
                host.note_window_theme(Some(*theme));
                host.refresh();
            }
            WindowEvent::Focused(true) => host.refresh(),
            _ => {}
        }
    }

    fn apply_host_appearance(&mut self, force: bool) -> bool {
        self.host_appearance
            .as_mut()
            .and_then(|host| host.take_change(force))
            .is_some_and(|appearance| self.app.apply_host_appearance(appearance))
    }
}

/// Follow the system chrome drawn over the window. Android reports it
/// from `TiloActivity`'s insets listener; elsewhere it stays zero.
fn sync_safe_area(app: &mut App, window: &Arc<Window>) {
    #[cfg(target_os = "android")]
    {
        let area = tilo_ui_base::scale::SafeArea::from_physical(
            crate::launch::android::safe_area_insets(),
            window.scale_factor(),
        );
        if area != app.layout.safe_area {
            app.layout.safe_area = area;
            app.layout.layout_dirty = true;
            window.request_redraw();
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = (app, window);
}

/// What the render thread calls once it presented a frame: the dev reload's
/// timing and the key record ([`tilo_ui_base::input_frame`]) the frame answers.
fn present_hook(
    reload: Option<super::DevReloadTiming>,
    key: Option<Box<dyn FnOnce() + Send>>,
) -> Option<tilo_ui_render::render_thread::PresentHook> {
    if reload.is_none() && key.is_none() {
        return None;
    }
    let submitted = tilo_process_services::time::wall();
    Some(Box::new(move |presented| {
        if let Some(timing) = reload {
            timing.record(submitted, presented);
        }
        if let Some(key) = key {
            key();
        }
    }))
}

#[cfg(test)]
mod early_window_tests;

/// What keeps a window hearing its settings change, for as long as it lives.
#[cfg(feature = "host")]
type SettingsWatch = settings_store::watch::SettingsWatch;
#[cfg(not(feature = "host"))]
type SettingsWatch = std::sync::Arc<tilo_ui_base::settings_source::Listener>;

/// Run `changed` whenever the settings this process reads change: with Tilo's model the profile's
/// settings file, else the source its host installed. `None` where there is nothing to hear.
fn watch_settings(changed: impl Fn() + Send + Sync + 'static) -> Option<SettingsWatch> {
    #[cfg(feature = "host")]
    let watch = settings_store::watch::watch_settings(changed).ok();
    #[cfg(not(feature = "host"))]
    let watch = tilo_ui_base::settings_source::source().map(|source| {
        let listener: SettingsWatch = std::sync::Arc::new(changed);
        source.changes().listen(&listener);
        listener
    });
    watch
}
