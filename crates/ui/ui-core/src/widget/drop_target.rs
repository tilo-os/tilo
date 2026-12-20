//! `DropTarget`: a view that takes what another view dragged ([`super::DragSource`] or a run's
//! item) and reports it as one event.
//!
//! A drop target reads the drag bus ([`crate::widget::drag_bus`]): while a drag is in flight it
//! shows the toolkit's drop answer over itself — a wash of the accent, a line clear of what it
//! holds, a slot where the thing would come to rest and a lifted card of the thing itself under
//! the pointer — and when the drag is let go inside its box it fires `drop` with the resource the
//! drag carried and the point inside it the person let go at. Nothing is taken that the target's
//! view did not ask for: a drag let go elsewhere is left for whatever target does hold the
//! pointer.

use std::collections::HashMap;

use taffy::{NodeId, TaffyTree};
use tilo_process_services::time::{Duration, Instant};
use vello::kurbo::{Point, Rect, RoundedRect, Stroke};
use winit::event::WindowEvent;

use tilo_ui_base::component::Event;
use tilo_ui_base::motion::{Direction, MotionSpec, MotionValue, Pace, Reduced, Shortcut};
use tilo_ui_base::tokens::MotionSource;

use crate::widget::arrange::{Part, Stack};
use tilo_ui_base::surface::shadow;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::Rhythm;
use tilo_ui_base::{widget::Decorator, widget::DrawChild, widget::Element, widget::Widget};

/// How a drag's lift opens over a target: quickly, and at once for a person who asked for less
/// motion, so the ghost and the slot are there when the hand is.
const LIFT: MotionSpec = MotionSpec {
    enter: Pace::Fast,
    exit: Pace::Fast,
    reduced: Reduced::Lands,
    shortcut: Shortcut::Lands,
};

/// How the insertion slot opens where a drop would land.
const SLOT: MotionSpec = MotionSpec {
    enter: Pace::Base,
    exit: Pace::Fast,
    reduced: Reduced::Lands,
    shortcut: Shortcut::Lands,
};

/// What a drop carries a target's view: a resource, or device files a source of this window stood
/// for.
enum Dropped {
    Resource(String),
    Files(Vec<String>),
}

/// How long a drag rests on a target before the target says so: enough for a pointer carrying an
/// entry across a row to pass, short enough that a folder opens under a person's hand. A target
/// that opens a folder after it is what a file manager's spring-loaded folders are.
pub const SPRING: Duration = Duration::from_millis(700);

/// What a payload carries, when it is something a target takes: a
/// [resource](super::drag_source::RESOURCE_PAYLOAD) drag's id, a run item's
/// ([`ITEM_PAYLOAD`](super::drag_run::ITEM_PAYLOAD): its key is the resource it stands for's id),
/// or the paths of a [files](super::drag_source::FILES_PAYLOAD) drag.
fn dropped_of(payload: &tilo_ui_base::dnd::DragPayload) -> Option<Dropped> {
    let tilo_ui_base::dnd::DragPayload::Custom { kind, blob } = payload else {
        return None;
    };
    if kind == super::drag_source::FILES_PAYLOAD {
        let files = super::drag_source::files_of(blob);
        return (!files.is_empty()).then_some(Dropped::Files(files));
    }
    if kind != super::drag_source::RESOURCE_PAYLOAD && kind != super::drag_run::ITEM_PAYLOAD {
        return None;
    }
    String::from_utf8(blob.clone())
        .ok()
        .filter(|id| !id.is_empty())
        .map(Dropped::Resource)
}

#[path = "drop_target_component.rs"]
mod component;
pub use component::DropTargetProps;

/// A view that takes drags. See the module docs.
pub struct DropTarget {
    /// The child, in a stack of one: the target's layout node is that stack's, so what it draws
    /// and lays out is the child whatever the child is.
    column: Stack,
    /// The resource a drag over it would drop now, while one hovers: what the line says.
    hovered: Option<String>,
    /// What a drop of a resource reports.
    drop: Event,
    /// What a drop of a source's device files reports.
    drop_files: Event,
    /// What a drag that rests on the target reports, once, while it still holds it: a folder's
    /// row opens its folder from here.
    spring: Event,
    /// When the drag that is over the target now has rested on it long enough to be said
    /// (`SPRING`), while one is.
    spring_at: Option<Instant>,
    /// The key this target is known by on the bus.
    key: String,
    /// Whether it takes the room's height (a gap or a band between windows) or its content's (a
    /// strip of cards in a column).
    filling: bool,
    rect: Rect,
    /// Where the pointer is, in the tree's own pixels: where a drag the desktop carries is.
    cursor: Point,
    /// Whether the desktop carries files over the window now.
    files_over: bool,
    /// How far the target's tint, its insertion slot and the lifted ghost have opened: `0` while
    /// no drag is over it, `1` while one is.
    reveal: MotionValue<f64>,
    /// How far the insertion slot has opened toward the size of what would land in it.
    slot: MotionValue<f64>,
    /// Whether a drag was over the target when its motion was last set.
    over_now_drawn: bool,
    guide_for: Vec<String>,
    guide_end: bool,
    guiding: bool,
    preview: Option<super::drag_bus::PreviewTiles>,
    /// Keep the last insertion still while its ink fades away.
    last_over: Point,
    /// A spring can finish between frames. Repaint its endpoint once.
    painted: (u64, u64),
    /// The slot the last draw painted, while one was: the box a drop of this drag would land
    /// in, at the target's trailing end.
    #[cfg(test)]
    slot_drawn: Option<Rect>,
    /// The line the last draw painted at the insertion boundary, while one was: whether it
    /// stands and where.
    #[cfg(test)]
    line_drawn: Option<(bool, f64)>,
    dirty: bool,
}

impl DropTarget {
    /// `child`, taking drops, known on the bus by `key` and reporting them through `drop`; it
    /// stands as tall as what it holds, as any container does.
    pub fn new(key: impl Into<String>, child: Element, drop: Event) -> Self {
        Self::built(key, child, drop, false)
    }

    /// `child`, taking drops, filling the height of the room it is given: the gap between two
    /// windows, which takes a tab carried into it at any height.
    pub fn filling(key: impl Into<String>, child: Element, drop: Event) -> Self {
        Self::built(key, child, drop, true)
    }

    fn built(key: impl Into<String>, child: Element, drop: Event, filling: bool) -> Self {
        let mut column = Stack::stack()
            .stretch_content()
            .fill_width()
            .gap(Rhythm::None);
        if filling {
            // The room the part gives it is the target's: a gap between windows takes the row's
            // whole height, so a tab carried into it at any height lands, where the bare content
            // it holds would give it only as much as that content measures.
            column = column.fill_height();
        }
        Self {
            column: column.push_part(Part::new(child)),
            filling,
            hovered: None,
            drop,
            drop_files: Event::default(),
            spring: Event::default(),
            spring_at: None,
            key: key.into(),
            rect: Rect::ZERO,
            cursor: Point::ZERO,
            files_over: false,
            reveal: MotionValue::new(0.0),
            slot: MotionValue::new(0.0),
            over_now_drawn: false,
            guide_for: Vec::new(),
            guide_end: false,
            guiding: false,
            preview: None,
            last_over: Point::ZERO,
            painted: (0, 0),
            #[cfg(test)]
            slot_drawn: None,
            #[cfg(test)]
            line_drawn: None,
            dirty: true,
        }
    }

    /// Whether it takes the height of the room it is in rather than the height of what it holds.
    #[must_use]
    pub fn fills_height(&self) -> bool {
        self.filling
    }

    /// What a drop of device files a source of this window stood for reports: their paths.
    #[must_use]
    pub fn with_files(mut self, drop_files: Event) -> Self {
        self.drop_files = drop_files;
        self
    }

    /// What a drag that has rested on the target for [`SPRING`] reports, once per drag: a folder
    /// whose row opens under the hand carrying a file or another entry.
    #[must_use]
    pub fn with_spring(mut self, spring: Event) -> Self {
        self.spring = spring;
        self
    }

    /// Take new content and what a drop reports, as a rebuilt view gives them.
    pub(crate) fn set_content(&mut self, content: Option<Element>, drop: Event, drop_files: Event) {
        if let Some(content) = content {
            let _ = self.column.replace(0, content);
        }
        self.drop = drop;
        self.drop_files = drop_files;
    }

    /// Take what a drag that rests on the target reports, as a rebuilt view gives it.
    pub(crate) fn set_spring(&mut self, spring: Event) {
        self.spring = spring;
    }

    /// Where a drop may land: this widget's own box.
    #[must_use]
    pub fn extent(&self) -> Rect {
        self.rect
    }

    /// The slot the last draw painted, while one was: the box a drop of the drag it showed would
    /// land in.
    #[cfg(test)]
    pub(crate) fn drawn_slot(&self) -> Option<Rect> {
        self.slot_drawn
    }

    /// The line the last draw painted at a drop's insertion boundary, while one was: whether it
    /// stands and where (a vertical line's x, or a horizontal line's y).
    #[cfg(test)]
    pub(crate) fn drawn_line(&self) -> Option<(bool, f64)> {
        self.line_drawn
    }

    /// The places the target's content holds, as its answer reads them.
    #[cfg(test)]
    pub(crate) fn drawn_places(&self) -> Vec<Rect> {
        self.places()
    }

    /// The places the target's content holds, in window pixels: its row of cards or list of rows.
    fn places(&self) -> Vec<Rect> {
        let mut found = Vec::new();
        self.column.for_each_child(&mut |child| {
            if found.is_empty() {
                found = child.drop_places();
            }
        });
        found
    }

    /// The insertion a drop at `pointer` makes among the target's places, in the `room` it offers:
    /// a slot the size of the place it would take, on those places' pitch, and the line that
    /// stands where it would land. A target that holds no places offers its whole room, without a
    /// line: the room is where the thing would come to rest.
    fn insertion(&self, room: Rect, pointer: Point) -> Insertion {
        let mut places = self.places();
        if places.is_empty() {
            return Insertion {
                slot: room,
                line: None,
            };
        }
        let min_x = places
            .iter()
            .map(|place| place.x0)
            .fold(f64::INFINITY, f64::min);
        let max_x = places
            .iter()
            .map(|place| place.x1)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_y = places
            .iter()
            .map(|place| place.y0)
            .fold(f64::INFINITY, f64::min);
        let max_y = places
            .iter()
            .map(|place| place.y1)
            .fold(f64::NEG_INFINITY, f64::max);
        // The axis the target lays its places along: the one they reach further on.
        let along_x = max_x - min_x >= max_y - min_y;
        places.sort_by(|left, right| {
            if along_x {
                left.x0.total_cmp(&right.x0)
            } else {
                left.y0.total_cmp(&right.y0)
            }
        });
        let (start, end): (fn(&Rect) -> f64, fn(&Rect) -> f64) = if along_x {
            (|place: &Rect| place.x0, |place: &Rect| place.x1)
        } else {
            (|place: &Rect| place.y0, |place: &Rect| place.y1)
        };
        // The pitch between neighbours: the widest gap they keep, so a strip of uneven columns
        // still lands at its own spacing.
        let gap = places
            .windows(2)
            .map(|pair| start(&pair[1]) - end(&pair[0]))
            .filter(|gap| *gap > 0.0)
            .fold(0.0_f64, f64::max);
        let at = if along_x { pointer.x } else { pointer.y };
        let mut boundaries = Vec::with_capacity(places.len() + 1);
        boundaries.push(start(&places[0]) - gap / 2.0);
        for pair in places.windows(2) {
            boundaries.push((end(&pair[0]) + start(&pair[1])) / 2.0);
        }
        boundaries.push(end(&places[places.len() - 1]) + gap / 2.0);
        let mut index = 0;
        let mut nearest = f64::INFINITY;
        for (i, boundary) in boundaries.iter().enumerate() {
            let away = (at - boundary).abs();
            if away < nearest {
                nearest = away;
                index = i;
            }
        }
        let last = &places[places.len() - 1];
        let (from, width, height, y0, x0) = if index < places.len() {
            let place = &places[index];
            (
                start(place),
                place.width(),
                place.height(),
                place.y0,
                place.x0,
            )
        } else {
            (
                end(last) + gap,
                last.width(),
                last.height(),
                last.y0,
                last.x0,
            )
        };
        let slot = if along_x {
            let width = width.min(room.width());
            let from = from.min((room.x1 - width).max(room.x0)).max(room.x0);
            let height = height.min(room.height());
            Rect::new(from, y0, from + width, y0 + height)
        } else {
            let width = width.min(room.width());
            let height = height.min(room.height());
            let from = from.min((room.y1 - height).max(room.y0)).max(room.y0);
            Rect::new(x0, from, x0 + width, from + height)
        };
        let boundary = if along_x {
            boundaries[index].clamp(room.x0, room.x1)
        } else {
            boundaries[index].clamp(room.y0, room.y1)
        };
        let span = if along_x {
            (room.y0, room.y1)
        } else {
            (room.x0, room.x1)
        };
        Insertion {
            slot,
            line: Some((along_x, boundary, span)),
        }
    }

    /// Take the drop the last drag left inside this target, if any: the resource it carried and
    /// where inside the target it was let go, in the target's own logical pixels. One target
    /// takes it; the rest see nothing.
    fn take(&mut self) -> Option<(Dropped, Point)> {
        if !self.guide_for.is_empty()
            && !crate::widget::drag_bus::landed()
                .is_some_and(|drag| self.guides(&drag.payload) && self.over(drag.pointer))
        {
            return None;
        }
        let landed = crate::widget::drag_bus::take(&self.key, self.rect)?;
        let dropped = dropped_of(&landed.payload)?;
        self.spring_at = None;
        self.dirty = true;
        Some((dropped, landed.pointer - self.rect.origin().to_vec2()))
    }

    fn guides(&self, payload: &tilo_ui_base::dnd::DragPayload) -> bool {
        matches!(payload, tilo_ui_base::dnd::DragPayload::Custom { kind, blob }
            if kind == super::drag_source::RESOURCE_PAYLOAD
                && self.guide_for.iter().any(|id| id.as_bytes() == blob.as_slice()))
    }

    // Edge lanes span the full rim. Split their overlapping corners along
    // the diagonal so overlay order never decides which lane takes a drop.
    // Horizontal edges own the exact tie.
    fn over(&self, p: Point) -> bool {
        let r = self.rect;
        if !r.contains(p) {
            return false;
        }
        if self.guide_for.is_empty() {
            return true;
        }
        if r.height() > r.width() {
            let depth = if self.guide_end {
                r.x1 - p.x
            } else {
                p.x - r.x0
            };
            depth < (p.y - r.y0).min(r.y1 - p.y)
        } else {
            let depth = if self.guide_end {
                r.y1 - p.y
            } else {
                p.y - r.y0
            };
            depth <= (p.x - r.x0).min(r.x1 - p.x)
        }
    }

    /// A guide is visible across the whole drag. Only the lane under the pointer
    /// opens, and only that lane can claim the drop.
    fn offering(&self) -> (bool, Option<(String, Point)>) {
        if self.files_over && self.guide_for.is_empty() && self.rect.contains(self.cursor) {
            return (
                false,
                crate::widget::drag_bus::offered().map(|label| (label, self.cursor)),
            );
        }
        let Some(drag) = crate::widget::drag_bus::current() else {
            return (false, None);
        };
        let guide = !self.guide_for.is_empty();
        if drag.source == self.key || (guide && !self.guides(&drag.payload)) {
            return (false, None);
        }
        let over = self.over(drag.pointer) && (guide || dropped_of(&drag.payload).is_some());
        (guide, over.then_some((drag.label, drag.pointer)))
    }

    fn motion_pending(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.reveal.is_moving(now)
            || self.slot.is_moving(now)
            || self.painted != (self.reveal.target().to_bits(), self.slot.target().to_bits())
    }
}

/// What a drop at the pointer would do to one target: the box it would come to rest in, and the
/// line that stands where it would land (a vertical line's x, or a horizontal line's y, and the
/// span it crosses).
struct Insertion {
    slot: Rect,
    line: Option<(bool, f64, (f64, f64))>,
}

impl Decorator for DropTarget {
    type Inner = Stack;

    fn inner(&self) -> &Stack {
        &self.column
    }

    fn inner_mut(&mut self) -> &mut Stack {
        &mut self.column
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let mut changed = self.column.update(state, path);
        // A drop let go inside this target since the last pass is the event it fires; a drag
        // that came or went changes the line it draws.
        if let Some((dropped, at)) = self.take() {
            let at = tilo_ui_base::component::Value::List(vec![
                tilo_ui_base::component::Value::Int(at.x.round() as i64),
                tilo_ui_base::component::Value::Int(at.y.round() as i64),
            ]);
            match dropped {
                Dropped::Resource(resource) => {
                    self.drop
                        .fire(Some(tilo_ui_base::component::Value::List(vec![
                            tilo_ui_base::component::Value::Resource(resource),
                            at,
                        ])));
                }
                Dropped::Files(files) => {
                    self.drop_files
                        .fire(Some(tilo_ui_base::component::Value::List(vec![
                            tilo_ui_base::component::Value::List(
                                files
                                    .into_iter()
                                    .map(tilo_ui_base::component::Value::Text)
                                    .collect(),
                            ),
                            at,
                        ])));
                }
            }
            changed = true;
        }
        let (guiding, offer) = self.offering();
        if self.guiding != guiding {
            self.guiding = guiding;
            self.dirty = true;
        }
        let over = offer.map(|(label, pointer)| {
            self.dirty |= self.last_over != pointer && !guiding;
            self.last_over = pointer;
            label
        });
        // Keep the last artwork through the closing animation. An unrelated
        // offer can never supply a preview to this guide.
        if guiding && over.is_some() {
            self.preview = super::drag_bus::preview_tiles();
        }
        if over != self.hovered {
            self.hovered = over;
            // A drag that has just come over the target rests on it from now: the moment it has
            // rested long enough is the deadline the loop wakes the target at. A drag that has
            // gone takes the deadline with it.
            self.spring_at = self
                .hovered
                .as_ref()
                .map(|_| tilo_process_services::time::now() + SPRING);
            self.dirty = true;
            changed = true;
        }
        changed | self.dirty
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.column.apply_layout(taffy, node, origin);
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        #[cfg(test)]
        {
            self.slot_drawn = None;
            self.line_drawn = None;
        }
        self.column.draw_child(scene, transform, text, theme, &env);
        let now = tilo_ui_base::motion::frame_now();
        let motion = theme.motion();
        let source = tilo_ui_base::motion::recent_input(now).unwrap_or(MotionSource::Action);
        let over = self.hovered.is_some();
        let visible = over || self.guiding;
        if self.reveal.target().to_bits() != f64::from(visible).to_bits()
            || self.over_now_drawn != over
        {
            self.over_now_drawn = over;
            self.reveal.set(
                f64::from(visible),
                LIFT.timing(Direction::of(visible), motion, source),
                now,
            );
            self.slot.set(
                f64::from(over),
                SLOT.timing(Direction::of(over), motion, source),
                now,
            );
        }
        let reveal = self.reveal.get(now).clamp(0.0, 1.0);
        let expansion = self.slot.get(now).clamp(0.0, 1.0);
        self.painted = (reveal.to_bits(), expansion.to_bits());
        if !self.guide_for.is_empty() || (reveal <= 0.0 && !visible) {
            return;
        }
        if self.rect.width() <= 0.0 || self.rect.height() <= 0.0 {
            return;
        }
        // A theme that holds still shows the target's answer at once, never a half-open one.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a reveal is clamped to 0..=1 before it narrows to an alpha"
        )]
        let alpha = reveal as f32;
        let line = f64::from(theme.tokens.metrics.drag_line_px).max(1.0);
        let radius = f64::from(theme.tokens.radii.control);
        let inset = f64::from(theme.tokens.spacing.rhythm.related);
        // The answer stands inside the target's edge, clear of what it holds: a well's own
        // content never sits on the outline that took it.
        let target = self.rect.inflate(-inset, -inset);
        if target.width() <= 0.0 || target.height() <= 0.0 {
            return;
        }
        let colors = theme.tokens.colors.intent;
        // The target is where the thing would land: a wash over its own ground, strong enough to
        // read as a state on the surfaces a target can hold.
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            colors.drop_wash.with_alpha(alpha),
            None,
            &RoundedRect::from_rect(target, radius),
        );
        // Where it would come to rest: the slot is the target's own place, at the insertion index
        // among its places and on their pitch; a target that holds none offers the whole room.
        let in_flight = crate::widget::drag_bus::current();
        let carried = in_flight
            .as_ref()
            .and_then(|flight| flight.runs.first())
            .map(|(_, rect)| rect.size());
        let pointer = self.last_over;
        let insertion = self.insertion(target, pointer);
        #[allow(
            clippy::cast_possible_truncation,
            reason = "the slot's share is clamped to 0..=1 before it narrows"
        )]
        let open = expansion as f32;
        let shown = alpha * open;
        if insertion.slot.width() > 0.5 && insertion.slot.height() > 0.5 && shown > 0.0 {
            #[cfg(test)]
            {
                self.slot_drawn = Some(insertion.slot);
            }
            let shape = RoundedRect::from_rect(insertion.slot, radius);
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                colors.drop_slot.with_alpha(shown),
                None,
                &shape,
            );
            scene.stroke(
                &Stroke::new(line),
                transform,
                colors.drop_line.with_alpha(shown),
                None,
                &shape,
            );
            if let Some((vertical, at, span)) = insertion.line {
                #[cfg(test)]
                {
                    self.line_drawn = Some((vertical, at));
                }
                let across = if vertical {
                    Rect::new(at - line / 2.0, span.0, at + line / 2.0, span.1)
                } else {
                    Rect::new(span.0, at - line / 2.0, span.1, at + line / 2.0)
                };
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    colors.drop_line.with_alpha(shown),
                    None,
                    &across,
                );
            }
        }
        // What the person holds, lifted under the pointer: a real card of the thing's size, its
        // shadow and its name, never a thin label that covers what it is over.
        let (Some(size), Some(label)) = (carried, self.hovered.as_deref()) else {
            return;
        };
        let width = size.width.min(self.rect.width()).max(48.0);
        let height = size.height.min(self.rect.height().max(48.0));
        let ghost = Rect::new(
            pointer.x - width / 2.0,
            pointer.y - height / 2.0,
            pointer.x + width / 2.0,
            pointer.y + height / 2.0,
        );
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            vello::peniko::BlendMode::default(),
            alpha,
            transform,
            &ghost.inflate(inset + 48.0, inset + 48.0),
        );
        shadow(
            scene,
            transform,
            ghost,
            radius,
            &theme.tokens.elevation.floating,
        );
        let ground = RoundedRect::from_rect(ghost, radius);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            theme.tokens.colors.surfaces.overlay,
            None,
            &ground,
        );
        scene.stroke(
            &Stroke::new(line),
            transform,
            colors.drop_line,
            None,
            &ground,
        );
        let size_text = theme.text(tilo_ui_base::tokens::TextRole::Label).size;
        let pad = inset;
        let budget = tilo_ui_base::num::f32_of_f64((ghost.width() - 2.0 * pad).max(0.0));
        let said = text.elide_to_width(label, size_text, budget);
        text.draw_text(
            scene,
            &said,
            size_text,
            theme.tokens.colors.text_primary,
            transform.pre_translate(vello::kurbo::Vec2::new(
                ghost.x0 + pad,
                ghost.center().y - f64::from(size_text) / 2.0,
            )),
            None,
        );
        scene.pop_layer();
    }

    // Paint a lane's guide over the controls without putting the lane
    // itself in front of their hit targets.
    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        self.column.draw_overlay(ctx);
        let (reveal, expansion) = self.painted;
        if self.guide_for.is_empty() || reveal == 0 {
            return;
        }
        let (scene, transform, _, theme, _) = ctx.parts();
        let alpha = tilo_ui_base::num::f32_of_f64(f64::from_bits(reveal));
        let expansion = f64::from_bits(expansion);
        let line = f64::from(theme.tokens.metrics.drag_line_px).max(1.0);
        let radius = f64::from(theme.tokens.radii.control);
        let inset = f64::from(theme.tokens.spacing.rhythm.related);
        let target = self.rect.inflate(-inset, -inset);
        if target.width() <= 0.0 || target.height() <= 0.0 {
            return;
        }
        let colors = theme.tokens.colors.intent;
        // A slim rail marks an available edge. It widens in place into a
        // translucent landing area, leaving the actual dock visible below.
        let vertical = target.height() > target.width();
        let long = target.width().max(target.height());
        let short = target.width().min(target.height());
        if expansion == 0.0 && self.hovered.is_none() {
            self.preview = None;
        }
        let icons = self.preview.as_deref().unwrap_or_default();
        let count = icons
            .len()
            .min(tilo_ui_base::num::usize_of_f64((long / 28.0).floor()));
        let pitch = if count == 0 {
            0.0
        } else {
            short
                .min(58.0)
                .min(long / tilo_ui_base::num::f64_of_usize(count))
        };
        let open = if count == 0 {
            long
        } else {
            pitch * tilo_ui_base::num::f64_of_usize(count)
        };
        let reach = long.min(128.0) + (open - long.min(128.0)) * expansion;
        let thickness = (line * 2.0).min(short);
        let depth = thickness + (short - thickness) * expansion;
        let size = if vertical {
            (depth, reach)
        } else {
            (reach, depth)
        };
        // Keep the grip clear of the dock and inspector controls. The
        // whole lane accepts a drop even when only the grip is visible.
        let sign = if self.guide_end { 1.0 } else { -1.0 };
        let travel = (short - depth) / 2.0 + (inset - line) * (1.0 - expansion);
        let mut centre = target.center();
        if vertical {
            centre.x += sign * travel;
        } else {
            centre.y += sign * travel;
        }
        let corner = if count == 0 {
            radius
        } else {
            radius.max(depth * 0.25)
        };
        let rail = RoundedRect::from_rect(
            Rect::from_center_size(centre, size),
            corner.min(depth / 2.0),
        );
        let amount = tilo_ui_base::num::f32_of_f64(expansion);
        if count > 0 && expansion > 0.0 {
            let opacity = alpha * amount;
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                opacity,
                transform,
                &rail,
            );
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                theme.tokens.colors.surfaces.overlay,
                None,
                &rail,
            );
            // The shared tile surface already provides its optical inset.
            let side = pitch.min(depth);
            for (index, icon) in icons.iter().take(count).enumerate() {
                let offset = (tilo_ui_base::num::f64_of_usize(index) + 0.5) * pitch - open / 2.0;
                let point = if vertical {
                    centre + (0.0, offset)
                } else {
                    centre + (offset, 0.0)
                };
                let tile = Rect::from_center_size(point, (side, side));
                tilo_ui_base::icons::tile::background(
                    scene,
                    transform,
                    tile,
                    theme,
                    icon.name(),
                    0.0,
                );
                let mark = tile.inflate(-side * 0.125, -side * 0.125);
                if !tilo_ui_base::icons::tile::paint(scene, transform, mark, *icon) {
                    icon.draw(scene, transform, mark, theme.tokens.colors.text_primary);
                }
            }
            scene.pop_layer();
        }
        let tint = if count == 0 { 0.74 } else { 0.9 };
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            colors.drop_line.with_alpha(alpha * (0.9 - tint * amount)),
            None,
            &rail,
        );
        scene.stroke(
            &Stroke::new(line),
            transform,
            colors.drop_line.with_alpha(alpha),
            None,
            &rail,
        );
    }

    // The flag stands until the frame has collected its damage: cleared in the draw, the change
    // that drew the line or took it away would name no region a host keeping its pixels repaints.
    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.column.mark_drawn();
    }

    // A decorator's damage is its inner's unless it says otherwise: the line, the slot and the
    // answer it draws over its content are its own, so its box is damaged when they change.
    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if self.dirty || self.motion_pending() {
            regions.push(Decorator::get_rect(self));
        } else {
            self.column.collect_damage(regions);
        }
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.motion_pending() || self.column.needs_redraw()
    }

    fn needs_animation_frame(&self) -> bool {
        self.motion_pending() || self.column.needs_animation_frame()
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        let inner = self.column.next_wake_deadline();
        match (self.spring_at, inner) {
            (Some(rested), Some(inner)) => Some(rested.min(inner)),
            (rested, inner) => rested.or(inner),
        }
    }

    fn serve_deadline(&mut self, now: Instant) -> bool {
        let mut changed = self.column.serve_deadline(now);
        if let Some(rested) = self.spring_at
            && now >= rested
        {
            self.spring_at = None;
            // The drag may have ended between the deadline and this pass: only a drag the target
            // holds now has rested on it.
            if self.offering().1.is_some() {
                self.spring.fire(None);
                changed = true;
            }
        }
        changed
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = ctx.logical(position);
                self.dirty |= self.files_over;
            }
            WindowEvent::HoveredFile(_) => {
                self.files_over = true;
                self.dirty = true;
            }
            WindowEvent::HoveredFileCancelled => {
                self.files_over = false;
                self.dirty = true;
            }
            _ => {}
        }
        self.column.handle_event(event, ctx);
        // Files a source of this window gave the desktop to carry, dropped back inside this
        // target, are that source's drag landing here: taken as a drop of the bus, at the point
        // the person let go. A target inside this one took it first when it held the pointer.
        if let WindowEvent::DroppedFile(path) = event {
            self.files_over = false;
            if !*ctx.handled
                && self.rect.contains(self.cursor)
                && crate::widget::drag_bus::came_back(path, self.cursor)
            {
                self.dirty = true;
                *ctx.handled = true;
            }
        }
    }

    fn get_rect(&self) -> Rect {
        self.column.get_rect()
    }

    fn name(&self) -> &'static str {
        "DropTarget"
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.column.build_layout(taffy, theme, node_map)
    }

    fn for_each_child(&self, visit: &mut dyn FnMut(&dyn Widget)) {
        self.column.for_each_child(visit);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl tilo_ui_base::component::PartViews for DropTarget {
    fn len(&self) -> usize {
        1
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        (index == 0).then_some(())?;
        self.column.child_mut(0)
    }

    fn insert(&mut self, index: usize, view: Element) {
        self.column.insert(index, Part::new(view));
    }

    fn remove(&mut self, index: usize) {
        self.column.remove(index);
    }

    fn move_view(&mut self, from: usize, to: usize) {
        self.column.move_part(from, to);
    }

    fn replace(&mut self, index: usize, view: Element) {
        let _ = self.column.replace(index, view);
    }
}

#[cfg(test)]
#[path = "drop_target_tests.rs"]
mod tests;
