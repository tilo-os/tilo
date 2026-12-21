//! `FloatingPanel`: the one body of a floating surface with a header slot, a body and a footer
//! slot (`docs/design-language.md`, "Primitives").

use std::collections::HashMap;

use taffy::{NodeId, Style, TaffyTree};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use winit::event::WindowEvent;

use tilo_ui_base::theme::Theme;
use tilo_ui_base::{widget::TaffyTreeExt, widget::Widget};

use super::SurfaceLevel;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatingPanelLayout {
    pub panel: Rect,
    pub header: Rect,
    pub rule: Option<Rect>,
    pub body: Rect,
    pub footer: Rect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatingPanelFace {
    header: f64,
    footer: f64,
    body_empty: bool,
}

impl FloatingPanelFace {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A header slot whose content is `height` tall (a field: its control
    /// height).
    #[must_use]
    pub fn header(mut self, height: f64) -> Self {
        self.header = height.max(0.0);
        self
    }

    /// A footer slot whose content is `height` tall.
    #[must_use]
    pub fn footer(mut self, height: f64) -> Self {
        self.footer = height.max(0.0);
        self
    }

    #[must_use]
    pub fn body_empty(mut self, empty: bool) -> Self {
        self.body_empty = empty;
        self
    }

    #[must_use]
    pub fn slot_inset(theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.rhythm.related)
    }

    /// The room between the panel's edge and what its body and its ways hold: a panel is a card
    /// over the desktop, so it keeps the padding a card keeps rather than a menu's.
    #[must_use]
    pub fn body_inset(theme: &Theme) -> f64 {
        f64::from(theme.tokens.spacing.rhythm.section)
    }

    #[must_use]
    pub fn header_extent(&self, theme: &Theme) -> f64 {
        if self.header > 0.0 {
            self.header + 2.0 * Self::slot_inset(theme)
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn footer_extent(&self, theme: &Theme) -> f64 {
        if self.footer > 0.0 {
            self.footer + 2.0 * Self::slot_inset(theme)
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn height_for(&self, body: f64, theme: &Theme) -> f64 {
        let body = if self.body_empty || body <= 0.0 {
            0.0
        } else {
            body + 2.0 * Self::body_inset(theme)
        };
        self.header_extent(theme) + body + self.footer_extent(theme)
    }

    /// Lay the parts out in `panel`.
    #[must_use]
    pub fn layout(&self, panel: Rect, theme: &Theme) -> FloatingPanelLayout {
        let slot = Self::slot_inset(theme);
        let inset = Self::body_inset(theme);
        let header_h = self.header_extent(theme);
        let footer_h = self.footer_extent(theme);
        let header = if header_h > 0.0 {
            Rect::new(
                panel.x0 + slot,
                panel.y0 + slot,
                panel.x1 - slot,
                panel.y0 + slot + self.header,
            )
        } else {
            Rect::ZERO
        };
        let body_top = panel.y0 + header_h;
        let body_bottom = panel.y1 - footer_h;
        let rule = (header_h > 0.0 && !self.body_empty && body_bottom > body_top)
            .then(|| Rect::new(panel.x0, body_top - 0.5, panel.x1, body_top + 0.5));
        let body = if self.body_empty {
            Rect::new(panel.x0, body_top, panel.x1, body_top)
        } else {
            Rect::new(
                panel.x0 + inset,
                body_top + inset,
                panel.x1 - inset,
                (body_bottom - inset).max(body_top + inset),
            )
        };
        let footer = if footer_h > 0.0 {
            Rect::new(
                panel.x0 + slot,
                panel.y1 - footer_h + slot,
                panel.x1 - slot,
                panel.y1 - slot,
            )
        } else {
            Rect::ZERO
        };
        FloatingPanelLayout {
            panel,
            header,
            rule,
            body,
            footer,
        }
    }

    /// Paint the panel in `panel` (its shadow, floating ground, inner hairline and the rule
    /// under the header) and return its layout and the theme its contents paint with.
    pub fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        panel: Rect,
        shadow: f32,
        theme: &Theme,
    ) -> (FloatingPanelLayout, Theme) {
        let radius = SurfaceLevel::Floating
            .radius(theme)
            .min(panel.height() / 2.0);
        tilo_ui_base::surface::floating_shadow(scene, transform, panel, radius, shadow, theme);
        self.paint_body(scene, transform, panel, theme)
    }

    /// [`Self::paint`] without the shadow, for a host that paints and fades
    /// the shadow itself (the shell's palette arriving).
    pub fn paint_body(
        &self,
        scene: &mut Scene,
        transform: Affine,
        panel: Rect,
        theme: &Theme,
    ) -> (FloatingPanelLayout, Theme) {
        let layout = self.layout(panel, theme);
        let radius = SurfaceLevel::Floating
            .radius(theme)
            .min(panel.height() / 2.0);
        tilo_ui_base::surface::panel(scene, transform, panel, radius, theme);
        let ground = SurfaceLevel::Floating.color(theme);
        if let Some(rule) = layout.rule {
            scene.fill(
                vello::peniko::Fill::NonZero,
                transform,
                tilo_ui_base::surface::edge_on(ground),
                None,
                &rule,
            );
        }
        (layout, theme.on_ground(ground))
    }
}

#[tilo_ui_base::component::not_a_component(
    part,
    "the panel `ui.FloatingPanel` is built from, around the view's header, body and footer"
)]
pub struct FloatingPanel {
    header: Option<Box<dyn Widget>>,
    body: Box<dyn Widget>,
    footer: Option<Box<dyn Widget>>,
    width: Option<f32>,
    fill_width: bool,
    fill_height: bool,
    /// What assistive technology calls it, when it names itself (a modal panel: `window
    /// switcher`), and the one line said after that name.
    label: Option<String>,
    description: Option<String>,
    /// It holds the screen while it shows: what it covers is dimmed, and it reads as a modal
    /// dialog rather than a group.
    modal: bool,
    /// It keeps the keyboard while it shows though it dims nothing: a surface a press off it
    /// dismisses, whose controls Tab must still reach.
    holds_keyboard: bool,
    /// It comes in from its trailing edge on the panel slide, as a banner rises in the corner,
    /// rather than growing from its own centre.
    slide: bool,
    /// The height the panel's window should be, when it is the whole of a surface that fits its
    /// content ([`Self::fit_height`]): what its parts need, followed on the expand/collapse motion.
    fit: Option<Fit>,
    rect: Rect,
    header_rect: Rect,
    body_rect: Rect,
    /// The panel arriving where it stands (`motion::Placed`): a panel a view places because the
    /// person asked for it comes in, and one the window's first paint shows rests.
    placed: tilo_ui_base::motion::Placed,
    /// Where the person left it, from the top-leading corner of what holds it, in logical pixels:
    /// it stands there, out of the flow its siblings make. `None` stands where they put it.
    place: Option<Point>,
    /// What hears where the person let it go: a panel with one moves when its header is dragged.
    moved: Option<Box<dyn FnMut(Point)>>,
    /// A drag of its header in flight.
    drag: Option<PanelDrag>,
    /// The pointer, last it was seen, in logical pixels.
    pointer: Point,
    /// What holds it: the room it is dragged in, and the corner its place is counted from.
    room: Rect,
    /// What hears the width the person drew its trailing edge out or in to: a panel with one
    /// resizes when that edge is dragged.
    resized: Option<Box<dyn FnMut(f64)>>,
    /// A drag of its trailing edge in flight: the pointer's x and the width when it took hold.
    resize: Option<(f64, f64)>,
    /// Its width changed under a drag and its layout must be solved again.
    width_changed: bool,
    /// Laid out once: a width it is given before then is the one its first layout reads.
    built: bool,
    /// Where its layout put it: held by the person, it stands under the pointer instead, and
    /// springs back here when the drag is called off.
    laid: Rect,
    /// The edge of what holds it it is kept at, rather than a place: it stands in that edge's
    /// slot ([`crate::edge_slots`]), and a drag let go moves it to the edge nearest the pointer.
    edge: Option<tilo_ui_controls::edge_slots::DockEdge>,
    /// What hears the edge a drag let it go at: a panel kept at an edge with one moves when its
    /// header is dragged.
    docked: Option<Box<dyn FnMut(tilo_ui_controls::edge_slots::DockEdge)>>,
    /// Whether it is up: a panel that is not comes and goes on the shared motion where it stands,
    /// and while it is not up it takes no input and names nothing.
    shown: bool,
}

/// How far either side of its trailing edge a press takes hold of a resizable panel's edge.
const EDGE_GRIP: f64 = 5.0;
/// The room a panel at `node`, laid out from `origin`, is placed and dragged in: what holds it.
/// A container wraps each thing it holds in a node of its own that hugs it, and a panel placed at
/// a point of its own is out of that flow, so a wrapper holding only it is empty; the room is then
/// the container's, the wrapper's parent.
fn room_of(taffy: &TaffyTree<()>, node: NodeId, origin: Point) -> Option<Rect> {
    let parent = taffy.parent(node)?;
    let held = taffy.layout(parent).ok()?;
    let room = Rect::from_origin_size(
        origin,
        (f64::from(held.size.width), f64::from(held.size.height)),
    );
    let wraps_nothing_else = taffy.children(parent).is_ok_and(|parts| parts.len() == 1)
        && (held.size.width < 1.0 || held.size.height < 1.0);
    if !wraps_nothing_else {
        return Some(room);
    }
    let Some(container) = taffy.parent(parent).and_then(|up| taffy.layout(up).ok()) else {
        return Some(room);
    };
    let at = Point::new(
        origin.x - f64::from(held.location.x),
        origin.y - f64::from(held.location.y),
    );
    Some(Rect::from_origin_size(
        at,
        (
            f64::from(container.size.width),
            f64::from(container.size.height),
        ),
    ))
}

/// The room a panel that hugs its content may take, in logical pixels: the height of the first box
/// that holds it at a height of its own, less its padding. A box that hugs what it holds (a column
/// of banners, a panel's own wrapper) keeps climbing to the box over it, so the ceiling is the band
/// a page is read in and never the page the panel itself makes.
fn room_height(taffy: &TaffyTree<()>, node: NodeId) -> Option<f32> {
    let mut current = taffy.parent(node)?;
    loop {
        let held = taffy.layout(current).ok()?;
        // A box that sizes itself to what it holds offers a panel no ceiling: the room is the
        // first box over it whose height comes from somewhere else, or the window itself. A box
        // pinned to both edges of what holds it takes that box's height, as a laid-out layer's
        // child does, even though its own style names no height.
        // A grow gives a box its height only down a column: across a row it gives the width,
        // and the box is as tall as what it holds.
        let down_a_column = taffy.parent(current).is_some_and(|parent| {
            taffy.style(parent).is_ok_and(|style| {
                style.display == taffy::Display::Flex
                    && matches!(
                        style.flex_direction,
                        taffy::FlexDirection::Column | taffy::FlexDirection::ColumnReverse
                    )
            })
        });
        let given = taffy.style(current).is_ok_and(|style| {
            style.size.height != taffy::Dimension::auto()
                || (style.flex_grow > 0.0 && down_a_column)
                || matches!(style.align_self, Some(taffy::AlignSelf::Stretch))
                || (style.position == taffy::Position::Absolute
                    && style.inset.top != taffy::LengthPercentageAuto::auto()
                    && style.inset.bottom != taffy::LengthPercentageAuto::auto())
        });
        if given || taffy.parent(current).is_none() {
            return Some((held.size.height - held.padding.top - held.padding.bottom).max(0.0));
        }
        current = taffy.parent(current)?;
    }
}

/// The narrowest and widest a person can draw a panel: room for a line of words, and no wider
/// than a card reads.
const RESIZE_MIN: f64 = 200.0;
const RESIZE_MAX: f64 = 640.0;

/// The least the pointer moves before a press on a panel's header counts as a drag.
const DRAG_SLOP: f64 = 4.0;
/// How near an edge of its room a dragged panel settles onto it.
const EDGE_GAP: f64 = 16.0;
/// What of a panel stays in its room wherever it is dragged: enough to take hold of it again.
const REACHABLE: f64 = 44.0;

/// A drag of a panel's header: where the pointer took it from, and where it holds it now.
struct PanelDrag {
    /// The pointer from the panel's top-leading corner.
    grip: vello::kurbo::Vec2,
    /// The panel's top-leading corner as it is dragged.
    at: Point,
    /// The pointer moved far enough to call it a drag.
    moved: bool,
}

#[derive(Default)]
struct Fit {
    wanted: f64,
    extent: tilo_ui_base::motion::Extent,
}

fn embed(widget: &mut dyn Widget) {
    if let Some(any) = widget.as_any_mut() {
        if let Some(field) = any.downcast_mut::<tilo_ui_controls::widget::SearchField>() {
            field.set_embedded(true);
        } else if let Some(input) = any.downcast_mut::<tilo_ui_controls::widget::TextInput>() {
            input.set_plain_chrome(true);
        }
    }
}

impl FloatingPanel {
    /// A panel around `body`.
    #[must_use]
    pub fn new(body: Box<dyn Widget>) -> Self {
        let placed = if tilo_ui_base::motion::window_has_shown() {
            tilo_ui_base::motion::Placed::closed()
        } else {
            tilo_ui_base::motion::Placed::opened()
        };
        Self {
            header: None,
            body,
            footer: None,
            width: None,
            fill_width: false,
            fill_height: false,
            label: None,
            description: None,
            modal: false,
            holds_keyboard: false,
            slide: false,
            fit: None,
            rect: Rect::ZERO,
            header_rect: Rect::ZERO,
            body_rect: Rect::ZERO,
            placed,
            place: None,
            moved: None,
            drag: None,
            pointer: Point::ZERO,
            room: Rect::ZERO,
            resized: None,
            resize: None,
            width_changed: false,
            built: false,
            laid: Rect::ZERO,
            edge: None,
            docked: None,
            shown: true,
        }
    }

    /// Stand kept at `edge` of what holds it, in that edge's slot, rather than at a place or where
    /// the flow of its siblings puts it.
    #[must_use]
    pub fn at_edge(mut self, edge: Option<tilo_ui_controls::edge_slots::DockEdge>) -> Self {
        self.edge = edge;
        self
    }

    /// [`Self::at_edge`] after construction.
    pub fn set_edge(&mut self, edge: Option<tilo_ui_controls::edge_slots::DockEdge>) {
        self.edge = edge;
    }

    /// Move to another edge when the person drags its header, and tell `docked` the edge nearest
    /// where they let it go.
    #[must_use]
    pub fn dockable(
        mut self,
        docked: impl FnMut(tilo_ui_controls::edge_slots::DockEdge) + 'static,
    ) -> Self {
        self.docked = Some(Box::new(docked));
        self
    }

    /// Whether it is up now.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.shown
    }

    /// Whether it is up: one that is not comes in when it is, and goes when it is no more, on the
    /// shared motion, where it stands.
    #[must_use]
    pub fn shown(mut self, shown: bool) -> Self {
        self.set_shown(shown);
        self
    }

    /// [`Self::shown`] after construction.
    pub fn set_shown(&mut self, shown: bool) {
        if shown && !self.shown {
            // The width a view gave it while it stood down is not laid out until it comes up:
            // the frame that shows it lays the panel out at that width.
            self.width_changed = true;
        }
        self.shown = shown;
        if !shown {
            self.drag = None;
        }
    }

    /// Resize when the person drags its trailing edge, and tell `resized` the width they let it
    /// go at, in logical pixels: the panel follows the edge as it moves.
    #[must_use]
    pub fn resizable(mut self, resized: impl FnMut(f64) + 'static) -> Self {
        self.resized = Some(Box::new(resized));
        self
    }

    /// Whether its trailing edge resizes it.
    #[must_use]
    pub fn is_resizable(&self) -> bool {
        self.resized.is_some()
    }

    /// Whether `point` takes hold of the trailing edge.
    fn on_edge(&self, point: Point) -> bool {
        self.resized.is_some()
            && (point.x - self.rect.x1).abs() <= EDGE_GRIP
            && point.y >= self.rect.y0
            && point.y <= self.rect.y1
    }

    /// A drag of the trailing edge: taken by a press on it, followed while it moves, and told
    /// where it let go. Whether the event was the edge's.
    fn resize_event(
        &mut self,
        event: &WindowEvent,
        ctx: &tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        use winit::event::{ElementState, MouseButton};
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let pointer = ctx.logical(position);
                let Some((from, width)) = self.resize else {
                    return false;
                };
                self.pointer = pointer;
                let wanted = (width + pointer.x - from)
                    .clamp(RESIZE_MIN, RESIZE_MAX)
                    .round();
                if self.width.map(f64::from) != Some(wanted) {
                    self.width = Some(tilo_ui_base::num::f32_of_f64(wanted));
                    self.width_changed = true;
                }
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if !self.on_edge(self.pointer) {
                    return false;
                }
                self.resize = Some((self.pointer.x, self.rect.width()));
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if self.resize.take().is_none() {
                    return false;
                }
                let width = self.width.map_or(self.rect.width(), f64::from);
                if let Some(resized) = &mut self.resized {
                    resized(width);
                }
                true
            }
            _ => false,
        }
    }

    /// Stand at `place`, from the top-leading corner of what holds it, rather than where the flow
    /// of its siblings puts it.
    #[must_use]
    pub fn at(mut self, place: Option<Point>) -> Self {
        self.place = place;
        self
    }

    /// Whether it moves when its header is dragged.
    #[must_use]
    pub fn is_movable(&self) -> bool {
        self.moved.is_some() || self.docked.is_some()
    }

    /// [`Self::at`] after construction.
    pub fn set_place(&mut self, place: Option<Point>) {
        self.place = place;
    }

    /// Move when the person drags its header, and tell `moved` where they let it go: settled onto
    /// an edge it was let go near, and kept inside what holds it with enough of it to take hold
    /// of again.
    #[must_use]
    pub fn movable(mut self, moved: impl FnMut(Point) + 'static) -> Self {
        self.moved = Some(Box::new(moved));
        self
    }

    /// Where a drag let go at `at` settles: onto an edge of the room it was let go near, and
    /// inside it.
    fn settled(&self, at: Point) -> Point {
        let size = self.rect.size();
        let room = self.room;
        let dropped = snap_to_edges(Rect::from_origin_size(at, size), room, EDGE_GAP);
        self.inside_room(dropped)
    }

    // A saved position can outlive the size of the display or the card.
    // Only a drop snaps to an edge. Layout keeps the requested position
    // wherever the measured card still fits.
    fn inside_room(&self, dropped: Rect) -> Point {
        let size = dropped.size();
        let room = self.room;
        let keep = |origin: f64, length: f64, low: f64, high: f64| {
            if high - length >= low {
                origin.clamp(low, high - length)
            } else {
                origin.clamp(low, (high - REACHABLE).max(low))
            }
        };
        Point::new(
            keep(dropped.x0, size.width, room.x0, room.x1),
            keep(dropped.y0, size.height, room.y0, room.y1),
        )
    }

    /// Put `header` in the header slot. A field there renders embedded.
    #[must_use]
    pub fn header(mut self, mut header: Box<dyn Widget>) -> Self {
        embed(header.as_mut());
        self.header = Some(header);
        self
    }

    /// Put `footer` in the footer slot.
    #[must_use]
    pub fn footer(mut self, footer: Box<dyn Widget>) -> Self {
        self.footer = Some(footer);
        self
    }

    #[must_use]
    pub fn width(mut self, px: f32) -> Self {
        self.set_width(Some(px));
        self
    }

    /// [`Self::width`] after construction; `None` takes its content's width.
    pub fn set_width(&mut self, px: Option<f32>) {
        // The person's hand on its edge wins over the width a view last said, until they let go.
        if self.resize.is_none() && self.width != px {
            self.width = px;
            self.width_changed = true;
        }
    }

    /// What assistive technology calls it, and the one line said after that name.
    #[must_use]
    pub fn named(mut self, label: Option<String>, description: Option<String>) -> Self {
        self.set_named(label, description);
        self
    }

    /// [`Self::named`] after construction.
    pub fn set_named(&mut self, label: Option<String>, description: Option<String>) {
        self.label = label.filter(|label| !label.trim().is_empty());
        self.description = description.filter(|description| !description.trim().is_empty());
    }

    /// It holds the screen while it shows: the window behind it is dimmed on the theme's scrim,
    /// fading with the panel, and assistive technology reads it as a modal dialog.
    #[must_use]
    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    /// [`Self::modal`] after construction.
    pub fn set_modal(&mut self, modal: bool) {
        self.modal = modal;
    }

    /// It keeps the keyboard while it shows, without dimming what it covers: what a surface a
    /// press off it dismisses needs, so Tab reaches its controls.
    #[must_use]
    pub fn holding_keyboard(mut self, holds: bool) -> Self {
        self.set_holding_keyboard(holds);
        self
    }

    /// [`Self::holding_keyboard`] after construction.
    pub(super) fn set_holding_keyboard(&mut self, holds: bool) {
        self.holds_keyboard = holds;
    }

    /// It arrives from its trailing edge on the panel slide, as a banner rises in the corner.
    #[must_use]
    pub fn slide(mut self, slide: bool) -> Self {
        self.slide = slide;
        self
    }

    /// [`Self::slide`] after construction.
    pub fn set_slide(&mut self, slide: bool) {
        self.slide = slide;
    }

    /// [`Self::fill_width`] after construction.
    pub fn set_fill_width(&mut self, fill: bool) {
        self.fill_width = fill;
    }

    /// Take the width it is offered rather than the width of
    /// its content: a panel that is the whole of its surface, as a popover's
    /// is, so a long row never stands past the window's edge.
    #[must_use]
    pub fn fill_width(mut self) -> Self {
        self.fill_width = true;
        self
    }

    /// Take the height it is offered rather than the height of
    /// its content: a panel whose surface fixes its footprint, so a page that
    /// shows less never moves the panel's edges and one that shows more
    /// scrolls inside the body it was given.
    #[must_use]
    pub fn fill_height(mut self) -> Self {
        self.fill_height = true;
        // The panel takes the height it is offered, so what it holds must scroll inside it: a
        // page taller than the room shows under the header and scrolls, rather than growing the
        // panel past the room or being cut off at its foot. The bar takes its own gutter, so no
        // field, button or card under it is cut by the bar at the page's trailing edge.
        if self
            .body
            .as_any()
            .is_none_or(|any| any.downcast_ref::<crate::widget::Scrollable>().is_none())
        {
            let body = std::mem::replace(
                &mut self.body,
                Box::new(tilo_ui_base::widget::Spacer::token(
                    tilo_ui_base::tokens::SpacingStep::S0,
                )),
            );
            self.body = Box::new(
                crate::widget::Scrollable::new_vertical()
                    .fill_parent_height()
                    // What the body holds stands in the room the panel took, not at the height
                    // of what it says: a page that fills the height it is offered takes the
                    // card's, and its ways forward stand at the card's foot.
                    .with_content_min_viewport_height()
                    .with_edge_fade()
                    .with_child(body),
            );
        }
        self
    }

    /// Be the whole of a surface whose height follows the panel's content: the panel takes the
    /// height it is offered, as [`Self::fill_height`] does, and asks the window for the height
    /// its parts need ([`Widget::preferred_window_size`]), moving there on the expand/collapse
    /// motion when its page changes.
    #[must_use]
    pub fn fit_height(mut self) -> Self {
        self.fill_height = true;
        self.fit = Some(Fit::default());
        self
    }

    pub(crate) fn header_mut(&mut self) -> &mut Option<Box<dyn Widget>> {
        &mut self.header
    }

    pub(crate) fn body_mut(&mut self) -> &mut Box<dyn Widget> {
        &mut self.body
    }

    pub(crate) fn footer_mut(&mut self) -> &mut Option<Box<dyn Widget>> {
        &mut self.footer
    }

    pub(crate) const fn has_header(&self) -> bool {
        self.header.is_some()
    }

    pub(crate) const fn has_footer(&self) -> bool {
        self.footer.is_some()
    }

    pub(crate) fn embed_header(header: &mut dyn Widget) {
        embed(header);
    }

    /// How its body's page is drawn taller than laid out, while a band opens or closes in it
    /// ([`tilo_ui_base::widget::Disclosing`]); the body's scroll view keeps its own box, so the page is
    /// asked through it.
    fn body_growth(&self) -> Option<tilo_ui_base::widget::Disclosing> {
        match self
            .body
            .as_any()
            .and_then(|any| any.downcast_ref::<crate::widget::Scrollable>())
        {
            Some(scroll) => scroll.content_disclosing(),
            None => self.body.disclosing(),
        }
    }

    fn body_is_empty(&self) -> bool {
        self.body_rect.height() <= 0.5
    }

    fn moving(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.placed.is_moving(now) || self.refitting(now)
    }

    /// Whether the height the panel fits is on its way from one page's to another's: its
    /// window then stands at the taller of the two ([`Widget::preferred_window_size`]) and the
    /// card moves inside it ([`Self::card`]).
    fn refitting(&self, now: tilo_process_services::time::Instant) -> bool {
        self.fit
            .as_ref()
            .is_some_and(|fit| fit.extent.is_moving(now) || self.body_growth().is_some())
    }

    /// The card as it is drawn this frame: the whole of the panel, but in a window that stands
    /// taller than the page it fits (while it refits, or until the window takes the page's
    /// height), the card's height on its motion.
    fn card(&self, now: tilo_process_services::time::Instant) -> Rect {
        match &self.fit {
            Some(fit)
                if fit.extent.is_known() && fit.extent.get(now) < self.rect.height() - 0.5 =>
            {
                let height = fit.extent.get(now).max(0.0);
                Rect::new(
                    self.rect.x0,
                    self.rect.y0,
                    self.rect.x1,
                    self.rect.y0 + height,
                )
            }
            _ => self.rect,
        }
    }

    /// How far above its laid-out place the footer is drawn: it stands at the card's foot.
    fn footer_shift(&self, card: Rect) -> f64 {
        card.y1 - self.rect.y1
    }

    fn slots_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn Widget>> {
        self.header
            .iter_mut()
            .chain(std::iter::once(&mut self.body))
            .chain(self.footer.iter_mut())
    }

    fn slots_frame(&self) -> bool {
        self.header
            .iter()
            .chain(std::iter::once(&self.body))
            .chain(self.footer.iter())
            .any(|slot| slot.needs_animation_frame())
    }

    fn slots_redraw(&self) -> bool {
        self.header
            .iter()
            .chain(std::iter::once(&self.body))
            .chain(self.footer.iter())
            .any(|slot| slot.needs_redraw())
    }

    /// The panel itself, drawn where `rect` says: what [`Widget::draw`] draws once the panel is
    /// posed where its arrival has reached.
    fn paint_panel(&mut self, card: Rect, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let header = if self.header.is_some() {
            self.header_rect.height()
        } else {
            0.0
        };
        let footer = self.footer.as_ref().map_or(0.0, |f| f.get_rect().height());
        let face = FloatingPanelFace::new()
            .header(header)
            .footer(footer)
            .body_empty(self.body_is_empty());
        let (_, inner) = face.paint(scene, transform, card, 1.0, theme);
        let footer_at = transform * Affine::translate((0.0, self.footer_shift(card)));
        let footer = self.footer.is_some();
        let slots = self.slots_mut().count();
        for (index, slot) in self.slots_mut().enumerate() {
            let at = if footer && index + 1 == slots {
                footer_at
            } else {
                transform
            };
            tilo_ui_base::widget::draw_child(slot.as_mut(), scene, at, text_renderer, &inner, &env);
        }
    }
}

impl FloatingPanel {
    /// A drag of the header, as `event` takes it on: whether the event was the drag's.
    fn drag_event(
        &mut self,
        event: &WindowEvent,
        ctx: &tilo_ui_base::widget::EventCtx<'_>,
    ) -> bool {
        use winit::event::{ElementState, MouseButton};
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = ctx.logical(position);
                let Some(drag) = &mut self.drag else {
                    return false;
                };
                let at = self.pointer - drag.grip;
                if !drag.moved && at.distance(self.rect.origin()) < DRAG_SLOP {
                    return false;
                }
                drag.moved = true;
                drag.at = at;
                // Held, it stands under the pointer, and what it holds goes with it: only its own
                // slots are placed again, from the layout already solved, so it is pressed and
                // read where it is drawn.
                self.rect = Rect::from_origin_size(at, self.laid.size());
                self.place_slots(ctx.taffy, ctx.node_id);
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                // The header's own controls had the press first ([`Widget::handle_event`]): only
                // its free room takes hold.
                if *ctx.handled || !self.header_rect.contains(self.pointer) {
                    return false;
                }
                self.drag = Some(PanelDrag {
                    grip: self.pointer - self.rect.origin(),
                    at: self.rect.origin(),
                    moved: false,
                });
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let Some(drag) = self.drag.take() else {
                    return false;
                };
                if drag.moved {
                    self.rect = self.laid;
                    self.place_slots(ctx.taffy, ctx.node_id);
                    // It springs from where it was let go to where it settles, rather than
                    // standing back where it was before it goes there.
                    self.placed
                        .carry(Rect::from_origin_size(drag.at, self.rect.size()));
                    if let Some(docked) = &mut self.docked {
                        docked(tilo_ui_controls::edge_slots::nearest_edge(
                            self.room,
                            self.pointer,
                        ));
                    } else {
                        let settled = self.settled(drag.at);
                        let place = Point::new(
                            (settled.x - self.room.x0).round(),
                            (settled.y - self.room.y0).round(),
                        );
                        if let Some(moved) = &mut self.moved {
                            moved(place);
                        }
                    }
                }
                true
            }
            // The pointer left what holds it, or the person pressed Escape: a drag in flight is
            // called off, and the panel springs back to where it stood.
            WindowEvent::CursorLeft { .. } => self.call_off(ctx),
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.logical_key
                        == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape) =>
            {
                self.call_off(ctx)
            }
            _ => false,
        }
    }
}

impl FloatingPanel {
    /// [`Self::cancel_drag`], from an event: what it holds goes back with it.
    fn call_off(&mut self, ctx: &tilo_ui_base::widget::EventCtx<'_>) -> bool {
        let moved = self.cancel_drag();
        if moved {
            self.rect = self.laid;
            self.place_slots(ctx.taffy, ctx.node_id);
        }
        moved
    }

    /// Place its header, body and footer in it as it stands now, from the layout `taffy` solved
    /// for its node `node`.
    fn place_slots(&mut self, taffy: &TaffyTree<()>, node: NodeId) {
        let wrappers = taffy.children(node).unwrap_or_default();
        let has_header = self.header.is_some();
        let origin = Point::new(self.rect.x0, self.rect.y0);
        let mut rects = Vec::new();
        for (slot, wrapper) in self.slots_mut().zip(wrappers) {
            let wrap_rect = tilo_ui_base::widget::layout_rect(taffy, wrapper, origin);
            if let Some(&child) = taffy.children(wrapper).unwrap_or_default().first() {
                slot.apply_layout(taffy, child, Point::new(wrap_rect.x0, wrap_rect.y0));
                rects.push(slot.get_rect());
            }
        }
        let mut rects = rects.into_iter();
        self.header_rect = if has_header {
            rects.next().unwrap_or(Rect::ZERO)
        } else {
            Rect::ZERO
        };
        self.body_rect = rects.next().unwrap_or(Rect::ZERO);
    }

    /// Call off a drag in flight: the panel springs back from where it was drawn to where it
    /// stands, and nothing hears of a move. Whether there was a drag to call off.
    fn cancel_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if drag.moved {
            self.placed
                .carry(Rect::from_origin_size(drag.at, self.rect.size()));
        }
        drag.moved
    }

    /// `event` to the header, the body and the footer, in turn, until one takes it.
    fn slots_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let wrappers = ctx.taffy.children(ctx.node_id).unwrap_or_default();
        let shift = self.footer_shift(self.card(tilo_ui_base::motion::frame_now()));
        let footer = self.footer.is_some();
        let slots = wrappers.len();
        for (index, (slot, wrapper)) in self.slots_mut().zip(wrappers).enumerate() {
            if *ctx.handled {
                return;
            }
            if let Some(&child) = ctx.taffy.children(wrapper).unwrap_or_default().first() {
                let event = if footer && index + 1 == slots {
                    tilo_ui_base::widget::disclosing::event_offset(
                        event,
                        vello::kurbo::Vec2::new(0.0, shift),
                        ctx.scale_factor,
                    )
                } else {
                    std::borrow::Cow::Borrowed(event)
                };
                slot.handle_event(&event, &mut ctx.reborrow(ctx.path, child));
            }
        }
    }
}

impl Widget for FloatingPanel {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let slot = tilo_ui_base::num::f32_of_f64(FloatingPanelFace::slot_inset(theme));
        let inset = tilo_ui_base::num::f32_of_f64(FloatingPanelFace::body_inset(theme));
        let wrap = |taffy: &mut TaffyTree<()>, child: NodeId, pad: f32, grow: f32| {
            taffy.parent_node(
                Style {
                    display: taffy::Display::Flex,
                    flex_direction: taffy::FlexDirection::Column,
                    padding: tilo_ui_base::widget::layout::insets_all(pad),
                    flex_shrink: 0.0,
                    flex_grow: grow,
                    ..Default::default()
                },
                &[child],
            )
        };
        let mut children = Vec::new();
        if let Some(header) = &mut self.header {
            let node = header.build_layout(taffy, theme, node_map);
            children.push(wrap(taffy, node, slot, 0.0));
        }
        // A body that outgrows the room scrolls inside it, as one that fills the room does: the
        // page stands as tall as what it holds up to the room, never past it. Its scroll view
        // hugs its content until the room caps it (`adjust_layout_style`), so a short page keeps
        // a short panel. Its content is never floored at the viewport: a viewport that only
        // has a ceiling would take that ceiling as the floor, and a short page would stand in a
        // card as tall as the room with the footer far under its last row.
        if !self.fill_height
            && self
                .body
                .as_any()
                .is_none_or(|any| any.downcast_ref::<crate::widget::Scrollable>().is_none())
        {
            let body = std::mem::replace(
                &mut self.body,
                Box::new(tilo_ui_base::widget::Spacer::token(
                    tilo_ui_base::tokens::SpacingStep::S0,
                )),
            );
            self.body = Box::new(
                crate::widget::Scrollable::new_vertical()
                    .with_edge_fade()
                    .with_child(body),
            );
        }
        let body = self.body.build_layout(taffy, theme, node_map);
        children.push(wrap(
            taffy,
            body,
            inset,
            if self.fill_height { 1.0 } else { 0.0 },
        ));
        if let Some(footer) = &mut self.footer {
            let node = footer.build_layout(taffy, theme, node_map);
            children.push(wrap(taffy, node, slot, 0.0));
        }
        let style = Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Column,
            // A panel that fills a side takes that room; one that hugs its content gives way to
            // the room it is given rather than standing past the window's edge, down to the least
            // its content needs, where what does not fit elides inside it.
            flex_shrink: if self.fill_width { 0.0 } else { 1.0 },
            // A panel that fills a side takes that room, never the least its content needs:
            // what does not fit elides or scrolls inside the body it was given.
            min_size: taffy::Size {
                width: if self.fill_width {
                    taffy::Dimension::length(0.0)
                } else {
                    taffy::Dimension::auto()
                },
                height: if self.fill_height {
                    taffy::Dimension::length(0.0)
                } else {
                    taffy::Dimension::auto()
                },
            },
            size: taffy::Size {
                width: if self.fill_width {
                    taffy::Dimension::percent(1.0)
                } else {
                    self.width
                        .map_or(taffy::Dimension::auto(), taffy::Dimension::length)
                },
                height: if self.fill_height {
                    taffy::Dimension::percent(1.0)
                } else {
                    taffy::Dimension::auto()
                },
            },
            // A panel that fills its room clips what it holds: its body scrolls inside it. A part
            // that clips and asks for its whole height takes the height the container gives its
            // parts ([`crate::widget::arrange::wrapped`]), so a panel asked for its height where
            // the container fixes one stands as tall as that room, rather than hugging its
            // header around a body of no height.
            overflow: taffy::Point {
                x: taffy::Overflow::Visible,
                y: if self.fill_height {
                    taffy::Overflow::Hidden
                } else {
                    taffy::Overflow::Visible
                },
            },
            ..Default::default()
        };
        // Kept at an edge, it stands out of the flow, and its slot is found once its size is
        // known ([`Widget::apply_layout`]).
        let place = if self.edge.is_some() {
            Some(Point::ZERO)
        } else {
            self.place
        };
        let style = match place {
            Some(place) => Style {
                position: taffy::Position::Absolute,
                inset: taffy::Rect {
                    left: taffy::LengthPercentageAuto::length(tilo_ui_base::num::f32_of_f64(
                        place.x,
                    )),
                    top: taffy::LengthPercentageAuto::length(tilo_ui_base::num::f32_of_f64(
                        place.y,
                    )),
                    right: taffy::LengthPercentageAuto::auto(),
                    bottom: taffy::LengthPercentageAuto::auto(),
                },
                ..style
            },
            None => style,
        };
        // Built at the width it holds now: no rebuild is owed for a width it was given before.
        self.width_changed = false;
        self.built = true;
        taffy.widget_node(style, &children, node_map, self)
    }

    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut tilo_ui_base::TextRenderer,
    ) -> bool {
        // A panel that fills the room takes it; one that hugs its content keeps the room it is
        // given as a ceiling, so a page that outgrows the band scrolls its body rather than
        // standing past what holds it.
        if self.fill_height || self.fit.is_some() {
            return false;
        }
        // A view's `fill` gives it the slot, not the card: the slot's wrapper grows the panel
        // into the room, and a card that takes what it holds stops at its own height there.
        if let Ok(mut own) = taffy.style(node).cloned()
            && own.flex_grow != 0.0
        {
            own.flex_grow = 0.0;
            let _ = taffy.set_style(node, own);
            return true;
        }
        let Some(room) = room_height(taffy, node) else {
            return false;
        };
        let Ok(wrappers) = taffy.children(node) else {
            return false;
        };
        let body_index = usize::from(self.header.is_some());
        let Some(&body_wrapper) = wrappers.get(body_index) else {
            return false;
        };
        let mut fixed = 0.0_f32;
        for (index, wrapper) in wrappers.iter().enumerate() {
            if index == body_index {
                continue;
            }
            if let Ok(held) = taffy.layout(*wrapper) {
                fixed += held.size.height;
            }
        }
        // The same inset `build_layout` gives the body's wrapper: it is the wrapper's own padding.
        let inset = taffy
            .layout(body_wrapper)
            .map_or(0.0, |held| held.padding.top + held.padding.bottom);
        let margin = if self.edge.is_some() {
            2.0 * tilo_ui_base::num::f32_of_f64(tilo_ui_controls::edge_slots::MARGIN)
        } else {
            0.0
        };
        let cap = (room - fixed - inset - margin).max(0.0);
        // Decided from the tree it is handed alone: a region measures the card in a copy of the
        // window's tree before the window's own solve, at a room of its own, so nothing is kept
        // on the panel between the two.
        if self
            .body
            .as_any()
            .and_then(|any| any.downcast_ref::<crate::widget::Scrollable>())
            .is_none()
        {
            return false;
        }
        // What the body holds stands at its own height inside its scroll view, capped or not, so
        // a body that fits keeps its own height and the card hugs it; one that outgrows the room
        // takes the room as its height and scrolls.
        let Ok(scroll) = taffy.child_at_index(body_wrapper, 0) else {
            return false;
        };
        let held = taffy.child_at_index(scroll, 0).unwrap_or(scroll);
        let content = taffy.layout(held).map_or(0.0_f32, |laid| laid.size.height);
        let want = if content > cap + 0.5 {
            Some(cap + inset)
        } else {
            None
        };
        let Ok(mut slot) = taffy.style(body_wrapper).cloned() else {
            return false;
        };
        // A folded widget can consist entirely of its header. Keep the
        // horizontal inset so expanding it measures the same text width.
        if self.header.is_some() && self.place.is_some() {
            let pad = if content <= 0.5 {
                taffy::LengthPercentage::length(0.0)
            } else {
                slot.padding.left
            };
            if slot.padding.top != pad {
                slot.padding.top = pad;
                slot.padding.bottom = pad;
                let _ = taffy.set_style(body_wrapper, slot);
                return true;
            }
        }
        let has = slot.size.height.into_option();
        let settled = match (has, want) {
            (Some(has), Some(want)) => (has - want).abs() <= 0.5,
            (None, None) => true,
            _ => false,
        };
        if settled {
            return false;
        }
        // The slot the body stands in is the height the card leaves it, so the card ends at the
        // room and the scroll inside takes it; given back to what the body holds once it fits.
        if let Some(height) = want {
            slot.size.height = taffy::style_helpers::length(height);
            slot.min_size.height = taffy::style_helpers::length(0.0_f32);
        } else {
            slot.size.height = taffy::Dimension::auto();
            slot.min_size.height = taffy::Dimension::auto();
        }
        let _ = taffy.set_style(body_wrapper, slot);
        true
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.room = room_of(taffy, node, origin).unwrap_or(self.rect);
        if let Some(edge) = self.edge {
            let size = self.rect.size();
            let slot = tilo_ui_controls::edge_slots::slot_of(self.room, edge, size);
            // In a room too narrow to keep it beside the work, an edge's margin leaves it lopsided
            // over the one window there is: it stands centred across the room, its gutters equal,
            // at the height its edge gives it.
            self.rect = if self.room.width() < 2.0 * size.width {
                slot.with_origin(Point::new(self.room.center().x - size.width / 2.0, slot.y0))
            } else {
                slot
            };
        } else if self.place.is_some() && self.room.width() > 0.0 && self.room.height() > 0.0 {
            self.rect = self.rect.with_origin(self.inside_room(self.rect));
        }
        self.laid = self.rect;
        // Held by the person, it stands under the pointer, and what it holds with it.
        if let Some(drag) = &self.drag
            && drag.moved
        {
            self.rect = Rect::from_origin_size(drag.at, self.rect.size());
        }
        self.place_slots(taffy, node);
        if let Some(fit) = &mut self.fit
            && let Some(scroll) = self.body.primary_vertical_scroll()
        {
            let beyond = scroll.metrics.content - scroll.metrics.viewport;
            fit.wanted = (self.rect.height() + beyond).max(1.0).ceil();
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        let now = tilo_ui_base::motion::frame_now();
        let arriving = self.placed.is_moving(now);
        // A section opening or closing in the page is drawn taller or shorter than it is laid
        // out, on its own motion: the card goes with its edge, so what follows it moves down
        // inside a card growing under it, rather than after it on a spring of its own.
        let growth = self.body_growth().map(|moving| moving.follower_offset(0.0));
        if let Some(fit) = &mut self.fit {
            if arriving || growth.is_some() {
                fit.extent.snap(fit.wanted + growth.unwrap_or(0.0));
            } else {
                fit.extent.follow(
                    fit.wanted,
                    theme.motion(),
                    tilo_ui_base::motion::input_source(),
                    now,
                );
            }
        }
        // A window fitted to its page is resized under it, not moved: the panel stands where the
        // window does.
        if self.fit.is_some() {
            self.placed.carry(self.rect);
        }
        // A banner's card rises from the edge it stands by, on the panel slide; a panel a view
        // places elsewhere arrives from its own centre.
        let spec = if self.slide {
            tilo_ui_base::motion::PanelSlide::SPEC
        } else {
            tilo_ui_base::motion::WindowMotion::OPEN
        };
        self.placed.follow_with(
            self.rect,
            self.shown,
            spec,
            theme.motion(),
            tilo_ui_base::motion::input_source(),
            now,
        );
        // Gone, it draws nothing until it is up again.
        if !self.placed.is_visible(now) {
            return;
        }
        // A panel the person drags stands under the pointer until it is let go.
        let card = match &self.drag {
            Some(drag) if drag.moved => Rect::from_origin_size(drag.at, self.rect.size()),
            _ => self.card(now),
        };
        // A card arriving rises from the edge it stands by; one that only moved (a newer banner
        // above it) glides to its new place, and the rest stand still.
        let pose = if self.slide && !self.placed.is_gliding(now) {
            tilo_ui_base::motion::PanelSlide::sheet_pose(
                self.placed.progress(now),
                card.width(),
                true,
                theme.motion(),
            )
        } else {
            self.placed.pose(card, now)
        };
        // A panel that holds the screen dims what it covers, and the dim fades with the panel.
        if self.modal
            && let Some(ground) = env.viewport
        {
            tilo_ui_base::overlay::scrim::modal(scene, transform, ground, pose.opacity, theme);
        }
        let drawn = pose.drawn_rect(card);
        let bounds = card.union(drawn);
        let banner = self.slide && !self.modal;
        let pointer = (self.shown && pose.is_visible()).then_some(drawn);
        let mut paint = |scene: &mut Scene, transform: Affine| {
            pose.paint(scene, transform, bounds, |scene, transform| {
                self.paint_panel(
                    card,
                    &mut tilo_ui_base::draw::DrawCtx::new(
                        scene,
                        transform,
                        text_renderer,
                        theme,
                        env.clone(),
                    ),
                );
            });
        };
        if banner {
            let ink = tilo_ui_base::chrome::shell::panel_bounds(drawn, theme);
            tilo_ui_base::lift::banner(scene, transform, ink, pointer, paint);
        } else {
            paint(scene, transform);
        }
    }

    /// Whether the panel is arriving: what asks for frames while it does, and what its slots
    /// ask for. Nothing at rest.
    fn needs_animation_frame(&self) -> bool {
        self.moving() || self.slots_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.moving() || self.drag.as_ref().is_some_and(|drag| drag.moved) || self.slots_redraw()
    }

    fn preferred_window_size(&self) -> Option<(f64, f64)> {
        let fit = self.fit.as_ref()?;
        let now = tilo_ui_base::motion::frame_now();
        // While the card refits, the window stands at the taller of where it comes from and
        // where it goes, in one step: a window resized each frame would trail the card (a size
        // is a round trip to the shell and a frame drawn whole), cutting off what follows a
        // section opening.
        let height = if !fit.extent.is_known() || self.placed.is_moving(now) {
            fit.wanted
        } else if self.refitting(now) {
            let reach = self.body_growth().map_or(0.0, |moving| moving.reach(0.0));
            fit.extent
                .get(now)
                .max(fit.wanted + reach)
                .max(self.rect.height())
        } else {
            fit.extent.get(now)
        };
        (self.rect.width() > 0.0 && height > 0.0)
            .then(|| (self.rect.width(), height.max(1.0).round()))
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        let press = matches!(
            event,
            WindowEvent::MouseInput {
                state: winit::event::ElementState::Pressed,
                ..
            }
        );
        // A panel that is not up takes nothing: a press goes to what is under it.
        if !self.shown {
            return;
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            self.pointer = ctx.logical(position);
        }
        // The trailing edge of a resizable panel is its own grip, before anything inside it.
        if self.resized.is_some() && self.resize_event(event, ctx) {
            *ctx.handled = true;
            return;
        }
        if self.is_movable() && !press && self.drag_event(event, ctx) {
            *ctx.handled = true;
            return;
        }
        self.slots_event(event, ctx);
        if self.is_movable() && press && self.drag_event(event, ctx) {
            *ctx.handled = true;
        }
    }

    fn children(&self) -> Vec<&dyn Widget> {
        let mut out: Vec<&dyn Widget> = Vec::new();
        // A panel that is not up names nothing and is pressed nowhere, though it is still drawn
        // while it goes.
        if !self.shown {
            return out;
        }
        if let Some(h) = &self.header {
            out.push(h.as_ref());
        }
        out.push(self.body.as_ref());
        if let Some(f) = &self.footer {
            out.push(f.as_ref());
        }
        out
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        for child in self.children() {
            visitor(child);
        }
    }

    /// Its slots are laid out whether it is up or not, so one that comes back stands where it went.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        for slot in self
            .header
            .iter()
            .chain(std::iter::once(&self.body))
            .chain(self.footer.iter())
        {
            visitor(slot.as_ref());
        }
        true
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.slots_mut()
            .map(|b| b.as_mut() as &mut (dyn Widget + '_))
            .collect()
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        // A card refitting inside its window changes its own edge and moves its footer.
        if self.refitting(tilo_ui_base::motion::frame_now()) {
            regions.push(self.rect);
        }
        for child in self.children() {
            child.collect_damage(regions);
        }
    }

    fn mark_drawn(&mut self) {
        for slot in self.slots_mut() {
            slot.mark_drawn();
        }
    }

    fn take_structure_dirty(&mut self) -> bool {
        let mut dirty = false;
        for slot in self.slots_mut() {
            dirty |= slot.take_structure_dirty();
        }
        dirty
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        // Its own width is a style the next build lays out, not a child's node to remount: a
        // trailing-edge drag asks for the rebuild that reads the width it was let go at.
        let width = self.shown && self.built && std::mem::take(&mut self.width_changed);
        let change = tilo_ui_base::widget::StructureChange::of(self.take_structure_dirty());
        if width {
            tilo_ui_base::widget::StructureChange::Rebuild
        } else {
            change
        }
    }

    fn get_rect(&self) -> Rect {
        // A panel that is not up is no surface of the window: it keeps its place for when it
        // comes back, but nothing of it stands on the page.
        if self.shown { self.rect } else { Rect::ZERO }
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        (self.resize.is_some() || self.on_edge(point))
            .then_some(winit::window::CursorIcon::EwResize)
    }

    /// Its edge drawn out, or its header held: the drag keeps the pointer wherever it goes, and
    /// the keys, so Escape calls it off.
    fn wants_pointer_capture(&self) -> bool {
        self.resize.is_some() || self.drag.is_some()
    }

    fn is_layout_dirty(&self) -> bool {
        // A panel that stands down shows nothing, so nothing of it stands a measure behind: what
        // its slots last held is laid out again on the frame that brings it up.
        let held = std::cell::Cell::new(false);
        let dirty = tilo_ui_base::widget::defaults::is_layout_dirty(&|visit| {
            held.set(true);
            self.for_each_child(visit)
        });
        self.shown && (self.width_changed || (held.get() && dirty))
    }

    fn layout_needs_measure(&self) -> bool {
        self.shown
            && (self.width_changed
                || tilo_ui_base::widget::defaults::layout_needs_measure(&|visit| {
                    self.for_each_child(visit)
                })
                .unwrap_or(false))
    }

    fn layout_measured(&mut self) {
        self.width_changed = false;
    }

    /// A panel that names itself reads as the thing it is: a modal panel is a dialog, holding the
    /// screen, and either is named with the line said after its name.
    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::a11y::{AccessNode, AccessState, Role};
        if !self.shown || (self.label.is_none() && self.description.is_none() && !self.modal) {
            return None;
        }
        let mut node = AccessNode::new(if self.modal {
            Role::Dialog
        } else {
            Role::Group
        })
        .with_optional_name(self.label.clone());
        node.description.clone_from(&self.description);
        if self.modal {
            node = node.with_state(AccessState {
                modal: true,
                ..Default::default()
            });
        }
        Some(node)
    }

    /// A modal panel holds the keyboard while it shows: Tab moves through what it holds, and the
    /// focus the person had before comes back when it closes. One that a press off it dismisses
    /// holds it too, without dimming what it covers.
    fn traps_focus(&self) -> bool {
        self.modal || (self.shown && self.holds_keyboard)
    }

    fn name(&self) -> &'static str {
        "FloatingPanel"
    }
}

/// `rect` moved onto an edge of `bounds` it is within 32 px of, `gap` in
/// from it: the settle every floating thing uses, cards and windows alike.
#[must_use]
pub fn snap_to_edges(rect: Rect, bounds: Rect, gap: f64) -> Rect {
    let mut out = rect;
    let threshold = 32.0;
    if (rect.x0 - bounds.x0).abs() < threshold {
        out = out + vello::kurbo::Vec2::new(bounds.x0 + gap - rect.x0, 0.0);
    }
    if (bounds.x1 - rect.x1).abs() < threshold {
        out = out + vello::kurbo::Vec2::new(bounds.x1 - gap - out.x1, 0.0);
    }
    if (rect.y0 - bounds.y0).abs() < threshold {
        out = out + vello::kurbo::Vec2::new(0.0, bounds.y0 + gap - rect.y0);
    }
    if (bounds.y1 - rect.y1).abs() < threshold {
        out = out + vello::kurbo::Vec2::new(0.0, bounds.y1 - gap - out.y1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_floating_panel_sizes_embeds_and_arrives_where_it_stands;



        phase a_field_in_the_header_slot_is_embedded;
        {
            let field = tilo_ui_controls::widget::TextInput::local();
            let panel = FloatingPanel::new(Box::new(tilo_ui_base::widget::Spacer::fixed(20.0)))
                .header(Box::new(field));
            let header = panel.header.as_ref().map(|h| h.as_ref());
            let plain = header
                .and_then(|h| h.as_any())
                .and_then(|a| a.downcast_ref::<tilo_ui_controls::widget::TextInput>())
                .is_some_and(tilo_ui_controls::widget::TextInput::is_plain);
            assert!(plain, "no fill and no outline of its own");
        }

    }

    /// A panel standing down shows nothing, so nothing of it stands a measure behind: a view that
    /// keeps a roster panel in its tree while nobody is here does not lay the shell out again on
    /// every frame. Coming up, it takes the width the view gave it while it stood down.
    #[test]
    fn a_panel_standing_down_stands_no_measure_behind() {
        let mut panel = FloatingPanel::new(Box::new(tilo_ui_base::widget::Spacer::fixed(20.0)));
        panel.set_width(Some(400.0));
        panel.set_shown(false);
        assert!(
            !panel.is_layout_dirty(),
            "a panel standing down stands nowhere to lay out"
        );
        assert!(
            !panel.layout_needs_measure(),
            "nor does it ask to be measured"
        );
        panel.set_shown(true);
        assert!(
            panel.layout_needs_measure(),
            "coming up, it is measured at the width it was given"
        );
        assert!(
            panel.is_layout_dirty(),
            "and the frame that shows it lays it out"
        );
    }

    /// A face whose header and footer slots hold their parts stands one group gap taller at each
    /// end than the slots' own 8 + 8 insets, and one surface draws no hairline between its own
    /// parts.
    #[test]
    fn a_face_with_its_own_parts_stands_one_group_apart_and_draws_no_rule() {
        use tilo_ui_base::tokens::Rhythm;
        let theme = Theme::light();
        let group = f64::from(theme.tokens.spacing.rhythm.get(Rhythm::Group));
        let (header, page, footer) = (36.0, 320.0, 40.0);
        let slots = FloatingPanelFace::new()
            .header(header)
            .footer(footer)
            .height_for(page, &theme);
        let face =
            FloatingPanelFace::new().height_for(header + page + footer + 2.0 * group, &theme);
        assert!(
            (face - slots - 16.0).abs() < 0.01,
            "the face stands one group gap taller at each end than the slots' 8 + 8: {face} \
             against {slots}"
        );
        let old = FloatingPanelFace::new()
            .header(header)
            .footer(footer)
            .layout(Rect::from_origin_size(Point::ZERO, (400.0, slots)), &theme);
        let new = FloatingPanelFace::new()
            .layout(Rect::from_origin_size(Point::ZERO, (400.0, face)), &theme);
        assert!(
            old.rule.is_some(),
            "a header slot draws the face's hairline over its body"
        );
        assert!(
            new.rule.is_none(),
            "one surface draws no hairline between its own parts"
        );
    }

    /// A card shrinking to a shorter page moves inside its window, which keeps its height until
    /// the card rests and then takes the card's in one step: resized each frame, the window
    /// would trail the card and cut off what it shows.
    #[test]
    fn a_shrinking_card_moves_inside_a_window_resized_once() {
        let start = tilo_process_services::time::now();
        let spare = Rect::new(0.0, 0.0, 380.0, 436.0);
        let mut panel =
            FloatingPanel::new(Box::new(tilo_ui_base::widget::Spacer::new())).fit_height();
        panel.rect = spare;
        panel.placed.snap(spare, false);
        let fit = panel.fit.as_mut().expect("it fits its page");
        fit.extent.snap(436.0);
        fit.wanted = 344.0;
        fit.extent.follow(
            344.0,
            Theme::dark().motion(),
            tilo_ui_base::tokens::MotionSource::Pointer,
            start,
        );
        let mut heights = Vec::new();
        for frame in 1..=60 {
            let _frame = tilo_ui_base::motion::pin_frame_at(
                start + std::time::Duration::from_millis(16 * frame),
            );
            let card = panel.card(tilo_ui_base::motion::frame_now());
            let window = Widget::preferred_window_size(&panel).map(|(_, height)| height);
            assert!(
                card.height() <= spare.height(),
                "the card stands in its window"
            );
            heights.push((window, card.height()));
        }
        let mut windows: Vec<_> = heights.iter().map(|(window, _)| *window).collect();
        windows.dedup();
        assert_eq!(
            windows,
            [Some(436.0), Some(344.0)],
            "the window keeps its height while the card moves, then takes the card's: {heights:?}"
        );
        assert!(
            heights
                .iter()
                .any(|(_, card)| *card < 436.0 && *card > 344.0),
            "the card moves inside it: {heights:?}"
        );
        assert!(
            heights
                .iter()
                .all(|(window, card)| *window != Some(344.0) || (*card - 344.0).abs() < 1e-6),
            "the window takes the card's height only once the card rests: {heights:?}"
        );
    }
}
