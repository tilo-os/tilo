//! What a shell reads of the session and asks it: the resources the session publishes, and the
//! screen's edges — the same everywhere, so a shell written once runs on each. A shell's views
//! read the session's readings and ask it for the rest through [`Ask`]s on the action API.

use std::collections::BTreeMap;

/// The origin the session's resources come from: the first part of their kinds.
pub const ORIGIN: &str = "session";
/// The resource the person's layout is published on: what a composed view's open becomes a
/// place on (`place`).
pub use crate::layout::RESOURCE as LAYOUT_RESOURCE;
/// The resource the session's chrome actions are published on.
pub use tilo_desktop_search::CHROME_RESOURCE;

/// What stands over the windows, and in what order, in the session's catalogue: the surface stack.
pub const OVERLAYS: &str = "desktop:overlays";
/// The surface the shell says it shows while the keys a held Super reaches stand over the windows.
/// It is a picture, not a surface: it stands over the windows but takes no key and no pointer, so
/// every chord still runs while it shows.
pub const PEEK_SURFACE: &str = "peek";
/// The resource the session publishes of its displays.
pub const DISPLAYS_RESOURCE: &str = "session:displays";
/// The resource the session publishes per part: the display that part draws on. Each part's own
/// reading (its view runs on that part's runtime), so what a shell draws is its display's.
pub const SCREEN_RESOURCE: &str = "session:screen";

/// The room the shell's own chrome leaves on each part: the display less the band the bar and
/// the dock hug, measured from the frame the part's style laid out (`device.room`). Each part's
/// own reading, like its display.
pub const ROOM_RESOURCE: &str = "session:room";

/// The shell's own record: the package's named root `shell` (`root shell: Shell`), reached in
/// its views as `shell`.
pub const SHELL_RECORD: &str = "shell";

/// The package id of the shell a device installs, and the one this build's fallback copy is.
pub const SHELL_APP: &str = "so.tilo.shell";

/// The layout's readings: what the person arranged.
pub use crate::layout::{
    LayoutDisplayReading, LayoutPersonReading, LayoutPlaceReading, LayoutQueryReading,
    LayoutReading, LayoutRecentReading, LayoutRefReading, LayoutRowReading, LayoutStripReading,
    LayoutWorkspaceReading,
};

/// What a shell asked of the session: an invocation on the action API, its arguments as any caller's
/// reach it (a list as a list, a map as an object).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub resource: String,
    pub action: String,
    pub arguments: BTreeMap<String, serde_json::Value>,
    /// The resource the invocation is made from, when it is made from one.
    pub from: Option<ui::tilo_actions::params::MadeFrom>,
}

/// How far from an output's edge the pointer resting there counts as at it: a bar or dock
/// pinned to a hiding edge is reached for by coming within this of that edge. The reach pad
/// the shell's own widgets use, so a glove and a mouse reach the same distance.
#[must_use]
pub fn reach_pad() -> f64 {
    f64::from(tilo_ui_base::tokens::Spacing::BASE.s2)
}

/// A window as the compositor shows it, for what the chrome needs of it: where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl WindowRect {
    fn covers(&self, edge_top: bool, band: f64, outputs: (i32, i32, u32, u32)) -> bool {
        let (x0, _, width, height) = outputs;
        let (left, right) = (f64::from(x0), f64::from(x0) + f64::from(width));
        let horizontal = self.x < right && self.x + self.width > left;
        if !horizontal {
            return false;
        }
        if edge_top {
            // A window reaching into the top band covers a bar there.
            let top = f64::from(outputs.1);
            self.y < top + band && self.y + self.height > top
        } else {
            // A window reaching into the bottom band covers a dock there.
            let bottom = f64::from(outputs.1) + f64::from(height);
            self.y < bottom && self.y + self.height > bottom - band
        }
    }

    fn covers_side(&self, edge_left: bool, band: f64, outputs: (i32, i32, u32, u32)) -> bool {
        let (x0, y0, width, height) = outputs;
        let (top, bottom) = (f64::from(y0), f64::from(y0) + f64::from(height));
        let vertical = self.y < bottom && self.y + self.height > top;
        if !vertical {
            return false;
        }
        if edge_left {
            let left = f64::from(x0);
            self.x < left + band && self.x + self.width > left
        } else {
            let right = f64::from(x0) + f64::from(width);
            self.x < right && self.x + self.width > right - band
        }
    }
}

/// What the screen says of the edges a bar or dock that shows only sometimes rides: whether
/// the pointer is at each edge, and whether a window stands where a bar or dock there would.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each edge's own facts, read one at a time"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenEdges {
    pub bar_reached: bool,
    pub bar_covered: bool,
    pub dock_reached: bool,
    pub dock_covered: bool,
    pub left_reached: bool,
    pub left_covered: bool,
    pub right_reached: bool,
    pub right_covered: bool,
}

/// What a screen says of its edges: the pointer at `pointer` and the windows `windows`, over
/// `outputs` (their bounding box, `(x, y, w, h)`), for a bar of `bar_band` and a dock of
/// `dock_band` logical pixels: each size is the person's own. The pointer is at an edge when it
/// rests within [`reach_pad`] of any output edge there, or over the band a shown bar or dock
/// would take.
#[must_use]
pub fn screen_edges(
    outputs: (i32, i32, u32, u32),
    (bar_band, dock_band): (f64, f64),
    pointer: (f64, f64),
    windows: &[WindowRect],
) -> ScreenEdges {
    let (x0, y0, width, height) = outputs;
    let (x, y) = pointer;
    let (left, right) = (f64::from(x0), f64::from(x0) + f64::from(width));
    let (top, bottom) = (f64::from(y0), f64::from(y0) + f64::from(height));
    let over_x = x >= left && x < right;
    let over_y = y >= top && y < bottom;
    let pad = reach_pad();
    let at_top = over_x && y >= top - pad && y <= top + pad;
    let at_bottom = over_x && y <= bottom + pad && y >= bottom - pad;
    let at_left = over_y && x >= left - pad && x <= left + pad;
    let at_right = over_y && x <= right + pad && x >= right - pad;
    ScreenEdges {
        // A bar reached for is reached at its own edge, or by the pointer coming to rest on
        // the band it shows in.
        bar_reached: at_top || (over_x && y >= top - pad && y <= top + bar_band),
        dock_reached: at_bottom || (over_x && y <= bottom + pad && y >= bottom - dock_band),
        bar_covered: windows.iter().any(|w| w.covers(true, bar_band, outputs)),
        dock_covered: windows.iter().any(|w| w.covers(false, dock_band, outputs)),
        left_reached: at_left || (over_y && x >= left - pad && x <= left + dock_band),
        left_covered: windows
            .iter()
            .any(|w| w.covers_side(true, dock_band, outputs)),
        right_reached: at_right || (over_y && x <= right + pad && x >= right - dock_band),
        right_covered: windows
            .iter()
            .any(|w| w.covers_side(false, dock_band, outputs)),
    }
}
