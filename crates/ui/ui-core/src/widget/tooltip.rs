//! `Tooltip` primitive — a small label revealed after a short hover delay.
use taffy::{NodeId, Size, Style, TaffyTree};
use tilo_process_services::time::{Duration, Instant};
use tilo_ui_base::motion::{ControlChange, MotionValue, frame_now};
use tilo_ui_base::num::f32_of_f64;
use vello::Scene;
use vello::kurbo::{Affine, BezPath, Point, Rect, Stroke, Vec2};
use winit::event::WindowEvent;

use tilo_ui_base::text_render::ParagraphAlign;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::TooltipSide;
use tilo_ui_controls::widget::floating_surface::PopoverSide;

// Once a hint is open, crossing a narrow gap to its neighbour should
// feel like reading along the strip. No timer runs while in the gap.
const CROSSING: Duration = Duration::from_millis(220);

fn neighbouring(a: Rect, b: Rect) -> bool {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1);
    let reach = a.width().min(a.height()).min(b.width()).min(b.height()) * 0.5;
    (dx < 0.0 && dy <= reach) || (dy < 0.0 && dx <= reach)
}

fn same_control(a: Rect, b: Rect) -> bool {
    a == b || a.contains(b.center()) || b.contains(a.center())
}

pub const HOVER_DWELL: Duration = Duration::from_millis(500);

/// A tooltip chip's spacing, every value a token (HIG 7b): the label
/// stands `s2` in from the chip's sides and `s1` from its top and bottom,
/// the chip hangs `s1` off its control (the tight relationship of a label
/// and the thing it names), stays the floating Panel margin
/// ([`super::floating_surface::viewport_margin`]) inside the window and is
/// never wider than a utility Panel, so a long hint wraps instead of
/// running off the window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ChipMetrics {
    role: TextRole,
    pad_x: f64,
    pad_y: f64,
    gap: f64,
    margin: f64,
    max_w: f64,
}

impl ChipMetrics {
    fn dock(theme: &Theme) -> Self {
        let spacing = theme.tokens.spacing;
        Self {
            role: TextRole::Label,
            pad_x: f64::from(spacing.s3),
            pad_y: f64::from(spacing.s3) / 2.0,
            gap: f64::from(spacing.s3),
            ..Self::of(theme)
        }
    }

    fn of(theme: &Theme) -> Self {
        let spacing = &theme.tokens.spacing;
        Self {
            role: TextRole::Caption,
            pad_x: f64::from(spacing.s2),
            pad_y: f64::from(spacing.s1),
            gap: f64::from(spacing.rhythm.tight),
            margin: tilo_ui_controls::widget::floating_surface::viewport_margin(theme),
            max_w: f64::from(theme.tokens.metrics.panel_width_utility),
        }
    }
}

pub fn chip_reach_above(theme: &Theme) -> f64 {
    let m = ChipMetrics::of(theme);
    let line = f64::from(theme.text(TextRole::Caption).line_height_px());
    (m.gap + line + 2.0 * m.pad_y + m.margin).ceil()
}

pub fn chip_size(label: &str, text_renderer: &mut TextRenderer, theme: &Theme) -> (f64, f64) {
    let m = ChipMetrics::of(theme);
    chip_size_with_width(label, text_renderer, theme, m.max_w, m)
}

pub fn chip_size_in_viewport(
    label: &str,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    viewport: Rect,
) -> (f64, f64) {
    let m = ChipMetrics::of(theme);
    let width = (viewport.width() - 2.0 * m.margin).clamp(0.0, m.max_w);
    fit_size(
        &m,
        chip_size_with_width(label, text_renderer, theme, width, m),
        viewport,
    )
}

fn chip_size_with_width(
    label: &str,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    width: f64,
    m: ChipMetrics,
) -> (f64, f64) {
    let content_width = f32_of_f64((width - 2.0 * m.pad_x).max(0.0));
    let (tw, th) = text_renderer.measure_style(label, Some(content_width), &theme.text(m.role));
    let w = (f64::from(tw) + 2.0 * m.pad_x).min(width);
    let h = f64::from(th) + 2.0 * m.pad_y;
    (w, h)
}

fn fit_size(m: &ChipMetrics, size: (f64, f64), viewport: Rect) -> (f64, f64) {
    (
        size.0.min((viewport.width() - 2.0 * m.margin).max(0.0)),
        size.1.min((viewport.height() - 2.0 * m.margin).max(0.0)),
    )
}

pub fn chip_rect_on(
    theme: &Theme,
    side: TooltipSide,
    anchor: Rect,
    size: (f64, f64),
    viewport: Rect,
) -> Rect {
    let metrics = if side.is_dock() {
        let mut m = ChipMetrics::dock(theme);
        // Keep the caption on the workspace side as a tile rises. In a
        // shallow window the usual air above and below it may not fit.
        let spare = match side {
            TooltipSide::DockAbove => anchor.y0 - viewport.y0 - size.1,
            TooltipSide::DockBelow => viewport.y1 - anchor.y1 - size.1,
            _ => f64::INFINITY,
        };
        if spare >= f64::from(theme.tokens.spacing.s1) && spare < m.gap + m.margin {
            m.gap = m.gap.min((spare * 0.75).ceil());
            m.margin = m.margin.min(spare - m.gap);
        }
        m
    } else {
        ChipMetrics::of(theme)
    };
    let preferred = match side {
        TooltipSide::Below | TooltipSide::DockBelow => PopoverSide::Below,
        TooltipSide::Beside | TooltipSide::DockRight => PopoverSide::Right,
        TooltipSide::DockAbove => PopoverSide::Above,
        TooltipSide::DockLeft => PopoverSide::Left,
    };
    place_chip(&metrics, anchor, size, viewport, preferred)
}

/// Preferred placement is centred just below the anchor; flips above when
/// it would spill past the bottom edge and there is more height above.
/// Clamped horizontally too, so a control at the far edge gets a chip that
/// hugs it instead of painting off-screen.
pub fn chip_rect(theme: &Theme, anchor: Rect, size: (f64, f64), viewport: Rect) -> Rect {
    place_chip(
        &ChipMetrics::of(theme),
        anchor,
        size,
        viewport,
        PopoverSide::Below,
    )
}

fn place_chip(
    m: &ChipMetrics,
    anchor: Rect,
    size: (f64, f64),
    viewport: Rect,
    side: PopoverSide,
) -> Rect {
    let (w, h) = fit_size(m, size, viewport);
    let spare = viewport.inset(-m.margin);
    let (rect, _) = tilo_ui_controls::widget::floating_surface::place_aligned(
        anchor,
        (w, h),
        side,
        tilo_ui_controls::widget::floating_surface::PanelAlign::Centre,
        m.gap,
        spare,
    );
    let x0 = rect.x0.min(spare.x1 - w).max(spare.x0);
    let y0 = rect.y0.min(spare.y1 - h).max(spare.y0);
    Rect::new(x0, y0, x0 + w, y0 + h)
}

/// The floating material every floating surface is made of (blurred where
/// the renderer runs the backdrop pass, the opaque panel ground otherwise),
/// with the panel edge, at the control radius: a tooltip is a small
/// floating Panel, not a card.
pub fn draw_chip(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    rect: Rect,
    label: &str,
) {
    draw_chip_marked(
        scene,
        transform,
        text_renderer,
        theme,
        (rect, chip_panel(rect, transform)),
        (label, None),
        None,
    );
}

// Follow the face even when the label is clamped at a screen corner.
// Pick the actual edge after placement, including a flipped panel.
fn dock_tip(scene: &mut Scene, transform: Affine, rect: Rect, anchor: Rect, theme: &Theme) {
    let center = anchor.center();
    // Omit the pointer when its point would land on the focus ring.
    let clearance = (anchor.y0 - rect.y1)
        .max(rect.y0 - anchor.y1)
        .max(anchor.x0 - rect.x1)
        .max(rect.x0 - anchor.x1);
    if clearance < f64::from(theme.tokens.spacing.s3) {
        return;
    }
    let (vertical, sign, edge) = if rect.y1 <= anchor.y0 {
        (true, 1.0, rect.y1)
    } else if rect.y0 >= anchor.y1 {
        (true, -1.0, rect.y0)
    } else if rect.x1 <= anchor.x0 {
        (false, 1.0, rect.x1)
    } else if rect.x0 >= anchor.x1 {
        (false, -1.0, rect.x0)
    } else {
        return;
    };
    let (start, end, at) = if vertical {
        (rect.x0, rect.x1, center.x)
    } else {
        (rect.y0, rect.y1, center.y)
    };
    let half = f64::from(theme.tokens.spacing.s3) / 2.0;
    let inset = f64::from(theme.tokens.radii.control) + half;
    if end - start < 2.0 * inset || half <= 0.0 {
        return;
    }
    let mid = at.clamp(start + inset, end - inset);
    let point = |x: f64, y: f64| {
        let along = mid + x * half;
        let out = edge + y * half * sign;
        if vertical {
            Point::new(along, out)
        } else {
            Point::new(out, along)
        }
    };
    let mut tip = BezPath::new();
    tip.move_to(point(-1.0, 0.0));
    tip.line_to(point(-0.25, 0.75));
    tip.quad_to(point(0.0, 1.0), point(0.25, 0.75));
    tip.line_to(point(1.0, 0.0));
    let mut fill = tip.clone();
    fill.line_to(point(1.0, -0.3));
    fill.line_to(point(-1.0, -0.3));
    fill.close_path();
    scene.fill(
        vello::peniko::Fill::NonZero,
        transform,
        tilo_ui_base::chrome::panel_ground(theme),
        None,
        &fill,
    );
    scene.stroke(
        &Stroke::new(1.0),
        transform,
        tilo_ui_base::chrome::panel_border(theme),
        None,
        &tip,
    );
}

fn mark_span(theme: &Theme) -> (f64, f64) {
    let rhythm = theme.tokens.spacing.rhythm;
    (f64::from(rhythm.related), f64::from(rhythm.tight))
}

// Align the resting panel before applying the entrance or exit pose.
// Keep the original text measure so a fraction of a pixel cannot wrap
// the last word. Rotated or skewed panels have no axis-aligned grid.
fn chip_panel(rect: Rect, transform: Affine) -> Rect {
    let [sx, b, c, sy, tx, ty] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 || sx == 0.0 || sy == 0.0 {
        return rect;
    }
    let x = |v: f64| ((v * sx + tx).round() - tx) / sx;
    let y = |v: f64| ((v * sy + ty).round() - ty) / sy;
    Rect::new(x(rect.x0), y(rect.y0), x(rect.x1), y(rect.y1))
}

fn draw_chip_marked(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    (rect, panel): (Rect, Rect),
    (label, mark): (&str, Option<vello::peniko::Color>),
    dock: Option<(Rect, Vec2)>,
) {
    let radius = f64::from(theme.tokens.radii.control);

    tilo_ui_base::surface::shadow(
        scene,
        transform,
        rect,
        radius,
        &theme.tokens.elevation.floating,
    );

    tilo_ui_base::surface::panel_unsnapped(scene, transform, panel, radius, theme);
    let on_panel = theme.on_ground(tilo_ui_base::chrome::panel_ground(theme));

    let m = if let Some((anchor, _)) = dock {
        dock_tip(scene, transform, panel, anchor, theme);
        ChipMetrics::dock(theme)
    } else {
        ChipMetrics::of(theme)
    };
    let text_style = theme.text(m.role);
    // Centre on the measured line, not the font size: the chip's box is
    // sized from the font size, so the label otherwise sits low by half the
    // face's ascent/descent difference.
    let (mark_px, mark_gap) = mark_span(theme);
    let lead = mark.map_or(0.0, |color| {
        let centre = vello::kurbo::Point::new(rect.x0 + m.pad_x + mark_px / 2.0, rect.center().y);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            color,
            None,
            &vello::kurbo::Circle::new(centre, mark_px / 2.0),
        );
        mark_px + mark_gap
    });
    let content = Rect::new(
        rect.x0 + m.pad_x + lead,
        rect.y0 + m.pad_y,
        rect.x1 - m.pad_x,
        rect.y1 - m.pad_y,
    );
    if content.width() <= 0.0 || content.height() <= 0.0 {
        return;
    }
    // Move the text and its clip together inside the padding. The panel
    // and its pointer stay exactly anchored to the current face.
    let transform = dock.map_or(transform, |(_, offset)| transform.pre_translate(offset));
    let content_width = f32_of_f64(content.width());
    let (label, detail) = match (dock, label.split_once('\n')) {
        (Some(_), Some((title, destination))) => (title, Some(destination)),
        _ => (label, None),
    };
    let (_, label_h) = text_renderer.measure_style(label, Some(content_width), &text_style);
    scene.push_layer(
        vello::peniko::Fill::NonZero,
        vello::peniko::BlendMode::default(),
        1.0,
        transform,
        &content,
    );
    let (text_style, text_y) = if let Some(detail) = detail {
        let y = content.y0 + f64::from(label_h) + f64::from(theme.tokens.spacing.s1);
        text_renderer.draw_style(
            scene,
            detail,
            on_panel.text_dim,
            transform.pre_translate((content.x0, y).into()),
            Some(content_width),
            &theme
                .text(TextRole::Caption)
                .with_align(ParagraphAlign::Center),
        );
        (text_style.with_align(ParagraphAlign::Center), content.y0)
    } else {
        (
            text_style,
            rect.y0 + (rect.height() - f64::from(label_h)) / 2.0,
        )
    };
    text_renderer.draw_style(
        scene,
        label,
        on_panel.tokens.colors.text_primary,
        transform.pre_translate((content.x0, text_y).into()),
        Some(content_width),
        &text_style,
    );
    scene.pop_layer();
}

pub fn on_screen(presence: &tilo_ui_base::presence::PresenceCtx, within: Rect) -> Rect {
    presence
        .viewport()
        .map(|screen| within.intersect(screen))
        .filter(|spare| spare.width() > 0.0 && spare.height() > 0.0)
        .unwrap_or(within)
}

pub fn draw_hover_tooltip(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: Rect,
    label: &str,
    viewport: Rect,
) {
    draw_hover_tooltip_on(
        scene,
        transform,
        text_renderer,
        theme,
        (anchor, TooltipSide::Below),
        label,
        viewport,
    );
}

pub fn draw_hover_tooltip_on(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: (Rect, TooltipSide),
    label: &str,
    viewport: Rect,
) {
    let rect = hover_chip_rect_on(text_renderer, theme, anchor, label, viewport);
    draw_chip_marked(
        scene,
        transform,
        text_renderer,
        theme,
        (rect, chip_panel(rect, transform)),
        (label, None),
        anchor.1.is_dock().then_some((anchor.0, Vec2::ZERO)),
    );
}

/// Where [`draw_person_tooltip_on`] puts a chip naming a person: its label beside the person's
/// colour mark, on `anchor`'s side, inside `viewport`.
pub fn person_tooltip_rect_on(
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: (Rect, TooltipSide),
    label: &str,
    viewport: Rect,
) -> Rect {
    let (width, height) = chip_size_in_viewport(label, text_renderer, theme, viewport);
    let (mark_px, mark_gap) = mark_span(theme);
    let size = (width + mark_px + mark_gap, height);
    chip_rect_on(theme, anchor.1, anchor.0, size, viewport)
}

pub fn draw_person_tooltip_on(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: (Rect, TooltipSide),
    (label, color): (&str, vello::peniko::Color),
    viewport: Rect,
) {
    let rect = person_tooltip_rect_on(text_renderer, theme, anchor, label, viewport);
    draw_chip_marked(
        scene,
        transform,
        text_renderer,
        theme,
        (rect, chip_panel(rect, transform)),
        (label, Some(color)),
        None,
    );
}

pub fn draw_marked_tooltip_on(
    scene: &mut Scene,
    transform: Affine,
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: (Rect, TooltipSide),
    marked: (&str, vello::peniko::Color),
    viewport: Rect,
) {
    draw_person_tooltip_on(
        scene,
        transform,
        text_renderer,
        theme,
        anchor,
        marked,
        viewport,
    );
}

pub fn hover_chip_rect_on(
    text_renderer: &mut TextRenderer,
    theme: &Theme,
    anchor: (Rect, TooltipSide),
    label: &str,
    viewport: Rect,
) -> Rect {
    let size = if anchor.1.is_dock() {
        let m = ChipMetrics::dock(theme);
        // A rail leaves less than the whole viewport to wrap the title in.
        // Measure before placement so clamping cannot cover the shortcut.
        let spare = viewport.inset(-m.margin);
        let width = if anchor.1.beside() {
            (spare.x1 - anchor.0.x1).max(anchor.0.x0 - spare.x0) - m.gap
        } else {
            spare.width()
        };
        let width = width.clamp(0.0, m.max_w);
        if let Some((title, detail)) = label.split_once('\n') {
            let (tw, th) = chip_size_with_width(title, text_renderer, theme, width, m);
            let caption = ChipMetrics {
                role: TextRole::Caption,
                pad_y: 0.,
                ..m
            };
            let (dw, dh) = chip_size_with_width(detail, text_renderer, theme, width, caption);
            (
                tw.max(dw).ceil().min(width),
                th + dh + f64::from(theme.tokens.spacing.s1),
            )
        } else {
            chip_size_with_width(label, text_renderer, theme, width, m)
        }
    } else {
        chip_size_in_viewport(label, text_renderer, theme, viewport)
    };
    chip_rect_on(theme, anchor.1, anchor.0, size, viewport)
}

/// Every pixel [`draw_chip`] can paint for a chip at `rect`: the chip, its
/// edge and snapping, and the floating shadow under it.
pub fn chip_paint_bounds(rect: Rect, theme: &Theme) -> Rect {
    // The chip snaps to whole pixels and strokes its edge on the outline:
    // two pixels cover both, antialiasing included.
    let chip = rect.inflate(2.0, 2.0);
    tilo_ui_base::surface::shadow_bounds(rect, &theme.tokens.elevation.floating)
        .map_or(chip, |shadow| shadow.union(chip))
}

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;

pub const DEFAULT_DELAY: Duration = Duration::from_millis(600);

#[tilo_ui_base::component::not_a_component(
    framework,
    "a tooltip is what a control says of itself (`Widget::tooltip`), which the window's one \
     tooltip layer (`TooltipHost`) reveals after a dwell; a view never places one"
)]
pub struct Tooltip {
    label: String,
    delay: Duration,
    /// `Some(accumulated)` while a hover is in progress, `None` when the
    /// pointer is not over the anchor.
    elapsed: Option<Duration>,
    is_visible: bool,
    rect: Rect,
    anchor: Rect,
    hover_since: Option<Instant>,
    appear: tilo_ui_base::motion::Appearing,

    dirty: bool,
    /// It takes a box only while it shows, so showing or hiding asks layout again.
    layout_dirty: bool,
}

impl std::fmt::Debug for Tooltip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tooltip")
            .field("label", &self.label)
            .field("delay", &self.delay)
            .field("elapsed", &self.elapsed)
            .field("is_visible", &self.is_visible)
            .field("rect", &self.rect)
            .field("anchor", &self.anchor)
            .field("hover_since", &self.hover_since)
            .field("appear", &self.appear)
            .field("dirty", &self.dirty)
            .field("layout_dirty", &self.layout_dirty)
            .finish()
    }
}

impl Tooltip {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            dirty: true,
            label: label.into(),
            delay: DEFAULT_DELAY,
            elapsed: None,
            is_visible: false,
            rect: Rect::ZERO,
            anchor: Rect::ZERO,
            hover_since: None,
            appear: tilo_ui_base::motion::Appearing::closed(),
            layout_dirty: true,
        }
    }

    fn set_shown(&mut self, shown: bool) {
        if self.is_visible != shown {
            self.is_visible = shown;
            self.layout_dirty = true;
        }
    }

    #[must_use]
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    #[must_use]
    pub fn with_anchor(mut self, anchor: Rect) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn set_anchor(&mut self, anchor: Rect) {
        self.dirty = true;
        self.anchor = anchor;
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn delay(&self) -> Duration {
        self.delay
    }

    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    pub fn on_hover_enter(&mut self, initial: Duration) {
        self.dirty = true;
        self.elapsed = Some(initial);
        let shown = initial >= self.delay;
        self.set_shown(shown);
    }

    pub fn on_hover_leave(&mut self) {
        self.dirty = true;
        self.elapsed = None;
        self.set_shown(false);
    }

    pub fn tick(&mut self, dt: Duration) {
        self.dirty = true;
        let Some(e) = self.elapsed.as_mut() else {
            return;
        };
        *e = e.saturating_add(dt);
        let shown = *e >= self.delay;
        self.set_shown(shown);
    }
}

const TOOLTIP_WIDTH: f64 = 220.0;
const TOOLTIP_HEIGHT: f64 = 28.0;

impl Widget for Tooltip {
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        _theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let (w, h) = if self.is_visible {
            (f32_of_f64(TOOLTIP_WIDTH), f32_of_f64(TOOLTIP_HEIGHT))
        } else {
            (0.0, 0.0)
        };
        let style = Style {
            size: Size::from_lengths(w, h),
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!(measured);

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if let Some(since) = self.hover_since
            && !self.is_visible
            && tilo_process_services::time::now().saturating_duration_since(since) >= self.delay
        {
            self.set_shown(true);
        }
        if !self.is_visible {
            self.appear.snap(false);
            return;
        }
        self.appear.follow_from(
            true,
            theme.motion(),
            tilo_ui_base::tokens::MotionSource::Pointer,
        );

        // Generous fallback so an unclamped chip still renders in bare test
        // harnesses that never push a viewport.
        let viewport = env
            .viewport
            .unwrap_or(Rect::new(0.0, 0.0, 100_000.0, 100_000.0));
        let size = chip_size_in_viewport(&self.label, text_renderer, theme, viewport);
        if self.anchor != Rect::ZERO {
            self.rect = chip_rect(theme, self.anchor, size, viewport);
        }
        let anchor = if self.anchor == Rect::ZERO {
            self.rect.center()
        } else {
            self.anchor.center()
        };
        let pose = self.appear.pose(self.rect, anchor);
        let (rect, label) = (self.rect, &self.label);
        pose.paint(
            scene,
            transform,
            chip_paint_bounds(rect, theme),
            |scene, transform| draw_chip(scene, transform, text_renderer, theme, rect, label),
        );
    }

    fn handle_event(&mut self, event: &WindowEvent, ctx: &mut tilo_ui_base::widget::EventCtx<'_>) {
        self.dirty = true;
        if self.anchor == Rect::ZERO {
            return;
        }
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let p = ctx.logical(position);
                let inside = self.anchor.contains(p);
                if inside && self.hover_since.is_none() {
                    self.on_hover_enter(Duration::ZERO);
                    self.hover_since = Some(tilo_process_services::time::now());
                } else if !inside && self.hover_since.is_some() {
                    self.on_hover_leave();
                    self.hover_since = None;
                }
            }
            WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::KeyboardInput { .. }
                if self.hover_since.is_some() =>
            {
                self.on_hover_leave();
                self.hover_since = None;
            }
            _ => {}
        }
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        self.hover_since
            .filter(|_| !self.is_visible)
            .map(|since| since.checked_add(self.delay).unwrap_or(since))
    }

    fn update(
        &mut self,
        _state: &tilo_ui_base::widget::AppModel,
        _path: &tilo_ui_base::widget::ModelPath,
    ) -> bool {
        let due = self.hover_since.is_some_and(|since| {
            !self.is_visible
                && tilo_process_services::time::now().saturating_duration_since(since) >= self.delay
        });
        if due {
            self.set_shown(true);
        }
        due
    }

    fn needs_animation_frame(&self) -> bool {
        self.appear.is_moving()
    }

    fn needs_redraw(&self) -> bool {
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
    }
    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "Tooltip"
    }

    fn accessibility_hidden(&self) -> bool {
        !self.is_visible
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        Some(
            AccessNode::new(Role::Tooltip)
                .with_name(self.label.clone())
                .with_state(AccessState {
                    hidden: self.accessibility_hidden(),
                    ..Default::default()
                }),
        )
    }
}

pub fn placed_target_at(
    widget: &dyn Widget,
    point: vello::kurbo::Point,
) -> Option<(Rect, String, TooltipSide)> {
    widget
        .tooltip_target_at(point)
        .map(|(rect, tip)| (rect, tip, widget.tooltip_side()))
}

pub fn smallest_target(
    targets: impl IntoIterator<Item = (Rect, String, TooltipSide)>,
) -> Option<(Rect, String, TooltipSide)> {
    let area = |rect: &Rect| (rect.width() * rect.height()).max(0.0);
    targets.into_iter().fold(
        None,
        |best: Option<(Rect, String, TooltipSide)>, target| match best {
            Some(best) if area(&best.0) <= area(&target.0) => Some(best),
            _ => Some(target),
        },
    )
}

#[derive(Clone, Debug)]
struct HoverTarget {
    label: String,
    anchor: Rect,
    since: Instant,
}

/// One spring carries both the text inset and clearance over the
/// outgoing shortcut. Keep the tip and hit testing on the live button.
struct CaptionGlide {
    from: Rect,
    inset: Vec2,
    remaining: MotionValue<f64>,
}

impl CaptionGlide {
    fn placement(&self, mut face: Rect, side: TooltipSide, now: Instant) -> Rect {
        // Only ease a retreat. A rising face needs its clearance immediately.
        let t = self.remaining.get(now).clamp(0., 1.);
        match side {
            TooltipSide::DockAbove => face.y0 -= (face.y0 - self.from.y0).max(0.) * t,
            TooltipSide::DockBelow => face.y1 += (self.from.y1 - face.y1).max(0.) * t,
            TooltipSide::DockLeft => face.x0 -= (face.x0 - self.from.x0).max(0.) * t,
            TooltipSide::DockRight => face.x1 += (self.from.x1 - face.x1).max(0.) * t,
            _ => {}
        }
        face
    }

    fn offset(&self, now: Instant) -> Vec2 {
        self.inset * self.remaining.get(now)
    }
}

/// One controller owned by the runner's `App` — not one tooltip widget per
/// control — is what makes tooltips work for every widget exposing
/// [`Widget::tooltip`] with zero per-app
/// wiring, and guarantees at most one chip on screen. Timing is wall-clock
/// through an injected `now: Instant`, so it's unit-testable.
pub struct TooltipHost {
    dwell: Duration,
    target: Option<HoverTarget>,
    visible: bool,
    /// Only dock captions can finish painting after losing their target.
    departing: Option<HoverTarget>,
    painted_progress: f64,
    appear: tilo_ui_base::motion::Appearing,
    /// The control the person acted on while pointing at it. Its tooltip
    /// stays away until the pointer leaves it: a press that opened a panel
    /// or popover must not have the control's hint come back over what it
    /// opened as soon as the pointer twitches.
    acted_on: Option<Rect>,
    crossing: Option<(Rect, Instant)>,
    painted_dock: Option<(Rect, TooltipSide)>,
    caption: Option<CaptionGlide>,
}

impl Default for TooltipHost {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for TooltipHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TooltipHost")
            .field("dwell", &self.dwell)
            .field("visible", &self.visible)
            .field("has_target", &self.target.is_some())
            .field("appear", &self.appear)
            .finish_non_exhaustive()
    }
}

impl TooltipHost {
    pub fn new() -> Self {
        Self {
            dwell: HOVER_DWELL,
            departing: None,
            painted_progress: 0.,
            target: None,
            visible: false,
            appear: tilo_ui_base::motion::Appearing::closed(),
            acted_on: None,
            crossing: None,
            painted_dock: None,
            caption: None,
        }
    }

    #[must_use]
    pub fn with_dwell(mut self, dwell: Duration) -> Self {
        self.set_dwell(dwell);
        self
    }

    pub fn set_dwell(&mut self, dwell: Duration) {
        self.dwell = dwell;
    }

    fn recompute_visible(&mut self, now: Instant) {
        if !self.visible
            && let Some(t) = &self.target
            && now.saturating_duration_since(t.since) >= self.dwell
        {
            self.visible = true;
        }
    }

    /// The current control, including while its hint is waiting to appear.
    pub fn anchor(&self) -> Option<Rect> {
        self.target.as_ref().map(|t| t.anchor)
    }

    /// Reading across neighbouring dock shortcuts shares one discovery
    /// delay. Keep only the current face eligible for that first reveal.
    pub fn on_dock_pointer(&mut self, anchor: Rect, label: String, now: Instant) -> bool {
        if !self.visible
            && let Some(current) = &mut self.target
            && neighbouring(current.anchor, anchor)
        {
            current.anchor = anchor;
            current.label = label;
            self.recompute_visible(now);
            return self.visible;
        }
        self.update_pointer(Some((anchor, label)), now, true)
    }

    /// Preserve the dwell as a control grows. After the first reveal a
    /// neighbouring hint can take its place without another half-second wait.
    pub fn on_pointer(&mut self, target: Option<(Rect, String)>, now: Instant) -> bool {
        self.update_pointer(target, now, false)
    }

    fn update_pointer(&mut self, target: Option<(Rect, String)>, now: Instant, dock: bool) -> bool {
        if let (Some(acted), Some((anchor, _))) = (self.acted_on, &target)
            && same_control(acted, *anchor)
        {
            self.acted_on = Some(*anchor);
            return false;
        }
        self.acted_on = None;
        let Some((anchor, label)) = target else {
            if let Some(previous) = self.target.take() {
                if self.visible {
                    self.crossing = Some((previous.anchor, now));
                    if self.painted_dock.is_some() && self.painted_progress > 0. {
                        self.visible = false;
                        self.departing = Some(previous);
                        return true;
                    }
                }
                self.hide();
                return true;
            }
            return false;
        };
        if let Some(current) = &mut self.target
            && current.label == label
            && same_control(current.anchor, anchor)
        {
            let moved = current.anchor != anchor;
            current.anchor = anchor;
            let was = self.visible;
            self.recompute_visible(now);
            return self.visible != was || (was && moved);
        }
        let adjacent = self.visible
            && self
                .target
                .as_ref()
                .is_some_and(|previous| neighbouring(previous.anchor, anchor));
        let crossed = self.crossing.take().is_some_and(|(previous, left)| {
            now.saturating_duration_since(left) <= CROSSING && neighbouring(previous, anchor)
        });
        self.target = Some(HoverTarget {
            label,
            anchor,
            since: now,
        });
        if dock && crossed {
            self.departing = None;
        } else if !adjacent {
            self.hide();
        }
        self.visible = adjacent || crossed;
        self.recompute_visible(now);
        true
    }

    pub fn refresh(&mut self, target: Option<(Rect, String)>) {
        let Some(current) = &mut self.target else {
            return;
        };
        match target {
            Some((anchor, label))
                if anchor == current.anchor
                    || (label == current.label && same_control(current.anchor, anchor)) =>
            {
                current.anchor = anchor;
                current.label = label;
            }
            _ => {
                self.target = None;
                self.hide();
            }
        }
    }

    /// Hide the chip during a wheel gesture. When the dwell expires the
    /// host probes the pointer again, as the shelf may have moved beneath it.
    pub fn restart_dwell(&mut self, now: Instant) {
        self.crossing = None;
        if let Some(target) = &mut self.target {
            target.since = now;
        }
        self.hide();
    }

    pub fn dismiss(&mut self) -> bool {
        self.crossing = None;
        let had = self.target.is_some() || self.departing.is_some();
        if let Some(target) = self.target.take() {
            self.acted_on = Some(target.anchor);
        }
        self.hide();
        had
    }

    /// Actions and ordinary tooltips clear the chip immediately.
    fn hide(&mut self) {
        self.departing = None;
        self.painted_progress = 0.;
        self.painted_dock = None;
        self.caption = None;
        self.visible = false;
        self.appear.snap(false);
    }

    fn dock_caption(
        &mut self,
        anchor: Rect,
        side: TooltipSide,
        theme: &Theme,
    ) -> Option<(Rect, Vec2)> {
        if !side.is_dock() {
            if self.painted_dock.take().is_some() {
                self.caption = None;
            }
            return None;
        }
        let previous = self.painted_dock.replace((anchor, side));
        let now = frame_now();
        if let Some((old, edge)) = previous
            && side == edge
            && !theme.motion().reduced()
        {
            if !same_control(old, anchor) {
                let from = old.center() - anchor.center();
                let padding = ChipMetrics::dock(theme);
                self.caption = neighbouring(old, anchor).then(|| {
                    let inset = if side.beside() {
                        Vec2::new(0., from.y.signum() * padding.pad_y / 3.)
                    } else {
                        Vec2::new(from.x.signum() * padding.pad_x * 0.4, 0.)
                    };
                    let mut remaining = MotionValue::new(1.);
                    remaining.set(0., ControlChange::magnify(theme.motion()), now);
                    CaptionGlide {
                        from: self
                            .caption
                            .as_ref()
                            .map_or(old, |glide| glide.placement(old, side, now)),
                        inset,
                        remaining,
                    }
                });
            }
        } else {
            self.caption = None;
        }
        Some((
            anchor,
            self.caption
                .as_ref()
                .map_or(Vec2::ZERO, |glide| glide.offset(now)),
        ))
    }

    pub fn pose(
        &mut self,
        chip: Rect,
        motion: tilo_ui_base::tokens::EffectiveMotion,
    ) -> tilo_ui_base::motion::Pose {
        if let Some((anchor, _)) = self.painted_dock {
            if motion.reduced() {
                self.appear.snap(self.visible);
            } else if self.departing.is_some() {
                self.appear.hide_hover(self.painted_progress, motion);
            } else {
                self.appear
                    .follow_from(true, motion, tilo_ui_base::tokens::MotionSource::Pointer);
            }
            // Retrace the arrival geometry and opacity even at exit speed.
            // Switching curves part-way through would jump on reversal.
            self.painted_progress = self.appear.progress();
            return tilo_ui_base::motion::Appear::pose(
                self.painted_progress,
                tilo_ui_base::motion::Direction::Enter,
                chip,
                anchor.center(),
                motion,
            );
        }
        self.appear.follow_from(
            self.visible,
            motion,
            tilo_ui_base::tokens::MotionSource::Pointer,
        );
        let anchor = self
            .target
            .as_ref()
            .map_or_else(|| chip.center(), |target| target.anchor.center());
        self.appear.pose(chip, anchor)
    }

    /// Paint the shown tooltip into `scene`, read again from what the
    /// widget under it offers now (`current`, with the side it prefers): a
    /// control rebuilt since the pointer settled (a toggle that now reads
    /// "Show") shows what it says now. The chip stays inside `viewport`
    /// (logical). Returns the resolved text, the chip, every pixel it may
    /// paint (shadow included) and whether it is on screen yet: an
    /// arrival's first frame draws nothing.
    pub fn paint_shown(
        &mut self,
        current: Option<(Rect, String, TooltipSide)>,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        scene: &mut Scene,
        transform: Affine,
        viewport: Rect,
    ) -> Option<(String, Rect, Rect, bool)> {
        let mut side = TooltipSide::Below;
        if self.visible().is_some() {
            if let Some((_, _, placed)) = &current {
                side = *placed;
            }
            if side.is_dock() {
                // The shelf was hit-tested at the pointer again after layout.
                // Hand the existing chip to the arriving neighbour without
                // replaying its entrance or waiting for another mouse event.
                if let (Some(target), Some((anchor, label, _))) = (&mut self.target, current) {
                    target.anchor = anchor;
                    target.label = label;
                }
            } else {
                self.refresh(current.map(|(rect, label, _)| (rect, label)));
            }
        }
        let (label, anchor) = if let Some(previous) = &self.departing {
            side = self.painted_dock?.1;
            (previous.label.as_str(), previous.anchor)
        } else {
            self.visible()?
        };
        let text = tilo_ui_base::i18n::I18nManager::lookup(label, None);
        let dock = self.dock_caption(anchor, side, theme);
        let placement = self
            .caption
            .as_ref()
            .map_or(anchor, |glide| glide.placement(anchor, side, frame_now()));
        let chip = hover_chip_rect_on(text_renderer, theme, (placement, side), &text, viewport);
        let panel = chip_panel(chip, transform);
        let pose = self.pose(chip, theme.motion());
        if self.departing.is_some() && !pose.is_visible() {
            self.hide();
            return None;
        }
        let mut bounds = chip_paint_bounds(chip, theme);
        if side.is_dock() {
            let reach = f64::from(theme.tokens.spacing.s2);
            bounds = bounds.union(chip.inflate(reach, reach));
        }
        pose.paint(scene, transform, bounds, |scene, transform| {
            draw_chip_marked(
                scene,
                transform,
                text_renderer,
                theme,
                (chip, panel),
                (&text, None),
                dock,
            );
        });
        let shown = pose.is_visible();
        Some((text, panel, bounds, shown))
    }

    pub fn dismissed_by(event: &winit::event::WindowEvent) -> bool {
        use winit::event::{ElementState, WindowEvent};
        matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } | WindowEvent::MouseWheel { .. }
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::Touch(_)
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::Focused(false)
        )
    }

    pub fn is_moving(&self) -> bool {
        self.appear.is_moving()
            || self
                .caption
                .as_ref()
                .is_some_and(|glide| glide.remaining.is_moving(frame_now()))
    }

    pub fn tick(&mut self, now: Instant) -> bool {
        let was = self.visible;
        self.recompute_visible(now);
        self.visible && !was
    }

    pub fn visible(&self) -> Option<(&str, Rect)> {
        if self.visible {
            self.target.as_ref().map(|t| (t.label.as_str(), t.anchor))
        } else {
            None
        }
    }

    pub fn needs_frame(&self) -> bool {
        self.target.is_some() && !self.visible
    }

    /// When a pending tooltip's dwell runs out: the host sleeps until then
    /// and paints once, instead of pumping frames through the wait.
    pub fn reveal_at(&self) -> Option<Instant> {
        self.target
            .as_ref()
            .filter(|_| !self.visible)
            .map(|t| t.since.checked_add(self.dwell).unwrap_or(t.since))
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;

    fn tip(label: &str) -> (Rect, String) {
        (Rect::new(0.0, 0.0, 40.0, 40.0), label.to_string())
    }

    tilo_test_env::scenario! {
        fn a_tooltip_host_reveals_places_and_dismisses_its_chip;

        phase long_dock_titles_wrap_clear_of_the_magnified_shortcut;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let mut text = TextRenderer::new();
            let theme = Theme::dark();
            let viewport = Rect::new(0., 0., 320., 600.);
            let title = "Notes — Planning the next visit to the inlet and the islands";
            for (side, anchor) in [
                (TooltipSide::DockRight, Rect::new(4., 4., 92., 92.)),
                (TooltipSide::DockLeft, Rect::new(228., 508., 316., 596.)),
                (TooltipSide::DockAbove, Rect::new(4., 508., 92., 596.)),
                (TooltipSide::DockBelow, Rect::new(228., 4., 316., 92.)),
            ] {
                let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
                host.on_pointer(Some((anchor, title.into())), tilo_process_services::time::now());
                let (label, chip, bounds, _) = host.paint_shown(
                    Some((anchor, title.into(), side)), &mut text, &theme,
                    &mut Scene::new(), Affine::IDENTITY, viewport,
                ).expect("pointer resting on the shortcut");
                assert_eq!(label, title);
                assert_eq!(chip.intersect(viewport), chip);
                assert!(chip.height() > anchor.height() / 3.0, "title wraps: {chip:?}");
                assert!(chip.intersect(anchor.inflate(6., 6.)).area() == 0., "{side:?}: {chip:?}");
                assert_eq!(bounds.intersect(chip), chip);
            }
        }

        phase dock_captions_land_on_device_pixels_at_fractional_scales;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let mut text = TextRenderer::new();
            let anchor = Rect::new(285.5, 512., 332., 558.5);
            for scale in [1.0, 1.25, 1.5, 2.0] {
                let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
                host.on_dock_pointer(anchor, "Music".into(), frame_now());
                let (_, chip, _, _) = host.paint_shown(
                    Some((anchor, "Music".into(), TooltipSide::DockAbove)), &mut text, &Theme::light(),
                    &mut Scene::new(), Affine::scale(scale), Rect::new(0., 0., 390., 600.),
                ).expect("the shortcut is named");
                for edge in [chip.x0, chip.y0, chip.x1, chip.y1] {
                    let pixel = edge * scale;
                    assert!((pixel - pixel.round()).abs() < 1e-6, "{chip:?} at {scale}");
                }
                assert!((chip.center().x - anchor.center().x).abs() <= 0.5);
            }
        }

        phase crossing_the_dock_moves_only_the_caption_inside_its_chip;
        {
            let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
            let mut text = TextRenderer::new();
            let mut theme = Theme::light();
            let viewport = Rect::new(0., 0., 600., 400.);
            let notes = Rect::new(120., 320., 180., 380.);
            let mail = Rect::new(184., 320., 244., 380.);
            let now = tilo_process_services::time::now();
            let _frame = tilo_ui_base::motion::pin_frame_at(now);
            let mut hover = |host: &mut TooltipHost, anchor: Rect, name: &str, theme: &Theme| {
                host.on_dock_pointer(anchor, name.into(), frame_now());
                let (label, chip, _, _) = host.paint_shown(
                    Some((anchor, name.into(), TooltipSide::DockAbove)), &mut text, theme,
                    &mut Scene::new(), Affine::IDENTITY, viewport,
                ).expect("the next name appears on the same frame");
                assert_eq!(name, label);
                assert!((chip.center().x - anchor.center().x).abs() < 1.);
                host.caption.as_ref().map_or(Vec2::ZERO, |glide| glide.offset(frame_now()))
            };
            assert_eq!(hover(&mut host, notes, "Notes", &theme), Vec2::ZERO);
            let entering = hover(&mut host, mail, "Mail", &theme);
            assert!(entering.x < 0. && entering.y == 0.);
            let _next = tilo_ui_base::motion::pin_frame_at(now + Duration::from_millis(50));
            assert!(hover(&mut host, mail, "Mail, 3 new", &theme).x.abs() < entering.x.abs());
            assert!(hover(&mut host, notes, "Notes", &theme).x > 0.);
            theme.reduce_motion = true;
            assert_eq!(hover(&mut host, notes, "Notes", &theme), Vec2::ZERO);
            assert_eq!(hover(&mut host, mail, "Mail", &theme), Vec2::ZERO);
        }

        phase a_caption_clears_the_receding_face_on_every_dock_edge;
        {
            let mut text = TextRenderer::new();
            let viewport = Rect::new(0., 0., 600., 600.);
            let now = tilo_process_services::time::now();
            for (side, raised, next) in [
                (TooltipSide::DockAbove, Rect::new(200., 440., 296., 536.), Rect::new(308., 452., 380., 524.)),
                (TooltipSide::DockBelow, Rect::new(200., 64., 296., 160.), Rect::new(308., 76., 380., 148.)),
                (TooltipSide::DockLeft, Rect::new(440., 200., 536., 296.), Rect::new(452., 308., 524., 380.)),
                (TooltipSide::DockRight, Rect::new(64., 200., 160., 296.), Rect::new(76., 308., 148., 380.)),
            ] {
                let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
                let theme = Theme::light();
                let mut paint = |anchor: Rect, name: &str, ms| {
                    let _frame = tilo_ui_base::motion::pin_frame_at(now + Duration::from_millis(ms));
                    host.on_dock_pointer(anchor, name.into(), frame_now());
                    let (label, chip, _, _) = host.paint_shown(
                        Some((anchor, name.into(), side)), &mut text, &theme,
                        &mut Scene::new(), Affine::IDENTITY, viewport,
                    ).unwrap();
                    assert_eq!(label, name);
                    if side.beside() {
                        assert!((chip.center().y - anchor.center().y).abs() < 1.);
                        if side == TooltipSide::DockLeft { chip.x1 } else { chip.x0 }
                    } else {
                        assert!((chip.center().x - anchor.center().x).abs() < 1.);
                        if side == TooltipSide::DockAbove { chip.y1 } else { chip.y0 }
                    }
                };
                let name = "Messages and conversations";
                let start = paint(raised, "Mail", 0);
                assert_eq!(paint(next, name, 500), start, "{side:?}");
                let midway = paint(next, name, 550);
                let end = paint(next, name, 1500);
                assert!((end - start).abs() >= 11.);
                assert!(midway > start.min(end) && midway < start.max(end), "{side:?}");
                assert_eq!(paint(raised, "Mail", 1516), start);
            }
        }

        phase leaving_the_dock_and_returning_retraces_the_painted_chip;
        {
            let mut text = TextRenderer::new();
            let viewport = Rect::new(0., 0., 600., 400.);
            let anchor = Rect::new(120., 320., 180., 380.);
            let now = tilo_process_services::time::now();
            for mut theme in [Theme::light(), Theme::dark()] {
                let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
                let mut paint = |host: &mut TooltipHost, theme: &Theme, over: bool, ms: u64| {
                    let _frame = tilo_ui_base::motion::pin_frame_at(now + Duration::from_millis(ms));
                    let current = if over {
                        host.on_dock_pointer(anchor, "Notes".into(), frame_now());
                        Some((anchor, "Notes".into(), TooltipSide::DockAbove))
                    } else {
                        host.on_pointer(None, frame_now());
                        None
                    };
                    let (_, chip, _, _) = host.paint_shown(
                        current, &mut text, theme, &mut Scene::new(), Affine::IDENTITY, viewport,
                    )?;
                    Some(host.pose(chip, theme.motion()))
                };
                paint(&mut host, &theme, true, 0);
                assert!(paint(&mut host, &theme, false, 200).is_none(), "no late flash");
                paint(&mut host, &theme, true, 300);
                let partial = paint(&mut host, &theme, true, 330).unwrap();
                assert!(partial.opacity > 0. && partial.opacity < 1.);
                assert_eq!(paint(&mut host, &theme, false, 550), Some(partial));
                assert!(host.visible().is_none() && host.reveal_at().is_none());
                let leaving = paint(&mut host, &theme, false, 570).unwrap();
                assert!(leaving.opacity > 0. && leaving.opacity < partial.opacity);
                assert_eq!(paint(&mut host, &theme, true, 570), Some(leaving));
                assert_eq!(paint(&mut host, &theme, true, 1100).unwrap().opacity, 1.);
                assert!(paint(&mut host, &theme, false, 1110).is_some());
                assert!(paint(&mut host, &theme, false, 1700).is_none());
                assert!(!host.is_moving());
                paint(&mut host, &theme, true, 1800);
                paint(&mut host, &theme, true, 2300);
                paint(&mut host, &theme, false, 2310);
                assert!(host.dismiss());
                assert!(paint(&mut host, &theme, false, 2310).is_none());
                theme.reduce_motion = true;
                assert_eq!(paint(&mut host, &theme, true, 2400).unwrap().opacity, 1.);
                assert!(paint(&mut host, &theme, false, 2410).is_none());
            }
        }
        phase a_shown_tooltip_reads_its_region_again;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let mut host = TooltipHost::new().with_dwell(Duration::ZERO);
            let now = tilo_process_services::time::now();
            host.on_pointer(Some(tip("Hide layer")), now);
            host.tick(now);
            host.refresh(Some(tip("Show layer")));
            assert_eq!(host.visible().map(|(label, _)| label), Some("Show layer"));
            host.refresh(None);
            assert!(host.visible().is_none(), "the region is gone");
        }

        phase a_control_acted_on_shows_no_tooltip_until_the_pointer_leaves_it;
        {
            let mut host = TooltipHost::new();
            let t0 = tilo_process_services::time::now();
            let at = |ms: u64| t0.checked_add(Duration::from_millis(ms)).unwrap_or(t0);
            let dwell = u64::try_from(HOVER_DWELL.as_millis()).unwrap_or(u64::MAX);
            host.on_pointer(Some(tip("Pinned messages")), at(0));
            host.tick(at(dwell + 1));
            assert!(host.visible().is_some(), "the hint shows after its dwell");

            assert!(host.dismiss(), "the press clears the shown hint");
            host.on_pointer(Some(tip("Pinned messages")), at(dwell + 10));
            host.tick(at(4 * dwell));
            assert!(
                host.visible().is_none() && host.reveal_at().is_none(),
                "the pointer resting on the pressed control brings no hint back"
            );

            host.on_pointer(None, at(4 * dwell + 1));
            host.on_pointer(Some(tip("Pinned messages")), at(4 * dwell + 2));
            host.tick(at(6 * dwell));
            assert!(
                host.visible().is_some(),
                "leaving the control and coming back shows its hint again"
            );
        }

        phase tooltip_host_dwell_reveals_restarts_and_dismisses;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            {
                let mut h = TooltipHost::new().with_dwell(Duration::from_millis(500));
                let t0 = tilo_process_services::time::now();
                assert!(
                    h.on_pointer(Some(tip("Search")), t0),
                    "new target changes state"
                );
                assert!(h.visible().is_none(), "not shown before the dwell elapses");
                assert!(h.needs_frame(), "a reveal is pending");
                assert_eq!(
                    h.reveal_at(),
                    Some(t0 + Duration::from_millis(500)),
                    "the host wakes when the dwell runs out"
                );

                h.tick(t0 + Duration::from_millis(300));
                assert!(h.visible().is_none());

                assert!(h.tick(t0 + Duration::from_millis(600)), "becomes visible");
                let (label, anchor) = h.visible().expect("revealed after dwell");
                assert_eq!(label, "Search");
                assert_eq!(anchor, Rect::new(0.0, 0.0, 40.0, 40.0));
                assert!(!h.needs_frame(), "no frame pump once shown");
                assert_eq!(h.reveal_at(), None, "nothing left to wake for");

                assert!(h.on_pointer(None, t0 + Duration::from_millis(650)));
                assert!(h.visible().is_none(), "hides on leave");
            }

            {
                let mut h = TooltipHost::new().with_dwell(Duration::ZERO);
                let t0 = tilo_process_services::time::now();
                h.on_pointer(Some(tip("Zoom in")), t0);
                assert!(h.visible().is_some(), "zero-dwell shows on hover");
                assert!(h.dismiss(), "dismiss reports it was showing");
                assert!(h.visible().is_none(), "click/scroll/key hides it");
                h.on_pointer(Some(tip("Zoom in")), t0);
                assert!(h.visible().is_none());
            }

            {
                let mut h = TooltipHost::new().with_dwell(Duration::from_millis(500));
                let t0 = tilo_process_services::time::now();
                h.on_pointer(Some(tip("Back")), t0);
                h.tick(t0 + Duration::from_millis(450));
                assert!(h.visible().is_none());
                let other = Some((Rect::new(50.0, 0.0, 90.0, 40.0), "Forward".to_string()));
                assert!(h.on_pointer(other, t0 + Duration::from_millis(460)));
                h.tick(t0 + Duration::from_millis(600));
                assert!(h.visible().is_none(), "dwell restarted on the new region");
                h.tick(t0 + Duration::from_millis(960));
                assert_eq!(h.visible().map(|(l, _)| l), Some("Forward"));
            }

            {
                let mut h = TooltipHost::new().with_dwell(Duration::from_millis(500));
                let t0 = tilo_process_services::time::now();
                h.on_pointer(Some(tip("Search")), t0);
                // The pointer keeps reporting the same region (a stable rect+label)
                // as it jitters — the accumulated dwell must not reset.
                h.on_pointer(Some(tip("Search")), t0 + Duration::from_millis(200));
                h.on_pointer(Some(tip("Search")), t0 + Duration::from_millis(400));
                assert!(
                    h.on_pointer(Some(tip("Search")), t0 + Duration::from_millis(550)),
                    "crossing the threshold on a jitter move flips to visible"
                );
                assert_eq!(h.visible().map(|(l, _)| l), Some("Search"));
            }
        }

        phase a_strip_keeps_its_hint_through_magnification_and_short_gaps;
        {
            let mut host = TooltipHost::new();
            let start = tilo_process_services::time::now();
            let at = |ms| start + Duration::from_millis(ms);
            let grown = Rect::new(-10., -20., 50., 40.);
            let next = Rect::new(56., 0., 96., 40.);
            host.on_pointer(Some(tip("Mail")), at(0));
            host.on_pointer(Some((grown, "Mail".into())), at(280));
            host.tick(at(501));
            assert_eq!(host.visible(), Some(("Mail", grown)));
            host.refresh(Some(tip("Mail")));
            assert!(host.visible().is_some());
            host.on_pointer(None, at(540));
            assert!(host.visible().is_none() && host.reveal_at().is_none());
            host.on_pointer(Some((next, "Files".into())), at(580));
            assert_eq!(host.visible(), Some(("Files", next)));
            host.on_pointer(Some((grown, "Mail".into())), at(610));
            assert_eq!(host.visible(), Some(("Mail", grown)));
            host.on_pointer(None, at(620));
            host.on_pointer(Some((next, "Files".into())), at(1050));
            assert!(host.visible().is_none());
            host.tick(at(1560));
            host.on_pointer(None, at(1570));
            host.dismiss();
            host.on_pointer(Some(tip("Mail")), at(1580));
            assert!(host.visible().is_none());
        }

        phase a_rail_chip_sits_beside_its_tool_and_covers_no_neighbour;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let theme = Theme::dark();
            let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
            let size = (120.0, 24.0);
            let tool = Rect::new(8.0, 100.0, 48.0, 140.0);
            let next = Rect::new(8.0, 144.0, 48.0, 184.0);
            let r = chip_rect_on(&theme, TooltipSide::Beside, tool, size, vp);
            assert!(r.x0 >= tool.x1, "after the tool: {r:?}");
            assert!(r.intersect(next).area() <= 0.0, "covers the next tool");
            assert!(
                (r.center().y - tool.center().y).abs() < 0.01,
                "level with it"
            );
            let right = Rect::new(752.0, 100.0, 792.0, 140.0);
            let r = chip_rect_on(&theme, TooltipSide::Beside, right, size, vp);
            assert!(r.x1 <= right.x0, "before the tool: {r:?}");
            assert_eq!(
                chip_rect_on(&theme, TooltipSide::Below, tool, size, vp),
                chip_rect(&theme, tool, size, vp)
            );
        }

    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::presence::PresenceCtx;
    use vello::kurbo::Point;

    fn feed(t: &mut Tooltip, p: Point) {
        let ev = WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: (p.x, p.y).into(),
        };
        tilo_ui_controls::testing::dispatch(t, &ev);
    }

    tilo_test_env::scenario! {
        fn an_anchored_tooltip_reveals_wraps_and_stays_on_screen;

        phase anchored_tooltip_reveals_after_delay_and_is_inert_without_an_anchor;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            {
                let mut t = Tooltip::new("Save")
                    .with_delay(Duration::ZERO)
                    .with_anchor(Rect::new(0.0, 0.0, 100.0, 30.0));
                assert!(!t.is_visible());
                feed(&mut t, Point::new(50.0, 15.0)); // inside anchor
                assert!(t.is_visible(), "zero-delay tooltip shows on hover-enter");
                feed(&mut t, Point::new(500.0, 500.0)); // outside
                assert!(!t.is_visible(), "hides on hover-leave");
            }

            {
                let mut t = Tooltip::new("Later")
                    .with_delay(Duration::from_millis(600))
                    .with_anchor(Rect::new(0.0, 0.0, 80.0, 24.0));
                assert_eq!(t.next_wake_deadline(), None);
                feed(&mut t, Point::new(10.0, 10.0)); // enter
                assert!(!t.needs_animation_frame(), "a dwell is not motion");
                let due = t.next_wake_deadline().expect("the reveal is scheduled");
                assert!(!t.is_visible());
                let doc = automerge::AutoCommit::new();
                assert!(
                    tilo_process_services::time::testing::with_monotonic_time(due, || {
                        Widget::update(&mut t, &doc, &automerge::ROOT)
                    }),
                    "the due reveal asks for a frame"
                );
                assert!(t.is_visible());
                assert_eq!(t.next_wake_deadline(), None);
            }

            {
                use tilo_ui_base::a11y::Role;
                // A freshly-built tooltip is not yet visible → hidden from the tree.
                let mut t = Tooltip::new("Save").with_delay(Duration::ZERO);
                let node = Widget::accessibility(&t).expect("tooltip is not presentational");
                assert_eq!(node.role, Role::Tooltip);
                assert_eq!(node.name.as_deref(), Some("Save"));
                assert!(node.state.hidden, "an unrevealed tooltip is hidden");

                t.on_hover_enter(Duration::ZERO);
                assert!(t.is_visible());
                let node = Widget::accessibility(&t).unwrap();
                assert!(
                    !node.state.hidden,
                    "a revealed tooltip is visible to the AT"
                );
            }

            {
                let mut t = Tooltip::new("x");
                feed(&mut t, Point::new(5.0, 5.0));
                assert!(!t.is_visible());
                t.on_hover_enter(Duration::ZERO);
                t.tick(Duration::from_millis(700));
                assert!(t.is_visible());
            }
        }

        phase tooltip_long_hint_wraps_inside_the_scaled_viewport;
        {
            let _settled = tilo_ui_base::motion::testing::settled();
            let label = "Close applications and end this session, then return to the login screen.";
            for (theme, width) in [
                (Theme::dark(), 800.0),
                (Theme::light(), 280.0),
                (Theme::dark().with_text_scale(2.0), 320.0),
                (Theme::high_contrast().with_ui_scale(1.5), 360.0),
            ] {
                let viewport = Rect::new(0.0, 0.0, width, 480.0);
                let mut tip = Tooltip::new(label)
                    .with_delay(Duration::ZERO)
                    .with_anchor(Rect::new(width - 60.0, 100.0, width - 20.0, 132.0));
                let pointer = tip.anchor.center();
                feed(&mut tip, pointer);
                let presence = PresenceCtx::default();
                presence.viewport.set(Some(viewport));
                let mut text = TextRenderer::new();
                tip.draw(&mut tilo_ui_base::draw::DrawCtx::new(&mut Scene::new(), Affine::IDENTITY, &mut text, &theme, presence.draw_env()));
                let rect = tip.get_rect();
                assert!(
                    viewport.contains_rect(rect),
                    "tooltip exceeds viewport: {rect:?}"
                );
                let (_, height) = text.measure_style(
                    label,
                    Some(f32_of_f64(
                        (rect.width() - 2.0 * ChipMetrics::of(&theme).pad_x).max(0.0),
                    )),
                    &theme.text(TextRole::Caption),
                );
                assert!(
                    rect.height() + 0.01 >= f64::from(height) + 2.0 * ChipMetrics::of(&theme).pad_y,
                    "complete wrapped hint must fit its painted box: {rect:?}, text height {height}"
                );
                assert_eq!(
                    tip.accessibility()
                        .expect("tooltip semantics")
                        .name
                        .as_deref(),
                    Some(label)
                );
            }
        }

        phase a_tooltip_near_the_screens_edge_stays_on_the_screen_inside_a_wider_window;
        {
            let theme = Theme::light();
            let window = Rect::new(0.0, 0.0, 900.0, 844.0);
            let screen = Rect::new(0.0, 0.0, 390.0, 844.0);
            let presence = PresenceCtx::default();
            presence.viewport.set(Some(screen));
            let spare = on_screen(&presence, window);
            assert_eq!(spare, screen, "the window's part of the screen");
            let anchor = Rect::new(228.0, 12.0, 382.0, 40.0);
            let mut text = TextRenderer::new();
            let label = "Fill Jane Doe's visa application";
            let size = chip_size_in_viewport(label, &mut text, &theme, spare);
            let rect = chip_rect_on(&theme, TooltipSide::Below, anchor, size, spare);
            let margin = ChipMetrics::of(&theme).margin;
            assert!(
                rect.x1 <= screen.x1 - margin + 0.5 && rect.x0 >= screen.x0,
                "the chip stays on the screen: {rect:?}"
            );
            assert!(rect.y0 >= anchor.y1, "and under its control: {rect:?}");
            let wide = chip_rect_on(&theme, TooltipSide::Below, anchor, size, window);
            assert!(wide.x1 > screen.x1, "{wide:?}");
            // A frame that names no screen keeps the window.
            assert_eq!(on_screen(&PresenceCtx::default(), window), window);
        }
    }
}
