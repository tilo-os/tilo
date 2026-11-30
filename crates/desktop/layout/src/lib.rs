//! A workspace's layout and the one way it changes: a [`LayoutAction`], made by [`apply`].
//!
//! The device's daemon applies an action to the layout document as the authority on it, and to the
//! person's own view of it where the action brings a window in front ([`apply_to_document`]); the person's shell applies the same action to the layout it shows at
//! once, for a drag and anything else that answers under the person's hand, and the layout the
//! document then holds settles it. Both go through [`apply`], so the two never disagree on what an
//! action does.

mod asked;
mod document;
mod tree;
mod window;

#[cfg(test)]
mod tests;

pub use asked::place_asked;
pub use document::{NotApplied, Written, apply_to_document, written_view};
pub use tree::{clamp_coord, clamp_side, locate};

use tilo_desktop_model::ownership::OpenedBy;
use tilo_desktop_model::{FloatPlace, Layout, TabId, WorkspaceId};

/// The operation type every layout action carries.
pub const OPERATION: &str = "tilo.shell.layout";

/// The size a place made from a resource takes on the canvas when the caller names none: the framed
/// canvas's window, in canvas pixels.
pub const DEFAULT_WIDTH: i64 = 720;
/// See [`DEFAULT_WIDTH`].
pub const DEFAULT_HEIGHT: i64 = 520;

/// A layout action: one change of a workspace's layout. The person's shell, the device's daemon,
/// an agent, the CLI and the tl shell all name changes of the layout by it, and [`apply`] is the one
/// function that makes them.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum LayoutAction {
    /// Move the place `place` into the row `row` , before the place `before` or last. A `strip`
    /// names a strip it becomes a tab of, in front, instead of the place's own strip: how a person,
    /// an agent and the REPL open something beside what they are in, and how a drag from a tab or a
    /// window bar lands on another strip (shell.md §2). A strip already the place's own is nothing
    /// to move.
    Move {
        place: u64,
        row: u64,
        #[serde(default)]
        before: Option<u64>,
        /// The strip it becomes a tab of; its own when left out.
        #[serde(default)]
        strip: Option<u64>,
        /// Whether it stands as a window of its own at that place, before the window holding
        /// `before` (or at the row's end), its other tabs left behind where they were: what a
        /// place let go in the gap between two windows does. Joined with the place's own window
        /// when left out.
        #[serde(default)]
        window: Option<bool>,
    },
    /// Resize the strip `strip` to `permille` of its row's width.
    Resize { strip: u64, permille: u32 },
    /// Maximize the strip `strip` (`maximized`), so it stands alone and fills the shell, or
    /// restore it beside its row's other windows.
    Maximize { strip: u64, maximized: bool },
    /// Close the place `place` ; its window goes with it.
    Close { place: u64 },
    /// Bring the place `place` in front of the strip it stands in, as choosing its tab does.
    Activate { place: u64 },
    /// Pin the place `place` (`pinned`), so an agent's layout leaves it alone (shell.md §5),
    /// or unpin it.
    Pin { place: u64, pinned: bool },
    /// Stand the place `place` at `(x, y)` canvas pixels, keeping every other place where it is:
    /// what a drag that let a place go on the canvas runs (`canvas.md` §6, "moving a window is one
    /// layout action", shell.md §2 `move`). The place's strip takes the point; nothing else
    /// changes. Appended last: existing encodings are unchanged.
    Position { place: u64, x: i64, y: i64 },
    /// Stand the resource `resource` on the canvas as its view `view`
    /// (empty for its primary published view), at `(x, y)` canvas pixels.
    /// The place is the new entry `place`, alone in its own strip `strip`,
    /// in the row `row`; `shows` is the resource's app, resolved here and
    /// never passed in (shell.md §8: showing something is an action on the
    /// layout, not on the resource).
    Place {
        workspace: WorkspaceId,
        row: u64,
        strip: u64,
        place: u64,
        resource: String,
        #[serde(default)]
        view: String,
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        /// Float the place above the workspace's windows at `float` , instead of setting it on the
        /// canvas: how a conversation popped out of its app opens, its draft and scroll kept in the
        /// window it already was. Left out, the place stands on the canvas as it always did.
        #[serde(default)]
        float: Option<FloatPlace>,
        /// `height` is the most it takes: what it shows hugs what it holds up to it
        /// (`CanvasPlace::hugs`, canvas.md §7) — a place put with no size of its own, by a click
        /// or by an agent beside its turn. A height of zero or less hugs up to a window's too.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hugs: bool,
    },
    /// Text typed on the canvas: the top result of the system's `find` stands there as its primary
    /// view (or `view` ). The session resolves it into a [`Place`] when the search answers, so
    /// the record only ever holds what was placed, never the words it was found by. A `strip` names
    /// the strip the found resource joins as a tab, in front, instead of a strip of its own: how a
    /// person opens a found thing beside what they are in (shell.md §2, §3), as pressing a
    /// reference does. The search is asked off the pass that invoked this — its sources may read a
    /// disk, a mailbox or a service — so the place stands on a later pass, never a frame's cost.
    PlaceFound {
        text: String,
        #[serde(default)]
        view: String,
        #[serde(default)]
        strip: Option<u64>,
        #[serde(default)]
        x: i64,
        #[serde(default)]
        y: i64,
        /// The size of the rectangle the person dragged, zero for a click: what is found is laid
        /// out to it.
        #[serde(default)]
        width: i64,
        #[serde(default)]
        height: i64,
        /// The part of the canvas the person saw when they pointed, in canvas pixels (zero size
        /// when the caller names none): an answer's views stand in free room inside it.
        #[serde(default)]
        seen_x: i64,
        #[serde(default)]
        seen_y: i64,
        #[serde(default)]
        seen_width: i64,
        #[serde(default)]
        seen_height: i64,
    },
    /// Float the place `place` above its workspace's windows at `float`:
    /// every member sees it there, and the strip it stands in is untouched,
    /// so snapping it back puts it exactly where it was. Appended last: an
    /// action already written names a variant by its own name, and none of
    /// them changed.
    Float { place: u64, float: FloatPlace },
    /// Snap the floating place `place` back among its workspace's windows.
    /// A `row` names the row it goes into, before the place `before` or last,
    /// as a drag into a gap does; left out, it returns to its own strip.
    /// Appended last.
    Snap {
        place: u64,
        #[serde(default)]
        row: Option<u64>,
        #[serde(default)]
        before: Option<u64>,
    },
    /// The system's `open` (`docs/designs/app-language/one-app-model.md` §3): the resource
    /// `resource` placed with its view `view` (empty for its primary one) beside the place showing
    /// `beside` — the turn that asked, by the address of its message — or beside the place in
    /// front when it names none. A resource already open is brought forward instead. The action API
    /// resolves it into the `Place` (or `Activate`) it makes before the step is recorded, so the
    /// record holds ids. Appended last.
    Open {
        resource: String,
        #[serde(default)]
        view: String,
        #[serde(default)]
        beside: String,
    },
    /// A place shows another resource: the place keeping its id, its strip and its place on the
    /// canvas, and the window it is now showing `resource` through `view` (empty for the
    /// resource's primary one). This is the one step an answered canvas query takes
    /// (shell.md §8, "Finding what to place"): the place the query stood in re-points at the
    /// channel it found, so the person's place is the same place, and Undo puts the query back.
    /// A resource a place cannot show refuses. Appended last.
    Show {
        place: u64,
        resource: String,
        #[serde(default)]
        view: String,
    },
    /// Ask the app the query `place` shows again for what the person typed: the query goes back to
    /// searching and the app's search action runs once more. Resolved where the app's action is
    /// ([`LayoutActions`]), never in the record: the record holds no running query. Appended last.
    RetryQuery { place: u64 },
    /// Give the place `place` the size `width` × `height` canvas pixels, its corner where it
    /// stands and every other place where it is: what dragging a place's edge or corner on the
    /// canvas runs (`canvas.md` §2). Appended last.
    Size { place: u64, width: i64, height: i64 },
    /// Report that the hugging place `place` is drawn `height` canvas pixels tall now: what its
    /// canvas sees of what it shows, up to the place's own height. View state, never an
    /// arranging step: it is kept as nobody's change of the layout, and the free area beside
    /// a place checks what it takes on the canvas by it (`CanvasPlace::occupied`, canvas.md §1,
    /// §7). Appended last.
    Drawn { place: u64, height: i64 },
    /// Remove the empty row `row` (a strip in a shell's bar) from its workspace, as the strip's own
    /// menu does. A row that holds a window, or a workspace's only row, refuses: the windows go
    /// first, and every workspace keeps a place to work. Appended last.
    RemoveRow { row: u64 },
    /// Open a window of the app `app` titled `title` on the layout, showing its record `record`
    /// (empty for the app's own), as its author's: beside the window in front, in the first
    /// workspace, its ids in the author's own share of the id space. A record a window shows
    /// already, or an app whose window is still opening on its own record, is left where it is:
    /// no change. `opened_by` names the agent run that opened it for the author. Appended last.
    OpenWindow {
        app: String,
        title: String,
        #[serde(default)]
        record: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opened_by: Option<OpenedBy>,
    },
}

impl LayoutAction {
    /// The action as an operation's payload decodes, when it is one.
    #[must_use]
    pub fn decode(type_id: &str, payload: &[u8]) -> Option<Self> {
        tilo_failure::ignored!(
            "an operation of another type, or one that does not read back, is not this action",
            (type_id == OPERATION)
                .then(|| serde_json::from_slice(payload).ok())
                .flatten()
        )
    }

    /// The verb the action is, as its step names it.
    #[must_use]
    pub const fn verb(&self) -> &'static str {
        match self {
            Self::Move { .. } => "move",
            Self::Resize { .. } => "resize",
            Self::Maximize { .. } => "maximize-strip",
            Self::Close { .. } => "close",
            Self::Activate { .. } => "activate",
            Self::Pin { .. } => "pin",
            Self::Position { .. } => "position",
            Self::Size { .. } => "size",
            Self::Drawn { .. } => "drawn",
            Self::RemoveRow { .. } => "drop-row",
            Self::Place { .. } | Self::PlaceFound { .. } => "place",
            Self::Open { .. } => "open",
            Self::Float { .. } => "float",
            Self::Snap { .. } => "snap-back",
            Self::Show { .. } => "show",
            Self::RetryQuery { .. } => "retry",
            Self::OpenWindow { .. } => "open-window",
        }
    }

    /// The window the action names by its key, when it names one already on the layout: what an
    /// action that finds it gone leaves as it is, when it comes from somewhere that saw the layout
    /// a moment ago.
    #[must_use]
    pub const fn window(&self) -> Option<TabId> {
        match self {
            Self::Move { place, .. }
            | Self::Close { place }
            | Self::Activate { place }
            | Self::Pin { place, .. }
            | Self::Position { place, .. }
            | Self::Float { place, .. }
            | Self::Snap { place, .. }
            | Self::Show { place, .. }
            | Self::RetryQuery { place }
            | Self::Size { place, .. }
            | Self::Drawn { place, .. } => Some(*place),
            Self::Resize { .. }
            | Self::Maximize { .. }
            | Self::Place { .. }
            | Self::PlaceFound { .. }
            | Self::Open { .. }
            | Self::RemoveRow { .. }
            | Self::OpenWindow { .. } => None,
        }
    }
}

/// How a resource a place shows is shown: the app publishing it, what the resource is called, what
/// the place is titled through the view it is shown through, and that view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    /// The app that publishes the resource, by its canonical id.
    pub app: String,
    /// The resource's label, as its window is shown under.
    pub label: String,
    /// What the place is titled, through [`Self::view`].
    pub title: String,
    /// The view the place shows the resource through; empty for the app's own default.
    pub view: String,
}

/// How the resource a caller names (`resource`) is shown through the view it asks for (`view`,
/// empty for its primary one), as what is published now says: `None` when nothing published is
/// that resource.
pub type Shows<'a> = &'a dyn Fn(&str, &str) -> Option<Shown>;

/// What an action is applied with, besides the layout.
#[derive(Clone, Copy)]
pub struct Applying<'a> {
    /// Whether the person whose layout it is asked for it: an agent's move leaves a place the
    /// person pinned where it is, and a place an agent puts beside its turn leaves the keyboard
    /// where the person has it.
    pub by_the_person: bool,
    /// Who the change is made as: the share of the id space a window it opens takes its ids from.
    pub author: &'a str,
    /// How a resource a place is put on is shown.
    pub shows: Shows<'a>,
    /// The record each window shows, by its key, as the layout notes them.
    pub records: &'a [(TabId, String)],
}

/// What [`apply`] changed besides the windows' arrangement: what the layout notes of its windows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Whether the layout changed at all.
    pub changed: bool,
    /// The windows that show the records they name from now on.
    pub shows: Vec<(TabId, String)>,
    /// The window the action opened.
    pub opened: Option<TabId>,
    /// The window the action closed: what the layout noted of it goes with it.
    pub closed: Option<TabId>,
    /// The window the action brings in front for the person who asked: which window a person
    /// looks at is theirs, kept in their own view of the layout, never in the layout the
    /// workspace shares.
    pub front: Option<TabId>,
}

/// Make `action` one change of `tree`, applied with `applying`: what it changed.
///
/// # Errors
/// Why `action` names something the layout does not hold, or asks for what it may not do.
pub fn apply(
    tree: &mut Layout,
    action: &LayoutAction,
    applying: &Applying<'_>,
) -> Result<Applied, String> {
    tree::change(tree, action, applying)
}

/// The size a place asked for at `width` by `height` takes on the canvas, and whether it hugs what
/// it shows. A place asked to hug (`hugs`: one put with no size of its own, at a click or beside an
/// agent's turn) takes `height` as the most it takes, and one asked with no height a window's;
/// what it shows hugs what it holds up to it (`CanvasPlace::hugs`, canvas.md §7): the free space
/// it is given is that most.
#[must_use]
pub fn canvas_size(width: i64, height: i64, hugs: bool) -> (u32, u32, bool) {
    let hugs = hugs || height <= 0;
    let height = if height <= 0 { DEFAULT_HEIGHT } else { height };
    (clamp_side(width), clamp_side(height), hugs)
}
