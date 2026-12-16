//! [`Magnify`]: one item of a dock that grows under the pointer, and settles back when it
//! leaves, so a run of items reads as a dock rather than a row of buttons.
//!
//! The pointer's place is the toolkit's own ([`last_pointer`]), noted by the host as it hands
//! input to the widgets: the item itself receives no move once the pointer is off it, so a view
//! that tracked hover would stall at its last place.

use std::collections::HashMap;

use taffy::{NodeId, TaffyTree};
use vello::kurbo::{Point, Rect};

use tilo_ui::ColorCompat;
use tilo_ui_base::component::{Component, Described, PartViews};
use tilo_ui_base::motion::{ControlChange, MotionValue, frame_now, last_pointer};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::EffectiveMotion;
use tilo_ui_base::widget::{DrawChild, Element, Spacer, Widget};

thread_local! {
    // A neighbour can push an unscaled tile sideways. Only a fully
    // rested run gives us new pointer anchors for its children.
    static RUN_GROWING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Scope the dock's layout pass, restoring the enclosing dock even on unwind.
pub(crate) fn layout_run(growing: bool, layout: impl FnOnce()) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            RUN_GROWING.set(self.0);
        }
    }
    let _restore = Restore(RUN_GROWING.replace(growing));
    layout();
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

pub(crate) fn tile_hue(identity: &str) -> tilo_ui_base::tokens::colors::PresenceHue {
    use tilo_ui_base::tokens::colors::PresenceHue;
    match identity {
        "layout-grid" => PresenceHue::Violet,
        "folder" | "folder-open" => PresenceHue::Sky,
        "file-text" | "notebook" => PresenceHue::Amber,
        "mail" | "inbox" => PresenceHue::Blue,
        "message-square" | "messages-square" => PresenceHue::Green,
        _ => PresenceHue::of_identity(identity),
    }
}

/// Gamut mapping each colour is expensive. Share the palette between
/// docks and frames, including while the pointer moves along the run.
pub(crate) fn tile_stops(
    hue: tilo_ui_base::tokens::colors::PresenceHue,
    dark: bool,
) -> [vello::peniko::Color; 3] {
    use std::sync::OnceLock;
    use tilo_ui_base::tokens::colors::PresencePalette;
    static LIGHT: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    static DARK: OnceLock<[PresencePalette; 3]> = OnceLock::new();
    let ramps = if dark {
        DARK.get_or_init(|| [0.56, 0.46, 0.36].map(|l| PresencePalette::new(l, 0.16)))
    } else {
        LIGHT.get_or_init(|| [0.92, 0.82, 0.72].map(|l| PresencePalette::new(l, 0.16)))
    };
    ramps.each_ref().map(|ramp| ramp.hue(hue))
}

/// An item of a dock that magnifies under the pointer.
#[derive(Component, Default)]
#[component(name = "Magnify", role = "Group")]
pub struct MagnifyProps {
    /// How much larger the item under the pointer stands: `0.6` makes it a little over half
    /// again as large at its middle, falling away to its own size a few items off, and `0` leaves
    /// it its size.
    pub zoom: f64,
    /// Scale at rest, independent of pointer magnification. Defaults to the control's own size.
    pub scale: Option<f64>,
    /// Icon name or app identity for a themed square behind a dock icon. Omit for a bare control.
    pub tile: Option<String>,
    /// Link a window flight to the measured centre of this item.
    pub destination: Option<String>,
    /// The direction the run lies in: `horizontal` for a dock along the foot, `vertical` for one
    /// up an edge.
    pub axis: Option<MagnifyAxis>,
    /// What it holds: one item's face.
    #[component(part(default))]
    pub body: Option<Element>,
}

pub struct Magnify {
    zoom: f64,
    scale: f64,
    tile: Option<String>,
    destination: Option<tilo_ui_base::motion::Destination>,
    axis: MagnifyAxis,
    child: Element,
    /// How much larger than its own size the item stands this frame, and the motion taking it
    /// there.
    extra: MotionValue<f64>,
    /// What the child was last laid at, so a frame that moved it is laid out again.
    applied: f64,
    /// Where the item rests: the pointer's distance is measured to this, not to the grown item,
    /// so its own growth never chases the pointer that caused it.
    rest: Rect,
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
            zoom: zoom.clamp(0.0, 3.0),
            axis: MagnifyAxis::default(),
            scale: 1.0,
            tile: None,
            destination: None,
            child,
            extra: MotionValue::new(0.0),
            applied: 0.0,
            rest: Rect::ZERO,
            away: false,
            motion: EffectiveMotion::default(),
            interaction: tilo_ui_base::interaction::InteractionEnvironment::default(),
            rect: Rect::ZERO,
            dirty: true,
        }
    }

    /// How much larger the item is now, at the pointer: 0 at rest, `zoom` at its middle.
    fn target(&self) -> f64 {
        if self.zoom <= 0.0 || self.away || !self.interaction.supports_hover() {
            return 0.0;
        }
        let Some(pointer) = last_pointer() else {
            return 0.0;
        };
        let rest = if self.rest.width() > 0.0 && self.rest.height() > 0.0 {
            self.rest
        } else {
            self.rect
        };
        if rest.width() <= 0.0 || rest.height() <= 0.0 {
            return 0.0;
        }
        // The item grows while the pointer is on the run's band, not merely near it: a pointer
        // at the screen's edge, reaching for a hidden dock, stands outside the band, while one
        // on the band grows the items along it as it moves.
        let band = rest.union(self.rect);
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
        let (delta, extent) = match self.axis {
            MagnifyAxis::Horizontal => (pointer.x - rest.center().x, rest.width()),
            MagnifyAxis::Vertical => (pointer.y - rest.center().y, rest.height()),
        };
        self.zoom * falloff(delta.abs() / (extent * SUPPORT)) * falloff(outside / REACH)
    }

    /// Take `view` as what it holds, laid at the growth it stands at now: a rebuilt item must not
    /// fall back to its own size for a frame while the pointer is still over it.
    fn adopt(&mut self, mut view: Element) {
        view.set_visual_scale(self.scale * (1.0 + self.extra.get(frame_now())));
        self.child = view;
        self.dirty = true;
    }

    /// Follow the pointer: set the growth's target and lay the child at what that is now.
    fn follow(&mut self, now: tilo_clock::time::Instant) -> bool {
        let timing = ControlChange::magnify(self.motion);
        self.extra.set(self.target(), timing, now);
        let scale = self.extra.get(now);
        if (scale - self.applied).abs() > 1e-4 || (scale == 0.0 && self.applied > 0.0) {
            self.applied = scale;
            self.child.set_visual_scale(self.scale * (1.0 + scale));
            self.dirty = true;
            // The item's own size follows the growth, so the run it stands in makes room for it.
            tilo_ui_base::widget::note_layout_moved();
            return true;
        }
        false
    }
}

impl Described for Magnify {
    type Props = MagnifyProps;

    fn from_props(_key: &str, props: MagnifyProps) -> Self {
        let MagnifyProps {
            zoom,
            axis,
            body,
            scale,
            tile,
            destination,
        } = props;
        let child = body.unwrap_or_else(|| {
            Box::new(Spacer::token(tilo_ui_base::tokens::SpacingStep::S0)) as Element
        });
        let mut magnify = Self::new(zoom, child);
        magnify.axis = axis.unwrap_or_default();
        magnify.scale = scale.unwrap_or(1.0).clamp(0.75, 2.5);
        magnify.tile = tile;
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
        let scale = props.scale.unwrap_or(1.0).clamp(0.75, 2.5);
        let axis = props.axis.unwrap_or_default();
        if (self.scale - scale).abs() > 1e-4 || self.tile != props.tile || axis != self.axis {
            self.scale = scale;
            self.tile = props.tile;
            self.rest = Rect::ZERO;
            self.dirty = true;
            self.child.set_visual_scale(scale * (1.0 + self.applied));
            tilo_ui_base::widget::note_layout_moved();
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
        let now = frame_now();
        let changed = self.follow(now);
        let moving = changed || self.extra.is_moving(now);
        let child = self.child.update(state, path);
        moving || child
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.motion = theme.motion();
        let now = frame_now();
        self.follow(now);
        self.child
            .set_visual_scale(self.scale * (1.0 + self.applied));
        self.child.build_layout(taffy, theme, node_map)
    }

    fn apply_layout(&mut self, taffy: &taffy::TaffyTree<()>, node: NodeId, origin: Point) {
        self.child.apply_layout(taffy, node, origin);
        let rect = self.child.get_rect();
        if let Some(target) = &self.destination
            && rect.area() > 0.0
        {
            target.place(taffy, rect.center());
        }
        if rect != self.rect {
            self.rect = rect;
            self.dirty = true;
        }
        // Laid at its own size, this is where the item rests: every pointer is measured from
        // here, so the item's growth never moves the place it is measured against.
        if self.applied <= 1e-4 && (!RUN_GROWING.get() || self.rest.is_zero_area()) {
            self.rest = rect;
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, env) = ctx.parts();
        let mut ink = transform;
        if let Some(identity) = &self.tile {
            let colors = &theme.tokens.colors;
            let ground = colors.surfaces.base;
            let hue = tile_hue(identity);
            // Leave the full hit box in place. The optical inset separates
            // the app surface from its badge, and leaves room for contact light.
            let side = self.rect.width().min(self.rect.height());
            let inset = (side * 0.055).min(3.0);
            let mut face = self.rect.inset(-inset);
            // Reserve the baseline for the running mark, even when inactive.
            let clearance = (side * 0.10).min(6.0);
            face.y1 -= clearance;
            // Centre the glyph on the optical face. The running mark lives outside
            // this transform, on the dock floor, and the full tile remains a target.
            ink *= vello::kurbo::Affine::translate((0.0, -clearance * 0.5));
            face.x0 += clearance * 0.5;
            face.x1 -= clearance * 0.5;
            let radius = face.width().min(face.height()) * 0.255;
            let body = face.to_rounded_rect(radius);
            let elevation = &theme.tokens.elevation;
            if theme.colors_are_forced() {
                scene.fill(vello::peniko::Fill::NonZero, transform, ground, None, &body);
                scene.stroke(
                    &vello::kurbo::Stroke::new(1.0),
                    transform,
                    colors.border_standard,
                    None,
                    &body,
                );
            } else {
                let mut shade = elevation.contact;
                let lift = tilo_ui_base::num::f32_of_f64(self.applied.min(1.0));
                shade.blur *= 1.0 + lift;
                shade.offset_y *= 1.0 + lift;
                tilo_ui_base::surface::shadow(scene, transform, face, radius, &shade);
                // A continuous highlight across the upper shoulder, with
                // deeper colour at the foot. Preserve the theme's ink contrast.
                let [top, middle, bottom] = tile_stops(hue, colors.palette.dark);
                let gradient = vello::peniko::Gradient::new_linear(
                    (face.x0, face.y0),
                    (face.x0 + face.width() * 0.28, face.y1),
                )
                .with_stops([top, middle, bottom].as_slice());
                scene.fill(
                    vello::peniko::Fill::NonZero,
                    transform,
                    &gradient,
                    None,
                    &body,
                );
                let rim =
                    vello::peniko::Gradient::new_linear((face.x0, face.y0), (face.x0, face.y1))
                        .with_stops(
                            [
                                elevation.glass_inner.color.with_alpha_factor(2.0),
                                colors.overlay_border_subtle,
                            ]
                            .as_slice(),
                        );
                scene.stroke(
                    &vello::kurbo::Stroke::new(1.0),
                    transform,
                    &rim,
                    None,
                    &tilo_ui_base::surface::edge_outline(face, radius),
                );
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
            winit::event::WindowEvent::CursorLeft { .. } => {
                self.away = true;
                self.dirty = true;
            }
            _ => {}
        }
        self.child.handle_event(event, ctx);
    }

    fn magnification(&self) -> f64 {
        1.0 + self.applied
    }

    fn needs_animation_frame(&self) -> bool {
        // The spring can expire between two frames. Keep the last layout owed
        // until the scale actually applied to the button reaches its destination.
        self.extra.is_moving(frame_now())
            || (self.extra.target() - self.applied).abs() > 1e-4
            || (self.extra.target() == 0.0 && self.applied > 0.0)
            || self.child.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.needs_animation_frame() || self.child.needs_redraw()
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
