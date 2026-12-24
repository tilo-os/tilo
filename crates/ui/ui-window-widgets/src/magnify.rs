//! [`Magnify`]: one item of a dock that grows under the pointer, and settles back when it
//! leaves, so a run of items reads as a dock rather than a row of buttons.
//!
//! The pointer's place is the toolkit's own ([`last_pointer`]), noted by the host as it hands
//! input to the widgets: the item itself receives no move once the pointer is off it, so a view
//! that tracked hover would stall at its last place.

use std::cell::Cell;
use std::collections::HashMap;

use crate::ChromeEdge;
use crate::window_preview::DockPicture;

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect, Vec2};

use tilo_ui_base::component::{Component, Described, PartViews};
use tilo_ui_base::motion::{ControlChange, MotionValue, frame_now, last_pointer};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::EffectiveMotion;
use tilo_ui_base::widget::{DrawChild, Element, Spacer, Widget};

#[derive(Clone, Copy)]
pub(crate) struct RunLayout {
    pub growth: f64,
    pub margin: Rect,
    /// Count the floating dock’s items even while a hovered item is leaving.
    pub tiles: Option<usize>,
    pub edge: ChromeEdge,
    pub shift: Vec2,
    pub spare: f64,
    pub held: bool,
    /// Shared keyboard anchor or corrected pointer for the magnification wave.
    pub focus: Option<Point>,
    /// Signed displacement of the wave on either side of the pointed tile.
    pub skew: f64,
    /// Pointer travel within the band, shared by all the tiles on this frame.
    pub travel: f64,
}

thread_local! {
    // A neighbour can push an unscaled tile sideways. Only a fully
    // rested run gives us new pointer anchors for its children.
    static RUN: std::cell::Cell<RunLayout> = const { std::cell::Cell::new(RunLayout {
        growth: 0.0,
        margin: Rect::ZERO,
        tiles: None,
        edge: ChromeEdge::Bottom,
        shift: Vec2::ZERO,
        spare: f64::INFINITY,
        held: false,
        focus: None,
        skew: 0.0,
        travel: 0.0,
    }) };
}

/// Scope the dock's layout pass, restoring the enclosing dock even on unwind.
pub(crate) fn layout_run<T>(run: RunLayout, layout: impl FnOnce() -> T) -> T {
    struct Restore(RunLayout);
    impl Drop for Restore {
        fn drop(&mut self) {
            RUN.set(self.0);
        }
    }
    let _restore = Restore(RUN.replace(run));
    layout()
}

// Use the resting centre, never the shifting button bounds. The button
// can sit inside multiple view wrappers, badges and overlays.
fn focused_anchor(widget: &dyn Widget, anchor: Option<Point>) -> Option<Point> {
    let anchor = widget
        .as_any()
        .and_then(|v| v.downcast_ref::<Magnify>())
        .filter(|tile| !tile.rest.is_zero_area())
        .map(|tile| tile.rest.center())
        .or(anchor);
    if widget.is_focused() {
        return anchor;
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        if found.is_none() {
            found = focused_anchor(child, anchor);
        }
    });
    found
}

/// The pointer can jump to the centre of a shortcut displaced by a
/// neighbour. Resolve that jump against the last frame once, before any
/// of the shortcuts update. Measuring again as they grow would oscillate.
#[derive(Default)]
pub(crate) struct DockPointer {
    last: Option<Point>,
    offset: f64,
    skew: f64,
}

/// A reserved dock owns the inset between the shortcut and its edge.
/// Project only the short axis. The gap between apps carries the wave,
/// but never turns into a button or a resize handle.
pub(crate) fn edge_point(edge: ChromeEdge, margin: Rect, at: Point) -> Point {
    if !margin.contains(at) {
        return at;
    }
    match edge {
        ChromeEdge::Bottom => Point::new(at.x, margin.y0 - 1.0),
        ChromeEdge::Top => Point::new(at.x, margin.y1 + 1.0),
        ChromeEdge::Leading => Point::new(margin.x1 + 1.0, at.y),
        ChromeEdge::Trailing => Point::new(margin.x0 - 1.0, at.y),
    }
}

/// Query only the visible shortcut on this part of the strip. A sibling
/// such as the clock or a resize grip must not inherit the shortcut's reach.
pub(crate) fn at_shortcut<T>(
    widget: &dyn Widget,
    point: Point,
    query: &impl Fn(&dyn Widget, Point) -> Option<T>,
) -> Option<T> {
    if let Some(tile) = widget.as_any().and_then(|v| v.downcast_ref::<Magnify>()) {
        if tile.rect.contains(point) && tile.clip.is_none_or(|clip| clip.contains(point)) {
            return query(tile, point);
        }
        return None;
    }
    let mut hit = None;
    widget.for_each_child(&mut |child| {
        if hit.is_none() {
            hit = at_shortcut(child, point, query);
        }
    });
    hit
}

impl DockPointer {
    /// Move the peak with a shortcut revealed under a resting pointer.
    pub(crate) fn carry(&mut self, delta: f64) {
        self.offset += delta;
    }

    fn aim(&mut self, dock: &dyn Widget, edge: ChromeEdge, margin: Rect) -> Option<Point> {
        let Some(at) = last_pointer() else {
            *self = Self::default();
            return None;
        };
        let at = edge_point(edge, margin, at);
        let previous = self.last.replace(at)?;
        let bounds = dock.get_rect();
        if !bounds.contains(at) {
            self.offset = 0.0;
            self.skew = 0.0;
            return None;
        }
        let horizontal = matches!(edge, ChromeEdge::Top | ChromeEdge::Bottom);
        // Re-entry can be perpendicular to the shelf. Resolve the hit
        // like a jump even when the pointer returns along the short axis.
        let distance = if !bounds.contains(previous) {
            f64::INFINITY
        } else if horizontal {
            (at.x - previous.x).abs()
        } else {
            (at.y - previous.y).abs()
        };
        if distance > 0.0 {
            // Give the correction back as the pointer travels, never on
            // a timer while the reader is deciding whether to click.
            self.skew = self.skew.signum() * (self.skew.abs() - distance).max(0.0);
            self.offset = self.offset.signum() * (self.offset.abs() - distance).max(0.0);
            if distance > REACH
                && let Some((offset, skew)) = jump_offset(dock, at, distance, horizontal)
            {
                self.offset = offset;
                self.skew = skew;
            }
        }
        if self.offset == 0.0 {
            None
        } else if horizontal {
            Some(Point::new(at.x + self.offset, at.y))
        } else {
            Some(Point::new(at.x, at.y + self.offset))
        }
    }
}

fn jump_offset(
    widget: &dyn Widget,
    at: Point,
    distance: f64,
    horizontal: bool,
) -> Option<(f64, f64)> {
    if let Some(tile) = widget.as_any().and_then(|v| v.downcast_ref::<Magnify>()) {
        if tile.zoom <= 0.0
            || tile.rest.is_zero_area()
            || !tile.rect.contains(at)
            || tile.clip.is_some_and(|r| !r.contains(at))
        {
            return None;
        }
        let (width, delta, shift) = if horizontal {
            (
                tile.rest.width(),
                at.x - tile.rect.center().x,
                tile.rest.center().x - tile.rect.center().x,
            )
        } else {
            (
                tile.rest.height(),
                at.y - tile.rect.center().y,
                tile.rest.center().y - tile.rect.center().y,
            )
        };
        if distance < width * 0.5 {
            return None;
        }
        // On the outer half of a displaced face the pointer may already
        // be beyond the resting slot. Following it there would push this
        // shortcut back past the pointer. Aim at the slot centre and keep
        // some lift on the incoming side for the overhang. Sample only
        // the pre-jump geometry, just as for a hit on the painted centre.
        if delta * shift < 0.0 {
            let overhang = ((delta - shift).abs() - width * 0.5).max(0.0);
            // Keep the peak on the hit shortcut. Skew its neighbours
            // toward the incoming side instead of moving the whole peak
            // back onto the app the pointer just left.
            let skew = (2.0 * overhang.min(delta.abs())).min(0.65 * width);
            return Some((shift - delta, shift.signum() * skew));
        }
        // A jump to the resting centre must give the same wave from
        // either direction. Only compensate when the painted centre
        // is closer, tapering to zero halfway between the two.
        let reach = 0.5 * width.min(shift.abs());
        return (reach > 0.0).then(|| (shift * falloff(delta.abs() / reach), 0.0));
    }
    let mut found = None;
    widget.for_each_child(&mut |child| {
        if found.is_none() {
            found = jump_offset(child, at, distance, horizontal);
        }
    });
    found
}

// Layers, badges and context menus can wrap the actual button.
// Find its slot in the first shared flex row or column.
fn flex_slot(tree: &TaffyTree<()>, mut node: NodeId) -> Option<(NodeId, NodeId)> {
    use taffy::tree::TraversePartialTree as _;
    while let Some(parent) = tree.parent(node) {
        if tree.child_count(parent) > 1
            && tree
                .style(parent)
                .is_ok_and(|s| s.display == taffy::Display::Flex)
        {
            return Some((parent, node));
        }
        node = parent;
    }
    None
}

fn slot_gap(row: &taffy::Style) -> f64 {
    let direction = row.flex_direction;
    let gap = if matches!(
        direction,
        taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse
    ) {
        row.gap.width
    } else {
        row.gap.height
    }
    .into_raw();
    if gap.tag() == taffy::CompactLength::LENGTH_TAG {
        f64::from(gap.value())
    } else {
        0.0
    }
}

/// A wave reaches at most two pitches. Each entry is zero for an
/// ordinary gap, or the measured centre spacing across a divider.
#[derive(Clone, Copy, Default)]
struct Spans {
    near: f64,
    far: f64,
}

impl Spans {
    fn distance(self, mut distance: f64, pitch: f64) -> f64 {
        // Collapse the nearer divider first so the second interval
        // always starts one logical pitch away.
        if self.near > 0.0 {
            distance -= (self.near - pitch) * falloff(1.0 - distance / self.near);
        }
        if self.far > 0.0 && distance > pitch {
            distance -= (self.far - pitch) * falloff(1.0 - (distance - pitch) / self.far);
        }
        distance
    }
}

/// Record both shoulders of the wave once at rest, in either layout direction.
pub(crate) fn measure_dividers(shelf: &dyn Widget) {
    #[derive(Default)]
    struct Run<'a> {
        previous: Option<&'a Magnify>,
        outward: Option<&'a Cell<Spans>>,
    }

    fn visit<'a>(widget: &'a dyn Widget, run: &mut Run<'a>) {
        let Some(tile) = widget.as_any().and_then(|w| w.downcast_ref::<Magnify>()) else {
            for child in widget.children() {
                visit(child, run);
            }
            return;
        };
        if tile.tile.is_none() || tile.zoom <= 0.0 || tile.rest.is_zero_area() {
            *run = Run::default();
            return;
        }
        let outward = run.outward.take();
        let Some(other) = run.previous.replace(tile) else {
            return;
        };
        if other.axis != tile.axis || other.clip != tile.clip {
            return;
        }
        let delta = tile.rest.center() - other.rest.center();
        let (along, across) = match tile.axis {
            MagnifyAxis::Horizontal => (delta.x, delta.y),
            MagnifyAxis::Vertical => (delta.y, delta.x),
        };
        let pitch = tile.rest_extent() + tile.slot_gap;
        // Exclude rounding differences and gaps big enough for another
        // shortcut. Never bridge between different sized preview wells.
        if across.abs() > 1.0
            || (tile.rest_extent() - other.rest_extent()).abs() > 1.0
            || along.abs() < pitch - 1.0
            || along.abs() >= 2.0 * pitch
        {
            return;
        }
        let (forward, back, inward) = if along > 0.0 {
            (&other.after, &tile.before, &other.before)
        } else {
            (&other.before, &tile.after, &other.after)
        };
        let span = if along.abs() > pitch.max(other.rest_extent() + other.slot_gap) + 1.0 {
            along.abs()
        } else {
            0.0
        };
        forward.set(Spans {
            near: span,
            far: 0.0,
        });
        back.set(Spans {
            near: span,
            far: inward.get().near,
        });
        if let Some(outer) = outward {
            outer.set(Spans {
                far: span,
                ..outer.get()
            });
        }
        run.outward = Some(forward);
    }
    visit(shelf, &mut Run::default());
}

/// On long shelves spend the nearest gaps
/// before shifting the entire run. Work on the flex items so their buttons,
/// badges, drag handles and hit tests all receive the same solved geometry.
pub(crate) fn pack_strip(shelf: &dyn Widget, tree: &mut TaffyTree<()>) {
    use taffy::tree::TraversePartialTree as _;
    type Groups = HashMap<NodeId, Vec<(NodeId, f64, f64)>>;
    fn collect(widget: &dyn Widget, tree: &TaffyTree<()>, groups: &mut Groups) {
        let Some(tile) = widget.as_any().and_then(|w| w.downcast_ref::<Magnify>()) else {
            widget.for_each_child(&mut |child| collect(child, tree, groups));
            return;
        };
        let Some((parent, node)) = tile.node.and_then(|node| flex_slot(tree, node)) else {
            return;
        };
        // Only borrow space from layout wrappers. Direct children
        // own their margins and may measure themselves from them.
        if Some(node) == tile.node {
            return;
        }
        let length = match tile.axis {
            MagnifyAxis::Horizontal => tile.rest.width(),
            MagnifyAxis::Vertical => tile.rest.height(),
        };
        // A gap outside the viewport cannot make room for a visible
        // button without pulling it under the clip. As a gap enters the
        // strip, lend it gradually so a wheel step cannot snap the wave.
        let share = tile.clip.map_or(1.0, |clip| {
            let visible = tile.rest.intersect(clip);
            let span = match tile.axis {
                MagnifyAxis::Horizontal => visible.width(),
                MagnifyAxis::Vertical => visible.height(),
            };
            (span / length.max(1.0)).clamp(0.0, 1.0)
        });
        groups
            .entry(parent)
            .or_default()
            .push((node, length * tile.applied, share));
    }
    let mut groups = Groups::new();
    collect(shelf, tree, &mut groups);
    // Only change a run composed entirely of magnifying controls.
    for (parent, slots) in groups {
        let count = slots.len();
        if count < 3
            || count != tree.child_count(parent)
            || slots
                .iter()
                .enumerate()
                .any(|(i, (slot, _, _))| tree.get_child_id(parent, i) != *slot)
        {
            continue;
        }
        let Ok(row) = tree.style(parent) else {
            continue;
        };
        let direction = row.flex_direction;
        let capacity = slot_gap(row);
        if capacity <= 0.0 {
            continue;
        }
        // Start with the two gaps beside each rising tile. Share
        // overflow equally until one side runs out. The remaining
        // gaps on the other side then keep the end tile on screen.
        let mut take: Vec<_> = slots
            .windows(2)
            .map(|pair| (0.0_f64, capacity * pair[0].2.min(pair[1].2)))
            .collect();
        for (i, &(_, mut growth, _)) in slots.iter().enumerate() {
            if growth <= 0.0 {
                continue;
            }
            let (before, after) = take.split_at_mut(i);
            for step in 0..before.len().max(after.len()) {
                let left = before
                    .len()
                    .checked_sub(step + 1)
                    .and_then(|j| before.get_mut(j))
                    .filter(|(used, limit)| *used < *limit);
                let right = after.get_mut(step).filter(|(used, limit)| *used < *limit);
                let part = if left.is_some() && right.is_some() {
                    growth * 0.5
                } else {
                    growth
                };
                for (space, limit) in [left, right].into_iter().flatten() {
                    let used = part.min(*limit - *space);
                    *space += used;
                    growth -= used;
                }
                if growth <= 1e-4 {
                    break;
                }
            }
        }
        for (&(slot, _, _), (share, _)) in slots.iter().skip(1).zip(take) {
            let Ok(style) = tree.style(slot) else {
                continue;
            };
            let mut margins = style.margin;
            let margin = match direction {
                taffy::FlexDirection::Row => &mut margins.left,
                taffy::FlexDirection::RowReverse => &mut margins.right,
                taffy::FlexDirection::Column => &mut margins.top,
                taffy::FlexDirection::ColumnReverse => &mut margins.bottom,
            };
            let original = margin.into_raw();
            if original.tag() != taffy::CompactLength::LENGTH_TAG || original.value() > 0.0 {
                continue;
            }
            let value = taffy::LengthPercentageAuto::length(-tilo_ui_base::num::f32_of_f64(share));
            if *margin != value {
                *margin = value;
                let mut style = style.clone();
                style.margin = margins;
                let _ = tree.set_style(slot, style);
            }
        }
    }
}

impl RunLayout {
    pub(crate) fn placed_tiles() -> usize {
        RUN.get().tiles.unwrap_or_default()
    }

    /// Resolve the input once per shelf, so the pressed tile and all
    /// neighbours share the same hold and keyboard anchor.
    pub(crate) fn input(
        shelf: &dyn Widget,
        reserve: bool,
        pointer: &mut DockPointer,
        margin: Rect,
        edge: ChromeEdge,
    ) -> Self {
        let mut travel = 0.0;
        let focus = if reserve && tilo_ui_base::focus_visible::navigating() {
            // Forget the old correction but keep the parked pointer. A
            // small nudge resumes its wave. A jump picks the face the
            // keyboard wave has actually placed under the pointer.
            let focus = focused_anchor(shelf, None);
            *pointer = DockPointer {
                last: last_pointer()
                    .map(|p| edge_point(edge, margin, p))
                    .or(focus),
                ..DockPointer::default()
            };
            focus
        } else if reserve {
            let previous = pointer.last;
            let aim = pointer.aim(shelf, edge, margin);
            if let Some((from, to)) = previous.zip(pointer.last)
                && from != to
                && shelf.get_rect().contains(from)
                && shelf.get_rect().contains(to)
            {
                let delta = to - from;
                let (along, across) = match edge {
                    ChromeEdge::Top | ChromeEdge::Bottom => (delta.x, delta.y),
                    ChromeEdge::Leading | ChromeEdge::Trailing => (delta.y, delta.x),
                };
                if along.abs() > across.abs() {
                    travel = along.abs();
                }
            }
            aim
        } else {
            None
        };
        Self {
            held: reserve && shelf.has_held_press(),
            focus,
            skew: pointer.skew,
            travel,
            ..RUN.get()
        }
    }
}

/// How far past an item's own box the pointer may stand and still grow it: the gap to the next
/// item, so a pointer in the gap grows both, and no further, so an edge's reveal grows none.
const REACH: f64 = 6.0;

/// At roughly one tile pitch on either side the neighbour still rises,
/// but the outer run stays anchored. Beyond the support no item needs a
/// new layout or an animation frame.
const SUPPORT: f64 = 2.25;

/// C² falloff. Both speed and acceleration meet the flat parts at the
/// centre and the limit, so slow pointer travel doesn't kick the outer tiles.
fn falloff(distance: f64) -> f64 {
    let t = (1.0 - distance).clamp(0.0, 1.0);
    t * t * t * (10.0 + t * (6.0 * t - 15.0))
}

// Follow the hand immediately on small steps. When the face itself
// moves under a still pointer, carry only the change in aim. Reapplying
// the entire remaining distance would speed up the motion on fast displays.
fn direct_step(step: f64, remaining: f64, fraction: f64) -> f64 {
    if step * remaining <= 0.0 {
        return 0.0;
    }
    let direct = falloff((fraction - 0.16) / 0.34);
    step.signum() * step.abs().min(remaining.abs()) * direct
}

/// The direction a run of magnified items lies in: an item grows while the pointer is on the
/// run's band, and never because it merely stands near it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MagnifyAxis {
    #[default]
    Horizontal,
    Vertical,
}

tilo_ui_base::choice!(MagnifyAxis, "MagnifyAxis", {
    Horizontal => "horizontal",
    Vertical => "vertical",
});

/// An item of a dock that magnifies under the pointer.
#[derive(Component, Default)]
#[component(name = "Magnify", role = "Group")]
pub struct MagnifyProps {
    /// How much larger the item under the pointer stands: `0.6` makes it a little over half
    /// again as large at its middle, falling away to its own size a few items off, and `0` leaves
    /// it its size.
    pub zoom: f64,
    /// Explicit growth above resting size for a preview with its own hit lanes.
    /// Follows the same spring as pointer magnification, including for touch.
    pub growth: Option<f64>,
    /// Scale at rest, independent of pointer magnification. Defaults to the control's own size.
    pub scale: Option<f64>,
    /// Icon name or app identity for a themed square behind a dock icon. Omit for a bare control.
    pub tile: Option<String>,
    /// Highlight this tile as the active item without moving its hit target.
    pub active: bool,
    /// Name this item for the surrounding scroll view's `keep` request.
    #[component(data)]
    pub keep: Option<String>,
    /// Link a window flight to the measured centre of this item.
    pub destination: Option<String>,
    /// A minimized window's live picture, when the session offers one.
    /// The compositor decides whether this window can still be shown.
    #[component(data)]
    pub preview: Option<String>,
    /// The direction the run lies in: `horizontal` for a dock along the foot, `vertical` for one
    /// up an edge.
    pub axis: Option<MagnifyAxis>,
    /// What it holds: one item's face.
    #[component(part(default))]
    pub body: Option<Element>,
}

pub struct Magnify {
    zoom: f64,
    growth: Option<f64>,
    scale: f64,
    tile: Option<String>,
    keep: Option<String>,
    active: bool,
    selection: MotionValue<f64>,
    selection_pending: bool,
    destination: Option<tilo_ui_base::motion::Destination>,
    preview: Option<Box<DockPicture>>,
    axis: MagnifyAxis,
    edge: ChromeEdge,
    margin: Rect,
    child: Element,
    node: Option<NodeId>,
    /// How much larger than its own size the item stands this frame, and the motion taking it
    /// there.
    extra: MotionValue<f64>,
    // A press changes paint only. It never changes the dock's measured
    // pitch, the hit target or the destination of a minimizing window.
    release: tilo_ui_base::motion::Attention,
    // Fixed-pitch taskbars give the hovered app depth without resizing
    // the run. The live window preview must stay registered to its well.
    lift: MotionValue<f64>,
    painted_lift: f64,
    light: MotionValue<f64>,
    painted_light: f64,
    light_visible: bool,
    compression: MotionValue<f64>,
    painted_compression: f64,
    /// What the child was last laid at, so a frame that moved it is laid out again.
    applied: f64,
    // Updates run outside the layout pass. Round on the same grid.
    device_scale: f32,
    /// Where the item rests: the pointer's distance is measured to this, not to the grown item,
    /// so its own growth never chases the pointer that caused it.
    rest: Rect,
    slot_gap: f64,
    before: Cell<Spans>,
    after: Cell<Spans>,
    focus: Option<Point>,
    skew: f64,
    /// Largest growth in this shelf at its last layout, zero at rest.
    run_growth: f64,
    /// Space left for the wave along a floating shelf, in logical pixels.
    spare: f64,
    scroll: Vec2,
    /// Layout moved the dock under a still pointer after this frame's update.
    retarget: bool,
    /// Wait for the new resting layout to be drawn before following the pointer again.
    refitting: bool,
    clip: Option<Rect>,
    /// The pointer left the window since it was last seen: nothing magnifies until it is back.
    away: bool,
    motion: EffectiveMotion,
    interaction: tilo_ui_base::interaction::InteractionEnvironment,
    rect: Rect,
    dirty: bool,
}

impl Magnify {
    fn new(zoom: f64, child: Element) -> Self {
        Self {
            growth: None,
            zoom: zoom.clamp(0.0, 3.0),
            axis: MagnifyAxis::default(),
            edge: ChromeEdge::Bottom,
            margin: Rect::ZERO,
            scale: 1.0,
            tile: None,
            keep: None,
            active: false,
            selection: MotionValue::new(0.0),
            selection_pending: false,
            destination: None,
            preview: None,
            child,
            node: None,
            extra: MotionValue::new(0.0),
            release: tilo_ui_base::motion::Attention::default(),
            lift: MotionValue::new(0.0),
            painted_lift: 0.0,
            light: MotionValue::new(0.0).with_tolerance(0.003),
            painted_light: 0.0,
            light_visible: false,
            compression: MotionValue::new(0.0),
            painted_compression: 0.0,
            applied: 0.0,
            device_scale: 1.0,
            rest: Rect::ZERO,
            slot_gap: 0.0,
            before: Cell::default(),
            after: Cell::default(),
            focus: None,
            skew: 0.0,
            run_growth: 0.0,
            spare: f64::INFINITY,
            scroll: Vec2::ZERO,
            retarget: false,
            refitting: false,
            clip: None,
            away: false,
            motion: EffectiveMotion::default(),
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            rect: Rect::ZERO,
            dirty: true,
        }
    }

    fn anchor(&self) -> Option<Point> {
        if tilo_ui_base::focus_visible::navigating() {
            return self
                .focus
                .filter(|p| self.clip.is_none_or(|clip| clip.contains(*p)));
        }
        if self.away || !self.interaction.supports_hover() {
            return None;
        }
        // Clipped tiles cannot react through an adjacent control.
        last_pointer()
            .map(|p| edge_point(self.edge, self.margin, p))
            .filter(|p| self.clip.is_none_or(|clip| clip.contains(*p)))
    }

    fn lift_target(&self) -> f64 {
        if self.tile.is_none() || !self.anchor().is_some_and(|p| self.rect.contains(p)) {
            return 0.0;
        }
        // Live pictures stay registered to their wells. A direct hover
        // always lights the bezel, even as neighbouring items grow.
        if self.destination.is_some() || self.motion.reduced() || self.zoom == 0.0 {
            return 1.0;
        }
        // A nearly full shelf may have only a pixel of travel. Fade the
        // fixed taskbar cue out as the wave gains enough room to lift the
        // artwork by its resting inset. Use peak growth, not the animated
        // size, so the plate never flashes as a regular wave starts.
        let extent = self.rest_extent();
        if extent <= 0.0 {
            return 0.0;
        }
        let peak = self.available_zoom(self.support(extent) * extent);
        falloff(peak / 0.15)
    }

    fn rest_extent(&self) -> f64 {
        match self.axis {
            MagnifyAxis::Horizontal => self.rest.width(),
            MagnifyAxis::Vertical => self.rest.height(),
        }
    }

    fn available_zoom(&self, radius: f64) -> f64 {
        self.zoom.min(self.spare / radius)
    }

    // Follow the light only while the tile is a target. During the return
    // its last highlight fades in place, even if the pointer crosses the
    // workspace or keyboard focus jumps to the other end of the shelf.
    fn light_target(&self) -> Option<f64> {
        if self.tile.is_none()
            || self.motion.reduced()
            || (self.applied == 0.0 && self.painted_lift == 0.0)
            || (self.extra.target() == 0.0 && self.lift.target() == 0.0)
            || self.rect.is_zero_area()
        {
            return None;
        }
        let p = self.anchor()?;
        let center = self.rect.center();
        let offset = match self.axis {
            MagnifyAxis::Horizontal => (p.x - center.x) / self.rect.width(),
            MagnifyAxis::Vertical => (p.y - center.y) / self.rect.height(),
        };
        Some(offset.clamp(-0.5, 0.5))
    }

    fn shoulder(&mut self, theme: &Theme, now: tilo_clock::time::Instant) -> (f64, f64) {
        let enabled = !theme.reduce_transparency
            && !theme.colors_are_forced()
            && !theme.tokens.colors.palette.high_contrast
            && !self.motion.reduced();
        if enabled && let Some(goal) = self.light_target() {
            // A newly lit face catches the pointer immediately. Track slow
            // movement directly, blending into the wave's spring for a jump
            // across the artwork. Never restart it on a stationary frame.
            if !self.light_visible {
                self.light.snap(goal);
            } else if (self.light.target() - goal).abs() > f64::EPSILON {
                let step = goal - self.light.target();
                let shift = direct_step(step, goal - self.light.get(now), step.abs());
                self.light.shift_by(shift);
                self.light.follow_hover(
                    self.painted_light,
                    goal,
                    ControlChange::magnify(theme.motion()),
                    now,
                );
            }
            self.light_visible = true;
            self.painted_light = self.light.get(now);
        } else if self.light_visible {
            // Freeze at the last painted position while fading. A reversal
            // can still see this light until the face reaches rest.
            self.light_visible = enabled && (self.applied > 0.0 || self.painted_lift > 0.0);
            self.light.snap(self.painted_light);
        }
        match self.axis {
            MagnifyAxis::Horizontal => (0.5 + 0.68 * self.painted_light, 0.0),
            MagnifyAxis::Vertical => (0.16, 0.38 + 0.56 * self.painted_light),
        }
    }

    // A centred shelf moves its ends by half the width of the wave.
    // Narrow the shoulders at high zoom to limit that travel without
    // flattening the peak the person chose in the desktop editor.
    fn support(&self, extent: f64) -> f64 {
        if self.tile.is_some() && self.zoom > 0.0 {
            let radius = (1.35 / self.zoom).min(SUPPORT) * extent;
            (radius / (extent + self.slot_gap)).clamp(1.0, 2.0)
        } else {
            SUPPORT
        }
    }

    /// How much larger the item is now, at the pointer: 0 at rest, `zoom` at its middle.
    fn target(&self) -> f64 {
        if let Some(growth) = self.growth {
            return growth;
        }
        if self.zoom <= 0.0 || self.motion.reduced() {
            return 0.0;
        }
        let Some(pointer) = self.anchor() else {
            return 0.0;
        };
        let rest = self.rest;
        if rest.width() <= 0.0 || rest.height() <= 0.0 {
            return 0.0;
        }
        // The item grows while the pointer is on the run's band, not merely near it: a pointer
        // at the screen's edge, reaching for a hidden dock, stands outside the band, while one
        // on the band grows the items along it as it moves.
        // The raised part of a dock is a single band. Crossing from the
        // centre to the tip of a large tile must not flatten its neighbours.
        // Use the growth already measured by Chrome, extending only toward
        // the workspace. The resting anchors still determine the wave along it.
        let mut band = rest.union(self.rect);
        if self.run_growth > 0.0 {
            let reach = self.run_growth * rest.width().min(rest.height());
            match self.edge {
                ChromeEdge::Bottom => band.y0 = band.y0.min(rest.y0 - reach),
                ChromeEdge::Top => band.y1 = band.y1.max(rest.y1 + reach),
                ChromeEdge::Leading => band.x1 = band.x1.max(rest.x1 + reach),
                ChromeEdge::Trailing => band.x0 = band.x0.min(rest.x0 - reach),
            }
        }
        let outside = match self.axis {
            MagnifyAxis::Horizontal => (band.y0 - pointer.y).max(pointer.y - band.y1),
            MagnifyAxis::Vertical => (band.x0 - pointer.x).max(pointer.x - band.x1),
        };
        if outside >= REACH {
            return 0.0;
        }
        // A smooth, compact falloff along the run. Crossing the tile's
        // centre has zero slope, and moving toward the enlarged icon's
        // top edge does not shrink it out from under the pointer.
        let pointer = self.focus.unwrap_or(pointer);
        let extent = self.rest_extent();
        let delta = match self.axis {
            MagnifyAxis::Horizontal => pointer.x - rest.center().x,
            MagnifyAxis::Vertical => pointer.y - rest.center().y,
        };
        // Map the physical gap to one ordinary pitch. The easing leaves
        // the slope at both centres unchanged. The handle, pointer hits
        // and the highlight still use their actual positions.
        let span = if delta < 0.0 {
            self.before.get()
        } else {
            self.after.get()
        };
        let pitch = extent + self.slot_gap;
        if self.tile.is_some() && delta.abs() >= span.near.max(pitch) + span.far.max(pitch) {
            return 0.0;
        }
        // The falloff spends roughly its support in tile widths across the peak
        // and both shoulders. Do not introduce scrolling just by hovering.
        let support = self.support(extent);
        let radius = support * extent;
        let zoom = self.available_zoom(radius);
        let delta = span.distance(delta.abs(), pitch).copysign(delta);
        // Apply the shift outside the centre, tapering continuously as
        // the hand moves again. The pointed tile still reaches full size.
        let delta = if self.skew == 0.0 {
            delta
        } else {
            delta + self.skew * falloff(1.0 - delta.abs() / (1.5 * extent))
        };
        let weight = if self.tile.is_some() {
            // Measure in resting pitches, including the gap. Across a seam
            // the two complementary halves sum to one, so the shelf ends
            // stay still. Blend whole pitches to keep that property even
            // when the zoom slider calls for narrower shoulders.
            let distance = delta.abs() / pitch;
            let narrow = falloff(distance);
            narrow + (support - 1.0) * (falloff(distance * 0.5) - narrow)
        } else {
            falloff(delta.abs() / radius)
        };
        zoom * weight * falloff(outside / REACH)
    }

    /// The selection stays on the shelf as the artwork lifts or compresses.
    /// Keep the running mark outside this animation, including at high contrast.
    fn paint_plate(
        &mut self,
        scene: &mut vello::Scene,
        transform: vello::kurbo::Affine,
        theme: &Theme,
        now: tilo_clock::time::Instant,
    ) {
        use tilo_ui_base::motion::unit_opacity;
        use vello::peniko::Fill;

        // A contrast theme uses a solid keyline on the artwork itself.
        // Switch it immediately so the old and new item never look selected
        // together, and avoid scheduling frames for an invisible wash.
        let colors = &theme.tokens.colors;
        if theme.colors_are_forced() || colors.palette.high_contrast {
            self.selection.snap(f64::from(self.active));
            self.selection_pending = false;
            return;
        }
        self.selection.set(
            f64::from(self.active),
            ControlChange::grow(theme.motion()),
            now,
        );
        self.selection_pending = self.selection.is_moving(now);
        // As the face lifts clear, let the running mark carry selection.
        // Read the painted size so a reversal or a held press stays in sync.
        let visibility = (1.0 - self.applied / 0.20).clamp(0.0, 1.0);
        let selection = self.selection.get(now);
        let selected = unit_opacity(selection * visibility);
        let hover = unit_opacity(self.painted_lift);
        if (selected == 0.0 && hover == 0.0) || self.tile.is_none() || self.destination.is_some() {
            return;
        }
        // Keep the plate on the shelf. Follow the tile along the run,
        // anchoring its resting size to the same edge as the running mark.
        let rect = self.plate_rect();
        let side = rect.width().min(rect.height());
        let radius = (side * 0.28).max(f64::from(theme.tokens.radii.control));
        let plate = rect.to_rounded_rect(radius);
        if selected > 0.0 {
            // Unfold the selection from behind the icon. Only the plate
            // moves. The hover wash, running mark and target stay put.
            let transform = transform
                * vello::kurbo::Affine::scale_about(0.82 + 0.18 * selection, rect.center());
            let accent = colors.intent.accent_ink;
            // Light the base of the artwork without boxing in its top or
            // badge. Start one fifth of the way across the slot, peak at
            // 70%, then fade before the running mark on the outer edge.
            let end = match self.edge {
                ChromeEdge::Bottom => Point::new(rect.center().x, rect.y1),
                ChromeEdge::Top => Point::new(rect.center().x, rect.y0),
                ChromeEdge::Leading => Point::new(rect.x0, rect.center().y),
                ChromeEdge::Trailing => Point::new(rect.x1, rect.center().y),
            };
            let start = rect.center().lerp(end, -0.6);
            let wash = |alpha| {
                vello::peniko::Gradient::new_linear(start, end).with_stops([
                    (0.0_f32, accent.with_alpha(0.0)),
                    (0.625, accent.with_alpha(alpha)),
                    (1.0, accent.with_alpha(0.0)),
                ])
            };
            let strength = if colors.palette.dark { 0.20 } else { 0.105 };
            scene.fill(
                Fill::NonZero,
                transform,
                &wash(strength * selected),
                None,
                &plate,
            );
            // The rim is already partly obscured at a neighbour's lift.
            // Clear it before the fill so no outline hangs below the icon.
            let rim = unit_opacity(selection * (1.0 - self.applied / 0.08).clamp(0.0, 1.0));
            if rim > 0.0 {
                scene.stroke(
                    &vello::kurbo::Stroke::new(1.0),
                    transform,
                    &wash(0.14 * rim),
                    None,
                    &rect.inset(-0.5).to_rounded_rect(radius - 0.5),
                );
            }
        }
        if hover > 0.0 {
            scene.fill(
                Fill::NonZero,
                transform,
                colors.text_primary.with_alpha(0.07 * hover),
                None,
                &plate,
            );
        }
    }

    fn plate_rect(&self) -> Rect {
        if self.applied <= 0.0 || self.rest.is_zero_area() {
            return self.rect;
        }
        let width = self.rest.width().min(self.rect.width());
        let height = self.rest.height().min(self.rect.height());
        let center = self.rect.center();
        let x = match self.edge {
            ChromeEdge::Leading => self.rect.x0,
            ChromeEdge::Trailing => self.rect.x1 - width,
            _ => center.x - width / 2.0,
        };
        let y = match self.edge {
            ChromeEdge::Top => self.rect.y0,
            ChromeEdge::Bottom => self.rect.y1 - height,
            _ => center.y - height / 2.0,
        };
        Rect::new(x, y, x + width, y + height)
    }

    // On a packed shelf the buttons share boundaries. Snap the extra
    // length before layout so adjacent hit areas round to the same seam.
    fn child_scale(&self, extra: f64) -> f64 {
        // A preview owns fixed hit lanes. Grow its artwork in paint only.
        if self.growth.is_some() {
            return self.scale;
        }
        let extent = self.rest_extent();
        let extra = if extent > 0.0 && self.spare < self.support(extent) * extent * self.zoom {
            let pixels = extent * f64::from(self.device_scale);
            (extra * pixels).round() / pixels
        } else {
            extra
        };
        self.scale * (1.0 + extra)
    }

    /// Take `view` as what it holds, laid at the growth it stands at now: a rebuilt item must not
    /// fall back to its own size for a frame while the pointer is still over it.
    fn adopt(&mut self, mut view: Element) {
        view.set_visual_scale(self.child_scale(self.extra.get(frame_now())));
        self.child = view;
        self.dirty = true;
    }

    /// Follow the pointer: set the growth's target and lay the child at what that is now.
    fn follow(&mut self, now: tilo_clock::time::Instant) {
        if self.growth.is_some() {
            return;
        }
        self.retarget = false;
        self.focus = RUN.get().focus;
        // On a jump the previous face can have a tiny step while the
        // destination has a large one. Start both on the spring together
        // so the outer edge cannot retreat on the input frame.
        let jumping = RUN.get().skew.abs() > self.skew.abs();
        self.skew = RUN.get().skew;
        // Every neighbour contributes to the position of the pressed face.
        // Hold the last applied sizes, including on a partial spring frame.
        // Compression and release are paint effects and continue independently.
        if RUN.get().held && !self.motion.reduced() {
            self.extra.snap(self.applied);
            return;
        }
        if self.refitting {
            return;
        }
        let target = self.target();
        let timing = ControlChange::magnify(self.motion);
        let previous = self.extra.target();
        // When catching a displaced face mid-return, all of its
        // neighbours contribute to the hit. Discard the unpainted
        // retreat and its velocity before retargeting the whole run.
        if jumping && previous == 0.0 && self.applied > 0.0 {
            self.extra.snap(self.applied);
        }
        // When the wave reaches a new tile, its first increment and the
        // outgoing tile's last decrement belong to the same input frame.
        // Waiting for a spring on just one side makes the tray breathe.
        let travel = RUN.get().travel;
        let pitch = self.rest_extent() + self.slot_gap;
        let sweeping = self.run_growth > 0.0 && travel > 0.0 && travel < pitch * 0.5;
        if !jumping && (sweeping || (target > 0.0 && previous > 0.0)) && !timing.is_instant() {
            // A spring alone still shows the previous pointer position on
            // the frame that retargets it. Carry nearby movement into this
            // frame, leaving the remaining travel and reversals to the
            // spring. Entering, leaving and jumping across the dock get
            // the full animation.
            let step = target - previous;
            let remaining = target - self.extra.get(now);
            // Use the same fraction of a slot for both sides of a handoff.
            // At high zoom the steep side of the curve can change twice
            // as fast as the hand, even during a steady sweep.
            let fraction = if sweeping {
                travel / pitch
            } else {
                step.abs() / self.zoom
            };
            self.extra.shift_by(direct_step(step, remaining, fraction));
        }
        self.extra.follow_hover(self.applied, target, timing, now);
        let scale = self.extra.get(now);
        if (scale - self.applied).abs() > 1e-4 || (scale == 0.0 && self.applied > 0.0) {
            // A packed shelf rounds growth to pixels. Keep the continuous
            // lift and light, but only move neighbours when a seam moves.
            let size = self.child_scale(scale);
            // Chrome also needs the transitions into and out of its
            // resting band, even if the last fraction rounds to zero.
            let resting_changed = (scale <= 1e-4) != (self.applied <= 1e-4);
            if resting_changed || (size - self.child_scale(self.applied)).abs() > f64::EPSILON {
                self.child.set_visual_scale(size);
                tilo_ui_base::widget::note_layout_moved();
            }
            self.applied = scale;
            self.dirty = true;
        }
    }
}

impl Described for Magnify {
    type Props = MagnifyProps;

    fn from_props(_key: &str, props: MagnifyProps) -> Self {
        let MagnifyProps {
            zoom,
            growth,
            axis,
            body,
            scale,
            tile,
            keep,
            active,
            destination,
            preview,
        } = props;
        let child = body.unwrap_or_else(|| {
            Box::new(Spacer::token(tilo_ui_base::tokens::SpacingStep::S0)) as Element
        });
        let mut magnify = Self::new(zoom, child);
        magnify.growth = growth.map(|v| v.clamp(0.0, 3.0));
        magnify.applied = magnify.growth.unwrap_or_default();
        magnify.extra.snap(magnify.applied);
        magnify.axis = axis.unwrap_or_default();
        magnify.scale = scale.unwrap_or(1.0).clamp(0.75, 2.5);
        magnify.tile = tile;
        magnify.keep = keep;
        magnify.active = active;
        magnify.selection = MotionValue::new(f64::from(active));
        magnify.preview = preview.map(|key| Box::new(DockPicture::new(key)));
        magnify.destination = destination.map(tilo_ui_base::motion::Destination::new);
        magnify
    }

    fn set_props(&mut self, props: MagnifyProps) -> bool {
        if self
            .destination
            .as_ref()
            .map(tilo_ui_base::motion::Destination::name)
            != props.destination.as_deref()
        {
            return false;
        }
        if self.active != props.active {
            self.active = props.active;
            self.dirty = true;
        }
        if self.keep != props.keep {
            self.keep = props.keep;
            tilo_ui_base::widget::note_layout_moved();
        }
        if self.preview.as_ref().map(|p| p.key()) != props.preview.as_deref() {
            self.preview = props.preview.map(|key| Box::new(DockPicture::new(key)));
            self.dirty = true;
            tilo_ui_base::widget::note_layout_moved();
        }
        let scale = props.scale.unwrap_or(1.0).clamp(0.75, 2.5);
        let axis = props.axis.unwrap_or_default();
        let resized = (self.scale - scale).abs() > 1e-4 || axis != self.axis;
        if resized || self.tile != props.tile {
            // Auto-fit can replace the provisional scale while the pointer
            // already rests on a shortcut. Measure one unmagnified layout
            // at the new pitch before Chrome holds the band's thickness.
            if resized {
                self.applied = 0.0;
                self.extra.snap(0.0);
                self.refitting = true;
            }
            self.scale = scale;
            self.tile = props.tile;
            self.rest = Rect::ZERO;
            self.dirty = true;
            self.child.set_visual_scale(self.child_scale(self.applied));
            tilo_ui_base::widget::note_layout_moved();
        }
        let growth = props.growth.map(|v| v.clamp(0.0, 3.0));
        if self.growth != growth {
            let changed_mode = self.growth.is_some() != growth.is_some();
            self.growth = growth;
            if changed_mode {
                self.child.set_visual_scale(self.child_scale(self.applied));
                self.dirty = true;
                tilo_ui_base::widget::note_layout_moved();
            }
            self.retarget = true;
        }
        self.zoom = props.zoom.clamp(0.0, 3.0);
        self.axis = axis;
        true
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "body").then_some(self as &mut dyn PartViews)
    }
}

impl PartViews for Magnify {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        (index == 0).then_some(&mut self.child)
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.adopt(view);
    }

    fn remove(&mut self, _index: usize) {
        self.child = Box::new(Spacer::token(tilo_ui_base::tokens::SpacingStep::S0));
        self.dirty = true;
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.adopt(view);
    }
}

impl Widget for Magnify {
    tilo_ui_base::described!();

    fn set_interaction_environment(
        &mut self,
        environment: tilo_ui_base::interaction::InteractionEnvironment,
    ) {
        self.interaction = environment;
        self.child.set_interaction_environment(environment);
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        // The spring schedules its own paint and layout. Reporting motion
        // as a model change would sync the entire desktop on every tick.
        self.follow(frame_now());
        self.child.update(state, path)
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.motion = theme.motion();
        self.device_scale = tilo_ui_base::widget::layout::device_scale();
        let now = frame_now();
        self.follow(now);
        self.child.set_visual_scale(self.child_scale(self.applied));
        let node = self.child.build_layout(taffy, theme, node_map);
        self.node = Some(node);
        // A hugging wrapper aligns itself at the start by default. A tile
        // should follow the row's outer edge just like a bare icon, or
        // smaller neighbours ride up with the tallest tile in the wave.
        if self.tile.is_some()
            && let Ok(style) = taffy.style(node)
            && style.align_self == Some(taffy::AlignSelf::Start)
        {
            let mut aligned = style.clone();
            aligned.align_self = None;
            let _ = taffy.set_style(node, aligned);
        }
        node
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: NodeId, origin: Point) {
        self.child.apply_layout(taffy, node, origin);
        let rect = self.child.get_rect();
        if let Some(target) = &self.destination
            && rect.area() > 0.0
        {
            let landing = if self.tile.is_some() {
                Miniature::new(rect).well
            } else {
                rect
            };
            target.place_bounds(taffy, landing);
        }
        let run = RUN.get();
        if let Some(tiles) = run.tiles {
            RUN.set(RunLayout {
                tiles: Some(tiles.saturating_add(1)),
                ..run
            });
        }
        let RunLayout {
            growth,
            edge,
            shift,
            spare,
            ..
        } = run;
        let resized = (self.spare - spare).abs() > 1e-4;
        self.spare = spare;
        self.run_growth = growth;
        self.margin = run.margin;
        let scroll = tilo_ui_base::widget::layout::scroll_translation();
        self.clip = tilo_ui_base::widget::layout_clip();
        // A taskbar can scroll the old selection entirely out of the
        // painted strip. Its last paint will never arrive there. Finish
        // paint-only effects now, leaving the wave to settle the layout.
        if self
            .clip
            .is_some_and(|clip| clip.intersect(rect).is_zero_area())
        {
            self.selection.snap(f64::from(self.active));
            self.selection_pending = false;
            self.lift.snap(0.0);
            self.painted_lift = 0.0;
            self.compression.snap(0.0);
            self.painted_compression = 0.0;
            self.release = tilo_ui_base::motion::Attention::default();
        }
        if let Some(picture) = &mut self.preview {
            let well = Miniature::new(rect).well;
            // A live picture is composited above the shell. Never let it
            // escape the scrolling lane and cover a clock or another control.
            let visible = self.destination.is_some()
                && self.tile.is_some()
                && well.area() > 0.0
                && self.clip.is_none_or(|clip| clip.intersect(well) == well);
            self.dirty |= picture.place(visible.then_some(well));
        }
        let movement = shift + (scroll - self.scroll);
        if !self.rest.is_zero_area() {
            self.rest = self.rest + movement;
            self.focus = self.focus.map(|at| at + movement);
        }
        self.scroll = scroll;
        if rect != self.rect || edge != self.edge {
            self.edge = edge;
            self.rect = rect;
            self.dirty = true;
        }
        // Laid at its own size, this is where the item rests: every pointer is measured from
        // here, so the item's growth never moves the place it is measured against.
        let first_layout = self.rest.is_zero_area();
        if self.applied <= 1e-4 && (growth <= 1e-4 || first_layout) {
            self.rest = rect;
            // Clear both spans even if the last other shortcut disappeared.
            self.before.set(Spans::default());
            self.after.set(Spans::default());
            if self.tile.is_some() {
                self.slot_gap = flex_slot(taffy, node)
                    .and_then(|(parent, _)| taffy.style(parent).ok())
                    .map_or(0.0, slot_gap);
            }
        }
        if first_layout || resized || movement != Vec2::ZERO {
            self.retarget = (self.target() - self.extra.target()).abs() > 1e-4;
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, env) = ctx.parts();
        let now = frame_now();
        let transform = if let Some(growth) = self.growth {
            self.retarget = false;
            self.extra.follow_hover(
                self.applied,
                growth,
                ControlChange::magnify(theme.motion()),
                now,
            );
            self.applied = self.extra.get(now);
            transform
                * vello::kurbo::Affine::scale_about(
                    1.0 + self.applied,
                    Point::new(self.rect.center().x, self.rect.y1),
                )
        } else {
            transform
        };
        // The solver can visit the previous bounds on its first pass.
        // Use the same anchor as the frame the person actually sees.
        if self.refitting {
            self.refitting = false;
            self.retarget = self.growth.is_none() && self.target() > 0.0;
        }
        let held = !theme.motion().reduced() && self.child.has_held_press();
        let timing = if held {
            ControlChange::magnify(theme.motion())
        } else {
            ControlChange::grow(theme.motion())
        };
        let lift = self.lift_target();
        self.lift.follow_hover(
            self.painted_lift,
            lift,
            ControlChange::magnify(theme.motion()),
            now,
        );
        self.painted_lift = self.lift.get(now);
        let light_at = self.shoulder(theme, now);
        self.paint_plate(scene, transform, theme, now);
        self.compression
            .set(if held { 0.09 } else { 0.0 }, timing, now);
        // A completed press rebounds in paint only. The wave, hit testing
        // and minimize destination keep their layout through the release.
        if self.tile.is_some()
            && !theme.motion().reduced()
            && let Some(at) = self.child.pending_activation()
        {
            self.release.pulse(theme.motion(), at);
        }
        let pulse = if theme.motion().reduced() {
            0.0
        } else {
            self.release.scale(now) - 1.0
        };
        // Spend most of the pulse on travel. A restore keeps the full
        // scale pulse on its badge and leaves the preview stationary.
        self.painted_compression = self.compression.get(now)
            - if self.destination.is_some() {
                pulse
            } else {
                pulse * 0.25
            };
        if let Some(identity) = &self.tile
            && self.destination.is_some()
        {
            let mini = Miniature::new(self.rect);
            let hover = tilo_ui_base::motion::unit_opacity(self.painted_lift);
            let registered = self
                .preview
                .as_ref()
                .is_some_and(|picture| picture.registered());
            mini.paint(scene, transform, theme, identity, hover, registered);
            // The full button still handles input. Only its badge compresses,
            // leaving the compositor picture registered to the window frame.
            // Scale the painted square, whose optical inset stops growing
            // at large sizes. Keep the release pulse inside the gap below
            // the live picture, even at maximum magnification.
            let face = tilo_ui_base::icons::tile::surface(self.rect);
            let extent = (0.38 * (1.0 - self.painted_compression)).min(0.40);
            let badge = transform
                * vello::kurbo::Affine::translate(mini.badge - self.rect.center())
                * vello::kurbo::Affine::scale_about(
                    extent * mini.side / face.rect().width().max(1.0),
                    self.rect.center(),
                );
            scene.stroke(
                &vello::kurbo::Stroke::new(2.0 / extent.max(0.1)),
                badge,
                theme.tokens.colors.surfaces.raised,
                None,
                &face,
            );
            tilo_ui_base::icons::tile::lit_background(
                scene,
                badge,
                self.rect,
                theme,
                identity,
                self.applied.max(f64::from(hover)),
                light_at,
            );
            // The compositor can cover the whole well. Keep unread counts
            // on the opposite side of the footer from the app mark.
            let counter = tilo_ui_base::draw::TileCounter {
                bounds: mini.counter(),
                transform,
            };
            let mut env = env;
            env.tile_counter = Some(&counter);
            self.child.draw_child(scene, badge, text, theme, &env);
            return;
        }
        let transform = transform
            * vello::kurbo::Affine::scale_about(1.0 - self.painted_compression, self.rect.center());
        let mut ink = transform;
        if let Some(identity) = &self.tile {
            // Leave the full hit box in place. The optical inset separates
            // the app surface from its badge, and leaves room for contact light.
            let side = self.rect.width().min(self.rect.height());
            // At high zoom the face used to grow to the edge of the target,
            // nearly touching the neighbouring artwork. Spend some of the
            // magnification on clearance and lift. This transform includes the
            // badge and press feedback, but never moves the hit box.
            let rise = self.applied.clamp(0.0, 1.0);
            // Let a press land back on the shelf. Keep the travel inside
            // the tile inset even on a tightly clipped strip.
            let hover = if theme.motion().reduced() {
                0.0
            } else {
                self.painted_lift.clamp(0.0, 1.0)
            } * (1.0 - self.painted_compression / 0.09).clamp(0.0, 1.0);
            let depth = rise.max(hover * 0.65);
            let offset = (side * 0.05).min(3.0) * (1.0 + hover) + rise * side * 0.06;
            // The running mark stays on the screen edge. Lift the artwork
            // towards the workspace without changing its hit target.
            let outward = vello::kurbo::Vec2::from(match self.edge {
                ChromeEdge::Bottom => (0.0, 1.0),
                ChromeEdge::Top => (0.0, -1.0),
                ChromeEdge::Leading => (-1.0, 0.0),
                ChromeEdge::Trailing => (1.0, 0.0),
            });
            tilo_ui_base::icons::tile::reflection(
                scene, transform, self.rect, theme, identity, outward, depth,
            );
            // Use the existing release spring. A compact taskbar has less
            // space than a floating dock. The reflection stays on the shelf.
            let travel = if self.zoom > 0.0 { 1.5 } else { 0.75 };
            let launch = if pulse > 0.0 {
                let clearance = self.clip.map_or(9.0, |clip| match self.edge {
                    ChromeEdge::Bottom => self.rect.y0 - clip.y0,
                    ChromeEdge::Top => clip.y1 - self.rect.y1,
                    ChromeEdge::Leading => clip.x1 - self.rect.x1,
                    ChromeEdge::Trailing => self.rect.x0 - clip.x0,
                });
                (side * pulse * travel).min(clearance.clamp(0.0, 9.0))
            } else {
                0.0
            };
            let lift = outward * -(offset + launch);
            ink *= vello::kurbo::Affine::translate(lift)
                * vello::kurbo::Affine::scale_about(1.0 - 0.12 * rise, self.rect.center());
            tilo_ui_base::icons::tile::lit_background(
                scene, ink, self.rect, theme, identity, depth, light_at,
            );
            if theme.colors_are_forced() || theme.tokens.colors.palette.high_contrast {
                let face = tilo_ui_base::icons::tile::surface(self.rect);
                // With motion and translucency disabled there is no other
                // hover cue. Keep the outer rim clear of the running mark
                // and leave the inner stroke to the active app.
                if self.lift.target() > 0.0 && !tilo_ui_base::focus_visible::navigating() {
                    scene.stroke(
                        &vello::kurbo::Stroke::new(1.5),
                        ink,
                        theme.tokens.colors.text_primary,
                        None,
                        &face
                            .rect()
                            .inset(2.25)
                            .to_rounded_rect(face.radii().top_left + 2.25),
                    );
                }
                if self.active {
                    scene.stroke(
                        &vello::kurbo::Stroke::new(2.5),
                        ink,
                        theme.tokens.colors.text_primary,
                        None,
                        &face
                            .rect()
                            .inset(-1.25)
                            .to_rounded_rect(face.radii().top_left - 1.25),
                    );
                }
            }
        }
        self.child.draw_child(scene, ink, text, theme, &env);
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        match event {
            winit::event::WindowEvent::CursorMoved { .. } => self.away = false,
            winit::event::WindowEvent::CursorLeft { .. }
            | winit::event::WindowEvent::Focused(false) => {
                self.away = true;
                self.dirty = true;
            }
            _ => {}
        }
        self.child.handle_event(event, ctx);
    }

    fn kept_in_view(&self) -> Option<&str> {
        self.keep.as_deref()
    }

    fn magnification(&self) -> f64 {
        1.0 + self.applied
    }

    fn animation_detail(&self) -> Option<String> {
        Some(format!(
            "rect {:?} clip {:?}, selection {}, lift {} -> {}, press {} -> {}, growth {} -> {}, retarget {}",
            self.rect,
            self.clip,
            self.selection_pending,
            self.painted_lift,
            self.lift_target(),
            self.painted_compression,
            self.compression.target(),
            self.applied,
            self.extra.target(),
            self.retarget
        ))
    }

    fn needs_animation_frame(&self) -> bool {
        // The spring can expire between two frames. Keep the last layout owed
        // until the scale actually applied to the button reaches its destination.
        let now = frame_now();
        self.retarget
            || self.selection_pending
            || self.light.is_moving(now)
            || (self.painted_light - self.light.target()).abs() > f64::EPSILON
            || self.release.is_moving(now)
            || self.lift.is_moving(now)
            || (self.painted_lift - self.lift_target()).abs() > f64::EPSILON
            || self.compression.is_moving(now)
            || (self.painted_compression - self.compression.target()).abs() > f64::EPSILON
            || self.extra.is_moving(now)
            || (self.extra.target() - self.applied).abs() > 1e-4
            || (self.extra.target() == 0.0 && self.applied > 0.0)
            || self.child.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.dirty
            || self.needs_animation_frame()
            || (self.light_visible
                && self
                    .light_target()
                    .is_some_and(|goal| (self.light.target() - goal).abs() > f64::EPSILON))
            || self.child.needs_redraw()
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.child.mark_drawn();
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn children(&self) -> Vec<&dyn Widget> {
        vec![self.child.as_ref()]
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        vec![self.child.as_mut()]
    }

    fn is_layout_dirty(&self) -> bool {
        self.dirty || self.child.is_layout_dirty()
    }

    fn layout_needs_measure(&self) -> bool {
        self.is_layout_dirty()
    }

    fn layout_measured(&mut self) {
        self.dirty = false;
    }

    fn take_structure_dirty(&mut self) -> bool {
        tilo_ui_base::widget::defaults::take_structure_dirty(self.children_mut())
    }

    fn name(&self) -> &'static str {
        "Magnify"
    }
}

/// Paint and compositor placement share one 16:10 picture area. The badge
/// is below it so the compositor can never obscure the app identity.
struct Miniature {
    well: Rect,
    badge: Point,
    side: f64,
}

impl Miniature {
    fn new(rect: Rect) -> Self {
        let side = rect.width().min(rect.height()).max(0.0);
        let center = rect.center();
        Self {
            well: Rect::from_center_size(center + (0., -0.126 * side), (side * 0.72, side * 0.45)),
            badge: center + (0.23 * side, 0.30 * side),
            side,
        }
    }

    fn counter(&self) -> Rect {
        Rect::from_center_size(
            self.badge - Vec2::new(0.48 * self.side, 0.0),
            (self.side * 0.49, self.side * 0.36),
        )
    }

    fn paint(
        &self,
        scene: &mut vello::Scene,
        transform: vello::kurbo::Affine,
        theme: &Theme,
        identity: &str,
        hover: f32,
        registered: bool,
    ) {
        use vello::kurbo::{Circle, RoundedRect, Stroke};
        use vello::peniko::Fill;
        let colors = &theme.tokens.colors;
        let unit = self.side / 100.;
        if unit <= 0.0 {
            return;
        }
        let frame = self.well.inflate(5. * unit, 12. * unit);
        let radius = unit * 10.;
        let body = RoundedRect::from_rect(frame, radius);
        let contrast = theme.colors_are_forced() || colors.palette.high_contrast;
        if !contrast {
            let mut shade = theme.tokens.elevation.contact;
            shade.blur *= 1.0 + hover;
            shade.offset_y *= 1.0 + hover;
            tilo_ui_base::surface::shadow(scene, transform, frame, radius, &shade);
        }
        scene.fill(
            Fill::NonZero,
            transform,
            colors.surfaces.raised,
            None,
            &body,
        );
        let ink = tilo_ui_base::icons::tile::miniature_ink(theme, identity);
        if !contrast && !theme.reduce_transparency {
            let wash =
                vello::peniko::Gradient::new_linear((frame.x0, frame.y0), (frame.x1, frame.y1))
                    .with_stops(
                        [ink.with_alpha(0.10 + 0.08 * hover), ink.with_alpha(0.)].as_slice(),
                    );
            scene.fill(Fill::NonZero, transform, &wash, None, &body);
        }
        scene.stroke(
            &Stroke::new(1.),
            transform,
            colors.border_standard,
            None,
            &body,
        );
        if hover > 0.0 {
            // Only paint the bezel. A session may supply the live picture
            // above the well, or withhold it at any point during the hover.
            let rim = if contrast {
                colors.text_primary
            } else {
                colors.intent.accent_ink.with_alpha(0.78 * hover)
            };
            scene.stroke(&Stroke::new(1.5), transform, rim, None, &body);
        }
        let fill = colors.surfaces.content;
        scene.fill(Fill::NonZero, transform, fill, None, &self.well);
        for index in 0..3 {
            let x = self.well.x0 + (6. + 7. * f64::from(index)) * unit;
            scene.fill(
                Fill::NonZero,
                transform,
                colors.text_dim,
                None,
                &Circle::new((x, self.well.y0 - 6. * unit), unit * 2.),
            );
        }
        // The compositor centres the picture at its original aspect ratio.
        // Keep the margins and transparent parts free of placeholder text.
        if registered {
            return;
        }
        // Quiet fallback when the window has no shareable picture.
        for (index, length) in (0..3).zip([0.61, 0.82, 0.43]) {
            let y = self.well.y0 + (9. + 11. * f64::from(index)) * unit;
            let line = Rect::new(
                self.well.x0 + 6. * unit,
                y,
                self.well.x0 + length * self.well.width(),
                y + 5. * unit,
            );
            scene.fill(
                Fill::NonZero,
                transform,
                if index == 0 || contrast {
                    ink
                } else {
                    colors.text_dim.with_alpha(0.49)
                },
                None,
                &RoundedRect::from_rect(line, 2.5 * unit),
            );
        }
    }
}
