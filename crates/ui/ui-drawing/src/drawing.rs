//! [`Drawing`] — shapes drawn with the design system (docs/designs/app-
//! language/components.md §4.1, the custom-widget ladder's second step).

use std::collections::HashMap;

use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_clock::time::Instant;
use tilo_ui_base::motion::{Appearing, Timing};
use tilo_ui_base::widget::{Cursor, TooltipSide};
use vello::Scene;
use vello::kurbo::{
    Affine, Arc, BezPath, Ellipse, Line, Point, Rect, RoundedRect, Shape as _, Stroke,
};
use vello::peniko::{Color, Fill, Gradient, ImageBrush};
use winit::event::{ElementState, MouseButton, WindowEvent};

use tilo_ui::ColorCompat;
use tilo_ui::color::to_rgb8;
use tilo_ui_base::paint::with_alpha_scaled;
use tilo_ui_base::{motion::Direction, motion::Feel, motion::MotionValue, motion::Reading};

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::{tokens::EffectiveMotion, tokens::MotionSource, tokens::TextRole};
use tilo_ui_base::{widget::TaffyTreeExt, widget::Tone, widget::Widget};

/// A colour of the design system a shape is painted in: a role of the person's theme, never a
/// colour of the app's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ink {
    #[default]
    Accent,
    Ink,
    Muted,
    Track,
    Success,
    Warning,
    Danger,
    Info,
    /// The desktop's own surface, under the windows.
    Base,
    /// A window's content surface.
    Surface,
    /// A window's sidebar surface.
    Sidebar,
    /// A dark media surface and the ink, guides and faint reflections over it.
    /// These stay legible when the surrounding window changes theme.
    MediaGround,
    MediaInk,
    MediaGuide,
    MediaSheen,
}

impl Ink {
    /// The colour the theme gives the role.
    #[must_use]
    pub fn colour(self, theme: &Theme) -> Color {
        let colors = &theme.tokens.colors;
        match self {
            Self::Accent => colors.intent.accent,
            Self::Ink => colors.text_primary,
            Self::Muted => colors.text_dim,
            Self::Track => with_alpha_scaled(colors.text_primary, 0.12),
            Self::Success => Tone::Success.colour(theme),
            Self::Warning => Tone::Warning.colour(theme),
            Self::Danger => Tone::Danger.colour(theme),
            Self::Info => Tone::Info.colour(theme),
            Self::Base => colors.surfaces.base,
            Self::Surface => colors.surfaces.content,
            Self::Sidebar => colors.surfaces.sidebar,
            Self::MediaGround => colors.media.scrim,
            Self::MediaInk => colors.media.ink,
            Self::MediaGuide => colors.media.guide,
            Self::MediaSheen => colors.media.sheen(),
        }
    }
}

tilo_ui_base::choice!(Ink, "Ink", {
    Accent => "accent", Ink => "ink", Muted => "muted", Track => "track",
    Success => "success", Warning => "warning", Danger => "danger", Info => "info",
    Base => "base", Surface => "surface", Sidebar => "sidebar",
    MediaGround => "media_ground", MediaInk => "media_ink",
    MediaGuide => "media_guide", MediaSheen => "media_sheen",
});

/// How heavy a stroke is: a token of the design system, never pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Weight {
    Hairline,
    #[default]
    Regular,
    Strong,
}

impl Weight {
    /// The stroke's width in logical pixels, from the theme's border tokens.
    #[must_use]
    pub fn width(self, theme: &Theme) -> f64 {
        let base = f64::from(theme.tokens.border.width).max(1.0);
        match self {
            Self::Hairline => base,
            Self::Regular => base * 3.0,
            Self::Strong => base * 6.0,
        }
    }
}

tilo_ui_base::choice!(Weight, "Weight", {
    Hairline => "hairline", Regular => "regular", Strong => "strong",
});

/// What a drawing means, for assistive technology and agents: required, so a drawing is
/// never only pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Meaning {
    /// Shows how far something has got; its `value` is the fraction.
    Progress,
    Chart,
    Picture,
    /// Only looks: nothing to announce.
    #[default]
    Decoration,
}

tilo_ui_base::choice!(Meaning, "Meaning", {
    Progress => "progress", Chart => "chart", Picture => "picture", Decoration => "decoration",
});

/// Which side of a text stands at its point: its start, its middle or its end. The text is centred
/// on the point's height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    Start,
    #[default]
    Middle,
    End,
}

tilo_ui_base::choice!(Anchor, "Anchor", {
    Start => "start", Middle => "middle", End => "end",
});

/// One shape of a [`Drawing`].
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A rectangle, rounded by `round` (a fraction of its shorter side, `0.5` a pill).
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        round: f64,
        fill: Option<Ink>,
        stroke: Option<Ink>,
        weight: Weight,
    },
    Ellipse {
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        fill: Option<Ink>,
        stroke: Option<Ink>,
        weight: Weight,
    },
    Arc {
        cx: f64,
        cy: f64,
        radius: f64,
        from: f64,
        to: f64,
        stroke: Ink,
        weight: Weight,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        stroke: Ink,
        weight: Weight,
    },
    Path {
        points: Vec<f64>,
        smooth: bool,
        closed: bool,
        fill: Option<Ink>,
        stroke: Option<Ink>,
        weight: Weight,
        wash: bool,
        /// How much of its fill's light reaches the shape: `1` is the ink as it is, `0` black.
        /// A filled cell of a surface shades by the angle its face turns to the light; nothing
        /// else uses it.
        shade: Option<f64>,
    },
    /// A text at (x, y), set in one of the theme's type roles.
    Text {
        x: f64,
        y: f64,
        text: String,
        role: TextRole,
        ink: Ink,
        anchor: Anchor,
        strong: bool,
    },
    /// A box filled in a colour of its own rather than the theme's: `colour` is `#rrggbb` or
    /// `#rrggbbaa`. What shows someone's own mark-up over a picture keeps the colour the file or
    /// the person gave it. `stroke_colour` and `stroke_width` (a fraction of the box's shorter
    /// side) draw its outline; an empty colour draws none.
    Area {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        round: f64,
        colour: String,
        stroke_colour: String,
        stroke_width: f64,
    },
    /// An ellipse filled and outlined in colours of its own: an oval on a slide, a dot on a chart,
    /// a mark someone coloured.
    Oval {
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        colour: String,
        stroke_colour: String,
        stroke_width: f64,
    },
    /// A line through `points`, x and y in turn, in a colour of its own. `width` is a fraction of
    /// the box's shorter side.
    Stroke {
        points: Vec<f64>,
        colour: String,
        width: f64,
    },
    /// A text at (x, y) in a colour, size and weight of its own: `size` is a fraction of the
    /// box's height, and `wrap` a fraction of its width to break the lines within (`0` keeps one
    /// line). A card's rank and suit, a label on a shape, a line of a paragraph a view sets.
    Label {
        x: f64,
        y: f64,
        text: String,
        colour: String,
        size: f64,
        anchor: Anchor,
        strong: bool,
        italic: bool,
        wrap: f64,
    },
    /// A picture at (x, y), covering (w, h). Its bytes are where `src` names them in the device's
    /// store, so a drawing carries an address and never its pixels.
    Picture {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        src: String,
    },
    /// A surface of cells, nine numbers each: four corners, x and y in turn, then how much of
    /// the fill's light reaches the cell (`1` the ink itself, `0` black). Cells are drawn in the
    /// order they are given, so a nearer fold covers the one behind it.
    ///
    /// It is one shape however many cells it holds: a surface of thousands of cells is one value
    /// a view hands the window, not thousands.
    Mesh { cells: Vec<f64>, fill: Ink },
}

enum Lowered {
    // Common chart bars and resize handles can be hit-tested directly.
    Box(RoundedRect),
    Area(BezPath),
    Outline(BezPath),
}

impl Shape {
    /// The shape's path in `bounds`, and whether its inside counts for a press (an area) or
    /// only its line does (an outline). A text has no path: it is set, not drawn.
    fn lowered(&self, bounds: Rect) -> Option<Lowered> {
        let at = |x: f64, y: f64| {
            Point::new(
                bounds.x0 + x * bounds.width(),
                bounds.y0 + y * bounds.height(),
            )
        };
        let side = bounds.width().min(bounds.height());
        match self {
            Self::Rect {
                x, y, w, h, round, ..
            }
            | Self::Area {
                x, y, w, h, round, ..
            } => {
                let rect = Rect::from_points(at(*x, *y), at(x + w, y + h));
                let radius = round.clamp(0.0, 0.5) * rect.width().min(rect.height());
                Some(Lowered::Box(RoundedRect::from_rect(rect, radius)))
            }
            Self::Ellipse { cx, cy, rx, ry, .. } | Self::Oval { cx, cy, rx, ry, .. } => {
                Some(Lowered::Area(
                    Ellipse::new(
                        at(*cx, *cy),
                        (rx * bounds.width(), ry * bounds.height()),
                        0.0,
                    )
                    .to_path(0.1),
                ))
            }
            Self::Arc {
                cx,
                cy,
                radius,
                from,
                to,
                ..
            } => {
                let turn = std::f64::consts::TAU;
                let start = from * turn - std::f64::consts::FRAC_PI_2;
                let sweep = (to - from) * turn;
                let r = radius * side;
                Some(Lowered::Outline(
                    Arc::new(at(*cx, *cy), (r, r), start, sweep, 0.0).to_path(0.1),
                ))
            }
            Self::Line { x1, y1, x2, y2, .. } => Some(Lowered::Outline(
                Line::new(at(*x1, *y1), at(*x2, *y2)).to_path(0.1),
            )),
            Self::Path {
                points,
                smooth,
                closed,
                fill,
                ..
            } => {
                let mut path = BezPath::new();
                let pts: Vec<Point> = points.chunks_exact(2).map(|p| at(p[0], p[1])).collect();
                if let Some(first) = pts.first() {
                    path.move_to(*first);
                    for pair in pts.windows(2) {
                        if *smooth {
                            let mid = pair[0].midpoint(pair[1]);
                            path.quad_to(pair[0], mid);
                        } else {
                            path.line_to(pair[1]);
                        }
                    }
                    if *smooth && let Some(last) = pts.last() {
                        path.line_to(*last);
                    }
                    if *closed {
                        path.close_path();
                    }
                }
                Some(if fill.is_some() || *closed {
                    Lowered::Area(path)
                } else {
                    Lowered::Outline(path)
                })
            }
            Self::Stroke { points, .. } => {
                let mut path = BezPath::new();
                let pts: Vec<Point> = points.chunks_exact(2).map(|p| at(p[0], p[1])).collect();
                if let Some(first) = pts.first() {
                    path.move_to(*first);
                    for pair in pts.windows(2) {
                        path.line_to(pair[1]);
                    }
                }
                Some(Lowered::Outline(path))
            }
            Self::Text { .. } | Self::Label { .. } | Self::Picture { .. } | Self::Mesh { .. } => {
                None
            }
        }
    }

    /// The shape's numbers, in a fixed order: what moves when a reading changes.
    fn numbers(&self, out: &mut Vec<f64>) {
        match self {
            Self::Rect {
                x, y, w, h, round, ..
            }
            | Self::Area {
                x, y, w, h, round, ..
            } => out.extend([*x, *y, *w, *h, *round]),
            Self::Ellipse { cx, cy, rx, ry, .. } | Self::Oval { cx, cy, rx, ry, .. } => {
                out.extend([*cx, *cy, *rx, *ry]);
            }
            Self::Arc {
                cx,
                cy,
                radius,
                from,
                to,
                ..
            } => out.extend([*cx, *cy, *radius, *from, *to]),
            Self::Line { x1, y1, x2, y2, .. } => out.extend([*x1, *y1, *x2, *y2]),
            Self::Path { points, .. } | Self::Stroke { points, .. } => {
                out.extend(points.iter().copied());
            }
            Self::Mesh { cells, .. } => out.extend(cells.iter().copied()),
            Self::Text { x, y, .. } | Self::Label { x, y, .. } => out.extend([*x, *y]),
            Self::Picture { x, y, w, h, .. } => out.extend([*x, *y, *w, *h]),
        }
    }

    /// The shape with its numbers taken, in [`Self::numbers`]' order, from `from`.
    fn take_numbers(&mut self, from: &mut impl Iterator<Item = f64>) {
        let mut next = |slot: &mut f64| {
            if let Some(value) = from.next() {
                *slot = value;
            }
        };
        match self {
            Self::Rect {
                x, y, w, h, round, ..
            }
            | Self::Area {
                x, y, w, h, round, ..
            } => {
                for slot in [x, y, w, h, round] {
                    next(slot);
                }
            }
            Self::Ellipse { cx, cy, rx, ry, .. }
            | Self::Oval { cx, cy, rx, ry, .. }
            | Self::Line {
                x1: cx,
                y1: cy,
                x2: rx,
                y2: ry,
                ..
            } => {
                for slot in [cx, cy, rx, ry] {
                    next(slot);
                }
            }
            Self::Arc {
                cx,
                cy,
                radius,
                from: start,
                to,
                ..
            } => {
                for slot in [cx, cy, radius, start, to] {
                    next(slot);
                }
            }
            Self::Path { points, .. } | Self::Stroke { points, .. } => {
                points.iter_mut().for_each(next);
            }
            Self::Mesh { cells, .. } => cells.iter_mut().for_each(&mut next),
            Self::Text { x, y, .. } | Self::Label { x, y, .. } => {
                for slot in [x, y] {
                    next(slot);
                }
            }
            Self::Picture { x, y, w, h, .. } => {
                for slot in [x, y, w, h] {
                    next(slot);
                }
            }
        }
    }

    /// Whether `other` is this shape with other numbers: the same case, and a path through as many
    /// points. Only such a change moves; any other lands at once.
    fn same_form(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Path { points: a, .. }, Self::Path { points: b, .. })
            | (Self::Stroke { points: a, .. }, Self::Stroke { points: b, .. }) => {
                a.len() == b.len()
            }
            (Self::Mesh { cells: a, .. }, Self::Mesh { cells: b, .. }) => a.len() == b.len(),
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    fn fill(&self) -> Option<Ink> {
        match self {
            Self::Rect { fill, .. } | Self::Ellipse { fill, .. } | Self::Path { fill, .. } => *fill,
            Self::Arc { .. }
            | Self::Line { .. }
            | Self::Text { .. }
            | Self::Area { .. }
            | Self::Oval { .. }
            | Self::Stroke { .. }
            | Self::Label { .. }
            | Self::Picture { .. }
            | Self::Mesh { .. } => None,
        }
    }

    fn stroke(&self) -> Option<(Ink, Weight)> {
        match self {
            Self::Rect { stroke, weight, .. }
            | Self::Ellipse { stroke, weight, .. }
            | Self::Path { stroke, weight, .. } => stroke.map(|ink| (ink, *weight)),
            Self::Arc { stroke, weight, .. } | Self::Line { stroke, weight, .. } => {
                Some((*stroke, *weight))
            }
            Self::Text { .. }
            | Self::Area { .. }
            | Self::Oval { .. }
            | Self::Stroke { .. }
            | Self::Label { .. }
            | Self::Picture { .. }
            | Self::Mesh { .. } => None,
        }
    }

    fn washed(&self) -> bool {
        matches!(self, Self::Path { wash: true, .. })
    }

    /// The light its fill is drawn with, when it says (`Shape::Path`'s `shade`).
    fn shaded_by(&self) -> Option<f64> {
        match self {
            Self::Path { shade, .. } => *shade,
            _ => None,
        }
    }
}

/// A preview can rebuild a drawing and move its bounds on every pointer
/// event. Measure drag travel against the box at press time, as on the web.
/// Hover and hit testing still follow the current artwork.
#[derive(Default)]
struct DrawingDrag {
    key: Option<String>,
    cursor: Point,
    held: Option<Rect>,
    caption: Option<Box<ResizeCaption>>,
}

struct HeldPointer(Point, Rect, Option<Box<ResizeCaption>>);

/// Only a held resize handle needs a caption. Keep its last value and
/// position through dismissal, when the label names the action again.
struct ResizeCaption {
    label: String,
    rect: Rect,
    anchor: Point,
    appear: Appearing,
}

impl Drop for DrawingDrag {
    fn drop(&mut self) {
        if let Some(bounds) = self.held
            && let Some(key) = self.key.take()
        {
            tilo_ui_base::motion::keep(
                key,
                None,
                HeldPointer(self.cursor, bounds, self.caption.take()),
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum PaintPart {
    Fill,
    Stroke,
}

/// A reading arrives before the next paint knows the theme. Resolve roles
/// there, but start on the same frame as the geometry, even on reversal.
struct InkChange {
    from: Ink,
    to: Ink,
    at: Instant,
    timing: Timing,
    colour: Option<MotionValue<Color>>,
}

impl InkChange {
    fn sample(&mut self, theme: &Theme, now: Instant) -> Option<Color> {
        let colour = self
            .colour
            .get_or_insert_with(|| MotionValue::new(self.from.colour(theme)));
        colour.set(self.to.colour(theme), self.timing, self.at);
        colour.is_moving(now).then(|| colour.get(now))
    }
}

/// Shapes drawn with the design system over a box of their own.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a drawing's layout flags are independent, and a bitfield would hide what each says"
)]
#[derive(Default)]
pub struct Drawing {
    /// The shapes of the latest reading: what the drawing comes to rest at.
    pub(crate) shapes: Vec<Shape>,
    pub(crate) meaning: Meaning,
    pub(crate) label: Option<String>,
    pub(crate) value: Option<f64>,
    pub(crate) width: f32,
    pub(crate) height: f32,
    /// Whether it takes the width of the box it stands in: a drawing that names no width fills
    /// its column, while one that names a width stands at that size.
    pub(crate) fills_width: bool,
    /// How emphatic its motion is, over the theme's.
    pub(crate) feel: Feel,
    /// The theme its shapes are drawn in, when it names one the toolkit ships: a preview of a
    /// theme other than the running one. `None` draws them in the running theme.
    pub(crate) theme: Option<Theme>,
    rect: Rect,
    drag: DrawingDrag,
    /// Each number of [`Self::shapes`] on its way from the reading before, while one moves: empty
    /// at rest, when the shapes are drawn as they are.
    moving: Vec<MotionValue<f64>>,
    /// Only the paints changing between readings own springs.
    inks: HashMap<(usize, PaintPart), InkChange>,
    /// The motion the person allows, as the last frame drew it: `None` until then, so the first
    /// reading is drawn where it is, never grown into.
    motion: Option<EffectiveMotion>,
    /// Where each text shape was set on the last frame, by its index, for what is under the pointer.
    text_boxes: Vec<Option<Rect>>,
    /// The shape the pointer is over, as last reported.
    hovered: Option<usize>,
    dirty: bool,
    pub(crate) layout_dirty: bool,
    pub(crate) on_press: Option<Box<dyn FnMut(usize)>>,
    /// Why a press on it does not run now, where the label does not say.
    pub(crate) description: Option<String>,
    pub(crate) on_hover: Option<Box<dyn FnMut(Option<usize>)>>,
    /// The pointer moved over the drawing, at fractions of its box.
    pub(crate) on_pointer: Option<Box<dyn FnMut(f64, f64)>>,
    /// A drag began, moved and ended over the drawing, each at fractions of its box.
    pub(crate) on_drag_start: Option<Box<dyn FnMut(f64, f64)>>,
    pub(crate) on_drag: Option<Box<dyn FnMut(f64, f64)>>,
    pub(crate) on_drag_end: Option<Box<dyn FnMut(f64, f64)>>,
    pub(crate) on_drag_cancel: Option<Box<dyn FnMut()>>,
    /// A pointer went down over the drawing, at fractions of its box: the point a person pressed.
    pub(crate) on_press_at: Option<Box<dyn FnMut(f64, f64)>>,
    /// The pointer moved while pressed, to fractions of the drawing's box.
    pub(crate) on_drag_at: Option<Box<dyn FnMut(f64, f64)>>,
    /// The pointer came up over the drawing, at fractions of its box.
    pub(crate) on_release_at: Option<Box<dyn FnMut(f64, f64)>>,
    /// The wheel turned over the drawing: across and down, in logical pixels.
    pub(crate) on_wheel: Option<Box<dyn FnMut(f64, f64)>>,
    /// A pinch over the drawing: the scale factor it asks for (1 is none).
    pub(crate) on_pinch: Option<Box<dyn FnMut(f64)>>,
    /// The stylus behind a press or a move while pressed, how hard its tip is down (`0..=1`).
    pub(crate) on_pen: Option<Box<dyn FnMut(f64)>>,
    /// The middle button went down over the drawing, moved while down, and came up, each at
    /// fractions of its box: how a drawing placed on a picture is panned.
    pub(crate) on_pan_start: Option<Box<dyn FnMut(f64, f64)>>,
    pub(crate) on_pan_at: Option<Box<dyn FnMut(f64, f64)>>,
    pub(crate) on_pan_end: Option<Box<dyn FnMut(f64, f64)>>,
    /// Whether the middle button is holding the drawing while it is panned.
    panning: bool,
    /// A radius, in logical pixels, its shapes are clipped to, so what a view zooms past its box
    /// never paints over what stands beside it. `None` clips nothing.
    pub(crate) clip: Option<f64>,
    /// What the pointer shows over it, when its view says: a crosshair over a canvas, a hand over
    /// what a drag moves.
    pub(crate) cursor: Option<tilo_ui_base::widget::Cursor>,
}

/// How far a wheel notch scrolls, in logical pixels: what a line of a mouse wheel is worth here.
const WHEEL_LINE: f64 = 40.0;

impl Drawing {
    fn layout_size(&self) -> Size<Dimension> {
        if self.fills_width {
            Size {
                width: Dimension::percent(1.0),
                height: Dimension::length(self.height),
            }
        } else {
            Size::from_lengths(self.width, self.height)
        }
    }

    /// The theme its shapes are drawn in: the one it names, or `running` when it names none the
    /// toolkit ships.
    #[must_use]
    pub fn drawn_theme<'a>(&'a self, running: &'a Theme) -> &'a Theme {
        self.theme.as_ref().unwrap_or(running)
    }

    /// The index of the topmost shape at `point`: inside an area or a text, or within reach of an
    /// outline's line.
    #[must_use]
    pub fn shape_at(&self, point: Point, theme_width: f64) -> Option<usize> {
        let reach = theme_width.max(6.0);
        self.shapes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, shape)| {
                let hit = match shape.lowered(self.rect) {
                    Some(Lowered::Box(rect)) => rect.contains(point),
                    Some(Lowered::Area(path)) => path.contains(point),
                    Some(Lowered::Outline(path)) => {
                        path.bounding_box().inflate(reach, reach).contains(point)
                    }
                    None => self
                        .text_boxes
                        .get(index)
                        .copied()
                        .flatten()
                        .is_some_and(|text| text.contains(point)),
                };
                hit.then_some(index)
            })
    }

    /// Follow changes to geometry and theme inks together. A new figure
    /// or a different number of shapes lands immediately.
    pub fn set_shapes(&mut self, shapes: Vec<Shape>) {
        if shapes == self.shapes {
            return;
        }
        self.dirty = true;
        let same_form = shapes.len() == self.shapes.len()
            && shapes.iter().zip(&self.shapes).all(|(a, b)| a.same_form(b));
        let Some(motion) = self.motion.filter(|_| same_form) else {
            self.moving.clear();
            self.inks.clear();
            self.shapes = shapes;
            return;
        };
        let now = tilo_ui_base::motion::frame_now();
        let source = tilo_ui_base::motion::recent_input(now).unwrap_or(MotionSource::Pointer);
        let timing = Reading::CHANGE.timing(Direction::Enter, self.feel.over(motion), source);
        if timing.is_instant() {
            self.moving.clear();
            self.inks.clear();
            self.shapes = shapes;
            return;
        }
        for (index, (before, after)) in self.shapes.iter().zip(&shapes).enumerate() {
            let stroke = |shape: &Shape| shape.stroke().map(|(ink, _)| ink);
            for (part, old, new) in [
                (PaintPart::Fill, before.fill(), after.fill()),
                (PaintPart::Stroke, stroke(before), stroke(after)),
            ] {
                if old == new {
                    continue;
                }
                let key = (index, part);
                if let (Some(from), Some(to)) = (old, new) {
                    let change = self.inks.entry(key).or_insert(InkChange {
                        from,
                        to,
                        at: now,
                        timing,
                        colour: None,
                    });
                    change.to = to;
                    change.at = now;
                    change.timing = timing;
                } else {
                    self.inks.remove(&key);
                }
            }
        }
        if self.moving.is_empty() {
            let mut at = Vec::new();
            for shape in &self.shapes {
                shape.numbers(&mut at);
            }
            self.moving = at.into_iter().map(MotionValue::new).collect();
        }
        let mut to = Vec::new();
        for shape in &shapes {
            shape.numbers(&mut to);
        }
        for (number, target) in self.moving.iter_mut().zip(to) {
            number.set(target, timing, now);
        }
        self.shapes = shapes;
    }

    /// Whether a number is still on its way to the latest reading.
    fn is_moving(&self, now: tilo_clock::time::Instant) -> bool {
        self.moving.iter().any(|number| number.is_moving(now))
    }

    /// The shapes as drawn at `now`: on their way while a reading moves, else as they are.
    #[doc(hidden)]
    #[must_use]
    pub fn drawn_at(&self, now: tilo_clock::time::Instant) -> Vec<Shape> {
        self.shapes_at(now).unwrap_or_else(|| self.shapes.clone())
    }

    fn shapes_at(&self, now: tilo_clock::time::Instant) -> Option<Vec<Shape>> {
        if !self.is_moving(now) {
            return None;
        }
        let mut numbers = self.moving.iter().map(|number| number.get(now));
        let mut shown = self.shapes.clone();
        for shape in &mut shown {
            shape.take_numbers(&mut numbers);
        }
        Some(shown)
    }

    /// Tell the view which shape the pointer is over now, when that changed.
    fn hover(&mut self, index: Option<usize>) {
        if index == self.hovered {
            return;
        }
        self.hovered = index;
        if let Some(hover) = self.on_hover.as_mut() {
            hover(index);
        }
    }

    /// Paint `shapes` into `bounds` with `theme`, and say where each text was set.
    pub fn paint(
        scene: &mut Scene,
        transform: Affine,
        bounds: Rect,
        shapes: &[Shape],
        theme: &Theme,
        text_renderer: &mut TextRenderer,
    ) -> Vec<Option<Rect>> {
        Self::paint_with(
            scene,
            transform,
            bounds,
            shapes,
            theme,
            text_renderer,
            |_, _, ink| ink.colour(theme),
        )
    }

    fn paint_with(
        scene: &mut Scene,
        transform: Affine,
        bounds: Rect,
        shapes: &[Shape],
        theme: &Theme,
        text_renderer: &mut TextRenderer,
        mut colour_of: impl FnMut(usize, PaintPart, Ink) -> Color,
    ) -> Vec<Option<Rect>> {
        shapes
            .iter()
            .enumerate()
            .map(|(index, shape)| {
                if let Shape::Picture { x, y, w, h, src } = shape {
                    let at = |x: f64, y: f64| {
                        Point::new(
                            bounds.x0 + x * bounds.width(),
                            bounds.y0 + y * bounds.height(),
                        )
                    };
                    let dest = Rect::from_points(at(*x, *y), at(x + w, y + h));
                    if dest.width() <= 0.0 || dest.height() <= 0.0 {
                        return None;
                    }
                    let picture = tilo_ui::widget::PictureSource { src: src.clone() };
                    let image = tilo_ui::pictures::Pictures::window().get(&picture)?;
                    let (iw, ih) = (f64::from(image.width), f64::from(image.height));
                    if iw <= 0.0 || ih <= 0.0 {
                        return None;
                    }
                    let scale = (dest.width() / iw).max(dest.height() / ih);
                    let (dw, dh) = (iw * scale, ih * scale);
                    let brush = Affine::translate((
                        dest.x0 + (dest.width() - dw) * 0.5,
                        dest.y0 + (dest.height() - dh) * 0.5,
                    )) * Affine::scale_non_uniform(scale, scale);
                    scene.push_layer(
                        Fill::NonZero,
                        vello::peniko::BlendMode::default(),
                        1.0,
                        transform,
                        &dest,
                    );
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        &ImageBrush::new(image),
                        Some(brush),
                        &dest,
                    );
                    scene.pop_layer();
                    return None;
                }
                if let Shape::Text {
                    x,
                    y,
                    text,
                    role,
                    ink,
                    anchor,
                    strong,
                } = shape
                {
                    let mut style = theme.text(*role);
                    if *strong {
                        style = style.strong();
                    }
                    let (width, height) = text_renderer.measure_style(text, None, &style);
                    let (width, height) = (f64::from(width), f64::from(height));
                    let px = bounds.x0 + x * bounds.width();
                    let left = match anchor {
                        Anchor::Start => px,
                        Anchor::Middle => px - width / 2.0,
                        Anchor::End => px - width,
                    };
                    let top = bounds.y0 + y * bounds.height() - height / 2.0;
                    text_renderer.draw_style(
                        scene,
                        text,
                        ink.colour(theme),
                        transform.pre_translate((left, top).into()),
                        None,
                        &style,
                    );
                    return Some(Rect::new(left, top, left + width, top + height));
                }
                if let Shape::Label {
                    x,
                    y,
                    text,
                    colour,
                    size,
                    anchor,
                    strong,
                    italic,
                    wrap,
                } = shape
                {
                    let ink = tilo_ui::color::parse_hex(colour)?;
                    let mut style = theme.text(TextRole::Body);
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "a text's size in a drawing, well inside f32"
                    )]
                    let size_px = (size * bounds.height()) as f32;
                    style.size = size_px;
                    style.line_height = size_px * 1.2;
                    if *strong {
                        style = style.strong();
                    }
                    if *italic {
                        style = style.with_italic(true);
                    }
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "a text's column in a drawing, well inside f32"
                    )]
                    let max_width = (*wrap > 0.0).then(|| (wrap * bounds.width()) as f32);
                    let (width, height) = text_renderer.measure_style(text, max_width, &style);
                    let (width, height) = (f64::from(width), f64::from(height));
                    let px = bounds.x0 + x * bounds.width();
                    let left = match anchor {
                        Anchor::Start => px,
                        Anchor::Middle => px - width / 2.0,
                        Anchor::End => px - width,
                    };
                    let top = bounds.y0 + y * bounds.height() - height / 2.0;
                    text_renderer.draw_style(
                        scene,
                        text,
                        ink,
                        transform.pre_translate((left, top).into()),
                        max_width,
                        &style,
                    );
                    return Some(Rect::new(left, top, left + width, top + height));
                }
                // A surface draws its cells itself: one shape whose geometry is a flat buffer,
                // each cell filled in the light its own face turns to, back to front.
                if let Shape::Mesh { cells, fill } = shape {
                    let at = |x: f64, y: f64| {
                        Point::new(
                            bounds.x0 + x * bounds.width(),
                            bounds.y0 + y * bounds.height(),
                        )
                    };
                    let colour = fill.colour(theme);
                    for cell in cells.chunks_exact(9) {
                        let mut path = BezPath::new();
                        let mut edge = cell[..8].chunks_exact(2).map(|p| at(p[0], p[1]));
                        let Some(first) = edge.next() else { continue };
                        path.move_to(first);
                        for corner in edge {
                            path.line_to(corner);
                        }
                        path.close_path();
                        scene.fill(
                            Fill::NonZero,
                            transform,
                            shaded(colour, Some(cell[8])),
                            None,
                            &path,
                        );
                    }
                    return None;
                }
                // A transparent hit region needs no paint geometry.
                if matches!(
                    shape,
                    Shape::Rect {
                        fill: None,
                        stroke: None,
                        ..
                    }
                ) {
                    return None;
                }
                let path = match shape.lowered(bounds)? {
                    Lowered::Box(rect) => rect.to_path(0.1),
                    Lowered::Area(path) | Lowered::Outline(path) => path,
                };
                match shape {
                    Shape::Area {
                        colour,
                        stroke_colour,
                        stroke_width,
                        ..
                    }
                    | Shape::Oval {
                        colour,
                        stroke_colour,
                        stroke_width,
                        ..
                    } => {
                        if let Some(colour) = tilo_ui::color::parse_hex(colour) {
                            scene.fill(Fill::NonZero, transform, colour, None, &path);
                        }
                        paint_own_stroke(
                            scene,
                            transform,
                            bounds,
                            &path,
                            stroke_colour,
                            *stroke_width,
                        );
                        return None;
                    }
                    Shape::Stroke { colour, width, .. } => {
                        if let Some(colour) = tilo_ui::color::parse_hex(colour) {
                            let width = (width * bounds.width().min(bounds.height())).max(0.5);
                            let stroke = Stroke::new(width)
                                .with_caps(vello::kurbo::Cap::Round)
                                .with_join(vello::kurbo::Join::Round);
                            scene.stroke(&stroke, transform, colour, None, &path);
                        }
                        return None;
                    }
                    _ => {}
                }
                if let Some(ink) = shape.fill() {
                    let colour = shaded(colour_of(index, PaintPart::Fill, ink), shape.shaded_by());
                    if shape.washed() {
                        let top = path.bounding_box();
                        let wash = Gradient::new_linear(
                            Point::new(top.x0, top.y0),
                            Point::new(top.x0, bounds.y1),
                        )
                        .with_stops([
                            (0.0_f32, colour.multiply_alpha(0.35)),
                            (1.0_f32, colour.multiply_alpha(0.0)),
                        ]);
                        let area = washed_area(&path, shape, bounds);
                        scene.fill(Fill::NonZero, transform, &wash, None, &area);
                    } else {
                        scene.fill(Fill::NonZero, transform, colour, None, &path);
                    }
                }
                if let Some((ink, weight)) = shape.stroke() {
                    let stroke = Stroke::new(weight.width(theme))
                        .with_caps(vello::kurbo::Cap::Round)
                        .with_join(vello::kurbo::Join::Round);
                    scene.stroke(
                        &stroke,
                        transform,
                        colour_of(index, PaintPart::Stroke, ink),
                        None,
                        &path,
                    );
                }
                None
            })
            .collect()
    }
}

impl Drawing {
    fn resize_side(&self) -> Option<TooltipSide> {
        match self.cursor {
            Some(Cursor::ResizeHorizontal) => Some(TooltipSide::Beside),
            Some(Cursor::ResizeVertical) => Some(TooltipSide::Below),
            _ => None,
        }
    }

    /// The point as a fraction of the drawing's box: how shapes are placed, so a gesture reads
    /// plainly against them.
    fn fraction(rect: Rect, point: Point) -> (f64, f64) {
        let width = rect.width().max(1.0);
        let height = rect.height().max(1.0);
        ((point.x - rect.x0) / width, (point.y - rect.y0) / height)
    }

    /// The gesture `event` makes on the drawing, when the pointer is over it: a pointer's move, a
    /// drag from press to release, a wheel turn, a pinch. Answers whether it is one this drawing
    /// takes, so a window can stop the event there instead of scrolling or panning under it.
    pub(crate) fn gesture(&mut self, event: &WindowEvent, scale_factor: f64) -> bool {
        if matches!(
            event,
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false)
        ) {
            self.hover(None);
        }
        if self.drag.held.is_some()
            && let Some(cancel) = self.on_drag_cancel.as_mut()
            && (matches!(event, WindowEvent::Focused(false))
                || matches!(event, WindowEvent::KeyboardInput {event,..} if event.state == ElementState::Pressed && event.logical_key == winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)))
        {
            self.drag.held = None;
            self.dirty |= self.drag.caption.is_some();
            cancel();
            return true;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.drag.cursor = Point::new(position.x / scale_factor, position.y / scale_factor);
                let (x, y) = Self::fraction(self.rect, self.drag.cursor);
                if self.rect.contains(self.drag.cursor)
                    && let Some(pointer) = self.on_pointer.as_mut()
                {
                    pointer(x, y);
                }
                // Captured moves end here, before handle_event sees them. Keep the
                // shape under the pointer current even when a drag leaves the box.
                if self.on_hover.is_some() {
                    let under = if self.rect.contains(self.drag.cursor) {
                        self.shape_at(self.drag.cursor, 1.0)
                    } else {
                        None
                    };
                    self.hover(under);
                }
                // A pan goes on where the pointer goes, and a drag with it, past the drawing's
                // edge as well: what it moves follows the hand.
                if self.panning {
                    if let Some(pan) = self.on_pan_at.as_mut() {
                        pan(x, y);
                    }
                    return true;
                }
                if let Some(bounds) = self.drag.held {
                    let (x, y) = Self::fraction(bounds, self.drag.cursor);
                    if let Some(drag) = self.on_drag.as_mut() {
                        drag(x, y);
                    }
                    if let Some(drag_at) = self.on_drag_at.as_mut() {
                        drag_at(x, y);
                    }
                    if let Some(pressure) = tilo_ui_base::pen::current().map(|pen| pen.pressure)
                        && let Some(pen) = self.on_pen.as_mut()
                    {
                        pen(pressure);
                    }
                    return true;
                }
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } if self.rect.contains(self.drag.cursor) => {
                // A preview inside a card must leave both halves of the click
                // to the card. Holding a passive drawing swallows the release.
                if self.on_press.is_none()
                    && self.on_press_at.is_none()
                    && self.on_drag_start.is_none()
                    && self.on_drag.is_none()
                    && self.on_drag_at.is_none()
                    && self.on_drag_end.is_none()
                    && self.on_drag_cancel.is_none()
                    && self.on_release_at.is_none()
                    && self.on_pen.is_none()
                {
                    return false;
                }
                self.drag.held = Some(self.rect);
                self.dirty |= self.resize_side().is_some();
                let (x, y) = Self::fraction(self.rect, self.drag.cursor);
                if let Some(pressure) = tilo_ui_base::pen::current().map(|pen| pen.pressure)
                    && let Some(pen) = self.on_pen.as_mut()
                {
                    pen(pressure);
                }
                if let Some(start) = self.on_drag_start.as_mut() {
                    start(x, y);
                }
                if let Some(press_at) = self.on_press_at.as_mut() {
                    press_at(x, y);
                }
                // A press is also the shape under the pointer's: what `press` reports.
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Middle,
                ..
            } if self.rect.contains(self.drag.cursor) => {
                if self.on_pan_start.is_none()
                    && self.on_pan_at.is_none()
                    && self.on_pan_end.is_none()
                {
                    return false;
                }
                self.panning = true;
                let (x, y) = Self::fraction(self.rect, self.drag.cursor);
                if let Some(start) = self.on_pan_start.as_mut() {
                    start(x, y);
                }
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Middle,
                ..
            } => {
                if !self.panning {
                    return false;
                }
                self.panning = false;
                let (x, y) = Self::fraction(self.rect, self.drag.cursor);
                if let Some(end) = self.on_pan_end.as_mut() {
                    end(x, y);
                }
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let Some(bounds) = self.drag.held.take() else {
                    return false;
                };
                let (x, y) = Self::fraction(bounds, self.drag.cursor);
                self.dirty |= self.drag.caption.is_some();
                if let Some(end) = self.on_drag_end.as_mut() {
                    end(x, y);
                }
                if let Some(release_at) = self.on_release_at.as_mut() {
                    release_at(x, y);
                }
                true
            }
            WindowEvent::MouseWheel { delta, .. } if self.rect.contains(self.drag.cursor) => {
                let (across, down) = match delta {
                    winit::event::MouseScrollDelta::LineDelta(x, y) => {
                        (f64::from(*x) * WHEEL_LINE, f64::from(*y) * WHEEL_LINE)
                    }
                    winit::event::MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
                };
                let Some(wheel) = self.on_wheel.as_mut() else {
                    return false;
                };
                wheel(across, down);
                true
            }
            WindowEvent::PinchGesture { delta, .. } if self.rect.contains(self.drag.cursor) => {
                let Some(pinch) = self.on_pinch.as_mut() else {
                    return false;
                };
                pinch(1.0 + *delta);
                true
            }
            _ => false,
        }
    }
}

impl Widget for Drawing {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        if let Some(key) = &self.drag.key
            && self.drag.held.is_none()
            && let Some(HeldPointer(cursor, bounds, caption)) = tilo_ui_base::motion::take_kept(key)
        {
            self.drag.cursor = cursor;
            self.drag.held = Some(bounds);
            self.drag.caption = caption;
        }
        self.layout_dirty = false;
        let style = Style {
            size: self.layout_size(),
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    // A size change can reuse this leaf. Update its dimensions before
    // the parent measures the row, retaining the parent's other styles.
    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        _text: &mut TextRenderer,
    ) {
        if !self.layout_dirty {
            return;
        }
        let size = self.layout_size();
        if let Ok(style) = taffy.style(node)
            && style.size != size
        {
            let mut style = style.clone();
            style.size = size;
            let _ = taffy.set_style(node, style);
        }
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn apply_layout(&mut self, tree: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(tree, node, origin);
        // Switching between touch and pointer input can reflow the view
        // after the move was delivered to the previous bounds. Withdraw
        // a stranded highlight without synthesizing entry into another
        // shape or interrupting a captured drag.
        if self.hovered.is_some()
            && self.drag.held.is_none()
            && self.rect != rect
            && !rect.contains(self.drag.cursor)
        {
            self.hover(None);
        }
        self.rect = rect;
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, running, mut env) = ctx.parts();
        let now = tilo_ui_base::motion::frame_now();
        let theme = self.theme.as_ref().unwrap_or(running);
        // Move the miniature as a whole, including its clip. Input geometry and
        // the rest of the card stay put, even when the sample has its own theme.
        let transform = if env.preview_lift > 0.0 && self.meaning == Meaning::Decoration {
            transform.pre_translate((0.0, -env.preview_lift).into())
        } else {
            transform
        };
        let motion = theme.motion();
        if motion.reduced() {
            self.moving.clear();
        }
        let moved = self.shapes_at(now);
        if moved.is_none() {
            self.moving.clear();
        }
        if motion.reduced()
            || theme.colors_are_forced()
            || theme.tokens.colors.palette.high_contrast
        {
            self.inks.clear();
        }
        let shapes = moved.as_deref().unwrap_or(&self.shapes);
        // A drawing that clips its shapes keeps what a view puts past its box (a picture zoomed
        // into it) inside it, so nothing paints over what stands beside it.
        if let Some(radius) = self.clip {
            let clip = RoundedRect::from_rect(self.rect, radius.max(0.0));
            scene.push_layer(
                Fill::NonZero,
                vello::peniko::BlendMode::default(),
                1.0,
                transform,
                &clip,
            );
        }
        let text_boxes = if self.inks.is_empty() {
            Self::paint(scene, transform, self.rect, shapes, theme, text_renderer)
        } else {
            let inks = &mut self.inks;
            let boxes = Self::paint_with(
                scene,
                transform,
                self.rect,
                shapes,
                theme,
                text_renderer,
                |index, part, ink| {
                    inks.get_mut(&(index, part))
                        .and_then(|change| change.sample(theme, now))
                        .unwrap_or_else(|| ink.colour(theme))
                },
            );
            inks.retain(|_, change| change.colour.is_some_and(|colour| colour.is_moving(now)));
            boxes
        };
        if self.clip.is_some() {
            scene.pop_layer();
        }
        self.motion = Some(motion);
        self.text_boxes = text_boxes;
    }

    fn tooltip(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.resize_side()?;
        if self.drag.held.is_some() {
            return None;
        }
        self.label.as_deref().map(std::borrow::Cow::Borrowed)
    }

    fn tooltip_side(&self) -> TooltipSide {
        self.resize_side().unwrap_or_default()
    }

    fn draw_overlay(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        use tilo_ui::widget::tooltip::{chip_paint_bounds, draw_chip, hover_chip_rect_on};

        if self.drag.caption.is_none() && self.drag.held.is_none() {
            return;
        }
        let (scene, transform, text, theme, env) = ctx.parts();
        let Some(viewport) = env.viewport else { return };
        if let Some(side) = self.resize_side()
            && let Some(bounds) = self.drag.held
            && let Some(label) = self.label.as_deref().filter(|s| !s.is_empty())
        {
            // The grip is inset from the edge of its surface. Keep the
            // value clear of both the surface and the moving pointer.
            let pad = f64::from(theme.tokens.spacing.s4);
            // During capture the surface can grow past its handle. Let
            // the pointer carry the same clearance along the resize axis.
            let mut anchor = self.rect;
            let pointer = self.drag.cursor;
            if side.beside() {
                let half = bounds.width() / 2.0;
                anchor.x0 = anchor.x0.min(pointer.x - half);
                anchor.x1 = anchor.x1.max(pointer.x + half);
            } else {
                let half = bounds.height() / 2.0;
                anchor.y0 = anchor.y0.min(pointer.y - half);
                anchor.y1 = anchor.y1.max(pointer.y + half);
            }
            let anchor = anchor.inflate(pad, pad);
            let rect = hover_chip_rect_on(text, theme, (anchor, side), label, viewport);
            let caption = self.drag.caption.get_or_insert_with(|| {
                Box::new(ResizeCaption {
                    label: String::new(),
                    rect,
                    anchor: anchor.center(),
                    appear: Appearing::closed(),
                })
            });
            label.clone_into(&mut caption.label);
            caption.rect = rect;
            caption.anchor = anchor.center();
            caption.appear.follow(true, theme.motion());
        } else if let Some(caption) = &mut self.drag.caption {
            caption.appear.follow(false, theme.motion());
            if !caption.appear.is_drawn() {
                self.drag.caption = None;
            }
        }
        if let Some(caption) = &self.drag.caption {
            let rect = caption.rect;
            let pose = caption.appear.pose(rect, caption.anchor);
            pose.paint(
                scene,
                transform,
                chip_paint_bounds(rect, theme),
                |scene, placement| {
                    draw_chip(scene, placement, text, theme, rect, &caption.label);
                },
            );
        }
    }

    fn needs_redraw(&self) -> bool {
        // Paint the exact end state once even when the clock has advanced
        // beyond the spring's deadline since the previous frame.
        self.dirty || !self.inks.is_empty() || !self.moving.is_empty()
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
    }

    /// Frames only while a reading moves: a drawing at rest asks for none.
    fn needs_animation_frame(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.is_moving(now)
            || self
                .drag
                .caption
                .as_ref()
                .is_some_and(|c| c.appear.is_moving())
            || self
                .inks
                .values()
                .any(|change| change.colour.is_some_and(|colour| colour.is_moving(now)))
    }

    fn wants_pointer_capture(&self) -> bool {
        self.drag.held.is_some()
            && (self.on_drag.is_some()
                || self.on_drag_end.is_some()
                || self.on_drag_at.is_some()
                || self.on_release_at.is_some())
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        if self.gesture(event, ctx.scale_factor) {
            // A drag, a wheel or a pinch over the drawing is the drawing's: the window under it
            // must not scroll or pan as well.
            *ctx.handled = true;
            return;
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && self.on_press.is_some()
            && self.rect.contains(self.drag.cursor)
            && let Some(index) = self.shape_at(self.drag.cursor, 1.0)
            && let Some(press) = self.on_press.as_mut()
        {
            press(index);
            *ctx.handled = true;
        }
    }

    fn name(&self) -> &'static str {
        "Drawing"
    }

    fn cursor_shape(&self, point: Point) -> Option<winit::window::CursorIcon> {
        if !self.rect.contains(point) {
            return None;
        }
        self.cursor.map(tilo_ui_base::widget::Cursor::icon)
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let node = match self.meaning {
            Meaning::Progress => AccessNode::new(Role::ProgressBar)
                .with_optional_name(self.label.clone())
                .with_optional_value(self.value.map(percent)),
            Meaning::Chart | Meaning::Picture => {
                AccessNode::new(Role::Image).with_optional_name(self.label.clone())
            }
            Meaning::Decoration => return None,
        };
        // Why it cannot be pressed now, if it says: read beside its name, never instead.
        Some(match &self.description {
            Some(why) => node.with_description(why.clone()),
            None => node,
        })
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO || self.layout_dirty
    }
}

/// Stroke `path` in a colour of the shape's own, `width` a fraction of the drawing's shorter side.
fn paint_own_stroke(
    scene: &mut Scene,
    transform: Affine,
    bounds: Rect,
    path: &BezPath,
    colour: &str,
    width: f64,
) {
    let Some(colour) = tilo_ui::color::parse_hex(colour) else {
        return;
    };
    if width <= 0.0 {
        return;
    }
    let stroke = Stroke::new((width * bounds.width().min(bounds.height())).max(0.5))
        .with_caps(vello::kurbo::Cap::Round)
        .with_join(vello::kurbo::Join::Round);
    scene.stroke(&stroke, transform, colour, None, path);
}

/// What a washed path fills: a closed path itself, and under an open one the area down to the
/// drawing's foot, so a trend's line and its wash are one shape and the line keeps its curve.
/// `colour` with `shade` of its light: each channel scaled, `1.0` the colour itself and `0.0`
/// black. A surface's cell is its ink lit by the angle it turns to the light.
fn shaded(colour: Color, shade: Option<f64>) -> Color {
    let Some(shade) = shade.map(|shade| shade.clamp(0.0, 1.0)) else {
        return colour;
    };
    let channel = |c: u8| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a channel and a 0..=1 shade make 0.0..=255.99, which narrows to u8 exactly"
        )]
        let lit = (f64::from(c) * shade).round() as u8;
        lit
    };
    let [r, g, b] = to_rgb8(colour);
    Color::from_rgba8(channel(r), channel(g), channel(b), colour.a())
}

fn washed_area(path: &BezPath, shape: &Shape, bounds: Rect) -> BezPath {
    if matches!(shape, Shape::Path { closed: true, .. }) {
        return path.clone();
    }
    let (Some(first), Some(last)) = (path.elements().first(), path.elements().last()) else {
        return path.clone();
    };
    let (Some(start), Some(end)) = (first.end_point(), last.end_point()) else {
        return path.clone();
    };
    let mut area = path.clone();
    area.line_to(Point::new(end.x, bounds.y1));
    area.line_to(Point::new(start.x, bounds.y1));
    area.close_path();
    area
}

/// A progress fraction as it is announced: `0.6` is "60%".
fn percent(value: f64) -> String {
    format!("{:.0}%", (value.clamp(0.0, 1.0) * 100.0).round())
}

mod drawing_component;
pub use drawing_component::{DrawingProps, shape_description};

#[cfg(test)]
mod tests;
