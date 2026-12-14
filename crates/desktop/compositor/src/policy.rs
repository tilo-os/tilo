//! Window management policy, asked by the compositor and decided elsewhere.
//! The compositor knows windows as Wayland toplevels; where they go, which one has focus and how
//! big they start is a policy's answer. The desktop's strips, workspaces and tabs implement
//! [`WindowPolicy`] on the desktop model; [`StackPolicy`] is the plain floating stack the
//! compositor runs with on its own (tests, screenshots, a bare session).

use smithay::utils::{Logical, Point, Rectangle};

use crate::input::{GestureEvent, Switch};

/// A point in the layout: logical pixels, as the desktop arranges outputs and windows.
pub type LayoutPoint = Point<i32, Logical>;

/// A rectangle in the layout, such as an output's: whole logical pixels.
pub type LayoutRect = Rectangle<i32, Logical>;

/// A finger on the screen, as the desktop reads it while it has the contact
/// ([`WindowPolicy::touch`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchSample {
    /// A finger touched down here.
    Down { x: f64, y: f64 },
    /// The finger moved here.
    Move { x: f64, y: f64 },
    /// The finger left the screen here.
    Lift { x: f64, y: f64 },
    /// The system took the contact (a palm, a cancelled touch).
    Cancel,
}

/// What a policy learns about a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowInfo {
    /// The window's identity, never reused while the compositor runs.
    pub id: u64,
    /// `xdg_toplevel.set_app_id` , when the client set one.
    pub app_id: Option<String>,
    /// `xdg_toplevel.set_title` , when the client set one.
    pub title: Option<String>,
    /// The window it belongs to (`xdg_toplevel.set_parent`, an X11 window's `WM_TRANSIENT_FOR` ): a
    /// dialog of that window.
    pub parent: Option<u64>,
    /// The smallest size the client accepts, when it set one.
    pub min_size: Option<(i32, i32)>,
    /// The largest size the client accepts, when it set one.
    pub max_size: Option<(i32, i32)>,
    /// The process that made the window: what it is asked of, the way a portal request names the
    /// app it comes from.
    pub pid: Option<u32>,
    /// The icon the window set for itself, when it set one: what its tab paints instead of its app
    /// kind's glyph.
    pub icon: Option<std::sync::Arc<crate::toplevel_icon::WindowIcon>>,
    /// The tag the window was given (`xdg_toplevel_tag_v1`), only from a connection the session
    /// handed to [`Self::pid`] itself (an app keeper's): a tag is the client's own text, so one
    /// from any other client could claim another window's place.
    pub tag: Option<String>,
    /// What the session made the window's connection for, when it made it for a spare window
    /// process: the app it bound that connection to names the window's app ([`Self::app_id`]),
    /// and [`Self::tag`] is the client's own word for its instance, which only the session can
    /// accept.
    pub made_for: Option<MadeFor>,
}

/// What the session made a spare window process's connection for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MadeFor {
    /// Nothing yet: its windows are no app's.
    Spare,
    /// The windows of `app` in `workspace`.
    App { app: String, workspace: String },
}

/// Where a window goes and the size it is asked to take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowPlacement {
    /// The window ([`WindowInfo::id`]).
    pub id: u64,
    /// Its top-left corner in the logical layout.
    pub location: LayoutPoint,
    /// The size it is configured to, or `None` to leave it to the client.
    pub size: Option<(i32, i32)>,
    /// The part of the logical layout it may draw on and take the pointer in, or `None` for all of
    /// it: a window of a strip spread over several displays shows on its own display only.
    pub clip: Option<LayoutRect>,
    /// Whether the policy has it cover its display, or `None` to leave that to the window's own
    /// asking. A window that asked for its display and is no longer given it is told so.
    pub fullscreen: Option<bool>,
}

/// Which edges of a window a resize drags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a window has four edges, each dragged or not"
)]
pub struct ResizeEdges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// What a window asks of the window manager (Wayland and X11 alike).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    /// Move it with the pointer while the pressed button is held.
    Move,
    /// Resize it with the pointer by these edges.
    Resize(ResizeEdges),
    /// Maximize it (`true`) or restore it.
    Maximize(bool),
    /// Make it fullscreen (on the named output, else its own) or restore it.
    Fullscreen { on: bool, output: Option<String> },
    /// Hide it until it is brought back.
    Minimize,
}

/// A wait of the keyboard's ([`WindowPolicy::keyboard_awaits_window`]): what it waits for, as the
/// policy names it. A window on its way, a press an app has not read, the launches on their way.
/// Keys that gave up on a name don't wait for it again, and wait for any other: a policy keeps a
/// name for as long as the person would call it the same wait (an app that reads no presses is one
/// wait, however many presses it is sent) and gives the next wait another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyboardWait(pub u64);

/// Decides placement, initial size and focus for windows.
pub trait WindowPolicy {
    /// The size a new toplevel is configured to before its first buffer, or `None` to let the
    /// client choose.
    fn initial_size(&mut self, window: &WindowInfo, outputs: &[LayoutRect]) -> Option<(i32, i32)>;

    /// Where a toplevel of `size` goes in the logical layout when it first shows a buffer.
    fn place(
        &mut self,
        window: &WindowInfo,
        size: (i32, i32),
        outputs: &[LayoutRect],
    ) -> LayoutPoint;

    /// Lay every mapped window out again (`windows` bottom first, with their current rectangles)
    /// after one mapped or went away, or the outputs changed. `None` leaves every window where it
    /// is.
    fn arrange(
        &mut self,
        _windows: &[(WindowInfo, LayoutRect)],
        _outputs: &[LayoutRect],
    ) -> Option<Vec<WindowPlacement>> {
        None
    }

    /// The outputs, each with the monitor on it: its identity from the
    /// display's EDID (make, model and serial), else its connector, which
    /// a layout follows between ports. `primary` names the monitor the
    /// person made primary, while it is lit; `None` while they named none,
    /// or the one they named is off or gone, and the first output stands
    /// in. Told when either changes, before the next placement.
    fn monitors(&mut self, _monitors: &[(LayoutRect, String)], _primary: Option<&str>) {}

    /// The pointer moved to `(x, y)` in the logical layout, wherever it went: over a window, a
    /// surface or nothing.
    fn pointer_moved(&mut self, _x: f64, _y: f64) {}

    /// A pointer button went down at `(x, y)` in the logical layout,
    /// wherever it went: over a window, a surface or nothing, and
    /// whether or not one of them takes it.
    fn pointer_pressed(&mut self, _x: f64, _y: f64) {}

    /// A finger touched down at `(x, y)` in the logical layout, over anything. Asked at the touch's
    /// begin: return whether the desktop takes the contact, so nothing under it does. A taken
    /// contact's motion and lift come here too, their answer ignored.
    fn touch(&mut self, _touch: TouchSample) -> bool {
        false
    }

    /// A window asked its size of ([`Self::initial_size`]) went away before it showed a buffer, so
    /// it never maps: whatever place it was given goes.
    fn withdrawn(&mut self, _window: &WindowInfo) {}

    /// Whether `window` floats over the shell as a card an app draws: framed square, in front of the
    /// windows, and taking no focus.
    fn overlay(&self, _window: &WindowInfo) -> bool {
        false
    }

    /// Whether a window takes keyboard focus when it first shows.
    fn focus_on_map(&mut self, _window: &WindowInfo) -> bool {
        true
    }

    /// What the keyboard waits for, if anything: a window that has not shown yet, at whose place
    /// the person looks, and which will take the keyboard as it shows. Their keys wait for it in
    /// order ([`crate::awaited_keys`]) until this says no more, named so keys that gave up on it
    /// are told from keys for the next ([`KeyboardWait`]). By default nothing waits.
    fn keyboard_awaits_window(&mut self) -> Option<KeyboardWait> {
        None
    }

    /// Whether only a key from this device may use the window's clipboard.
    /// Remote typing still reaches the window.
    fn local_clipboard(&self, _window: &WindowInfo) -> bool {
        false
    }

    /// Whether pressing a pointer button on a window focuses and raises it.
    fn focus_on_click(&mut self, _window: &WindowInfo) -> bool {
        true
    }

    /// A touchpad gesture of three or more fingers, which belongs to the desktop (workspaces,
    /// strips, the overview; [`crate::gestures`] turns the stream into those actions). Asked at the
    /// gesture's begin: return whether the desktop takes it. A taken gesture's updates and end come
    /// here too, their answer ignored; one not taken goes to the client under the pointer, as
    /// gestures of one or two fingers always do.
    fn gesture(&mut self, _gesture: &GestureEvent) -> bool {
        false
    }

    /// A switch changed state: the lid closed or opened, a convertible folded into or out of tablet
    /// shape.
    fn switch(&mut self, _switch: Switch, _on: bool) {}

    /// A window asked to be moved, resized, maximized, made fullscreen or minimized. Return `true`
    /// to have the compositor do what a floating window manager does (a pointer grab; covering the
    /// output and restoring), `false` when the policy answers it itself (through
    /// [`WindowPolicy::arrange`], which is asked next). By default every request but minimizing,
    /// which needs somewhere to bring the window back from, is granted.
    fn request(&mut self, _window: &WindowInfo, request: &WindowRequest) -> bool {
        !matches!(request, WindowRequest::Minimize)
    }

    /// The window the policy brought forward itself (a person switching windows from the desktop's
    /// own controls), asked after every placement: the compositor gives it the keyboard. `None`
    /// leaves focus where it is.
    fn focused(&mut self) -> Option<u64> {
        None
    }

    /// `window` asked for the keyboard (an xdg-activation request). `fresh` is whether its token is
    /// recent enough to come from what the person just did. Whether it gets the keyboard; a window
    /// refused is one waiting for the person, which a policy shows where they look.
    fn activate(&mut self, _window: &WindowInfo, fresh: bool) -> bool {
        fresh
    }

    /// The windows a person closed through the policy's own controls since it was last asked: the
    /// compositor asks each client to close them.
    fn take_close_requests(&mut self) -> Vec<u64> {
        Vec::new()
    }
}

/// Floating windows centred on the first output, each focused as it maps and on click.
#[derive(Clone, Copy, Debug, Default)]
pub struct StackPolicy;

impl WindowPolicy for StackPolicy {
    fn initial_size(
        &mut self,
        _window: &WindowInfo,
        _outputs: &[LayoutRect],
    ) -> Option<(i32, i32)> {
        None
    }

    fn place(
        &mut self,
        _window: &WindowInfo,
        size: (i32, i32),
        outputs: &[LayoutRect],
    ) -> LayoutPoint {
        let Some(output) = outputs.first() else {
            return Point::from((0, 0));
        };
        let x = output
            .loc
            .x
            .saturating_add(output.size.w.saturating_sub(size.0).max(0) / 2);
        let y = output
            .loc
            .y
            .saturating_add(output.size.h.saturating_sub(size.1).max(0) / 2);
        Point::from((x, y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::utils::Size;

    #[test]
    fn stack_policy_centres_on_the_first_output_and_clamps_oversized_windows() {
        let outputs = [
            Rectangle::new(Point::from((100, 0)), Size::from((800, 600))),
            Rectangle::new(Point::from((900, 0)), Size::from((800, 600))),
        ];
        let window = WindowInfo::default();
        assert_eq!(
            StackPolicy.place(&window, (200, 100), &outputs),
            Point::from((400, 250))
        );
        assert_eq!(
            StackPolicy.place(&window, (2000, 2000), &outputs),
            Point::from((100, 0))
        );
        assert_eq!(
            StackPolicy.place(&window, (10, 10), &[]),
            Point::from((0, 0))
        );
    }
}
