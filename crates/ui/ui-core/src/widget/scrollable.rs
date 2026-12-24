use std::cell::Cell;
use std::rc::Rc;
use tilo_process_services::time::{Duration, Instant};
use tilo_ui_base::num::f32_of_f64;
use tilo_ui_base::{widget::AppModel, widget::ModelPath};

use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::scroll::scrollbar::Scrollbar;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::{widget::Element, widget::ScrollAxis, widget::Widget};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::BlendMode;
use winit::event::{ElementState, MouseButton, WindowEvent};

#[path = "scrollable_bars.rs"]
mod bars;
#[path = "scrollable_input.rs"]
mod input;
#[path = "scrollable_snap.rs"]
mod snap;

/// Remove only the scroller's ink at an overflowing edge. The caller
/// keeps the rows in a layer so glass and tinted grounds remain intact.
pub(super) fn mask_edge(
    scene: &mut Scene,
    transform: Affine,
    band: Rect,
    edge: tilo_ui_base::surface::ContentEdge,
    theme: &Theme,
) {
    use vello::peniko::{Compose, Fill, Mix};
    scene.push_layer(
        Fill::NonZero,
        BlendMode::new(Mix::Normal, Compose::DestOut),
        1.0,
        transform,
        &band,
    );
    tilo_ui_base::surface::paint_content_edge_fade(
        scene,
        transform,
        band,
        edge,
        theme.tokens.colors.surfaces.content,
    );
    scene.pop_layer();
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CursorMoveOutcome {
    /// The child still needs this move to update its hover state.
    Forward,
    /// The move was consumed by an active scrollbar drag.
    DragConsumed,
    /// The same position was already routed and nothing moved underneath it.
    Coalesced,
}

/// The thumb and its margins before a theme is known (`metrics.scroll_thumb`
/// and `(metrics.scrollbar_gutter - scroll_thumb) / 2` at 1x).
const BAR_THICKNESS: f64 = 8.0;
const BAR_MARGIN: f64 = 4.0;
const MIN_THUMB_LEN: f64 = tilo_ui_base::scroll::scrollbar::MIN_THUMB_LEN;
/// Content must exceed the viewport by more than this (logical px) before
/// its scrollbar is shown.
const FIT_EPS: f32 = 0.5;
const STRIP_FIT_EPS: f32 = 1.0;
/// How far the bar's grab/reveal zone extends past its track, so the thin
/// thumb stays grabbable near the edge.
const HOVER_EXPAND: f64 = 6.0;
const LINE_STEP: f32 = 48.0;
#[allow(
    clippy::cast_possible_truncation,
    reason = "PAGE_FRACTION is a fixed 0..1 fraction; narrowing to f32 loses only unused precision"
)]
const PAGE_FRACTION: f32 = tilo_ui_base::widget::PAGE_FRACTION as f32;
const HOLD_INITIAL_MS: u64 = 300;
const HOLD_REPEAT_MS: u64 = 55;

/// `Instant + Duration` can panic on overflow; the fallback (keep `from`
/// unchanged) is unreachable outside decades of continuous uptime and just
/// means the deadline fires on the very next tick instead.
fn deadline_after(from: Instant, ms: u64) -> Instant {
    from.checked_add(Duration::from_millis(ms)).unwrap_or(from)
}

/// A track click-and-hold in progress: the bar keeps paging toward the
/// press point until released or the thumb reaches the click.
#[derive(Clone, Copy, Debug)]
struct TrackHold {
    vertical: bool,
    /// `+1` toward the end, `-1` toward the start.
    dir: f64,
    /// The press point; paging stops once the thumb reaches it.
    anchor: Point,
    next_at: Instant,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent, orthogonal flag (fade state, drag state, layout mode, ...); they aren't a combinatorial state machine, so folding them into an enum/bitflags type would only obscure the field names at each call site"
)]
pub struct Scrollable {
    axis: ScrollAxis,
    reveal_focus: bool,
    last_focus_path: Option<Vec<usize>>,
    /// The descendant (by its id) to show at the next layout that places it
    /// ([`Self::reveal_on_layout`]).
    reveal_id: Option<String>,
    offset_x: f32,
    offset_y: f32,
    content_w: f32,
    content_h: f32,
    /// How far below the content's top its deepest widget reached when the
    /// layout last solved it (`layout::max_edges`), kept while it
    /// only moves.
    walked_h: f32,
    /// How far past the content's start its furthest widget reached, when the view scrolls
    /// sideways: taffy's `content_size` can stop at the box a wrapper was laid out in while the
    /// boxes inside it run on.
    walked_w: f32,
    viewport_w: f32,
    viewport_h: f32,
    /// The glide after a flick: the lists' decay
    /// ([`tilo_ui_base::virtual_viewport::glide_step`]), in whole device pixels so
    /// a host that copies what a scroll keeps on screen copies every frame
    /// of it.
    glide: tilo_ui_base::virtual_viewport::ScrollGlide,
    /// The motion toward what [`Self::scroll_into_view`] was asked to show.
    scroll_to: tilo_ui_base::motion::ScrollTo,
    /// The name of the descendant to keep in view (`Widget::kept_in_view`), and the name it
    /// last brought into view: a change of the kept one glides to it, at the pace
    /// [`tilo_ui_base::motion::ScrollTo`] sets from the person's recent input, and what stays the same
    /// leaves where the person put it.
    keep: Option<String>,
    /// The descendant that named itself the one to keep in view last, by its place in the tree:
    /// a different widget naming it (the front strip changing) is what brings it into view, so a
    /// person panning the row between changes keeps where they put it.
    kept: Option<usize>,
    /// How often the view has asked for the one it keeps: each new ask shows it again, though
    /// its name is the same and the person scrolled away from it.
    keep_asks: i64,
    /// Whether the place kept is a link's: shown once, never again though the widget naming it
    /// is built anew ([`Self::keep_in_view_once`]).
    keep_once: bool,
    /// Whether the place a link asked for was shown.
    landed: bool,
    /// Told once a link's place is shown ([`Self::when_shown`]), so the view that asked lets go of
    /// it.
    shown_event: tilo_ui_base::component::Event,
    /// Told the part of the content on screen when a frame shows another part
    /// ([`Self::set_on_in_view`]).
    on_in_view: Option<Box<dyn FnMut(Rect)>>,
    /// The part of the content last told as on screen.
    in_view_told: Option<Rect>,
    /// Device pixels per logical pixel on the display the last input came
    /// from: glides and jumps step in whole ones.
    device_scale: f64,
    /// The motion the theme allows, sampled by the latest draw.
    motion: tilo_ui_base::tokens::EffectiveMotion,
    /// The content's opacity in the latest draw: below 1 while it fades in
    /// after a long jump.
    fade_drawn: Cell<f32>,
    /// The content's opacity in the frame the host last presented.
    fade_shown: f32,
    /// Pins the outer viewport to an exact height instead of `percent(1.0)`,
    /// which resolves against nothing (viewport collapses to zero) when the
    /// parent has no definite height. See [`Scrollable::fill_parent_height`]
    /// for the flex-grow alternative.
    fixed_height: Option<f32>,
    /// Lets a document-size viewport shrink to its content while still
    /// becoming scrollable before it crowds its parent. This is deliberately
    /// distinct from `fixed_height`: dialogs often have short and long pages
    /// in one flow and should not reserve a large empty viewport for the
    /// short page.
    max_height: Option<f32>,
    height_limit_dirty: bool,
    /// Absorbs the parent's remaining flex height instead of claiming
    /// `percent(1.0)`. `fixed_height` wins if both are set.
    fill_parent_height: bool,
    /// The content is wrapped to fill at least the viewport
    /// ([`Self::with_content_min_viewport_height`]).
    content_fills_viewport: bool,
    /// The content is at least as wide as the viewport while it only scrolls
    /// sideways ([`Self::with_content_min_viewport_width`]).
    content_fills_viewport_width: bool,
    /// The content stands in the middle of the view when it is shorter than it, and at its top
    /// when it is taller ([`Self::centred`]).
    centre: bool,
    child: Option<Element>,
    /// A content shown in place of another since the host last read it
    /// ([`Self::replace_child`]): described.
    structure: tilo_ui_base::widget::StructureChange,
    /// Retained Taffy identity for `child`; refreshed with the layout tree so
    /// event and scroll-layout paths never allocate `taffy.children()`.
    child_node: Option<NodeId>,
    pub rect: Rect,
    /// True whenever `scroll_by`/`tick` actually moved `offset_*`; a wheel
    /// event that only mutates this touches no descendant. Cleared by
    /// `mark_drawn`.
    scroll_dirty: bool,
    /// The content moved since the layout pass last placed it: the paint
    /// half of a scroll is [`Self::scroll_dirty`], this is the layout half.
    scroll_unplaced: bool,
    show_scrollbar: bool,
    strip: bool,
    /// Magnified controls can extend across a strip's resting band.
    strip_span: Option<(f64, f64)>,
    /// Resting length and the part of the magnification placed before the pointer.
    strip_rest: f32,
    strip_balance: f64,
    strip_lift: f64,
    strip_shift: f64,
    /// Lets `MouseInput::Pressed` hit-test the thumb/track without a prior
    /// hover edge.
    last_cursor: Point,
    cursor_initialized: bool,
    content_hovered: bool,
    vbar: Scrollbar,
    hbar: Scrollbar,
    /// `true` (default): bar fades in on activity, out when idle. `false`:
    /// always full opacity ([`Scrollable::always_visible`]).
    overlay: bool,
    /// `None` until first woken, so a freshly-shown list has no bar until
    /// content overflows or the user interacts.
    last_activity: Option<Instant>,
    /// Pointer inside a bar's reveal zone: pins the overlay visible and
    /// expands the track chrome.
    pointer_near_bar: [bool; 2],
    reveals: [tilo_ui_base::scroll::scrollbar::ThumbReveal; 2],
    /// Rising-edge latch so the bar flashes into view the first frame its
    /// content overflows, then obeys the fade.
    was_overflowing: bool,
    focused: bool,
    hold: Option<TrackHold>,
    /// Visual-only dirty flag (bar fade/hover): triggers a redraw but,
    /// unlike [`Self::scroll_dirty`], no `apply_layout`.
    bar_dirty: bool,
    /// Whether the last scene painted the transient part of an overlay bar.
    /// This keeps one terminal frame alive to return to the resting state.
    bar_visible_last_draw: Cell<bool>,
    /// Set by the frame that finishes fading a bar, then
    /// consumed by `mark_drawn` after its track damage is submitted.
    terminal_bar_damage: Cell<bool>,
    /// Theme setting sampled by the latest draw. It prevents a reduced-motion
    /// bar (which intentionally remains visible) from requesting fade ticks.
    reduce_motion_active: bool,
    /// The content drew windows the last time it was drawn: a sideways scroll here moves the view
    /// along them, as the shell's control hints teach ([`crate::control_hints`]).
    holds_windows: bool,
    /// Release-velocity samples of the continuous (touchpad/touchscreen)
    /// gesture in progress; a fast lift turns into [`Self::fling`].
    kinetic: tilo_ui_base::virtual_viewport::KineticSampler,
    /// The give past the ends while fingers pull the content there, and its
    /// spring back once they let go ([`tilo_ui_base::motion::RubberBand`]).
    band: tilo_ui_base::motion::RubberBand,
    /// Survives this widget being dropped and rebuilt — needed by apps that
    /// recreate their whole widget subtree every frame. Every offset
    /// mutation writes back through `clamp`. See
    /// [`Scrollable::with_persisted_offset`].
    persisted_offset: Option<Rc<Cell<(f32, f32)>>>,
    /// The trailing gutter reserved for the vertical bar
    /// (`metrics.scrollbar_gutter`), resolved in `build_layout`.
    content_gutter: f32,
    /// Thumb thickness and the margin around it in the gutter, from the
    /// theme (`metrics.scroll_thumb`, `metrics.scrollbar_gutter`).
    bar_thickness: f64,
    bar_margin: f64,
    /// The rounded corners of the window this view sits in, learned where
    /// it last drew: its bars keep out of them.
    corners: tilo_ui_base::scroll::scrollbar::SurfaceCorners,
    /// Whether the content overflowed on the layout last applied, so the
    /// bar's gutter is reserved: vertical (trailing edge) and horizontal
    /// (bottom). Content that fits keeps the full width. What a layout pass
    /// decides lives in its tree (the view's padding); this is taken from the
    /// layout applied, for drawing.
    pub reserve_vertical: bool,
    /// The gutters each tree this layout solves found the content overflowing
    /// without ([`NeededGutters`]): kept until the layout is applied, so
    /// content that fits only beside its own bar does not drop the bar and
    /// overflow again, pass after pass. A retained tree is laid out again
    /// without being rebuilt, so applying the layout is what ends it.
    gutters_needed: Vec<NeededGutters>,
    /// Keep the themed trailing gutter even when vertical content fits.
    stable_vertical_gutter: bool,
    /// Let the bar stand over the content rather than take a gutter of its own: the content keeps
    /// the width its room gives it, and the thumb fades in over its trailing edge. A body that
    /// fills a panel reads with equal insets either way.
    reserve_horizontal: bool,
    /// See [`Scrollable::with_edge_fade`].
    edge_fade: bool,
    /// Reports the trailing gutter currently reserved, for a pinned footer
    /// that shares this scroller's measure.
    gutter_probe: Option<Rc<Cell<f32>>>,
    /// Reserved bottom gutter that is excluded from both painting and scroll
    /// metrics. Sticky-footer dialogs use this to end overflowing prose on a
    /// clean boundary instead of clipping half a text baseline against the
    /// footer.
    bottom_content_inset: f32,
    /// Stable semantic key for the scroll group. Without one the group's id
    /// follows its layout node, so no control inside it has a durable
    /// identity and none is published as an action resource.
    semantic_key: Option<String>,
    /// What a screen reader calls the scroll region. An overflowing region
    /// is a keyboard stop (Tab reaches it to scroll by keyboard), so one
    /// without a name is announced as an unnamed control.
    label: Option<String>,
    /// What the frame being drawn shows of the content, and what the last
    /// frame the host presented showed: a scroll between the two that moved
    /// nothing else is offered to the host as a copy
    /// ([`tilo_ui_base::scroll_copy::offer`]).
    shown: tilo_ui_base::scroll_copy::ShownFrames<Shown>,
    /// The layout scale the offset was last taken to ([`Scrollable::land_offsets`]),
    /// or `None` before the content was first placed.
    placed_scale: Option<f32>,
    /// See [`Scrollable::following_end`].
    follow_end: bool,
    /// What the content stands for ([`Scrollable::shows`]): the page a sidebar chose, the item a
    /// list opened.
    shows: Option<String>,
    /// The offsets along each axis the detents its content offers sit at
    /// ([`Widget::snap_points`]), in content coordinates and ascending: a
    /// board's gutters, a page each. Empty where the content offers none, and
    /// the view scrolls freely.
    snap_x: Vec<f32>,
    snap_y: Vec<f32>,
    /// The offset this view is a view of, when a host owns the scrolling (the shell's row of
    /// windows, whose pan the desktop presents): the drawn offset follows it by the shared
    /// motion, and a host that presents no pan leaves it `None` and the view scrolls itself.
    bound: Option<f32>,
    /// Where the offset the person's wheel or fingers ask for goes, back to the host that owns
    /// the scrolling.
    ask: Option<Rc<dyn Fn(f64)>>,
    /// When the person's wheel or fingers last moved the content: a hand's move is a request to
    /// the host, which presents the offset this view draws at.
    hand_at: Option<Instant>,
    /// The offset the person's hand began at, and how far it has asked the content to move since:
    /// what a move asks for is that start plus the whole travel, so a request never waits on the
    /// host's echo of the one before it.
    hand_base: Option<f32>,
    hand_delta: f32,
    /// The offset this view last asked its host for: where the hand's next window begins, whatever
    /// the host has echoed so far.
    last_asked: Option<f32>,
}

/// Where a frame shows the content: its offset, the clip it paints into,
/// the transform it is drawn with, and what paints over the content there
/// without moving with it (the bars' tracks, the edge fades' bands).
#[derive(Clone, Debug, PartialEq)]
struct Shown {
    offset: (f64, f64),
    clip: Rect,
    transform: Affine,
    overlays: Vec<Rect>,
}

impl tilo_ui_base::scroll_copy::Shown for Shown {
    fn scroll(&self) -> vello::kurbo::Vec2 {
        vello::kurbo::Vec2::new(self.offset.0, self.offset.1)
    }

    fn clip(&self) -> Rect {
        self.clip
    }

    fn transform(&self) -> Affine {
        self.transform
    }

    /// The content's own widgets say what changed in it.
    fn same_view(&self, _other: &Self) -> bool {
        true
    }

    fn overlays(&self, out: &mut Vec<Rect>) {
        out.extend(&self.overlays);
    }
}

impl Scrollable {
    /// Box this widget in the SDK so thin apps reuse its shared implementation.
    /// This keeps the widget's vtable instantiation out of the app.
    #[must_use]
    pub fn into_widget(self) -> Box<dyn tilo_ui_base::widget::Widget> {
        Box::new(self)
    }

    pub fn new(axis: ScrollAxis) -> Self {
        Self {
            axis,
            reveal_focus: false,
            last_focus_path: None,
            reveal_id: None,
            offset_x: 0.0,
            offset_y: 0.0,
            content_w: 0.0,
            content_h: 0.0,
            walked_h: 0.0,
            walked_w: 0.0,
            viewport_w: 0.0,
            viewport_h: 0.0,
            glide: tilo_ui_base::virtual_viewport::ScrollGlide::new(),
            scroll_to: tilo_ui_base::motion::ScrollTo::new(),
            keep: None,
            kept: None,
            keep_asks: 0,
            keep_once: false,
            landed: false,
            shown_event: tilo_ui_base::component::Event::None,
            on_in_view: None,
            in_view_told: None,
            device_scale: 1.0,
            motion: tilo_ui_base::tokens::EffectiveMotion::default(),
            fade_drawn: Cell::new(1.0),
            fade_shown: 1.0,
            fixed_height: None,
            max_height: None,
            fill_parent_height: false,
            content_fills_viewport: false,
            content_fills_viewport_width: false,
            centre: false,
            child: None,
            structure: tilo_ui_base::widget::StructureChange::None,
            child_node: None,
            rect: Rect::ZERO,
            scroll_dirty: false,
            scroll_unplaced: false,
            height_limit_dirty: false,
            show_scrollbar: true,
            strip: false,
            strip_span: None,
            strip_rest: 0.0,
            strip_balance: 0.5,
            strip_lift: 0.0,
            strip_shift: 0.0,
            last_cursor: Point::ZERO,
            cursor_initialized: false,
            content_hovered: false,
            vbar: Scrollbar::vertical(),
            hbar: Scrollbar::horizontal(),
            overlay: true,
            last_activity: None,
            pointer_near_bar: [false; 2],
            reveals: Default::default(),
            was_overflowing: false,
            focused: false,
            hold: None,
            bar_dirty: false,
            bar_visible_last_draw: Cell::new(false),
            terminal_bar_damage: Cell::new(false),
            reduce_motion_active: false,
            holds_windows: false,
            kinetic: tilo_ui_base::virtual_viewport::KineticSampler::new(),
            band: tilo_ui_base::motion::RubberBand::new(),
            persisted_offset: None,
            content_gutter: 0.0,
            bar_thickness: BAR_THICKNESS,
            bar_margin: BAR_MARGIN,
            corners: tilo_ui_base::scroll::scrollbar::SurfaceCorners::default(),
            reserve_vertical: false,
            gutters_needed: Vec::new(),
            stable_vertical_gutter: false,
            reserve_horizontal: false,
            edge_fade: false,
            gutter_probe: None,
            bottom_content_inset: 0.0,
            semantic_key: None,
            label: None,
            shown: tilo_ui_base::scroll_copy::ShownFrames::default(),
            placed_scale: None,
            follow_end: false,
            shows: None,
            snap_x: Vec::new(),
            snap_y: Vec::new(),
            bound: None,
            ask: None,
            hand_at: None,
            hand_base: None,
            hand_delta: 0.0,
            last_asked: None,
        }
    }
    pub fn new_vertical() -> Self {
        Self::new(ScrollAxis::Vertical)
    }
    pub fn new_horizontal() -> Self {
        Self::new(ScrollAxis::Horizontal)
    }
    /// Open at the end of the content and stay there while it grows, unless the person scrolled
    /// away from the end: a conversation's transcript, whose newest message is last.
    #[must_use]
    pub fn following_end(mut self) -> Self {
        self.follow_end = true;
        self
    }
    /// The content, to change it in place and keep the scroll position.
    pub fn child_mut(&mut self) -> Option<&mut Element> {
        self.child.as_mut()
    }
    #[must_use]
    pub fn with_child(mut self, c: Element) -> Self {
        self.child = Some(self.content(c));
        self
    }
    /// Show `c` instead of the content, which it returns, keeping the scroll position. A
    /// change the frame's damage describes: the new content draws itself whole, and the host
    /// repaints where the boxes it moved were and are.
    pub fn replace_child(&mut self, c: Element) -> Option<Element> {
        let c = self.content(c);
        self.structure = self
            .structure
            .join(tilo_ui_base::widget::StructureChange::Described);
        self.child.replace(c)
    }
    /// `c` as the child, in the wrapper that keeps it at least the viewport's height when the
    /// view asks for one.
    fn content(&self, c: Element) -> Element {
        // Vertical centering uses the child's measured height and align_self
        // below. A grid here would measure wrapped rows at their intrinsic
        // minimum width and can put the first control below the viewport.
        let centre_across = self.centre && self.axis_has_horizontal() && !self.horizontal_strip();
        if self.content_fills_viewport || centre_across {
            Box::new(ViewportContent::new(c).centred(self.centre))
        } else {
            c
        }
    }

    /// A single run of controls, such as a toolbar or dock.
    pub fn is_strip(&self) -> bool {
        self.strip
    }

    fn horizontal_strip(&self) -> bool {
        self.strip && self.axis_has_horizontal()
    }

    // A persistent or high-contrast track needs the full gutter. Leave
    // that room to the controls instead of doubling the reservation.
    fn balance_track(&self) -> bool {
        self.centre && self.horizontal_strip() && self.bar_margin == 0.0
    }

    /// Let auto-height content fill at least the measured viewport height,
    /// retaining its intrinsic height when it overflows. This does not change
    /// an explicitly sized child's authored height. Ordinary form fields stay
    /// content-sized unless their Scrollable opts in.
    ///
    /// Adds a presentational single-child wrapper to normal widget traversal;
    /// the content keeps its identity, focus and action bindings. Where the
    /// scroll view's height comes from its content rather than its parent,
    /// there is no viewport to fill and the content keeps its own height.
    #[must_use]
    pub fn with_content_min_viewport_height(mut self) -> Self {
        if !self.content_fills_viewport {
            if let Some(child) = self.child.take() {
                self.child = Some(Box::new(ViewportContent::new(child).centred(self.centre)));
            }
            self.content_fills_viewport = true;
        }
        self
    }

    /// Stand the content in the middle of the view when it fits in it: a prompt or an empty state
    /// whose few lines sit centred in the room, while content taller than the view starts at its
    /// top and scrolls as ever. A horizontal strip balances its compact
    /// track so its buttons stay level with controls beside the strip.
    #[must_use]
    pub fn centred(mut self, on: bool) -> Self {
        self.centre = on;
        self
    }

    /// Keep content that only scrolls sideways at least as wide as the
    /// viewport: a row whose children share its width by weight fills the
    /// view when they fit, and still grows past it, to scroll, when their
    /// own least widths need more room.
    #[must_use]
    pub fn with_content_min_viewport_width(mut self) -> Self {
        self.content_fills_viewport_width = true;
        self
    }

    /// Give the scroll group a stable semantic key, so the controls it
    /// scrolls keep durable identities and stay reachable as actions.
    #[must_use]
    pub fn with_semantic_key(mut self, key: impl Into<String>) -> Self {
        self.semantic_key = Some(key.into());
        self
    }

    /// Name the scroll region for assistive technology: what Tab announces
    /// when the region overflows and becomes a keyboard stop.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The bar still auto-hides per-axis whenever content fits regardless
    /// of this flag; `false` suppresses it unconditionally.
    #[must_use]
    pub fn with_scrollbar(mut self, show: bool) -> Self {
        self.show_scrollbar = show;
        self
    }

    /// Keep the themed vertical scrollbar gutter when content fits, so sibling
    /// pages use the same content width across an overflow transition. The
    /// scrollbar itself still appears only when scrolling is possible.
    #[must_use]
    pub fn with_stable_vertical_gutter(mut self) -> Self {
        self.stable_vertical_gutter = true;
        self
    }

    #[must_use]
    pub fn always_visible(mut self) -> Self {
        self.overlay = false;
        self
    }

    #[must_use]
    pub fn with_height(mut self, px: f32) -> Self {
        self.fixed_height = Some(px);
        self
    }

    /// Keep the viewport only as tall as its content up to `px`. Overflowing
    /// content remains scrollable, while a short page keeps an intrinsic,
    /// compact surface rather than a large empty pane.
    #[must_use]
    pub fn with_max_height(mut self, px: f32) -> Self {
        self.max_height = Some(px.max(0.0));
        self
    }

    /// Keep the viewport as tall as its content and let it shrink only when
    /// its parent runs out of room, so the content scrolls just in a window
    /// too short to show it. `with_max_height` without a number.
    #[must_use]
    pub fn fit_content_height(mut self) -> Self {
        self.max_height = Some(f32::INFINITY);
        self
    }

    /// Resize a content-sized viewport without replacing its child/editor.
    /// The shared measured solver updates the retained node's constraint.
    pub fn set_max_height(&mut self, px: f32) {
        let height = Some(px.max(0.0));
        if self.max_height != height {
            self.max_height = height;
            self.height_limit_dirty = true;
            self.scroll_dirty = true;
            self.scroll_unplaced = true;
        }
    }

    /// Whether its content is drawn taller or shorter than laid out while a band moves in it: a
    /// surface that fits its window to this view's content goes with it. The view's own box does
    /// not move, so this is not its [`Widget::disclosing`].
    #[must_use]
    pub fn content_disclosing(&self) -> Option<tilo_ui_base::widget::Disclosing> {
        self.child.as_ref().and_then(|child| child.disclosing())
    }

    /// Take the height the parent leaves: the rest of a column under a
    /// fixed bar, the whole of a grid row or a fixed-height container,
    /// including at the root of a window whose content has a max width.
    #[must_use]
    pub fn fill_parent_height(mut self) -> Self {
        self.fill_parent_height = true;
        self
    }

    /// Fade the content out at an edge while more of it can scroll in from
    /// there (`ui::surface::content_edge_fade` against the ground it is
    /// drawn on), so a cut-off line reads as "more below" rather than as
    /// clipped. Nothing fades at an edge the content has reached.
    #[must_use]
    pub fn with_edge_fade(mut self) -> Self {
        self.edge_fade = true;
        self
    }

    /// [`Self::with_cursor`] on a scroller that is already built.
    pub(crate) fn set_cursor(&mut self, cursor: Point) {
        self.last_cursor = cursor;
    }

    /// [`Self::with_semantic_key`] on a scroller that is already built.
    pub(crate) fn set_semantic_key(&mut self, key: impl Into<String>) {
        self.semantic_key = Some(key.into());
    }

    /// [`Self::with_persisted_offset`] on a scroller that is already built.
    pub(crate) fn set_persisted_offset(&mut self, cell: Rc<Cell<(f32, f32)>>) {
        let (x, y) = cell.get();
        self.offset_x = x;
        self.offset_y = y;
        self.persisted_offset = Some(cell);
    }

    /// Share the trailing gutter this scroller reserves for its bar (zero
    /// while the content fits) with a sibling laid out to the same measure.
    pub(crate) fn with_gutter_probe(mut self, probe: Rc<Cell<f32>>) -> Self {
        self.gutter_probe = Some(probe);
        self
    }

    /// The seeded offset is clamped to the content and viewport the first
    /// layout resolves, before the content is placed, so a restored offset
    /// past the end of shorter content never shows a blank frame.
    #[must_use]
    pub fn with_persisted_offset(mut self, cell: Rc<Cell<(f32, f32)>>) -> Self {
        let (x, y) = cell.get();
        self.offset_x = x;
        self.offset_y = y;
        self.persisted_offset = Some(cell);
        self
    }

    /// Seed the most recent pointer position when rebuilding a retained view.
    ///
    /// Mouse wheel and button events do not carry a position.  A parent that
    /// recreates its scrollable every frame must therefore carry its last
    /// cursor into the replacement, otherwise a still click or wheel after a
    /// rebuild is incorrectly treated as being outside the viewport.
    #[must_use]
    pub fn with_cursor(mut self, cursor: Point) -> Self {
        self.last_cursor = cursor;
        self
    }

    /// Reserve a clean bottom edge inside the viewport for a sticky-footer
    /// separation. Content is clipped above this gutter and the effective
    /// viewport used by scrolling shrinks by the same amount, so the final
    /// content remains reachable.
    #[must_use]
    pub fn with_bottom_content_inset(mut self, px: f32) -> Self {
        self.bottom_content_inset = px.max(0.0);
        self
    }

    fn active_bottom_content_inset(&self) -> f32 {
        if self.content_h > self.viewport_h + FIT_EPS {
            self.bottom_content_inset
        } else {
            0.0
        }
    }

    fn effective_viewport_h(&self) -> f32 {
        (self.viewport_h - self.active_bottom_content_inset()).max(0.0)
    }

    /// The actual interactive/paint viewport after any active sticky-footer
    /// separation has been reserved.
    pub fn content_viewport_rect(&self) -> Rect {
        let (left, right) = self.strip_span.unwrap_or((self.rect.x0, self.rect.x1));
        Rect::new(
            left,
            self.rect.y0,
            right,
            (self.rect.y1 - f64::from(self.active_bottom_content_inset())).max(self.rect.y0),
        )
    }

    // A fitting shelf grows about its centre. An overflowing strip has a
    // fixed viewport, so flex layout would push every enlarged icon toward
    // the far end. Share that expansion without scrolling the rest anchors.
    fn balance_strip(&mut self) {
        self.strip_shift = 0.0;
        if !self.strip {
            self.strip_rest = 0.0;
            return;
        }
        let horizontal = self.horizontal_strip();
        let (length, room) = if horizontal {
            (self.content_w, self.viewport_w)
        } else {
            (self.content_h, self.viewport_h)
        };
        self.strip_lift = (self.magnification() - 1.0).max(0.0);
        if self.strip_lift <= 1e-4 {
            self.strip_balance = 0.5;
            return;
        }
        if self.strip_rest <= room + FIT_EPS || tilo_ui_base::focus_visible::navigating() {
            return;
        }
        // Keep the last balance through a press and while the wave settles
        // after leaving. Only a pointer on the shelf steers it.
        if let Some(p) = tilo_ui_base::motion::last_pointer()
            && self.rect.contains(p)
            && !self.has_held_press()
        {
            // Grow the outermost tiles inward. Blend into the centred
            // wave over one tile so the end never snaps as we sweep.
            let (at, pitch) = if horizontal {
                (p.x - self.rect.x0, self.rect.height())
            } else {
                (p.y - self.rect.y0, self.rect.width())
            };
            // After a scroll it is the viewport that clips a rising tile,
            // even when many more shortcuts stand beyond that edge.
            let start = at;
            let end = f64::from(room) - at;
            let edge = |gap: f64| (1.5 - gap / pitch.max(1.0)).clamp(0.0, 1.0);
            self.strip_balance = (1.0 - edge(start) + edge(end)) * 0.5;
        }
        self.strip_shift = f64::from((length - self.strip_rest).max(0.0)) * self.strip_balance;
    }

    // Only actual scrolling moves the anchors used to measure hover.
    // Place the expanded row separately, including on focus and reveal passes.
    fn place_content(&mut self, tree: &TaffyTree<()>) -> Point {
        let clip = self.content_viewport_rect();
        let scroll = self.content_origin();
        let mut origin = scroll;
        if self.strip_shift > 0.0 {
            let remaining = self.clamp_along_axis(f32::MAX) - self.offset_along_axis();
            let shift = self.strip_shift.min(f64::from(remaining.max(0.0)));
            if self.horizontal_strip() {
                origin.x -= shift;
            } else {
                origin.y -= shift;
            }
        }
        if let (Some(child), Some(node)) = (&mut self.child, self.child_node) {
            tilo_ui_base::widget::layout::with_scrolled_content(clip, scroll, || {
                child.apply_layout(tree, node, origin);
            });
        }
        origin
    }

    // A side dock holds its resting width while the controls grow
    // towards the page. Measure the overhang on either side before
    // placing descendants so layout, paint and input share one clip.
    // Only the cross axis can expand. Items scrolled past either end
    // of the lane stay clipped.
    fn magnified_span(&self, tree: &TaffyTree<()>) -> Option<(f64, f64)> {
        if !self.strip
            || !matches!(self.axis, ScrollAxis::Vertical)
            || self.magnification() <= 1.0 + 1e-4
        {
            return None;
        }
        fn include(tree: &TaffyTree<()>, node: NodeId, origin: f64, span: &mut (f64, f64)) {
            let Ok(layout) = tree.layout(node) else {
                return;
            };
            let x = origin + f64::from(layout.location.x);
            span.0 = span.0.min(x);
            span.1 = span.1.max(x + f64::from(layout.size.width));
            use taffy::tree::TraversePartialTree as _;
            for i in 0..tree.child_count(node) {
                include(tree, tree.get_child_id(node, i), x, span);
            }
        }
        let mut span = (self.rect.x0, self.rect.x1);
        include(tree, self.child_node?, self.content_origin().x, &mut span);
        Some(span)
    }

    /// What the content is clipped to when it paints: the viewport, grown
    /// sideways by `row_bleed` where the viewport does not scroll that way.
    /// A row's hover and selection lift stands that far outside the content
    /// edge by design, so a list flush with a vertical scroller's edges
    /// keeps its rounded lift instead of a band cut square at the edge.
    /// Hit-testing and culling stay on [`Self::content_viewport_rect`].
    fn paint_clip_rect(&self, theme: &Theme) -> Rect {
        let viewport = self.content_viewport_rect();
        let clip = if matches!(self.axis, ScrollAxis::Vertical) {
            viewport.inflate(tilo_ui_base::chrome::row_bleed(theme), 0.0)
        } else if self.strip && matches!(self.axis, ScrollAxis::Horizontal) {
            viewport.inflate(0.0, tilo_ui_base::chrome::row_bleed(theme))
        } else {
            viewport
        };
        // A departing shortcut can still be magnified. Keep its painted
        // height as well as both ends while it fades. Never extend the hit
        // area or reveal scrolled-out items.
        if self.strip
            && let Some(previous) = self.shown.presented()
        {
            let old = previous.clip;
            let closing = if self.horizontal_strip() {
                old.width() > viewport.width()
                    && (old.center().x - viewport.center().x).abs() < 1.0
                    && !self.horizontal_overflows()
            } else {
                matches!(self.axis, ScrollAxis::Vertical)
                    && old.height() > viewport.height()
                    && (old.center().y - viewport.center().y).abs() < 1.0
                    && !self.vertical_overflows()
            };
            if closing && self.painting_past_ends(viewport) {
                return old.union(clip);
            }
        }
        clip
    }

    fn painting_past_ends(&self, viewport: Rect) -> bool {
        self.child.as_ref().is_some_and(|child| {
            let bounds = child.paint_bounds();
            let outside = if self.horizontal_strip() {
                bounds.x0 < viewport.x0 || bounds.x1 > viewport.x1
            } else {
                bounds.y0 < viewport.y0 || bounds.y1 > viewport.y1
            };
            outside && child.needs_animation_frame()
        })
    }

    pub fn set_content_size(&mut self, w: f32, h: f32) {
        self.content_w = w;
        self.content_h = h;
        self.clamp();
        self.cursor_initialized = false;
    }
    pub fn set_viewport_size(&mut self, w: f32, h: f32) {
        self.viewport_w = w;
        self.viewport_h = h;
        self.clamp();
        self.cursor_initialized = false;
    }
    pub fn offset_x(&self) -> f32 {
        self.offset_x
    }
    pub fn offset_y(&self) -> f32 {
        self.offset_y
    }

    pub fn max_offset_y(&self) -> f32 {
        (self.content_h - self.effective_viewport_h()).max(0.0)
    }

    pub fn set_offset_y(&mut self, y: f32) {
        self.offset_y = y;
        self.clamp();
        self.cursor_initialized = false;
    }

    /// Keep the place the person scrolled to, as a scroller built with its cell does
    /// ([`Self::with_persisted_offset`]): the first layout clamps it to the content the scroller
    /// comes to hold, so a place past the end of shorter content never shows a blank frame.
    pub fn keep_offset(&mut self, x: f32, y: f32) {
        self.offset_x = x;
        self.offset_y = y;
        self.cursor_initialized = false;
    }

    pub fn vertical_overflows(&self) -> bool {
        self.content_h > self.effective_viewport_h() + FIT_EPS
    }

    /// Whether the content is wider than the viewport shows, so it scrolls sideways.
    pub fn horizontal_overflows(&self) -> bool {
        self.content_w > self.viewport_w + FIT_EPS
    }

    /// For a manually-driven (child-less) Scrollable, when the caller paints
    /// content itself rather than through this widget's `draw`. Pair with
    /// [`Scrollable::set_content_size`].
    pub fn set_viewport_rect(&mut self, rect: Rect) {
        self.rect = rect;
        self.set_viewport_size(
            f32_of_f64(rect.width().max(0.0)),
            f32_of_f64(rect.height().max(0.0)),
        );
    }

    pub fn draw_bar_overlay(&self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        self.draw_scrollbars(scene, transform, theme);
    }
    pub fn momentum_speed(&self) -> f32 {
        let (vx, vy) = self.glide.velocity();
        f32_of_f64(vx.hypot(vy))
    }

    /// Move the content by `dx`, `dy`: the hand (a wheel, a key, a bar
    /// drag) or the caller takes over from any jump in progress.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) {
        self.scroll_to.take_over(tilo_ui_base::motion::frame_now());
        self.move_by(dx, dy);
    }

    fn move_by(&mut self, dx: f32, dy: f32) {
        let (ox, oy) = (self.offset_x, self.offset_y);
        match self.axis {
            ScrollAxis::Vertical => {
                self.offset_y += dy;
            }
            ScrollAxis::Horizontal => {
                self.offset_x += dx;
            }
            ScrollAxis::Both => {
                self.offset_x += dx;
                self.offset_y += dy;
            }
        }
        self.clamp();
        // Only signal dirty if the clamp didn't eat the entire delta — at
        // the content edges offset_y doesn't actually change. Bitwise
        // comparison is intentional: this asks "did clamp change the exact
        // stored value at all", not "are these two offsets close".
        if self.offset_x.to_bits() != ox.to_bits() || self.offset_y.to_bits() != oy.to_bits() {
            self.scroll_dirty = true;
            self.scroll_unplaced = true;
            self.cursor_initialized = false;
            self.wake();
        }
    }

    /// The offset the content is drawn at: where it is scrolled, and past
    /// an end by the give fingers pull it there with.
    fn drawn_offset(&self) -> (f64, f64) {
        let give = self
            .band
            .give(tilo_ui_base::motion::frame_now(), self.device_scale);
        (
            f64::from(self.offset_x) + give.x,
            f64::from(self.offset_y) + give.y,
        )
    }

    /// Where the content's origin lands on screen, as drawn: exactly where
    /// [`Self::drawn_offset`] puts it. A scroll that moves the content by
    /// part of a pixel moves it by exactly that much, because the copy it
    /// offers ([`tilo_ui_base::scroll_copy`]) moves the pixels it was shown at by
    /// the same delta: content placed on any coarser grid than the offsets
    /// it is scrolled by would sit a pixel away from the pixels a host
    /// copied, and every edge in the content would jump. An offset carried
    /// from a display of another scale is taken to this display's pixels
    /// where the layout scale changes ([`Self::land_offsets`]), not here.
    fn content_origin(&self) -> Point {
        let (x, y) = self.drawn_offset();
        Point::new(self.rect.x0 - x, self.rect.y0 - y)
    }

    /// Take the offset to this display's device pixels when the layout scale
    /// changed since the content was placed: an offset kept across a display
    /// whose scale changed (a window dragged to another screen, one restored
    /// on a display unlike the one it was saved on) lands whole rather than
    /// between pixels. A scroll keeps its fraction, which the copy path
    /// needs.
    fn land_offsets(&mut self) {
        let scale = tilo_ui_base::widget::layout::device_scale().max(f32::MIN_POSITIVE);
        if self
            .placed_scale
            .is_some_and(|placed| placed.to_bits() == scale.to_bits())
        {
            return;
        }
        self.placed_scale = Some(scale);
        let grid = f64::from(scale);
        let on_grid = |at: f32| f32_of_f64((f64::from(at) * grid).floor() / grid);
        self.offset_x = on_grid(self.offset_x);
        self.offset_y = on_grid(self.offset_y);
    }

    /// Whether the give moved since the content was placed with it.
    fn give_unplaced(&self) -> bool {
        self.band
            .needs_frame(tilo_ui_base::motion::frame_now(), self.device_scale)
    }

    fn wake(&mut self) {
        self.last_activity = Some(tilo_process_services::time::now());
        self.bar_dirty = true;
    }
    /// Glide on at `vx`, `vy` (logical pixels per second, in content
    /// space); zero stops a glide. Only along the axes this view scrolls:
    /// a flick that wavers sideways in a list that scrolls up and down
    /// glides up or down alone.
    pub fn fling(&mut self, vx: f32, vy: f32) {
        let vx = if self.axis_has_horizontal() { vx } else { 0.0 };
        let vy = if self.axis_has_vertical() { vy } else { 0.0 };
        self.glide.set_device_scale(self.device_scale);
        self.glide.fling(f64::from(vx), f64::from(vy));
    }

    /// Advance a glide to `now` (the frame's time): by the time since the
    /// last step, or since the fling began — never by an idle gap before it.
    pub fn advance_momentum(&mut self, now: tilo_process_services::time::Instant) {
        let (dx, dy) = self.glide.advance(now);
        self.glided(dx, dy);
    }

    /// Advance a glide by `dt` seconds ([`tilo_ui_base::virtual_viewport::glide_step`]).
    pub fn tick(&mut self, dt: f32) {
        let elapsed = Duration::from_secs_f64(f64::from(dt.max(0.0)));
        let (dx, dy) = self.glide.advance_by(elapsed);
        self.glided(dx, dy);
    }

    /// Move by a glide's step; an axis the content cannot move further
    /// along stops, and the other glides on. Each axis is judged alone: in
    /// a short frame one axis's step can round to nothing while the
    /// other's moves a pixel, and that is no end.
    fn glided(&mut self, dx: f64, dy: f64) {
        let before = (self.offset_x, self.offset_y);
        self.move_by(f32_of_f64(dx), f32_of_f64(dy));
        if dx != 0.0 && self.offset_x.to_bits() == before.0.to_bits() {
            self.glide.stop_x();
        }
        if dy != 0.0 && self.offset_y.to_bits() == before.1.to_bits() {
            self.glide.stop_y();
        }
    }

    /// Follow a jump in progress ([`Self::scroll_into_view`]) to where it is
    /// drawn at `now`.
    fn follow_scroll_to(&mut self, now: Instant) {
        let Some(at) = self
            .scroll_to
            .offset_in_device_pixels(now, self.device_scale)
        else {
            return;
        };
        self.move_by(
            f32_of_f64(at.x) - self.offset_x,
            f32_of_f64(at.y) - self.offset_y,
        );
        let _ = self.scroll_to.arrived(now);
    }

    /// A jump still moves, or has arrived and waits for the frame that
    /// puts the content at its target.
    fn jump_in_progress(&self) -> bool {
        self.scroll_to.target().is_some()
            || self.scroll_to.is_moving(tilo_ui_base::motion::frame_now())
            || self.fade_drawn.get() < 1.0
    }

    /// The content fades in after a long jump, or the last frame drew it
    /// still fading: its whole viewport repaints.
    fn content_fading(&self) -> bool {
        self.fade_drawn.get() < 1.0
            || self.fade_shown < 1.0
            || self.scroll_to.opacity(tilo_ui_base::motion::frame_now()) < 1.0
    }
    /// Reveal newly focused controls while allowing manual scroll away from
    /// unchanged focus. Opt-in for form panels; ordinary scrolling is unchanged.
    #[must_use]
    pub fn with_focus_reveal(mut self) -> Self {
        self.reveal_focus = true;
        self
    }

    /// Show the descendant whose id is `id` (`Widget::test_id`) once a layout
    /// has placed it, moving as little as it takes: what just arrived on a
    /// surface the person pans (a place put on the shell) is where they can
    /// see it. The latest asked wins; one never placed is never shown.
    pub fn reveal_on_layout(&mut self, id: impl Into<String>) {
        self.reveal_id = Some(id.into());
    }

    /// Say what the content stands for: the page a sidebar chose, the item a list opened. When
    /// it stands for something else, the view starts that from its start (the top of a page, the
    /// end of a transcript that follows its end) and lands there at once, so a page never opens
    /// where the person left the one before it. The same thing shown again with new content (an
    /// edit, a sync) keeps the place the person scrolled to.
    pub fn shows(&mut self, what: Option<String>) {
        if self.shows == what {
            return;
        }
        let other = self.shows.is_some();
        self.shows = what;
        if other {
            let y = if self.follow_end {
                self.max_offset_y()
            } else {
                0.0
            };
            self.glide.stop();
            self.scroll_to
                .land(vello::kurbo::Vec2::new(0.0, f64::from(y)));
            self.move_by(-self.offset_x, y - self.offset_y);
        }
    }

    /// Keep the descendant that names itself `name` ([`Widget::kept_in_view`]) in view: when
    /// the one that is named changes (the front strip of a row, as the person moves between
    /// windows), the content moves the least it takes to show it, gliding at the pace
    /// [`tilo_ui_base::motion::ScrollTo`] sets from the person's recent input. A scroll between changes
    /// leaves the content where the person put it.
    pub fn keep_in_view(&mut self, name: impl Into<String>) {
        self.keep_in_view_asked(name, self.keep_asks);
    }

    /// [`Self::keep_in_view`], answering each ask: a new `asks` count (a link to a section the
    /// page already names, followed again) shows the named one again, though the person
    /// scrolled away from it since.
    pub fn keep_in_view_asked(&mut self, name: impl Into<String>, asks: i64) {
        let name = name.into();
        if self.keep.as_deref() != Some(name.as_str()) || self.keep_asks != asks {
            self.keep = Some(name);
            self.keep_asks = asks;
            self.kept = None;
            self.keep_once = false;
            self.landed = false;
            self.scroll_unplaced = true;
        }
    }

    /// Show the place a link names, once: the page opens on it, and from there it is the
    /// person's. A row of it built again, or the page laid out again, leaves the content where
    /// they scrolled it. The view lets go of the place when it is told it was shown
    /// ([`Self::when_shown`]), and a page built without it keeps nothing.
    pub fn keep_in_view_once(&mut self, name: impl Into<String>) {
        let name = name.into();
        if self.keep.as_deref() != Some(name.as_str()) || !self.keep_once {
            self.keep_in_view_asked(name, 0);
            self.keep_once = true;
        }
    }

    /// What to tell once a link's place is shown ([`Self::keep_in_view_once`]): the view that
    /// asked lets go of it there, so the place is not asked for again by a window that opens
    /// later.
    pub fn when_shown(&mut self, event: tilo_ui_base::component::Event) {
        self.shown_event = event;
    }

    /// Tell the view the part of the content on screen, in the content's own logical pixels
    /// from its top left corner: once a frame at most, and only when it is another part than the
    /// one last told. A view built again hands it its callback again; what it was told stays.
    pub fn set_on_in_view(&mut self, callback: Option<Box<dyn FnMut(Rect)>>) {
        self.on_in_view = callback;
    }

    /// The part of the content the viewport shows, in the content's own coordinates.
    fn content_in_view(&self) -> Rect {
        let (x, y) = (self.offset_x.max(0.0), self.offset_y.max(0.0));
        let width = self.viewport_w.min(self.content_w - x).max(0.0);
        let height = self.effective_viewport_h().min(self.content_h - y).max(0.0);
        Rect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x + width),
            f64::from(y + height),
        )
    }

    /// Tell the view the part of the content this frame shows, when it is not the one it was
    /// last told.
    fn tell_in_view(&mut self) {
        if self.on_in_view.is_none() {
            return;
        }
        let shown = self.content_in_view();
        if self.in_view_told == Some(shown) {
            return;
        }
        self.in_view_told = Some(shown);
        if let Some(told) = self.on_in_view.as_mut() {
            told(shown);
        }
    }

    /// Draw at the offset `target` this view is a view of, or scroll itself again with `None`:
    /// a host that owns the scrolling presents it, and a change moves the content there by the
    /// shared motion. A value that echoes what the wheel or fingers last asked is where the
    /// content already is or is going, so it moves nothing.
    pub fn set_bound(&mut self, target: Option<f32>) {
        let Some(target) = target else {
            if self.bound.take().is_some() {
                self.scroll_dirty = true;
                self.scroll_unplaced = true;
                self.wake();
            }
            return;
        };
        // Before the first layout places the content, a target kept to a size nothing knows yet
        // would be no offset at all: the layout clamps it once it knows.
        let target = if self.content_w > 0.0 || self.content_h > 0.0 {
            self.clamp_along_axis(target)
        } else {
            target
        };
        if self
            .bound
            .is_some_and(|bound| bound.to_bits() == target.to_bits())
        {
            return;
        }
        self.bound = Some(target);
        // The host's offset is the one this view draws at: a change takes the content there by the
        // shared motion, whether an agent asked it or the person's own hand reported it.
        self.move_to_bound();
    }

    /// Draw at the offset `target` a host presents, from the build: [`Self::set_bound`] without
    /// its motion, for a view built where the offset already stands.
    #[must_use]
    pub fn bound_to(mut self, target: f32, ask: Rc<dyn Fn(f64)>) -> Self {
        self.ask = Some(ask);
        self.bound = Some(target);
        match self.axis {
            ScrollAxis::Vertical => self.offset_y = target,
            ScrollAxis::Horizontal | ScrollAxis::Both => self.offset_x = target,
        }
        // Before the first layout, nothing knows how much the content scrolls: the layout keeps
        // the offset inside it then.
        if self.content_w > 0.0 || self.content_h > 0.0 {
            self.clamp();
        }
        self
    }

    /// Where what the person's wheel or fingers ask of the bound offset goes: the host that owns
    /// the scrolling presents it back as the offset this view draws at.
    pub fn set_ask(&mut self, ask: Rc<dyn Fn(f64)>) {
        self.ask = Some(ask);
    }

    /// Whether this view already reports what the person asks of it.
    #[must_use]
    pub fn reports_asked(&self) -> bool {
        self.ask.is_some()
    }

    /// The offset this view draws at, along the axis it scrolls.
    #[must_use]
    pub fn offset_along_axis(&self) -> f32 {
        if self.axis_has_horizontal() {
            self.offset_x
        } else {
            self.offset_y
        }
    }

    /// `target` kept inside what the content can show along the axis it scrolls.
    fn clamp_along_axis(&self, target: f32) -> f32 {
        let max = if self.axis_has_horizontal() {
            (self.content_w - self.viewport_w).max(0.0)
        } else {
            self.max_offset_y()
        };
        target.clamp(0.0, max)
    }

    /// Whether a motion of this view's own is under way.
    #[must_use]
    pub fn moving(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.glide.is_active() || self.scroll_to.target().is_some() || self.scroll_to.is_moving(now)
    }

    /// Whether the person's wheel or fingers still hold this view.
    fn held_by_a_gesture(&self) -> bool {
        let now = tilo_process_services::time::now();
        // The hand's own window covers the frames between its moves and their reports reaching
        // the host: within it the travel it asks for is counted from where the hand began.
        self.hand_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(500))
    }

    /// Take the content to the bound offset by the shared motion.
    fn move_to_bound(&mut self) {
        let Some(target) = self.bound else {
            return;
        };
        let now = tilo_ui_base::motion::frame_now();
        let source = tilo_ui_base::motion::recent_input(now)
            .unwrap_or(tilo_ui_base::tokens::MotionSource::Action);
        self.move_along_axis(target, source, now);
    }

    fn move_along_axis(
        &mut self,
        target: f32,
        source: tilo_ui_base::tokens::MotionSource,
        now: Instant,
    ) {
        let (tx, ty) = match self.axis {
            ScrollAxis::Vertical => (self.offset_x, target),
            ScrollAxis::Horizontal | ScrollAxis::Both => (target, self.offset_y),
        };
        let viewport = vello::kurbo::Vec2::new(
            f64::from(self.viewport_w),
            f64::from(self.effective_viewport_h()),
        );
        let drawn = vello::kurbo::Vec2::new(f64::from(self.offset_x), f64::from(self.offset_y));
        let target = vello::kurbo::Vec2::new(f64::from(tx), f64::from(ty));
        self.glide.stop();
        if self
            .scroll_to
            .go_from(drawn, target, viewport, self.motion, source, now)
            == tilo_ui_base::motion::ScrollJump::Glide
        {
            self.follow_scroll_to(now);
        } else {
            self.move_by(tx - self.offset_x, ty - self.offset_y);
        }
        self.scroll_dirty = true;
        self.scroll_unplaced = true;
        self.wake();
    }

    /// Ask the host that presents this view's offset for `delta` more travel along the axis it
    /// scrolls, from where the person's hand began: the host presents it, and the content follows.
    fn ask_hand(&mut self, delta: f32) {
        let now = tilo_process_services::time::now();
        if !self.held_by_a_gesture() {
            // Where the hand begins is what this view last asked for, else where the host presents
            // it: the whole travel is counted from there.
            let at = self
                .last_asked
                .or(self.bound)
                .unwrap_or_else(|| self.offset_along_axis());
            self.hand_base = Some(self.clamp_along_axis(at));
            self.hand_delta = 0.0;
        }
        self.hand_at = Some(now);
        self.hand_delta += delta;
        let base = self.hand_base.unwrap_or_else(|| self.offset_along_axis());
        let target = self.clamp_along_axis(base + self.hand_delta);
        self.ask_offset(target);
    }

    /// Ask the host that presents this view's offset for `target`.
    fn ask_offset(&mut self, target: f32) {
        self.last_asked = Some(target);
        let Some(ask) = self.ask.as_deref() else {
            return;
        };
        ask(f64::from(target));
    }

    /// How far a release at `velocity` (logical px per second, in content space) would glide: the
    /// whole decay, `v/k` ([`tilo_ui_base::virtual_viewport::FLING_DECAY_PER_SECOND`]).
    fn gliding_on(velocity: f64) -> f32 {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a glide's travel is small beside f32's range"
        )]
        let distance = (velocity / tilo_ui_base::virtual_viewport::FLING_DECAY_PER_SECOND) as f32;
        distance
    }

    // Keep a selected control clear of the continuation fade. In a very
    // narrow strip the control itself takes priority over either margin.
    fn strip_context(&self, rect: Rect) -> Rect {
        if !self.strip || !self.edge_fade {
            return rect;
        }
        let margin = |span: f32, size: f64| {
            ((f64::from(span) - size) * 0.5).clamp(0.0, tilo_ui_base::surface::CONTENT_FADE_PX)
        };
        if self.axis_has_horizontal() {
            rect.inflate(margin(self.viewport_w, rect.width()), 0.0)
        } else {
            rect.inflate(0.0, margin(self.effective_viewport_h(), rect.height()))
        }
    }

    fn reveal_focus_rect(&mut self, rect: Rect) {
        let x = f32_of_f64(rect.x0 - self.rect.x0) + self.offset_x;
        let y = f32_of_f64(rect.y0 - self.rect.y0) + self.offset_y;
        let (w, h) = (f32_of_f64(rect.width()), f32_of_f64(rect.height()));
        if self.strip && tilo_ui_base::focus_visible::navigating() {
            self.scroll_into_view(x, y, w, h);
        } else {
            self.scroll_into_view_at_once(x, y, w, h);
        }
    }

    /// Show the content rect at `x`, `y` (`w` by `h`, in content
    /// coordinates), moving as little as it takes. A jump the person's hand
    /// or key just asked for moves there ([`tilo_ui_base::motion::ScrollTo`]): it
    /// glides when short and fades in at the target when long; one nobody
    /// asked for (a sync, a restored view) or an agent's lands at once.
    pub fn scroll_into_view(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let now = tilo_ui_base::motion::frame_now();
        let (tx, ty) = self.offset_showing(x, y, w, h);
        let viewport = vello::kurbo::Vec2::new(
            f64::from(self.viewport_w),
            f64::from(self.effective_viewport_h()),
        );
        let drawn = vello::kurbo::Vec2::new(f64::from(self.offset_x), f64::from(self.offset_y));
        let target = vello::kurbo::Vec2::new(f64::from(tx), f64::from(ty));
        self.glide.stop();
        if self.scroll_to.go(drawn, target, viewport, self.motion, now)
            == tilo_ui_base::motion::ScrollJump::Glide
        {
            self.follow_scroll_to(now);
        } else {
            self.move_by(tx - self.offset_x, ty - self.offset_y);
        }
        if self.scroll_to.is_moving(now) {
            self.scroll_dirty = true;
            self.scroll_unplaced = true;
        }
    }

    /// Show the descendant [`Self::reveal_on_layout`] asked for, when this
    /// layout placed it, and lay the content out again where it now stands.
    fn reveal_asked(&mut self, taffy: &TaffyTree<()>) {
        fn placed(widget: &dyn Widget, id: &str) -> Option<Rect> {
            if widget.test_id() == Some(id) {
                return Some(widget.get_rect());
            }
            widget
                .children()
                .into_iter()
                .find_map(|child| placed(child, id))
        }
        let Some(id) = self.reveal_id.as_deref() else {
            return;
        };
        // A descendant that is built but not laid out yet has no box: the layout that places it
        // shows it.
        let Some(rect) = self
            .child
            .as_ref()
            .and_then(|child| placed(child.as_ref(), id))
            .filter(|rect| rect.width() > 0.0 || rect.height() > 0.0)
        else {
            return;
        };
        self.reveal_id = None;
        let viewport = self.content_viewport_rect();
        let (tx, ty) = self.offset_showing(
            f32_of_f64(rect.x0 - viewport.x0) + self.offset_x,
            f32_of_f64(rect.y0 - viewport.y0) + self.offset_y,
            f32_of_f64(rect.width()),
            f32_of_f64(rect.height()),
        );
        self.glide.stop();
        self.move_by(tx - self.offset_x, ty - self.offset_y);
        self.scroll_to
            .land(vello::kurbo::Vec2::new(f64::from(tx), f64::from(ty)));
        self.place_content(taffy);
    }

    /// Show the descendant that names itself the one to keep in view, when that name changed:
    /// the front strip of a row, as the person moves between windows. It moves the least it
    /// takes, at the pace [`tilo_ui_base::motion::ScrollTo`] sets from the person's recent input.
    fn keep_asked(&mut self, taffy: &TaffyTree<()>) {
        /// A widget's place in the tree, as a number: its address without the metadata of its
        /// trait object, so the scroll knows the one it keeps changed.
        #[allow(
            clippy::ptr_as_ptr,
            reason = "a widget's identity is its address: the cast drops the trait object's metadata"
        )]
        fn identity(widget: &dyn Widget) -> usize {
            std::ptr::from_ref(widget) as *const () as usize
        }
        // A control that holds the keyboard and names the part of itself to stay in view (a grid
        // whose selection the arrows move) is kept there without the view naming it: what the
        // person moves through stays where they can see it.
        fn focused_keep(widget: &dyn Widget) -> Option<String> {
            if widget.is_focusable()
                && widget.is_focused()
                && let Some(name) = widget.kept_in_view()
            {
                return Some(name.to_owned());
            }
            widget.children().into_iter().find_map(focused_keep)
        }
        // Open the collapsed section that hides the place named, wherever it stands.
        fn open_to(widget: &mut dyn Widget, name: &str) -> bool {
            if let Some(section) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<crate::widget::Section>())
                && section.open_to(name)
            {
                return true;
            }
            widget
                .children_mut()
                .into_iter()
                .any(|child| open_to(child, name))
        }
        // The place named, with the heading of the section it stands in where both fit the view:
        // a link to one agent of a page's list opens on the list's title too, never on a place
        // whose heading the view's edge cut off.
        fn kept(widget: &dyn Widget, name: &str, room: f64) -> Option<(usize, Rect)> {
            if let Some((found, mut rect)) = widget
                .children()
                .into_iter()
                .find_map(|child| kept(child, name, room))
            {
                let headed = widget
                    .as_any()
                    .and_then(|any| any.downcast_ref::<crate::widget::Section>())
                    .is_some_and(crate::widget::Section::is_titled);
                let top = widget.get_rect().y0;
                if headed && top < rect.y0 && rect.y1 - top <= room {
                    rect.y0 = top;
                }
                return Some((found, rect));
            }
            (widget.kept_in_view() == Some(name)).then(|| (identity(widget), widget.get_rect()))
        }
        let room = f64::from(self.effective_viewport_h());
        let Some(name) = self.keep.clone().or_else(|| {
            self.child
                .as_ref()
                .and_then(|child| focused_keep(child.as_ref()))
        }) else {
            return;
        };
        // A link's place, once shown, is the person's from there.
        if self.keep_once && self.landed {
            return;
        }
        // A place a collapsed section hides opens that section; the layout its opening asks for
        // places it, and shows it.
        if self.keep.is_some()
            && let Some(child) = &mut self.child
            && open_to(child.as_mut(), &name)
        {
            return;
        }
        let Some((identity, rect)) = self
            .child
            .as_ref()
            .and_then(|child| kept(child.as_ref(), &name, room))
            .filter(|(_, rect)| rect.width() > 0.0 || rect.height() > 0.0)
        else {
            // The one it keeps has not been placed yet (a window just built has no box until a
            // layout gives it one): the layout that places it asks again.
            return;
        };
        if self.kept == Some(identity) {
            return;
        }
        self.kept = Some(identity);
        if self.keep_once && !self.landed {
            self.landed = true;
            self.shown_event.fire_view(None);
        }
        let rect = self.strip_context(rect);
        let viewport = self.content_viewport_rect();
        let x = f32_of_f64(rect.x0 - viewport.x0) + self.offset_x;
        let y = f32_of_f64(rect.y0 - viewport.y0) + self.offset_y;
        // A link opens the page on its place, as an anchor does: the place heads the view, or
        // stands as high as the content's end lets it. Kept focus moves the least it takes.
        let height = if self.keep_once {
            f32_of_f64(rect.height().max(room))
        } else {
            f32_of_f64(rect.height())
        };
        self.scroll_into_view(x, y, f32_of_f64(rect.width()), height);
        self.place_content(taffy);
    }

    /// [`Self::scroll_into_view`] that lands at once: keyboard focus moving
    /// to a control out of view while tabbing.
    pub fn scroll_into_view_at_once(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let (tx, ty) = self.offset_showing(x, y, w, h);
        self.glide.stop();
        self.scroll_to
            .land(vello::kurbo::Vec2::new(f64::from(tx), f64::from(ty)));
        self.move_by(tx - self.offset_x, ty - self.offset_y);
    }

    /// The offset that shows the content rect at `x`, `y`, `w` by `h`,
    /// moving the least from where the content is going, and landing on a
    /// detent where the content offers them.
    fn offset_showing(&self, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
        let (mut ox, mut oy) = self
            .scroll_to
            .target()
            .map_or((self.offset_x, self.offset_y), |target| {
                (f32_of_f64(target.x), f32_of_f64(target.y))
            });
        if y < oy {
            oy = y;
        } else if y + h > oy + self.effective_viewport_h() {
            oy = (y + h - self.effective_viewport_h()).max(0.0);
        }
        if x < ox {
            ox = x;
        } else if x + w > ox + self.viewport_w {
            ox = (x + w - self.viewport_w).max(0.0);
        }
        let viewport_h = self.effective_viewport_h();
        let oy = self.snap_showing(&self.snap_y, oy, viewport_h, y, h);
        let ox = self.snap_showing(&self.snap_x, ox, self.viewport_w, x, w);
        let max_x = (self.content_w - self.viewport_w).max(0.0);
        // Whatever it shows, the content lands on a display's pixel: a row whose top falls
        // between pixels would draw its edges blurred. The content's edge moves to the pixel at or
        // past it, so the offset only shrinks and stays within the content's end.
        // The display the content was last placed on: a reveal a key or a click asks for runs
        // between layouts, where no layout names the display.
        let scale = f64::from(
            self.placed_scale
                .unwrap_or_else(tilo_ui_base::widget::layout::device_scale),
        )
        .max(f64::MIN_POSITIVE);
        let snap = |offset: f32, edge: f64| {
            // A content edge a rounding error short of a pixel already stands on it.
            let content = ((edge - f64::from(offset)) * scale - 1e-4).ceil() / scale;
            f32_of_f64(edge - content).max(0.0)
        };
        let viewport = self.content_viewport_rect();
        (
            snap(ox.clamp(0.0, max_x), viewport.x0),
            snap(oy.clamp(0.0, self.max_offset_y()), viewport.y0),
        )
    }
    /// The gutters for the bar the view needs, laid out at `size` holding `reserved` (vertical,
    /// horizontal) with its content laid out to `content`: the bar's gutter on the edge it
    /// scrolls along while the content overflows the viewport, none once it fits.
    ///
    /// Narrower content is usually taller, not always: a grid whose cells scale with the width
    /// can overflow at full width and fit beside the gutter. A gutter the content needed in a box
    /// of this size then stays until the layout is applied, so this settles within two steps.
    /// What was needed is remembered per box size: a region measuring the view at its natural
    /// height solves a copy of the tree with this same widget, in a box of another size, and a
    /// gutter decided there is not the window's.
    fn gutters(
        &mut self,
        size: (f32, f32),
        reserved: (bool, bool),
        content: &taffy::Layout,
    ) -> (bool, bool) {
        let pad = |held: bool| if held { self.content_gutter } else { 0.0 };
        let viewport_w = size.0 - pad(reserved.0);
        let viewport_h = size.1 - pad(reserved.1);
        let content_w = content.size.width.max(content.content_size.width);
        let content_h = content.size.height.max(content.content_size.height);
        let vertical = self.axis_has_vertical()
            && self.show_scrollbar
            && viewport_h > 0.0
            && (self.stable_vertical_gutter
                || content_h > viewport_h - self.active_bottom_content_inset() + FIT_EPS);
        let horizontal = self.axis_has_horizontal()
            && self.show_scrollbar
            && viewport_w > 0.0
            && content_w > viewport_w + if self.strip { STRIP_FIT_EPS } else { FIT_EPS };
        let fresh = NeededGutters {
            size,
            gutters: (false, false),
        };
        let index = if let Some(index) = self
            .gutters_needed
            .iter()
            .position(|held| held.size == size)
        {
            index
        } else {
            self.gutters_needed.push(fresh);
            self.gutters_needed.len() - 1
        };
        let needed = &mut self.gutters_needed[index];
        if vertical && !reserved.0 {
            needed.gutters.0 = true;
        }
        if horizontal && !reserved.1 {
            needed.gutters.1 = true;
        }
        let vertical = vertical || (reserved.0 && needed.gutters.0);
        let horizontal = horizontal || (reserved.1 && needed.gutters.1);
        if let Some(probe) = &self.gutter_probe {
            probe.set(if vertical { self.content_gutter } else { 0.0 });
        }
        (vertical, horizontal)
    }

    fn clamp(&mut self) {
        let max_x = (self.content_w - self.viewport_w).max(0.0);
        let max_y = self.max_offset_y();
        self.offset_x = self.offset_x.clamp(0.0, max_x);
        self.offset_y = self.offset_y.clamp(0.0, max_y);
        // Single write-back point: every offset mutation funnels through here.
        if let Some(cell) = &self.persisted_offset {
            cell.set((self.offset_x, self.offset_y));
        }
    }

    fn axis_has_vertical(&self) -> bool {
        matches!(self.axis, ScrollAxis::Vertical | ScrollAxis::Both)
    }
    fn axis_has_horizontal(&self) -> bool {
        matches!(self.axis, ScrollAxis::Horizontal | ScrollAxis::Both)
    }
}

/// The gutters a solve found a scroll view's content overflowing without, in a box of `size`
/// ([`Scrollable::gutters`]).
#[derive(Clone, Copy, Debug)]
struct NeededGutters {
    size: (f32, f32),
    /// Vertical, horizontal.
    gutters: (bool, bool),
}

/// A presentational Grid surface at least as tall as the scroll view's
/// viewport. Container supplies the ordinary single-child lifecycle; we
/// register its layout node as this wrapper's own node. The child style is
/// never rewritten.
///
/// The minimum is a percentage of the viewport, so it resolves only where
/// the scroll view's height is given to it. It was the scroll view's last
/// solved height, measured between passes: where an ancestor took its height
/// from content, that height became the content's floor, and with the scroll
/// view and this wrapper adjusting a pass apart the two traded heights
/// without settling.
struct ViewportContent {
    inner: tilo_ui_controls::widget::Container,
    /// The content stands in the middle of the track when it is shorter than the view.
    centre: bool,
}

impl ViewportContent {
    fn new(child: Element) -> Self {
        Self {
            inner: tilo_ui_controls::widget::Container::new()
                .with_no_padding()
                .with_child(child),
            centre: false,
        }
    }

    fn centred(mut self, on: bool) -> Self {
        self.centre = on;
        self
    }
}

impl tilo_ui_base::widget::Decorator for ViewportContent {
    type Inner = tilo_ui_controls::widget::Container;

    fn inner(&self) -> &tilo_ui_controls::widget::Container {
        &self.inner
    }

    fn inner_mut(&mut self) -> &mut tilo_ui_controls::widget::Container {
        &mut self.inner
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        nodes: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        use taffy::style_helpers::{fr, length, min_content, minmax};
        let node = self.inner.build_layout(taffy, theme, nodes);
        // The flexible track fills short content; its intrinsic minimum keeps a long measured
        // editor taller than the viewport. A page that takes the height it is offered and clips
        // to it is not measured that way: it fills the viewport and scrolls what it holds inside
        // itself, so its own content never pushes the track past the room it was given.
        let mut fills_height = false;
        let mut at = taffy.child_at_index(node, 0).ok();
        while let Some(child) = at {
            let Ok(style) = taffy.style(child) else {
                break;
            };
            if style.size.height == taffy::Dimension::percent(1.0_f32)
                && style.overflow.y != taffy::Overflow::Visible
            {
                fills_height = true;
                break;
            }
            // The page that fills its height may stand inside the wrapper a panel gives its
            // body; what holds it is one child wide, so the search follows that chain.
            let mut children = taffy.children(child).unwrap_or_default().into_iter();
            at = match (children.next(), children.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            };
        }
        let track_min = if fills_height {
            length(0.0_f32)
        } else {
            min_content()
        };
        let _ = taffy.set_style(
            node,
            Style {
                display: taffy::Display::Grid,
                grid_template_rows: vec![minmax(track_min, fr(1.0_f32))],
                grid_template_columns: vec![minmax(length(0.0_f32), fr(1.0_f32))],
                // Centred, the content stands in the middle of the track it fills; a track as tall
                // as taller content leaves it where it starts.
                align_items: self.centre.then_some(taffy::AlignItems::Center),
                size: Size {
                    width: Dimension::percent(1.0),
                    // The content stands as tall as what it holds, floored at the room the
                    // viewport gives it: short content fills the viewport, and content taller than
                    // it keeps its own height, so the viewport scrolls it. An exact viewport height
                    // here would stretch a long page to the room and leave nothing to scroll. A
                    // page that takes the height it is offered and clips to it is exactly the room:
                    // it scrolls what it holds, and what follows its content stands at its foot.
                    height: if fills_height {
                        Dimension::percent(1.0_f32)
                    } else {
                        Dimension::auto()
                    },
                },
                min_size: Size {
                    width: Dimension::length(0.0),
                    height: Dimension::percent(1.0),
                },
                flex_shrink: 0.0,
                ..Default::default()
            },
        );
        tilo_ui_base::widget::register_node(nodes, node, self);
        node
    }

    fn name(&self) -> &'static str {
        "ScrollableContent"
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        self.inner
            .for_each_child(&mut |child| child.collect_damage(regions));
    }
}

impl Widget for Scrollable {
    tilo_ui_base::provides!(dyn tilo_ui_base::widget::controls::ActionControls);

    fn follows_end(&self) -> bool {
        self.follow_end
    }

    fn primary_vertical_scroll(&self) -> Option<tilo_ui_base::widget::PrimaryScrollRegion> {
        Some(tilo_ui_base::widget::PrimaryScrollRegion {
            key: "primary",
            owner_generation: None,
            metrics: self.v_metrics(),
        })
    }
    fn apply_primary_vertical_scroll(
        &mut self,
        action: tilo_ui_base::widget::PrimaryScrollAction,
    ) -> tilo_ui_base::widget::PrimaryScrollResult {
        // As any scroll does, it asks for the frame that places what came into view.
        action.apply_to(self, Self::primary_vertical_scroll, |s, _, next| {
            s.scroll_by(0.0, next as f32 - s.offset_y);
        })
    }

    fn tooltip_side(&self) -> tilo_ui_base::widget::TooltipSide {
        use tilo_ui_base::widget::TooltipSide;
        if self.strip && self.axis_has_vertical() {
            TooltipSide::Beside
        } else {
            TooltipSide::Below
        }
    }

    fn child_clip_rect(&self) -> Option<Rect> {
        Some(self.content_viewport_rect())
    }
    /// Which way its content may go on past it.
    fn layout_info(&self) -> Option<tilo_ui_base::widget::LayoutInfo> {
        use tilo_ui_base::{widget::LayoutInfo, widget::ScrollDirection, widget::ScrollLayout};
        let direction = match self.axis {
            ScrollAxis::Vertical => ScrollDirection::Vertical,
            ScrollAxis::Horizontal => ScrollDirection::Horizontal,
            ScrollAxis::Both => ScrollDirection::Both,
        };
        Some(LayoutInfo::Scroll(ScrollLayout { direction }))
    }
    fn sync(&mut self, s: &AppModel, p: &ModelPath) {
        if let Some(c) = &mut self.child {
            c.sync(s, p);
        }
    }

    /// A glide in progress advances here, once per frame, and moves only
    /// this view: like a wheel that only pans
    /// ([`tilo_ui_base::widget::note_view_only_pan`]) it is no change of the model,
    /// so it does not report one; reporting it synced the app and
    /// republished its resources on every frame of every fling. The host
    /// places the content where the glide took it
    /// ([`tilo_ui_base::widget::note_layout_moved`]).
    fn update(&mut self, s: &AppModel, p: &ModelPath) -> bool {
        if self.glide.is_active() {
            // On the frame's instant, the one its layout reads the view at.
            self.advance_momentum(tilo_ui_base::motion::frame_now());
        }
        // The give springing back moves the content like a glide does.
        if self.give_unplaced() {
            self.scroll_dirty = true;
            self.scroll_unplaced = true;
        }
        // A jump in progress, like a glide, moves only this view.
        self.follow_scroll_to(tilo_ui_base::motion::frame_now());
        // The offset this view is a view of: what its host presents takes the content there by
        // the shared motion, once this view's own motion is done.
        if let Some(bound) = self.bound
            && (self.content_w > 0.0 || self.content_h > 0.0)
            && !self.moving()
            && (self.offset_along_axis() - bound).abs() > 0.5
        {
            self.move_to_bound();
        }
        // Click-and-hold auto-repeat: the host wakes on the repeat's
        // deadline (`next_wake_deadline`), not on animation frames.
        let held = self.hold.is_some() && {
            let before = (self.offset_x, self.offset_y);
            self.advance_hold(tilo_process_services::time::now());
            (self.offset_x, self.offset_y) != before
        };
        if self.scroll_dirty {
            tilo_ui_base::widget::note_layout_moved();
        }
        let child = self.child.as_mut().is_some_and(|c| c.update(s, p));
        held || child
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.height_limit_dirty = false;
        self.gutters_needed.clear();
        self.child_node = self
            .child
            .as_mut()
            .map(|c| c.build_layout(taffy, theme, node_map));
        // Content that only scrolls sideways is as wide as it wants to be
        // (its max-content width), not squeezed into the viewport.
        if matches!(self.axis, ScrollAxis::Horizontal)
            && let Some(child) = self.child_node
            && let Ok(current) = taffy.style(child)
        {
            let mut style = current.clone();
            style.size.width = Dimension::auto();
            if self.content_fills_viewport_width {
                style.min_size.width = Dimension::percent(1.0);
            }
            style.flex_shrink = 0.0;
            let _ = taffy.set_style(child, style);
        }
        // Centred, the content takes the free room above and below it as margin, so it stands in
        // the middle when it fits and starts at the top when it is taller than the view.
        if self.centre
            && self.axis_has_vertical()
            && let Some(child) = self.child_node
            && let Ok(current) = taffy.style(child)
        {
            // A fixed child in a fixed view tells, before the solve, whether it fits: content
            // taller than the view starts at the top. A content-sized one is told after it is
            // measured.
            let centre = match current.size.height.into_option().zip(self.fixed_height) {
                Some((content, viewport)) => content <= viewport + 0.5,
                None => true,
            };
            let mut style = current.clone();
            style.align_self = Some(if centre {
                taffy::AlignSelf::Center
            } else {
                taffy::AlignSelf::FlexStart
            });
            let _ = taffy.set_style(child, style);
        }
        let height = match self.fixed_height {
            Some(px) => Dimension::length(px),
            None if self.fill_parent_height => Dimension::auto(),
            None if self.max_height.is_some() => Dimension::auto(),
            None => Dimension::percent(1.0),
        };
        let metrics = &theme.tokens.metrics;
        self.bar_thickness = f64::from(metrics.scroll_thumb);
        // A single strip already has padding around its controls. Keep the
        // entire draggable track but omit the two margins around it. A
        // persistent bar or contrast override always gets its full gutter.
        let compact = self.strip
            && self.overlay
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast;
        let gutter = if !self.show_scrollbar {
            0.0
        } else if compact {
            metrics.scroll_thumb
        } else {
            metrics.scrollbar_gutter
        };
        self.bar_margin = f64::from((gutter - metrics.scroll_thumb).max(0.0) / 2.0);
        self.content_gutter = gutter;
        let pad_right =
            taffy::LengthPercentage::length(if self.reserve_vertical && self.axis_has_vertical() {
                gutter
            } else {
                0.0
            });
        let pad_bottom = taffy::LengthPercentage::length(
            if self.reserve_horizontal && self.axis_has_horizontal() {
                gutter
            } else {
                0.0
            },
        );
        let style = Style {
            size: Size {
                width: Dimension::percent(1.0),
                height,
            },
            // Growing into the parent's room never takes a content-sized
            // minimum, or a long page would push its parent taller.
            min_size: Size {
                width: Dimension::auto(),
                height: if self.fill_parent_height || (self.strip && self.axis_has_vertical()) {
                    Dimension::length(0.0)
                } else {
                    Dimension::auto()
                },
            },
            flex_basis: if self.fill_parent_height {
                Dimension::length(0.0)
            } else {
                Dimension::auto()
            },
            // A scroller that holds its content is never stretched by the box around it: it
            // stands as tall as what it holds, as every box does. One that fills the room takes it.
            align_self: if self.fill_parent_height {
                Some(taffy::AlignSelf::Stretch)
            } else if self.max_height == Some(f32::INFINITY) {
                Some(taffy::AlignSelf::FlexStart)
            } else {
                None
            },
            // Vertical content must keep its intrinsic height so overflow is
            // measurable. Scope the flex-row cross-axis opt-out to this
            // parent; child `align_self` remains available to normal Row and
            // other manual compositions. Horizontal-only content retains the
            // default cross-axis stretch to the viewport height.
            align_items: self
                .axis_has_vertical()
                .then_some(taffy::AlignItems::FlexStart),
            max_size: Size {
                width: Dimension::auto(),
                height: if self.strip
                    && self.axis_has_vertical()
                    && self.max_height == Some(f32::INFINITY)
                {
                    Dimension::percent(1.0)
                } else {
                    self.max_height
                        .filter(|px| px.is_finite())
                        .map_or(Dimension::auto(), Dimension::length)
                },
            },
            flex_grow: if self.fill_parent_height { 1.0 } else { 0.0 },
            overflow: taffy::Point {
                x: taffy::Overflow::Hidden,
                y: taffy::Overflow::Hidden,
            },
            padding: taffy::Rect {
                left: taffy::LengthPercentage::length(0.0),
                right: pad_right,
                top: if self.balance_track() {
                    pad_bottom
                } else {
                    taffy::LengthPercentage::length(0.0)
                },
                bottom: pad_bottom,
            },
            ..Default::default()
        };
        let node = match self.child_node {
            Some(c) => taffy.parent_node(style, &[c]),
            None => taffy.leaf_node(style),
        };
        let _ = taffy.set_restyled_for_width(node, self.child_node.is_some());
        node_map.insert(node, std::ptr::from_mut::<dyn Widget>(self));
        node
    }

    /// A height limit changed since the view was built is set in every tree the view is laid
    /// out in (a region measures it in a copy first): the flag is spent once a layout applied it.
    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) {
        if !self.height_limit_dirty {
            return;
        }
        let Ok(mut style) = taffy.style(node).cloned() else {
            return;
        };
        let max = self.max_height.map_or(Dimension::auto(), Dimension::length);
        let size = match self.fixed_height {
            Some(px) => Dimension::length(px),
            None if self.fill_parent_height => Dimension::length(0.0),
            None => Dimension::auto(),
        };
        if style.max_size.height != max || style.size.height != size {
            style.max_size.height = max;
            style.size.height = size;
            let _ = taffy.set_style(node, style);
        }
    }

    /// Its bar's gutter, once what it holds turns out to overflow it or to fit.
    fn style_laid_out(
        &mut self,
        styles: &mut taffy::Restyle<'_>,
        laid: &taffy::LayoutOutput,
    ) -> bool {
        let Some(child) = self.child_node else {
            return false;
        };
        let node = styles.node();
        let none = taffy::LengthPercentage::length(0.0);
        let current = styles.style(node);
        let reserved = (
            current.padding.right != none,
            current.padding.bottom != none,
        );
        let content = *styles.laid(child);
        // A document or padded, centred stack leaves a clear margin on both sides.
        // Share the trailing one with the overlay track, even before the
        // page overflows, so typing never moves the column or rewraps it.
        // Keep the separate lane for persistent bars and linked footers.
        let stable_column = self.stable_vertical_gutter && !self.axis_has_horizontal();
        let column = stable_column
            && content.padding.right > 0.0
            && self
                .child
                .as_ref()
                .is_some_and(|child| child.readable_column().is_some());
        let shares_margin = (column
            || (stable_column && self.centre && content.padding.left >= self.content_gutter))
            && self.overlay
            && self.gutter_probe.is_none()
            && content.padding.right >= self.content_gutter;
        let (vertical, horizontal) = if shares_margin {
            (false, false)
        } else {
            self.gutters((laid.size.width, laid.size.height), reserved, &content)
        };
        let mut changed = false;
        // A short window can spend the outer page margins before it
        // needs to scroll. Use the allocated pane, never the height of
        // its contents. Match the web document's top inset at both ends.
        let style = styles.style(child);
        if column
            && !self.centre
            && self.max_height.is_none()
            && style.size.height == Dimension::auto()
            && style.padding.top != none
            && style.padding.bottom != none
        {
            let room = (laid.size.height * 0.1 - 30.0).max(10.0);
            let inset = taffy::LengthPercentage::length(room.min(content.padding.right));
            if style.padding.top != inset || style.padding.bottom != inset {
                let mut style = style.clone();
                style.padding.top = inset;
                style.padding.bottom = inset;
                styles.set_style(child, style);
                changed = true;
            }
        }
        // Centred content takes the free room above and below as margin only while it fits: a
        // page taller than the view starts at its top, where scrolling begins.
        if self.centre && self.axis_has_vertical() {
            let fits = content.size.height <= laid.size.height + 0.5;
            let current = styles.style(child).clone();
            let centred = current.align_self == Some(taffy::AlignSelf::Center);
            if centred != fits {
                let mut style = current;
                style.align_self = Some(if fits {
                    taffy::AlignSelf::Center
                } else {
                    taffy::AlignSelf::FlexStart
                });
                styles.set_style(child, style);
                changed = true;
            }
        }
        if (vertical, horizontal) == reserved {
            return changed;
        }
        let mut style = styles.style(node).clone();
        style.padding.right =
            taffy::LengthPercentage::length(if vertical { self.content_gutter } else { 0.0 });
        style.padding.bottom =
            taffy::LengthPercentage::length(if horizontal { self.content_gutter } else { 0.0 });
        // A centred strip shares a baseline with controls outside its
        // viewport. Balance the track below it as overflow comes and goes.
        if self.balance_track() {
            style.padding.top = style.padding.bottom;
        }
        styles.set_style(node, style);
        true
    }

    // The parent measures a hugging strip before the strip can reserve
    // its track. Repeat that measurement only when the gutter changes,
    // so the thumb never shares a row with the running marks.
    fn adjust_layout_style(
        &mut self,
        tree: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        if !self.horizontal_strip() || self.max_height != Some(f32::INFINITY) {
            return false;
        }
        let (Ok(style), Ok(layout)) = (tree.style(node), tree.layout(node)) else {
            return false;
        };
        let reserved = style.padding.bottom != taffy::LengthPercentage::length(0.0);
        if layout.size.height <= 0.0 || reserved == (layout.padding.bottom > 0.0) {
            return false;
        }
        tree.mark_dirty(node).is_ok()
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.scroll_unplaced = false;
        // The window's own tree holds the limit now ([`Self::size_before_solve`]).
        self.height_limit_dirty = false;
        // Geometry may have moved beneath a stationary pointer. The next
        // same-position event must therefore be routed once again.
        self.cursor_initialized = false;
        // This layout is over: the next one checks the gutters afresh, so
        // content that now fits at full width gives its bar back.
        self.gutters_needed.clear();
        let l = taffy.layout(node).copied().unwrap_or_default();
        // The gutters this layout settled on are the ones its style holds: the parent reads a
        // child's padding before the solve reaches the child, so the layout's own padding misses
        // a gutter set once the content was laid ([`Self::style_laid_out`]).
        let none = taffy::LengthPercentage::length(0.0);
        let (right, bottom) = taffy.style(node).map_or((false, false), |style| {
            (style.padding.right != none, style.padding.bottom != none)
        });
        self.reserve_vertical = self.axis_has_vertical() && right;
        self.reserve_horizontal = self.axis_has_horizontal() && bottom;
        self.rect = tilo_ui_base::widget::placed(&l, origin);
        // An offset carried from a display of another scale lands whole here
        // before anything places or measures against it.
        self.land_offsets();
        // At the end before this layout: a transcript that follows its end stays there.
        let at_end = self.follow_end && self.max_offset_y() - self.offset_y <= FIT_EPS;
        let previous_content = (self.content_w, self.content_h);
        let previous_rest = self.strip_rest;
        let narrower = if self.horizontal_strip() {
            l.size.width + FIT_EPS < self.viewport_w
        } else {
            l.size.height + FIT_EPS < self.viewport_h
        };
        self.viewport_w = l.size.width;
        self.viewport_h = l.size.height;
        // Measure the solved content, including descendant overflow, before
        // clamping. Clamping against only taffy's estimate can repeatedly lose
        // the last pixel when rounded child edges extend beyond that estimate.
        if let Some(child_node) = self.child_node {
            let cl = taffy.layout(child_node).copied().unwrap_or_default();
            self.content_w = cl.content_size.width.max(cl.size.width);
            self.content_h = cl.content_size.height.max(cl.size.height);
        }
        let previous_offset = (self.offset_x, self.offset_y);
        let placing_again = tilo_ui_base::widget::placing_again(taffy);
        self.balance_strip();
        self.strip_span = self.magnified_span(taffy);
        // Content placed below knows what this view shows of it
        // (`widget::layout_clip`), so a long collection lays out only that.
        let origin = self.place_content(taffy);
        if let Some(c) = &mut self.child {
            if let Some(child_node) = self.child_node {
                let cl = taffy.layout(child_node).copied().unwrap_or_default();
                if c.child_clip_rect().is_some() {
                    self.content_w = cl.size.width;
                    self.content_h = cl.size.height;
                } else {
                    self.content_w = cl.content_size.width.max(cl.size.width);
                    self.content_h = cl.content_size.height.max(cl.size.height);
                }

                // taffy's content_size can still cap at the available block for
                // a flex column shorter than the literal sum of its children.
                // Walk the subtree and take the deeper of the two so scrolling
                // always reaches the real last pixel; placed again, the
                // content only moved and the walk would find the same.
                if !placing_again {
                    let (max_x, max_y) = tilo_ui_base::widget::layout::max_edges(c.as_ref());
                    self.walked_h = f32_of_f64((max_y - origin.y).max(0.0));
                    self.walked_w = f32_of_f64((max_x - origin.x).max(0.0));
                }
                // A box placed on the pixel grid can end a pixel past content that fits: the
                // layout's own `FIT_EPS` slack, rounded. That pixel is no overflow, or the bar
                // would stand over rows the view kept no gutter for.
                let rounded_past_fit = self.content_h <= self.effective_viewport_h() + FIT_EPS
                    && self.walked_h <= self.effective_viewport_h() + 1.0;
                if self.walked_h > self.content_h && !rounded_past_fit {
                    self.content_h = self.walked_h;
                }
                // A sideways view's content is as wide as the furthest box it holds, even where
                // the wrapper around it is exactly the viewport's width and reports no overflow
                // of its own.
                if self.axis_has_horizontal() && self.walked_w > self.content_w {
                    self.content_w = self.walked_w;
                }
            }
        }
        // The last child can extend past the flex wrapper. Remember the
        // measured extent so the next hover uses the same scroll range.
        if self.strip {
            let (extent, room) = if self.horizontal_strip() {
                (&mut self.content_w, self.viewport_w)
            } else {
                (&mut self.content_h, self.viewport_h)
            };
            // The lane and its final tile round independently. A one-pixel
            // overhang would put a permanent thumb across the running marks
            // and let a wheel nudge the whole dock by that pixel.
            if *extent <= room + STRIP_FIT_EPS {
                *extent = extent.min(room);
            }
            // If an item leaves during a wave, even the enlarged run can
            // be shorter than the old resting length. Drop that stale
            // range now so a fitting dock never flashes a scroll thumb.
            if self.strip_lift <= 1e-4 || *extent < self.strip_rest {
                self.strip_rest = *extent;
            }
        }
        // A selected tile can move out of reach as the shelf narrows or
        // its resting buttons grow (for example when switching to touch).
        // Ignore hover magnification and leave manual scrolling alone.
        if self.strip && (narrower || self.strip_rest > previous_rest + FIT_EPS) {
            self.kept = None;
        }
        if at_end {
            self.offset_y = self.max_offset_y();
        }
        self.clamp();
        if previous_offset != (self.offset_x, self.offset_y) {
            // A restored offset or a resize may need clamping. Publish
            // geometry at the final offset in this same layout pass.
            self.place_content(taffy);
        }
        // Where the content's detents stand at this layout's offsets, for the
        // release, the key and the reveal that settle on one.
        self.collect_snap_points();
        // Flash the overlay bar the first frame content overflows.
        // Placed again, focus is where it was and stands revealed.
        if self.reveal_focus && !placing_again {
            fn focused(
                widget: &dyn Widget,
                path: &mut Vec<usize>,
                viewport_height: f64,
            ) -> Option<(Vec<usize>, Rect)> {
                if widget.is_focusable() && widget.is_focused() {
                    return Some((path.clone(), widget.get_rect()));
                }
                for (index, child) in widget.children().into_iter().enumerate() {
                    path.push(index);
                    if let Some((path, rect)) = focused(child, path, viewport_height) {
                        let rect = widget
                            .focus_reveal_context()
                            .filter(|context| context.height() <= viewport_height)
                            .unwrap_or(rect);
                        return Some((path, rect));
                    }
                    path.pop();
                }
                None
            }
            let focus = self.child.as_ref().and_then(|child| {
                focused(
                    child.as_ref(),
                    &mut Vec::new(),
                    f64::from(self.effective_viewport_h()),
                )
            });
            let focus = focus.map(|(path, rect)| (path, self.strip_context(rect)));
            let path = focus.as_ref().map(|(path, _)| path.clone());
            // The first keyboard reveal can precede the dock spring. Follow
            // the growing run only while it changes the scroll extent, so
            // paging and pointer scrolling can still leave the tile behind.
            let growing = self.strip
                && previous_content != (self.content_w, self.content_h)
                && tilo_ui_base::focus_visible::navigating()
                && focus.as_ref().is_some_and(|(_, rect)| {
                    let clip = self.content_viewport_rect();
                    (self.axis_has_horizontal()
                        && rect.width() <= clip.width()
                        && (rect.x0 < clip.x0 || rect.x1 > clip.x1))
                        || (self.axis_has_vertical()
                            && rect.height() <= clip.height()
                            && (rect.y0 < clip.y0 || rect.y1 > clip.y1))
                });
            if path != self.last_focus_path || growing {
                self.last_focus_path = path;
                if let Some((_, rect)) = focus {
                    self.reveal_focus_rect(rect);
                    self.place_content(taffy);
                }
            }
        }
        self.reveal_asked(taffy);
        let scrollable_now = self.vbar_active() || self.hbar_active();
        if self.strip && self.show_scrollbar && !scrollable_now {
            // A fitting strip has nothing to reveal. Defer the lookup until
            // it overflows, including when the viewport shrinks around it.
            self.kept = None;
        } else {
            self.keep_asked(taffy);
        }
        // Content that has just begun to overflow is something to scroll, not
        // something the person did: an overlay bar appears when they scroll
        // (or reach for it), never because a window was opened at a size its
        // content does not fit or because a resize made it overflow. A bar
        // that is always drawn is repainted so the thumb shows at once.
        if scrollable_now && !self.was_overflowing {
            self.bar_dirty = true;
            if !self.overlay && self.last_activity.is_none() {
                self.wake();
            }
        }
        self.was_overflowing = scrollable_now;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, tr, theme, mut env) = ctx.parts();
        self.reduce_motion_active = theme.reduce_motion;
        self.motion = theme.motion();
        let corners = tilo_ui_base::scroll::scrollbar::SurfaceCorners::seen(theme, transform);
        if corners != self.corners {
            self.corners = corners;
            self.bar_dirty = true;
        }
        // A frame is drawn once: the part of the content it shows is told once, when it moved.
        self.tell_in_view();
        let clip = self.paint_clip_rect(theme);
        self.shown.note(Shown {
            offset: self.drawn_offset(),
            clip,
            transform: tilo_ui_base::scroll_copy::on_screen(transform),
            overlays: self.copy_overlays(clip),
        });
        // A magnified shortcut crosses the thin position marker. Keep the
        // marker behind it until the person reaches for the bar itself.
        let behind_strip = self.strip
            && self.overlay
            && self.bar_margin == 0.0
            && self.strip_lift > 1e-4
            && !self.bar_pinned();
        if behind_strip {
            self.draw_scrollbars(scene, transform, theme);
        }
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            BlendMode::default(),
            1.0,
            transform,
            &clip,
        );
        // A contracting strip can still paint whole controls beyond its
        // new ends. Cull against that same span until the slide finishes.
        // Keep the cross-axis bleed decorative and hit testing unchanged.
        let mut visible = self.content_viewport_rect();
        if self.horizontal_strip() {
            visible.x0 = clip.x0;
            visible.x1 = clip.x1;
        } else if self.strip && matches!(self.axis, ScrollAxis::Vertical) {
            visible.y0 = clip.y0;
            visible.y1 = clip.y1;
        }
        let previous_viewport = env.push_viewport(visible);
        // After a long jump the content fades in where it landed.
        let opacity = self.scroll_to.opacity(tilo_ui_base::motion::frame_now());
        self.fade_drawn.set(opacity);
        let fading = opacity < 1.0;
        if fading {
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                BlendMode::default(),
                opacity,
                transform,
                &clip,
            );
        }
        // Unless fading in, what a copy keeps is not drawn (`draw_cull`).
        let keep = self.shown.keep().filter(|_| !fading);
        let windows = crate::control_hints::anchors::windows_drawn();
        let keeping = keep.is_some();
        if let Some(c) = &mut self.child {
            tilo_ui_base::draw_cull::keeping(scene, keep, |scene| {
                tilo_ui_base::widget::draw_child(c.as_mut(), scene, transform, tr, theme, &env);
            });
        }
        // Windows drawn along a row that scrolls sideways: those scrolled past either end lie out
        // of view, which the shell's control hints teach the way to.
        if crate::control_hints::anchors::windows_drawn() != windows {
            self.holds_windows = true;
            if self.axis_has_horizontal() {
                let max_x = (self.content_w - self.viewport_w).max(0.0);
                crate::control_hints::anchors::windows_beyond(
                    self.offset_x > 0.5,
                    self.offset_x < max_x - 0.5,
                );
            }
        } else if !keeping {
            self.holds_windows = false;
        }
        if fading {
            scene.pop_layer();
        }
        env.pop_viewport(previous_viewport);
        if self.strip {
            self.draw_edge_fades(scene, transform, theme);
        }
        scene.pop_layer();
        if !self.strip {
            self.draw_edge_fades(scene, transform, theme);
        }
        if !behind_strip {
            self.draw_scrollbars(scene, transform, theme);
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "ordered pointer capture, child-first wheel dispatch, and clip routing share one event boundary"
    )]
    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.cursor_initialized = false;
                self.content_hovered = false;
                let mut changed = self.vbar.set_hover(false)
                    | self.hbar.set_hover(false)
                    | std::mem::take(&mut self.pointer_near_bar).contains(&true);
                if matches!(event, WindowEvent::Focused(false)) {
                    changed |=
                        self.vbar.release() | self.hbar.release() | self.hold.take().is_some();
                }
                if changed {
                    self.wake();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                match self.on_cursor_moved(*position, ctx.scale_factor) {
                    CursorMoveOutcome::DragConsumed => {
                        *ctx.handled = true;
                        return;
                    }
                    // Only the scrollbar bookkeeping is coalesced. Descendants
                    // may have lost hover on CursorLeft, or changed their own
                    // interaction state without moving this pointer.
                    CursorMoveOutcome::Forward | CursorMoveOutcome::Coalesced => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let cur = self.last_cursor;
                // Thumb press → drag; track press → page + hold.
                if self.on_track_or_thumb_press(cur) {
                    *ctx.focus_target = Some(ctx.node_id);
                    *ctx.handled = true;
                    return;
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let had_hold = self.hold.take().is_some();
                let dragged = self.vbar.is_dragging() || self.hbar.is_dragging();
                if self.vbar.release() || self.hbar.release() || had_hold {
                    if self.cursor_initialized {
                        self.update_bar_hover(self.last_cursor);
                    }
                    self.wake();
                    // A bar dragged and let go settles on a detent like a
                    // finger does.
                    if dragged && self.snaps() {
                        self.settle_snap((0.0, 0.0), tilo_ui_base::tokens::MotionSource::Pointer);
                    }
                    self.scroll_dirty = true;
                    self.scroll_unplaced = true;
                    *ctx.handled = true;
                    return;
                }
            }
            _ => {}
        }
        if let WindowEvent::MouseWheel { delta, phase, .. } = event {
            if *ctx.handled || !self.content_viewport_rect().contains(self.last_cursor) {
                return;
            }
            // The deepest region under the pointer gets first refusal. At its
            // boundary it leaves the event unhandled so this viewport can move.
            if let Some(child) = &mut self.child
                && let Some(child_node) = self.child_node
            {
                child.handle_event(event, &mut ctx.reborrow(ctx.path, child_node));
                if *ctx.handled {
                    return;
                }
            }
            // Ctrl+scroll zooms (`crate::content_zoom`): what no child took
            // goes to the window, never into a scroll.
            if tilo_ui_controls::content_zoom::is_zoom_scroll(event, ctx.modifiers) {
                return;
            }
            // Only consume when it moved the view, so an at-the-edge wheel
            // bubbles to an outer/sibling scroll region.
            *ctx.handled = self.on_wheel(
                delta,
                *phase,
                ctx.modifiers.state().shift_key(),
                ctx.scale_factor,
            );
            let shift = ctx.modifiers.state().shift_key();
            let moved_x = matches!(self.axis, ScrollAxis::Horizontal)
                || match delta {
                    winit::event::MouseScrollDelta::LineDelta(x, y) => {
                        *x != 0.0 || (shift && *y != 0.0)
                    }
                    winit::event::MouseScrollDelta::PixelDelta(p) => {
                        p.x.abs() > p.y.abs() || (shift && p.y != 0.0)
                    }
                };
            // Every child refused it and it moved only this view: nothing
            // the app publishes changed.
            if *ctx.handled {
                tilo_ui_base::widget::note_view_only_pan();
                // A sideways scroll along a row of windows moves the view across them.
                if self.holds_windows && self.axis_has_horizontal() && moved_x {
                    crate::control_hints::performed::note(
                        crate::control_hints::performed::Performed::PannedView,
                    );
                }
            }
            return;
        }

        // Clipping is an interaction boundary as well as a paint boundary.
        // In particular, a control translated beneath a sticky footer must
        // not retain hover or receive a press merely because its un-clipped
        // layout rect still contains the pointer. A child that already owns
        // pointer capture continues receiving motion/release so drag and
        // pressed-state cleanup remain correct.
        // A menu open anywhere in the content holds the pointer as a capture does: its
        // `modal_capture` reaches up through every container, where `wants_pointer_capture`
        // is only what each container chose to pass on.
        let child_has_capture = self
            .child
            .as_ref()
            .is_some_and(|child| tilo_ui_base::widget::holds_pointer(child.as_ref()));
        let pointer_in_content = match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.content_viewport_rect().contains(ctx.logical(position))
            }
            WindowEvent::MouseInput { .. } => {
                self.content_viewport_rect().contains(self.last_cursor)
            }
            _ => true,
        };
        // A capturing child also gets presses outside: what it shows past
        // the clip (an open menu) is chosen or dismissed by them.
        let child_pointer_allowed = pointer_in_content
            || (child_has_capture
                && matches!(
                    event,
                    WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. }
                ));
        if !child_pointer_allowed {
            // End hover once when crossing the clip. The leave must not
            // consume the motion headed to a neighbouring view.
            if let WindowEvent::CursorMoved { device_id, .. } = event
                && std::mem::take(&mut self.content_hovered)
                && let Some(child) = &mut self.child
                && let Some(node) = self.child_node
            {
                let mut handled = false;
                let mut leave = ctx.reborrow(ctx.path, node);
                leave.handled = &mut handled;
                child.handle_event(
                    &WindowEvent::CursorLeft {
                        device_id: *device_id,
                    },
                    &mut leave,
                );
            }
            return;
        }
        if let Some(child) = &mut self.child
            && let Some(child_node) = self.child_node
        {
            if matches!(event, WindowEvent::CursorMoved { .. }) {
                self.content_hovered = true;
            }
            child.handle_event(event, &mut ctx.reborrow(ctx.path, child_node));
        }
        // A focused control takes its own navigation keys first, even when the
        // pane also has focus. End on a slider sets its maximum. Page keys
        // left alone by a field can also page the surrounding view.
        if !*ctx.handled
            && let WindowEvent::KeyboardInput { event: ke, .. } = event
            && ke.state == ElementState::Pressed
        {
            let page = matches!(
                ke.logical_key,
                winit::keyboard::Key::Named(
                    winit::keyboard::NamedKey::PageUp | winit::keyboard::NamedKey::PageDown
                )
            );
            if page
                && !ctx.modifiers.state().intersects(
                    winit::keyboard::ModifiersState::CONTROL
                        | winit::keyboard::ModifiersState::ALT
                        | winit::keyboard::ModifiersState::SUPER,
                )
                && (self.focused
                    || self
                        .child
                        .as_deref()
                        .is_some_and(crate::widget::context_menu_area::focus_within))
            {
                let before = (self.offset_x, self.offset_y);
                self.on_navigation_key(&ke.logical_key);
                *ctx.handled = (self.offset_x, self.offset_y) != before;
            } else if !page && self.focused {
                *ctx.handled = self.on_navigation_key(&ke.logical_key);
            }
        }
        // An already-focused editor can consume a press without requesting
        // focus again. Only use the pane as a fallback for an unhandled
        // background press; never displace the child's existing focus.
        if !*ctx.handled
            && ctx.focus_target.is_none()
            && pointer_in_content
            && !self
                .child
                .as_deref()
                .is_some_and(crate::widget::context_menu_area::focus_within)
            && matches!(
                event,
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                }
            )
        {
            *ctx.focus_target = Some(ctx.node_id);
        }
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.child
            .as_ref()
            .map(|c| c.as_ref() as &dyn Widget)
            .into_iter()
            .collect()
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if let Some(child) = &self.child {
            visitor(child.as_ref());
        }
    }

    /// Its content under what the view shows of it: a long column below
    /// visits only the children near the viewport.
    fn for_each_child_in_clip(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if let Some(child) = &self.child {
            tilo_ui_base::widget::with_layout_clip(self.content_viewport_rect(), || {
                visitor(child.as_ref());
            });
        }
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.child
            .as_mut()
            .map(|c| c.as_mut() as &mut (dyn Widget + '_))
            .into_iter()
            .collect()
    }

    fn name(&self) -> &'static str {
        "Scrollable"
    }

    /// Non-overflowing wrappers stay out of the tab order.
    fn is_focusable(&self) -> bool {
        self.show_scrollbar && (self.vbar_active() || self.hbar_active())
    }
    fn set_focus(&mut self, focused: bool) {
        if self.focused != focused {
            self.focused = focused;
            self.wake();
        }
    }
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn wants_pointer_capture(&self) -> bool {
        self.vbar.is_dragging()
            || self.hbar.is_dragging()
            || self.hold.is_some()
            || self
                .child
                .as_ref()
                .is_some_and(|c| c.wants_pointer_capture())
    }

    fn needs_animation_frame(&self) -> bool {
        self.glide.is_active()
            || self.give_unplaced()
            || self.jump_in_progress()
            || self.bar_motion_in_progress()
            || self.needs_terminal_fade_frame()
            || self
                .child
                .as_ref()
                .is_some_and(|c| c.needs_animation_frame())
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        self.fade_start_deadline_at(tilo_ui_base::motion::frame_now())
            .into_iter()
            .chain(self.hold.map(|hold| hold.next_at))
            .chain(
                self.child
                    .as_ref()
                    .and_then(|child| child.next_wake_deadline()),
            )
            .min()
    }

    /// Wheel activity damages the viewport immediately. During the opaque
    /// hold the thumb stays unchanged; only the fade itself needs new damage.
    fn needs_redraw(&self) -> bool {
        self.scroll_dirty
            || self.content_fading()
            || self.bar_dirty
            || self.bar_motion_in_progress()
            || self.needs_terminal_fade_frame()
            || self
                .child
                .as_ref()
                .is_some_and(|c| c.needs_redraw() || c.needs_animation_frame())
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.content_fading() {
            regions.push(self.rect);
            return;
        }
        if self.scroll_dirty {
            match self.shown.compare(self, regions) {
                tilo_ui_base::scroll_copy::Since::Copied => {
                    // What changed in the content besides moving, where its
                    // widgets say; the host carries it with the copy.
                    let clip = self.shown.drawing().map_or(self.rect, |shown| shown.clip);
                    if let Some(child) = &self.child {
                        let first = regions.len();
                        tilo_ui_base::widget::with_layout_clip(
                            self.content_viewport_rect(),
                            || {
                                child.collect_damage(regions);
                            },
                        );
                        if let Some(changed) = regions.get_mut(first..) {
                            for rect in changed {
                                *rect = rect.intersect(clip);
                            }
                        }
                    }
                    return;
                }
                tilo_ui_base::scroll_copy::Since::Repaint => {
                    regions.push(self.rect);
                    return;
                }
                // Scrolled back where the screen shows it: only what changed.
                tilo_ui_base::scroll_copy::Since::Still => {}
            }
        }

        if let Some(child) = &self.child {
            let first = regions.len();
            tilo_ui_base::widget::with_layout_clip(self.content_viewport_rect(), || {
                child.collect_damage(regions);
            });
            if let Some(child_regions) = regions.get_mut(first..) {
                for rect in child_regions {
                    *rect = rect.intersect(self.rect);
                }
            }
        }
        if self.bar_dirty || self.bar_motion_in_progress() || self.needs_terminal_fade_frame() {
            for bar in [self.vertical_track(), self.horizontal_track()]
                .into_iter()
                .flatten()
            {
                regions.push(bar);
            }
        }
    }

    /// A scroll demands `apply_layout` even though nothing changed size.
    fn is_layout_dirty(&self) -> bool {
        self.scroll_unplaced || self.child.as_ref().is_some_and(|c| c.is_layout_dirty())
    }

    /// `scroll_dirty` alone must NOT force a full `compute_layout` — only a
    /// measure-dirty descendant does — or every scroll frame
    /// re-solves the whole content tree.
    fn layout_needs_measure(&self) -> bool {
        self.child
            .as_ref()
            .is_some_and(|c| c.layout_needs_measure())
    }

    fn mark_drawn(&mut self) {
        // Not drawn this frame (hidden, culled, or a cache above it reused),
        // what the screen shows where it lies is not known to be its content:
        // the next scroll repaints its viewport before copies resume.
        self.shown.present();
        self.fade_shown = self.fade_drawn.get();
        self.scroll_dirty = false;
        self.bar_dirty = false;
        self.terminal_bar_damage.set(false);
        if let Some(c) = &mut self.child {
            c.mark_drawn();
        }
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn reveal_descendant(&mut self, target: *const dyn Widget, rect: Rect) -> bool {
        let Some(child) = &mut self.child else {
            return false;
        };
        if !child.stands_for(target.cast::<()>()) && !child.reveal_descendant(target, rect) {
            return false;
        }
        if self.strip {
            self.reveal_focus_rect(self.strip_context(rect));
            return true;
        }
        let viewport = self.content_viewport_rect();
        let x = tilo_ui_base::num::f32_of_f64(rect.x0 - viewport.x0 + f64::from(self.offset_x));
        let y = tilo_ui_base::num::f32_of_f64(rect.y0 - viewport.y0 + f64::from(self.offset_y));
        let (w, h) = (
            tilo_ui_base::num::f32_of_f64(rect.width()),
            tilo_ui_base::num::f32_of_f64(rect.height()),
        );
        // Keep enough surrounding context to identify a form control after
        // keyboard traversal. Merely placing a focused field flush against
        // the viewport edge can hide its label and the adjacent action,
        // producing an apparently anonymous text box on compact setup pages.
        // The margin is capped so very small viewports still prioritise the
        // control itself.
        let context = (self.effective_viewport_h() * 0.12).clamp(16.0, 56.0);
        // What already stands in the view with the context that fits around it moves nothing:
        // Tab onto a control the person sees with its label, or onto a list the view shows all
        // of (no context fits around it), leaves the page where they are reading.
        let (ox, oy) = self
            .scroll_to
            .target()
            .map_or((self.offset_x, self.offset_y), |target| {
                (f32_of_f64(target.x), f32_of_f64(target.y))
            });
        let (view_w, view_h) = (self.viewport_w, self.effective_viewport_h());
        let fits = |room: f32, size: f32| context.min(((room - size) / 2.0).max(0.0));
        let (cx, cy) = (fits(view_w, w), fits(view_h, h));
        let (content_w, content_h) = (self.content_w.max(x + w), self.content_h.max(y + h));
        if (x - cx).max(0.0) >= ox
            && (y - cy).max(0.0) >= oy
            && (x + w + cx).min(content_w) <= ox + view_w
            && (y + h + cy).min(content_h) <= oy + view_h
        {
            return true;
        }
        self.scroll_into_view_at_once(
            (x - context).max(0.0),
            (y - context).max(0.0),
            w + context * 2.0,
            h + context * 2.0,
        );
        true
    }

    /// The meaningful label belongs to whatever it wraps; a region that
    /// becomes a keyboard stop carries its own ([`Self::with_label`]).
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let mut node = AccessNode::new(Role::Group);
        if let Some(label) = &self.label {
            node = node.with_name(label.clone());
        }
        Some(match &self.semantic_key {
            Some(key) => node.with_semantic_key(key.clone()),
            None => node,
        })
    }

    fn take_structure_dirty(&mut self) -> bool {
        let own = std::mem::take(&mut self.structure).rebuilds();
        self.child
            .as_mut()
            .is_some_and(|c| c.take_structure_dirty())
            | own
    }

    /// The view adds no structure of its own but a content replaced in place,
    /// which is described: a change its content can describe (a long list
    /// mounting the rows a scroll brought near) stays described.
    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        let own = std::mem::take(&mut self.structure);
        self.child
            .as_mut()
            .map_or(own, |child| own.join(child.take_structure_change()))
    }
}

impl tilo_ui_base::widget::controls::ActionControls for Scrollable {
    fn action_control_bindings(&self) -> Vec<tilo_ui_base::widget::ControlBindingMetadata> {
        tilo_ui_base::widget::controls::children_action_control_bindings(self)
    }
    fn has_action_control_bindings(&self) -> bool {
        tilo_ui_base::widget::controls::children_have_action_control_bindings(self)
    }
}

mod component;
pub use component::ScrollProps;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    #![allow(
        dead_code,
        clippy::expect_used,
        clippy::unwrap_used,
        clippy::wildcard_imports,
        reason = "shared test-support helpers"
    )]
    use super::*;
    use std::collections::HashMap;
    use taffy::{NodeId, Style, TaffyTree};
    use tilo_ui_base::theme::Theme;
    use tilo_ui_base::widget::{Element, TaffyTreeExt, Widget};
    use tilo_ui_controls::widget::{Column, Text};
    use vello::kurbo::{Point, Rect};
    use winit::event::{ElementState, MouseButton, WindowEvent};
    pub fn vertical(content_h: f32) -> Scrollable {
        let mut s = Scrollable::new_vertical();
        s.rect = Rect::new(0.0, 0.0, 200.0, 300.0);
        s.set_viewport_size(200.0, 300.0);
        s.set_content_size(200.0, content_h);
        s
    }
    pub fn mouse(state: ElementState) -> WindowEvent {
        tilo_ui_base::synthetic_input::mouse_input(state, MouseButton::Left)
    }
    /// Solve `root` the way the host does: measure, adjust, repeat.
    pub fn host_solve(root: &mut dyn Widget, width: f32, height: f32) {
        crate::test_support::host_solve(root, width, height);
    }
    pub fn tall_child() -> Element {
        let mut col = Column::new().with_intrinsic_height();
        for i in 0..40 {
            col = col.push(Box::new(Text::new(&format!("row {i}"))));
        }
        Box::new(col)
    }
    pub fn both(content_w: f32, content_h: f32) -> Scrollable {
        let mut s = Scrollable::new(ScrollAxis::Both);
        s.rect = Rect::new(0.0, 0.0, 300.0, 300.0);
        s.set_viewport_size(300.0, 300.0);
        s.set_content_size(content_w, content_h);
        s
    }
    /// A field that holds the keyboard focus and handles no key: a note's
    /// paragraph has no page of its own to move through.
    #[tilo_ui_base::component::not_a_component(
        framework,
        "a test's field that holds the keyboard focus"
    )]
    pub struct FocusedField {
        pub rect: Rect,
    }
    impl Widget for FocusedField {
        fn build_layout(
            &mut self,
            taffy: &mut TaffyTree<()>,
            _theme: &Theme,
            node_map: &mut HashMap<NodeId, *mut dyn Widget>,
        ) -> NodeId {
            let style = Style {
                size: taffy::Size::from_lengths(200.0, 2000.0),
                ..Default::default()
            };
            taffy.widget_leaf(style, node_map, self)
        }

        fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
            self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        }

        fn is_focused(&self) -> bool {
            true
        }

        fn name(&self) -> &'static str {
            "FocusedField"
        }

        fn get_rect(&self) -> Rect {
            self.rect
        }
    }
    /// A 100 px block that asks a scroll view around it to keep it in view, by `name`.
    #[tilo_ui_base::component::not_a_component(
        framework,
        "a test's block that asks to be kept in view"
    )]
    pub struct Kept {
        pub rect: Rect,
        pub name: &'static str,
    }
    impl Widget for Kept {
        fn build_layout(
            &mut self,
            taffy: &mut TaffyTree<()>,
            _theme: &Theme,
            node_map: &mut HashMap<NodeId, *mut dyn Widget>,
        ) -> NodeId {
            let style = Style {
                size: taffy::Size::from_lengths(100.0, 100.0),
                ..Default::default()
            };
            taffy.widget_leaf(style, node_map, self)
        }

        fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
            self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        }

        fn name(&self) -> &'static str {
            "Kept"
        }

        fn get_rect(&self) -> Rect {
            self.rect
        }

        fn kept_in_view(&self) -> Option<&str> {
            Some(self.name)
        }
    }
    /// Lay `scroll` out `height` tall, as a window solves it: whether it holds a gutter for its bar.
    pub fn pass(
        scroll: &mut Scrollable,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        nodes: &HashMap<NodeId, *mut dyn Widget>,
        height: f32,
    ) -> bool {
        let mut text = TextRenderer::new();
        let mut style = taffy.style(node).unwrap().clone();
        style.size = taffy::Size {
            width: Dimension::length(400.0),
            height: Dimension::length(height),
        };
        taffy.set_style(node, style).unwrap();
        tilo_ui_base::widget::layout::solve_built(
            scroll,
            taffy,
            (node, node),
            nodes,
            taffy::Size::max_content(),
            &mut text,
        )
        .unwrap();
        scroll.apply_layout(taffy, node, vello::kurbo::Point::ZERO);
        taffy.style(node).unwrap().padding.right != taffy::LengthPercentage::length(0.0)
    }
}

#[cfg(test)]
#[path = "scrollable_column_tests.rs"]
mod column_tests;
#[cfg(test)]
#[path = "scrollable_gutter_tests.rs"]
mod gutter_tests;
#[cfg(test)]
#[path = "scrollable_tests.rs"]
mod tests;

/// What a scroll view's tests read and drive from outside the module.
#[cfg(feature = "test-support")]
impl Scrollable {
    /// The detents the content snaps to, along x.
    #[must_use]
    pub fn test_snap_x(&self) -> &[f32] {
        &self.snap_x
    }

    /// Set the motion the view settles with.
    pub fn test_set_motion(&mut self, motion: tilo_ui_base::tokens::EffectiveMotion) {
        self.motion = motion;
    }

    /// Move the content by `dx`, `dy`, as a finger or touchpad reports it.
    pub fn test_pan(&mut self, dx: f32, dy: f32) -> bool {
        self.pan(dx, dy)
    }

    /// Turn a wheel's delta into a scroll.
    pub fn test_on_wheel(
        &mut self,
        delta: &winit::event::MouseScrollDelta,
        phase: winit::event::TouchPhase,
        shift: bool,
        scale_factor: f64,
    ) -> bool {
        self.on_wheel(delta, phase, shift, scale_factor)
    }

    /// Whether the view settles on a detent.
    #[must_use]
    pub fn test_snaps(&self) -> bool {
        self.snaps()
    }

    /// Move the content by `dx`, `dy`.
    pub fn test_move_by(&mut self, dx: f32, dy: f32) {
        self.move_by(dx, dy);
    }
}
