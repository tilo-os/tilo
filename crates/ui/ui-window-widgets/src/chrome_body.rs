//! The body of the system's chrome — a bar or a dock — as a described component.

use taffy::{NodeId, TaffyTree};
use tilo_clock::time::{Duration, Instant};
use tilo_ui::widget::Scrollable;
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect, RoundedRect, Stroke};

use tilo_ui_base::{component::Component, component::Described, component::PartViews};

use tilo_ui_base::motion::{
    ControlChange, Direction, ListChange, MotionValue, frame_now, unit_opacity,
};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::DrawChild;
use tilo_ui_base::{tokens::ChromeMaterial, tokens::Rhythm, tokens::SurfaceRole};
use tilo_ui_base::{widget::Decorator, widget::Element, widget::Widget};
use tilo_ui_controls::widget::Container;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChromeShape {
    #[default]
    Square,
    Rounded,
}

tilo_ui_base::choice!(ChromeShape, "ChromeShape", {
    Square => "square",
    Rounded => "rounded",
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChromeEdge {
    Top,
    #[default]
    Bottom,
    Leading,
    Trailing,
}

tilo_ui_base::choice!(ChromeEdge, "ChromeEdge", {
    Top => "top",
    Bottom => "bottom",
    Leading => "leading",
    Trailing => "trailing",
});

/// What a floating chrome body covers: the content under it (the default) or the shell's
/// wallpaper, which a dock or a floating bar stands over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChromeGround {
    #[default]
    Content,
    Wallpaper,
}

tilo_ui_base::choice!(ChromeGround, "ChromeGround", {
    Content => "content",
    Wallpaper => "wallpaper",
});

/// A bar or a dock's body: the theme's bar finish behind what the body holds.
#[derive(Component, Default)]
#[component(name = "Chrome", role = "Group", label = "name")]
pub struct ChromeProps {
    /// What the body is, for assistive technology.
    pub name: Option<String>,
    /// How the body sits in its edge: edge to edge and square (the default), or an inset, rounded body.
    pub shape: Option<ChromeShape>,
    /// The screen edge this body occupies. Omit for an inline panel or a preview that takes no desktop space.
    pub edge: Option<ChromeEdge>,
    /// What the body is made of: the theme's bar body (the default), the theme's glass, or that glass made
    /// calm.
    pub material: Option<ChromeMaterial>,
    /// What a floating body covers: the content under it (the default), or the shell's wallpaper
    /// for a dock or a floating bar, whose body then steps up off the wallpaper and keeps a 3:1
    /// edge against it.
    pub over: Option<ChromeGround>,
    /// Keep the band the body rests in, and let what it holds grow over it: a dock's item under
    /// the pointer stands above the band's edge rather than pushing the band, and the windows
    /// under it, up.
    pub reserve: bool,
    /// Let a self-contained control stand alone. Fade the ground without moving the controls or their hit targets.
    pub bare: bool,
    /// Mark this surface as the one being edited, without changing its size.
    pub selected: bool,
    /// What the body holds.
    #[component(part(default))]
    pub body: Option<Element>,
}

pub struct ChromeBody {
    name: Option<String>,
    shape: ChromeShape,
    edge: ChromeEdge,
    on_edge: bool,
    material: ChromeMaterial,
    /// The ground a floating body covers.
    over: ChromeGround,
    /// The band the body keeps while what it holds magnifies: its across size at rest (height on
    /// a top or foot edge, width up a side).
    reserve: bool,
    bare: bool,
    ground: MotionValue<f64>,
    ground_pending: bool,
    rest_across: Option<f64>,
    /// Length before any tile rises. Measuring the growing run would make
    /// the permitted growth change in response to its own animation.
    rest_along: Option<f64>,
    local_wave: bool,
    tiles: usize,
    painted_tiles: usize,
    // Only the painted ground moves. The row already animates its own
    // controls, including hit testing and fading out departing items.
    rim: Option<Box<MotionValue<Rect>>>,
    rim_damage: Rect,
    raised: bool,
    /// The fixed point on the dock's outer edge, independent of tile growth.
    anchor: Option<Point>,
    pointer: crate::magnify::DockPointer,
    // Only an overflowing shelf can reveal a shortcut. Sleep between
    // the last pointer sample and the single check of the raised face.
    reveal_enabled: bool,
    hover_due: Option<(Instant, Point)>,
    revealing: Option<(Point, f32)>,
    margin: Rect,
    /// The style the container was built with, kept while the band is held so it comes back when
    /// the growth settles.
    resting_style: Option<taffy::Style>,
    container: Container,
    painted_rect: Rect,
    /// The body's own paint changed since the frame that last drew it: its material, the edge it
    /// stands on or the ground it covers, none of which anything it holds marks as damage.
    dirty: bool,
    selected: bool,
    selection: MotionValue<f64>,
    selection_pending: bool,
}

impl Described for ChromeBody {
    type Props = ChromeProps;

    fn from_props(key: &str, props: ChromeProps) -> Self {
        let ChromeProps {
            name,
            shape,
            edge,
            material,
            over,
            reserve,
            bare,
            selected,
            body,
        } = props;
        let shape = shape.unwrap_or_default();
        let container = match shape {
            ChromeShape::Square => Container::new()
                .with_inset(Rhythm::Tight)
                .narrows()
                .with_id(key.to_owned()),
            ChromeShape::Rounded => Container::new()
                .hug()
                .with_inset(Rhythm::Related)
                .narrows()
                .with_id(key.to_owned()),
        };
        let mut built = Self {
            name,
            shape,
            edge: edge.unwrap_or_default(),
            on_edge: edge.is_some(),
            material: material.unwrap_or_default(),
            over: over.unwrap_or_default(),
            reserve,
            bare,
            ground: MotionValue::new(f64::from(!bare)),
            ground_pending: false,
            rest_across: None,
            rest_along: None,
            local_wave: false,
            tiles: 0,
            painted_tiles: 0,
            rim: None,
            rim_damage: Rect::ZERO,
            raised: false,
            anchor: None,
            pointer: crate::magnify::DockPointer::default(),
            reveal_enabled: false,
            hover_due: None,
            revealing: None,
            margin: Rect::ZERO,
            resting_style: None,
            container,
            painted_rect: Rect::ZERO,
            // A body just built has painted no band yet: whatever stands under it draws its
            // ground again.
            dirty: true,
            selected,
            selection: MotionValue::new(f64::from(selected)),
            selection_pending: false,
        };
        if let Some(content) = body {
            built.container.set_child(content);
        }
        built
    }

    fn part_views(&mut self, part: &str) -> Option<&mut dyn PartViews> {
        (part == "body").then_some(self as &mut dyn PartViews)
    }

    fn set_props(&mut self, props: ChromeProps) -> bool {
        let shape = props.shape.unwrap_or_default();
        // The container is built with the shape's own inset and hug, so the host builds the
        // body again around what it holds when the shape changes.
        if shape != self.shape {
            return false;
        }
        if self.on_edge != props.edge.is_some() {
            self.on_edge = props.edge.is_some();
            tilo_ui_base::widget::note_layout_moved();
        }
        let edge = props.edge.unwrap_or_default();
        let material = props.material.unwrap_or_default();
        let over = props.over.unwrap_or_default();
        // The body's ground is its own paint, and nothing it holds marks it: a body made of
        // another material, standing on another edge or over another ground repaints its band.
        if edge != self.edge || material != self.material || over != self.over {
            self.dirty = true;
        }
        if self.bare != props.bare {
            self.bare = props.bare;
            self.dirty = true;
        }
        if self.selected != props.selected {
            self.selected = props.selected;
            self.dirty = true;
        }
        if self.edge != edge {
            self.anchor = None;
            self.hover_due = None;
            self.revealing = None;
            self.pointer = crate::magnify::DockPointer::default();
            self.rest_across = None;
            self.rest_along = None;
            self.local_wave = false;
            self.resting_style = None;
        }
        self.name = props.name;
        self.edge = edge;
        self.material = material;
        self.over = over;
        if self.reserve != props.reserve {
            self.reserve = props.reserve;
            self.resting_style = None;
        }
        true
    }
}

impl PartViews for ChromeBody {
    fn len(&self) -> usize {
        usize::from(self.container.has_child())
    }

    fn view_mut(&mut self, index: usize) -> Option<&mut Element> {
        (index == 0).then(|| self.container.child_mut()).flatten()
    }

    fn insert(&mut self, _index: usize, view: Element) {
        self.container.set_child(view);
    }

    fn remove(&mut self, _index: usize) {
        self.container.take_child();
    }

    fn move_view(&mut self, _from: usize, _to: usize) {}

    fn replace(&mut self, _index: usize, view: Element) {
        self.container.replace_child(view);
    }
}

// A long strip already scrolls at rest. Let it keep its full wave as
// the user wheels through it. Only inspect a shelf that fills its slot.
fn overflows(tree: &TaffyTree<()>, node: NodeId, edge: ChromeEdge, room: f32) -> bool {
    use taffy::tree::TraversePartialTree as _;
    (0..tree.child_count(node)).any(|i| {
        let child = tree.get_child_id(node, i);
        let Ok(layout) = tree.layout(child) else {
            return false;
        };
        // A constrained column can fit the box while its last tile
        // extends beyond it. Use the same extent as the scroll viewport.
        let size = layout.size;
        let length = match edge {
            ChromeEdge::Top | ChromeEdge::Bottom => size.width.max(layout.content_size.width),
            ChromeEdge::Leading | ChromeEdge::Trailing => {
                size.height.max(layout.content_size.height)
            }
        };
        length > room + 1.0 || overflows(tree, child, edge, room)
    })
}

// A dock can hold more than one strip. Only visit the one the pointer hit.
fn strip_at(widget: &mut dyn Widget, point: Point) -> Option<&mut Scrollable> {
    if widget.as_any().is_some_and(|v| v.is::<Scrollable>()) {
        let strip = widget.as_any_mut()?.downcast_mut::<Scrollable>()?;
        return (strip.is_strip() && strip.content_viewport_rect().contains(point))
            .then_some(strip);
    }
    widget
        .children_mut()
        .into_iter()
        .find_map(|child| strip_at(child, point))
}

impl ChromeBody {
    /// Whether this body occupies a screen edge. Inline panels share the
    /// same materials and default paint direction without reserving space.
    #[must_use]
    pub fn occupies_edge(&self) -> bool {
        self.on_edge
    }

    fn draw_controls(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let (scene, transform, text, theme, env) = ctx.parts();
        // What the body holds stands on the body's own ground: a control's hover plate and its
        // ink are measured against what is under it, not the window ground behind the chrome.
        let inside = theme.on_ground(tilo_ui_base::chrome::panel_ground(theme));
        self.container
            .draw_child(scene, transform, text, &inside, &env);
    }

    /// The body's size across the edge it rides: its height on a top or foot edge, its width up
    /// a side.
    fn across(&self, rect: Rect) -> f64 {
        match self.edge {
            ChromeEdge::Top | ChromeEdge::Bottom => rect.height(),
            ChromeEdge::Leading | ChromeEdge::Trailing => rect.width(),
        }
    }

    /// Only the inset of the chrome and the surrounding row belongs to
    /// this dock. An adjacent taskbar or a hidden dock keeps its own pixels.
    fn edge_margin(&self, tree: &TaffyTree<()>, node: NodeId, rect: Rect) -> Rect {
        if !self.reserve || !self.on_edge {
            return Rect::ZERO;
        }
        let inset = |id| {
            tree.layout(id).map_or(0.0, |layout| {
                let p = layout.padding;
                f64::from(match self.edge {
                    ChromeEdge::Top => p.top,
                    ChromeEdge::Bottom => p.bottom,
                    ChromeEdge::Leading => p.left,
                    ChromeEdge::Trailing => p.right,
                })
            })
        };
        let inner = inset(node);
        // View calls and layers may stand between the chrome and the
        // padded row. Walk only through wrappers flush with this edge.
        let mut child = node;
        let mut outer = 0.0;
        while let Some(parent) = tree.parent(child) {
            outer = inset(parent);
            if outer > 0.0 {
                break;
            }
            let (Ok(c), Ok(p)) = (tree.layout(child), tree.layout(parent)) else {
                break;
            };
            let gap = match self.edge {
                ChromeEdge::Top => c.location.y,
                ChromeEdge::Bottom => p.size.height - c.size.height - c.location.y,
                ChromeEdge::Leading => c.location.x,
                ChromeEdge::Trailing => p.size.width - c.size.width - c.location.x,
            };
            if gap.abs() > 0.5 {
                break;
            }
            child = parent;
        }
        let band = match self.edge {
            ChromeEdge::Bottom => Rect::new(rect.x0, rect.y1 - inner, rect.x1, rect.y1 + outer),
            ChromeEdge::Top => Rect::new(rect.x0, rect.y0 - outer, rect.x1, rect.y0 + inner),
            ChromeEdge::Leading => Rect::new(rect.x0 - outer, rect.y0, rect.x0 + inner, rect.y1),
            ChromeEdge::Trailing => Rect::new(rect.x1 - inner, rect.y0, rect.x1 + outer, rect.y1),
        };
        tilo_ui_base::widget::layout_clip().map_or(band, |clip| band.intersect(clip))
    }

    fn shortcut_at_edge<T>(
        &self,
        at: Point,
        query: impl Fn(&dyn Widget, Point) -> Option<T>,
    ) -> Option<T> {
        if !self.margin.contains(at) {
            return None;
        }
        let projected = crate::magnify::edge_point(self.edge, self.margin, at);
        crate::magnify::at_shortcut(&self.container, projected, &query)
    }

    // Floating docks grow on both sides of their centre. A full taskbar
    // keeps its leading edge. Neither should move the hover lens as it grows.
    fn dock_anchor(&self, rect: Rect) -> Point {
        let floating = self.shape == ChromeShape::Rounded;
        let x = if floating { rect.center().x } else { rect.x0 };
        let y = if floating { rect.center().y } else { rect.y0 };
        match self.edge {
            ChromeEdge::Top => Point::new(x, rect.y0),
            ChromeEdge::Bottom => Point::new(x, rect.y1),
            ChromeEdge::Leading => Point::new(rect.x0, y),
            ChromeEdge::Trailing => Point::new(rect.x1, y),
        }
    }

    fn flush_sides(&self) -> tilo_ui_base::part_paint::Sides {
        use tilo_ui_base::part_paint::Sides;
        if self.shape != ChromeShape::Square {
            return Sides::NONE;
        }
        match self.edge {
            ChromeEdge::Top => Sides::TOP.union(Sides::LEADING).union(Sides::TRAILING),
            ChromeEdge::Bottom => Sides::BOTTOM.union(Sides::LEADING).union(Sides::TRAILING),
            ChromeEdge::Leading => Sides::LEADING.union(Sides::TOP).union(Sides::BOTTOM),
            ChromeEdge::Trailing => Sides::TRAILING.union(Sides::TOP).union(Sides::BOTTOM),
        }
    }

    /// The material painter already strokes the glass rim. Only wash the
    /// face here so there is one edge at every magnification.
    fn glass_face(
        &self,
        scene: &mut Scene,
        transform: Affine,
        body: RoundedRect,
        light: &tilo_ui_base::chrome::shell::ShelfLight,
    ) {
        use vello::peniko::{Fill, Gradient};

        let rect = body.rect();
        let (start, end) = match self.edge {
            ChromeEdge::Top | ChromeEdge::Bottom => ((rect.x0, rect.y0), (rect.x0, rect.y1)),
            ChromeEdge::Leading | ChromeEdge::Trailing => ((rect.x0, rect.y0), (rect.x1, rect.y0)),
        };
        let glaze = Gradient::new_linear(start, end).with_stops(light.face.as_slice());
        scene.fill(Fill::NonZero, transform, &glaze, None, &body);
    }

    fn painted_band(&mut self, theme: &Theme) -> Rect {
        let rect = self.inner().get_rect();
        // A removal can visit the old layout with the new children before
        // the solver resizes it. Compare consecutive painted frames only.
        let previous = std::mem::replace(&mut self.painted_rect, rect);
        let count = std::mem::replace(&mut self.painted_tiles, self.tiles);
        let now = frame_now();
        let motion = theme.motion();
        let same_band = self.dock_anchor(previous).distance(self.dock_anchor(rect)) < 1.0
            && (self.across(previous) - self.across(rect)).abs() < 1.0;
        if previous != rect
            && count > 0
            && self.tiles > 0
            && count != self.tiles
            && same_band
            && let Some(source) =
                tilo_ui_base::RowMotions::<usize>::caused_by_hand(now, motion.reduced())
        {
            let rim = self
                .rim
                .get_or_insert_with(|| Box::new(MotionValue::new(previous)));
            // Match the row's reversal from the currently visible pose.
            rim.snap(rim.get(now));
            rim.set(
                rect,
                ListChange::MOVE.timing(Direction::Enter, motion, source),
                now,
            );
        }
        let Some(rim) = &mut self.rim else {
            return rect;
        };
        // The neighbour of a restored preview can still be settling. Carry
        // that change through the running slide without restarting its clock.
        if motion.reduced() || !same_band {
            rim.snap(rect);
        } else if rim.target() != rect {
            let target = rim.target();
            rim.shift_by(Rect::new(
                rect.x0 - target.x0,
                rect.y0 - target.y0,
                rect.x1 - target.x1,
                rect.y1 - target.y1,
            ));
        }
        if !rim.is_moving(now) {
            self.rim = None;
            return rect;
        }
        let drawn = rim.get(now);
        let band = drawn.union(rect);
        self.rim_damage = Self::with_shadow(band, theme);
        drawn
    }

    fn with_shadow(band: Rect, theme: &Theme) -> Rect {
        let mut damage = band;
        for shadow in tilo_ui_base::surface::floating_lift(theme) {
            if let Some(bounds) = tilo_ui_base::surface::shadow_bounds(band, &shadow) {
                damage = damage.union(bounds);
            }
        }
        damage
    }

    fn paint_body(&mut self, scene: &mut Scene, transform: Affine, theme: &Theme) {
        let rect = self.painted_band(theme);
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let radius = match self.shape {
            ChromeShape::Square => 0.0,
            ChromeShape::Rounded => {
                let side = rect.width().min(rect.height());
                let panel = f64::from(theme.tokens.radii.panel);
                // Follow the resting tiles, never their animated height. A
                // vertical dock has the same silhouette as a horizontal one.
                let radius = if self.reserve {
                    (self.rest_across.unwrap_or(side) * 0.31).clamp(panel, panel * 1.65)
                } else {
                    panel
                };
                radius.min(side * 0.5)
            }
        };
        let now = frame_now();
        self.ground.set(
            f64::from(!self.bare),
            ControlChange::grow(theme.motion()),
            now,
        );
        self.ground_pending = self.ground.is_moving(now);
        let strength = unit_opacity(self.ground.get(now));
        if strength >= 1.0 {
            self.paint_ground(scene, transform, theme, rect, radius);
        } else if strength > 0.0 {
            // Only the material fades. Keep the whole shadow inside the layer,
            // including when a running app joins a lone shortcut mid-hover.
            let bounds = Self::with_shadow(rect, theme);
            self.rim_damage = if self.rim.is_some() {
                self.rim_damage.union(bounds)
            } else {
                bounds
            };
            scene.push_layer(
                vello::peniko::Fill::NonZero,
                vello::peniko::BlendMode::default(),
                strength,
                transform,
                &bounds,
            );
            self.paint_ground(scene, transform, theme, rect, radius);
            scene.pop_layer();
        }

        self.selection.set(
            f64::from(self.selected),
            ControlChange::grow(theme.motion()),
            now,
        );
        self.selection_pending = self.selection.is_moving(now);
        let opacity = unit_opacity(self.selection.get(now));
        if opacity > 0.0 && rect.width().min(rect.height()) > 2.0 {
            scene.stroke(
                &Stroke::new(2.0),
                transform,
                theme.tokens.colors.intent.accent_ink.with_alpha(opacity),
                None,
                &RoundedRect::from_rect(rect.inset(-1.0), (radius - 1.0).max(0.0)),
            );
        }
    }

    fn paint_ground(
        &self,
        scene: &mut Scene,
        transform: Affine,
        theme: &Theme,
        rect: Rect,
        radius: f64,
    ) {
        let body = RoundedRect::from_rect(rect, radius);
        if radius > 0.0 {
            // A rounded body floats over what it covers: its shadow falls outside it only,
            // so what shows through is not darkened.
            tilo_ui_base::surface::floating_shadow(scene, transform, rect, radius, 1.0, theme);
        }
        // A square body stands on its screen edge: a bar casts no shadow there, and no rim
        // either. It reaches the edge in one colour, and one 1 px hairline marks its open side.
        let finish = theme.chrome_material(self.material);
        // A rounded body over the shell's wallpaper — a dock, a floating bar — is a floating
        // surface a person must see above the picture: it stands one level up off the wallpaper,
        // keeps the finish the person chose over that lift (so translucent still reads as glass
        // and calm as calm), and draws the 3:1 rest edge a control's boundary needs over the
        // wallpaper itself.
        if matches!(self.shape, ChromeShape::Rounded) && self.over == ChromeGround::Wallpaper {
            let ground = theme.tokens.colors.surfaces.base;
            let lift = theme.tokens.colors.raised_on(ground);
            scene.fill(vello::peniko::Fill::NonZero, transform, lift, None, &body);
            tilo_ui_base::part_paint::backdrop::fill_role_flush(
                scene,
                transform,
                &body,
                SurfaceRole::Bar,
                &finish,
                theme,
                lift,
                self.flush_sides(),
            );
            scene.stroke(
                &Stroke::new(1.0),
                transform,
                tilo_ui_base::surface::edge_on_ground(lift, ground),
                None,
                &RoundedRect::from_rect(rect.inset(-0.5), radius + 0.5),
            );
            return;
        }
        tilo_ui_base::part_paint::backdrop::fill_role_flush(
            scene,
            transform,
            &body,
            SurfaceRole::Bar,
            &finish,
            theme,
            tilo_ui_base::chrome::panel_ground(theme),
            self.flush_sides(),
        );
        if self.reserve
            && radius > 2.0
            && self.material == ChromeMaterial::Glass
            && let Some(light) = tilo_ui_base::chrome::shell::shelf_light(theme, &finish)
        {
            self.glass_face(scene, transform, body, &light);
        }
        // The band's edge is the floating surfaces' one (`chrome::panel_border`), or the border a
        // theme draws round everything: a band stands over whatever wallpaper is under it as a
        // menu or a card does. A square band runs to its screen edges, so it draws one 1 px edge
        // on its open side, kept on the edge itself.
        let (width, ink) = match self.shape {
            ChromeShape::Square => (1.0, tilo_ui_base::chrome::panel_border(theme)),
            ChromeShape::Rounded => tilo_ui_base::surface::border(theme)
                .unwrap_or_else(|| (1.0, tilo_ui_base::chrome::panel_border(theme))),
        };
        if ink.components[3] <= 0.0 {
            return;
        }
        match self.shape {
            ChromeShape::Square => {
                let half = width / 2.0;
                let (from, to) = match self.edge {
                    ChromeEdge::Top => ((rect.x0, rect.y1 - half), (rect.x1, rect.y1 - half)),
                    ChromeEdge::Bottom => ((rect.x0, rect.y0 + half), (rect.x1, rect.y0 + half)),
                    ChromeEdge::Leading => ((rect.x1 - half, rect.y0), (rect.x1 - half, rect.y1)),
                    ChromeEdge::Trailing => ((rect.x0 + half, rect.y0), (rect.x0 + half, rect.y1)),
                };
                scene.stroke(
                    &Stroke::new(width),
                    transform,
                    ink,
                    None,
                    &vello::kurbo::Line::new(from, to),
                );
            }
            ChromeShape::Rounded => {
                scene.stroke(
                    &Stroke::new(width),
                    transform,
                    ink,
                    None,
                    &RoundedRect::from_rect(
                        rect.inset(-width / 2.0),
                        (radius - width / 2.0).max(0.0),
                    ),
                );
            }
        }
    }
}

impl Decorator for ChromeBody {
    type Inner = Container;

    fn tooltip_side(&self) -> tilo_ui_base::widget::TooltipSide {
        use tilo_ui_base::widget::TooltipSide;
        if !self.reserve {
            return TooltipSide::Below;
        }
        match self.edge {
            ChromeEdge::Bottom => TooltipSide::DockAbove,
            ChromeEdge::Top => TooltipSide::DockBelow,
            ChromeEdge::Leading => TooltipSide::DockRight,
            ChromeEdge::Trailing => TooltipSide::DockLeft,
        }
    }

    fn handle_event(
        &mut self,
        event: &winit::event::WindowEvent,
        ctx: &mut tilo_ui_base::widget::EventCtx<'_>,
    ) {
        use winit::event::WindowEvent;
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let at = Point::new(position.x / ctx.scale_factor, position.y / ctx.scale_factor);
                if self.reveal_enabled && self.revealing.is_none() {
                    let point = crate::magnify::edge_point(self.edge, self.margin, at);
                    let band = self.container.get_rect();
                    let distance = match self.edge {
                        ChromeEdge::Top | ChromeEdge::Bottom => {
                            (point.x - band.x0).min(band.x1 - point.x)
                        }
                        ChromeEdge::Leading | ChromeEdge::Trailing => {
                            (point.y - band.y0).min(band.y1 - point.y)
                        }
                    };
                    if self.hover_due.is_none_or(|(_, p)| p != point) {
                        self.hover_due = (band.contains(point)
                            && distance < self.across(band) * 2.0)
                            .then(|| (frame_now() + Duration::from_millis(280), point));
                    }
                }
                if let Some(point) = self.shortcut_at_edge(at, |_, point| Some(point))
                    && !self.container.wants_pointer_capture()
                {
                    let mapped =
                        tilo_ui_base::widget::event_offset(event, at - point, ctx.scale_factor);
                    self.container.handle_event(&mapped, ctx);
                    return;
                }
            }
            WindowEvent::CursorLeft { .. }
            | WindowEvent::Focused(false)
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::Touch(_) => {
                self.hover_due = None;
                if let Some((at, _)) = self.revealing.take()
                    && let Some(strip) = strip_at(&mut self.container, at)
                {
                    strip.scroll_by(0.0, 0.0);
                }
                if matches!(event, WindowEvent::MouseWheel { .. }) {
                    self.pointer = crate::magnify::DockPointer::default();
                }
            }
            _ => {}
        }
        self.container.handle_event(event, ctx);
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        self.container
            .next_wake_deadline()
            .into_iter()
            .chain(self.hover_due.map(|(due, _)| due))
            .min()
    }

    fn serve_deadline(&mut self, now: Instant) -> bool {
        let changed = self.container.serve_deadline(now);
        if let Some((due, at)) = self.hover_due
            && due <= now
        {
            self.hover_due = None;
            if !tilo_ui_base::focus_visible::navigating()
                && let Some(strip) = strip_at(&mut self.container, at)
                && let Some(face) =
                    crate::magnify::at_shortcut(strip, at, &|tile, _| Some(tile.get_rect()))
                && strip.reveal_hovered_control(face, at)
            {
                self.revealing = Some((at, strip.offset_along_axis()));
                return true;
            }
        }
        changed
    }

    fn tooltip_target_at(&self, at: Point) -> Option<(Rect, String)> {
        fn tip(widget: &dyn Widget, at: Point) -> Option<(Rect, String)> {
            let mut found = widget.tooltip_target_at(at);
            widget.for_each_child(&mut |child| {
                if found.is_none() {
                    found = tip(child, at);
                }
            });
            found
        }
        let (mut anchor, label) = self.shortcut_at_edge(at, tip)?;
        // Keep the tooltip's brief gutter grace along the extended strip.
        // Its inward edge, where the label sits, stays on the painted face.
        match self.edge {
            ChromeEdge::Bottom => anchor.y1 = self.margin.y1,
            ChromeEdge::Top => anchor.y0 = self.margin.y0,
            ChromeEdge::Leading => anchor.x0 = self.margin.x0,
            ChromeEdge::Trailing => anchor.x1 = self.margin.x1,
        }
        Some((anchor, label))
    }

    fn inner(&self) -> &Container {
        &self.container
    }

    fn inner_mut(&mut self) -> &mut Container {
        &mut self.container
    }

    fn update(
        &mut self,
        state: &tilo_ui_base::widget::AppModel,
        path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let changed = crate::magnify::layout_run(
            crate::magnify::RunLayout::input(
                &self.container,
                self.reserve,
                &mut self.pointer,
                self.margin,
                self.edge,
            ),
            || self.container.update(state, path),
        );
        if let Some((at, previous)) = self.revealing.take()
            && let Some(strip) = strip_at(&mut self.container, at)
        {
            let current = strip.offset_along_axis();
            self.pointer.carry(f64::from(previous - current));
            if strip.moving() {
                self.revealing = Some((at, current));
            }
        }
        changed
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let node = crate::magnify::layout_run(
            crate::magnify::RunLayout::input(
                &self.container,
                self.reserve,
                &mut self.pointer,
                self.margin,
                self.edge,
            ),
            || self.container.build_layout(taffy, theme, node_map),
        );
        // A side dock hugs a short list but must yield to its parent's
        // height. Otherwise a long column can put its last buttons below
        // the screen while reporting that the entire strip fits.
        if self.reserve
            && matches!(self.edge, ChromeEdge::Leading | ChromeEdge::Trailing)
            && let Ok(mut style) = taffy.style(node).cloned()
        {
            style.min_size.height = taffy::Dimension::length(0.0);
            style.max_size.height = taffy::Dimension::percent(1.0);
            let _ = taffy.set_style(node, style);
        }
        // Content-sized scrollers opt out of stretch with an explicit
        // start alignment. Let the shelf choose the cross-axis anchor so
        // a magnified bottom row grows up, away from the screen edge.
        if self.reserve
            && self.edge == ChromeEdge::Bottom
            && let Some(&child) = taffy.children(node).unwrap_or_default().first()
            && let Ok(mut style) = taffy.style(child).cloned()
            && style.align_self == Some(taffy::AlignSelf::FlexStart)
        {
            style.align_self = Some(taffy::AlignSelf::FlexEnd);
            let _ = taffy.set_style(child, style);
        }
        // The node is this body's: the hooks it overrides (the band it reserves) are reached
        // through the node map, where the inner body would otherwise stand.
        tilo_ui_base::widget::register_node(node_map, node, self);
        node
    }

    fn size_before_solve(
        &mut self,
        tree: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        self.container.size_before_solve(tree, node, text);
        if self.reserve
            && self.shape == ChromeShape::Rounded
            && self.local_wave
            && (self.resting_style.is_some() || self.container.magnification() > 1.0 + 1e-4)
        {
            crate::magnify::pack_strip(&self.container, tree);
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let growth = self.container.magnification() - 1.0;
        let growing = growth > 1e-4;
        // A top or leading shelf is drawn before the page it borders.
        // Its enlarged controls extend over that page, just as they do
        // on the bottom and trailing shelves drawn after it.
        self.raised =
            self.reserve && growing && matches!(self.edge, ChromeEdge::Leading | ChromeEdge::Top);
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        let shift = if self.reserve {
            let anchor = self.dock_anchor(rect);
            let previous = self.anchor.unwrap_or(anchor);
            // Rounded layout can move the midpoint half a pixel as a tile
            // grows. Accumulate small moves until the dock actually travels.
            if growing && anchor.distance(previous) < 1.0 {
                vello::kurbo::Vec2::ZERO
            } else {
                self.anchor = Some(anchor);
                anchor - previous
            }
        } else {
            vello::kurbo::Vec2::ZERO
        };
        let mut spare = f64::INFINITY;
        if self.reserve && self.shape == ChromeShape::Rounded && taffy.parent(node).is_some() {
            let offered = tilo_ui_base::widget::offered_room(taffy, node);
            let (length, room) = match self.edge {
                ChromeEdge::Top | ChromeEdge::Bottom => (rect.width(), offered.width),
                ChromeEdge::Leading | ChromeEdge::Trailing => (rect.height(), offered.height),
            };
            if !growing {
                let scrolling =
                    length + 2.0 >= f64::from(room) && overflows(taffy, node, self.edge, room);
                self.rest_along = (!scrolling).then_some(length);
            }
            if let Some(rest) = self.rest_along {
                // Leave a pixel at either end for layout rounding.
                spare = (f64::from(room) - rest - 2.0).max(0.0);
            }
        }
        self.margin = self.edge_margin(taffy, node, rect);
        let run = crate::magnify::RunLayout {
            margin: self.margin,
            growth,
            tiles: (self.reserve && self.shape == ChromeShape::Rounded).then_some(0),
            edge: self.edge,
            shift,
            spare,
            held: false,
            focus: None,
            skew: 0.0,
            travel: 0.0,
        };
        self.tiles = crate::magnify::layout_run(run, || {
            self.container.apply_layout(taffy, node, origin);
            crate::magnify::RunLayout::placed_tiles()
        });
        if !growing {
            if self.tiles > 1 {
                crate::magnify::measure_dividers(&self.container);
            }
            self.rest_across = Some(self.across(self.container.get_rect()));
            // A wave reaches two neighbours on either side. Once two
            // such groups fit, jumping between them should never push
            // the destination out from under the pointer.
            self.local_wave = self.rest_along.is_none() || self.tiles >= 10;
        }
    }

    /// Hold the rested band while what the body holds magnifies, so the items grow over the band
    /// (and the windows under it) rather than pushing it. Released as soon as the growth settles,
    /// so a size setting that changes the band still moves it.
    ///
    /// Asked at every solve, because a layout pass builds the body's style again: the band is set
    /// on each solve it is held, and put back on each solve it is not.
    fn adjust_layout_style(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) -> bool {
        if !self.reserve {
            return false;
        }
        let Ok(current) = taffy.style(node).cloned() else {
            return false;
        };
        if self.container.magnification() > 1.0 + 1e-4 {
            let Some(across) = self.rest_across else {
                return false;
            };
            let mut held = current.clone();
            let band = taffy::Dimension::length(tilo_ui_base::num::f32_of_f64(across));
            match self.edge {
                ChromeEdge::Top | ChromeEdge::Bottom => {
                    held.size.height = band;
                    held.min_size.height = band;
                    held.max_size.height = band;
                    held.align_items = Some(if self.edge == ChromeEdge::Bottom {
                        taffy::AlignItems::FlexEnd
                    } else {
                        taffy::AlignItems::FlexStart
                    });
                }
                ChromeEdge::Leading | ChromeEdge::Trailing => {
                    held.size.width = band;
                    held.min_size.width = band;
                    held.max_size.width = band;
                    held.align_items = Some(if self.edge == ChromeEdge::Leading {
                        taffy::AlignItems::FlexStart
                    } else {
                        taffy::AlignItems::FlexEnd
                    });
                }
            }
            self.resting_style.get_or_insert(current.clone());
            if held == current {
                return false;
            }
            taffy.set_style(node, held).is_ok()
        } else {
            let Some(resting) = self.resting_style.as_ref() else {
                return false;
            };
            if *resting == current {
                self.resting_style = None;
                return false;
            }
            let resting = resting.clone();
            self.resting_style = None;
            taffy.set_style(node, resting).is_ok()
        }
    }

    /// The body paints where its content or its own ground changed: a bar at rest draws nothing.
    fn needs_animation_frame(&self) -> bool {
        self.rim.is_some()
            || self.ground_pending
            || self.selection_pending
            || self.container.needs_animation_frame()
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.container.needs_redraw() || Decorator::needs_animation_frame(self)
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        self.container.collect_damage(regions);
        if self.rim.is_some() || self.ground_pending {
            regions.push(self.rim_damage);
        }
        if self.tiles != self.painted_tiles && self.tiles > 0 && self.painted_tiles > 0 {
            regions.push(self.painted_rect.union(self.container.get_rect()));
        }
        // The band is the body's own ground, which no content of it marks: a body made of
        // another material repaints all of it.
        if self.dirty || self.selection_pending {
            regions.push(Decorator::get_rect(self));
        }
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.container.mark_drawn();
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        let (scene, transform, _, theme, _) = ctx.parts();
        self.reveal_enabled = self.reserve
            && self.shape == ChromeShape::Rounded
            && self.local_wave
            && !theme.motion().reduced();
        if !self.reveal_enabled {
            self.hover_due = None;
        }
        self.paint_body(scene, transform, theme);
        if !self.raised {
            self.draw_controls(ctx);
        }
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        if self.raised {
            self.draw_controls(ctx);
        }
        self.container.draw_overlay(ctx);
    }

    fn take_structure_dirty(&mut self) -> bool {
        self.container.take_structure_dirty()
    }

    fn take_structure_change(&mut self) -> tilo_ui_base::widget::StructureChange {
        Widget::take_structure_change(&mut self.container)
    }

    fn name(&self) -> &'static str {
        "Chrome"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        self.name.as_ref().map(|name| {
            tilo_ui_base::a11y::AccessNode::new(tilo_ui_base::a11y::Role::Group)
                .with_optional_name(Some(name.clone()))
        })
    }
}
