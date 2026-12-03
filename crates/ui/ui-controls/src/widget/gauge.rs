//! Gauges: [`ProgressRing`] (a countdown or progress ring with a centred readout) and
//! [`BarGauge`] (a labelled horizontal bar).

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

use taffy::style_helpers::{length, percent};
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::Scene;
use vello::kurbo::{Affine, Arc, Cap, Circle, Join, Point, Rect, RoundedRect, Stroke, Vec2};
use vello::peniko::{Brush, Color, Fill};

use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::{TextRenderer, TextStyle};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::{widget::Tone, widget::Widget};

const BAR_TRACK_H: f64 = 8.0;

/// The narrowest a fitted bar draws, in glyphs: five still leave a bar long enough to read as a
/// level rather than a dash.
const MIN_BAR_GLYPHS: f32 = 5.0;

/// Paint options of a [`BarGauge`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GaugeStyle {
    pub compact_labels: bool,
}

impl GaugeStyle {
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.compact_labels = true;
        self
    }
}

/// The ink one line of a [`GaugeReading`] is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GaugeInk {
    /// The theme's primary ink: what the eye lands on.
    #[default]
    Primary,
    /// The theme's secondary ink: the line that recedes.
    Dim,
}

impl GaugeInk {
    #[must_use]
    pub fn colour(self, theme: &Theme) -> Color {
        match self {
            Self::Primary => theme.text_primary,
            Self::Dim => theme.text_dim,
        }
    }
}

/// How a [`GaugeReading`] sets its two lines, the label over the track and the value at its end:
/// the ink each takes, and whether the value leads.
///
/// The default is a gauge standing on its own page: a label in the primary ink, a caption-sized
/// value dimmed at the track's end, and a bare trough. A reading composed under something that
/// already names it says so instead, as the hardware keys' readout does: its label dim and its
/// value the line that leads ([`GaugeLook::READOUT`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GaugeLook {
    pub label: GaugeInk,
    pub value: GaugeInk,
    /// The value is drawn at the label's size in a column of its own, which a long label elides a
    /// gap short of, over a trough whose edge is drawn so its extent reads on any ground.
    pub value_leads: bool,
}

impl GaugeLook {
    pub const PAGE: Self = Self {
        label: GaugeInk::Primary,
        value: GaugeInk::Dim,
        value_leads: false,
    };

    pub const READOUT: Self = Self {
        label: GaugeInk::Dim,
        value: GaugeInk::Primary,
        value_leads: true,
    };

    /// The style the value is drawn in: the label's size where it leads, else a caption.
    fn value_style(self, theme: &Theme) -> TextStyle {
        let role = if self.value_leads {
            TextRole::Label
        } else {
            TextRole::Caption
        };
        theme.text(role).numeric()
    }
}

impl Default for GaugeLook {
    fn default() -> Self {
        Self::PAGE
    }
}

/// What an immediate-mode gauge paints: how full it is, in which colour, and the text
/// around it.
#[derive(Clone, Copy, Debug)]
pub struct GaugeReading<'a> {
    /// Fill fraction, clamped to `0..1` when painted.
    pub frac: f32,
    pub color: Color,
    pub label: &'a str,
    pub value: &'a str,
    /// How the label and the value are set.
    pub look: GaugeLook,
}

impl Default for GaugeReading<'_> {
    fn default() -> Self {
        Self {
            frac: 0.0,
            color: Color::TRANSPARENT,
            label: "",
            value: "",
            look: GaugeLook::PAGE,
        }
    }
}

/// A gauge's lines and where they sit: borrowed where a line fits as it is, owned where elided.
struct GaugeLines<'a> {
    label: Option<(std::borrow::Cow<'a, str>, Rect)>,
    value: Option<(std::borrow::Cow<'a, str>, Rect)>,
}

/// Rounds a `0..=1` fraction to a whole percentage for the accessibility
/// value string. Always within `0..=100`, far inside `i64` range.
#[allow(
    clippy::cast_possible_truncation,
    reason = "frac is clamped to 0..1 immediately above, so the percentage is always within 0..=100"
)]
fn pct(frac: f32) -> i64 {
    (frac.clamp(0.0, 1.0) * 100.0).round() as i64
}

#[path = "gauge_component.rs"]
mod component;
pub use component::{BarGaugeProps, ProgressRingProps};

/// Fraction thresholds (inclusive lower bounds) at which a gauge switches
/// from success → warning → danger. The default mirrors the dashboard
/// convention: `>= 0.85` danger, `>= 0.6` warning, else success.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaugeThresholds {
    pub warning: f32,
    pub danger: f32,
}

impl Default for GaugeThresholds {
    fn default() -> Self {
        Self {
            warning: 0.6,
            danger: 0.85,
        }
    }
}

impl GaugeThresholds {
    pub fn color(&self, theme: &Theme, frac: f32) -> Color {
        let s = &theme.tokens.colors.semantic;
        if frac >= self.danger {
            s.danger
        } else if frac >= self.warning {
            s.warning
        } else {
            s.success
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Fillcolor {
    Threshold(GaugeThresholds),
    Fixed(Color),
    Neutral,
    Ink,
}

/// How large a [`ProgressRing`] is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProgressRingSize {
    Small,
    #[default]
    Regular,
    Large,
}

impl ProgressRingSize {
    /// The ring's diameter under `theme`. A ring with a readout grows with
    /// the text scale so its value never elides.
    #[must_use]
    pub fn diameter(self, theme: &Theme) -> f64 {
        self.diameter_with_readout(theme, false)
    }

    fn diameter_with_readout(self, theme: &Theme, readout: bool) -> f64 {
        if readout && self == Self::Small {
            return f64::from(theme.tokens.metrics.min_pointer_target)
                * f64::from(theme.text_growth());
        }
        let metrics = &theme.tokens.metrics;
        let growth = f64::from(theme.text_growth());
        match self {
            Self::Small => f64::from(metrics.icon_lg),
            Self::Regular => f64::from(metrics.min_pointer_target) * 3.0 * growth,
            Self::Large => f64::from(metrics.min_pointer_target) * 5.0 * growth,
        }
    }

    fn thickness(self, theme: &Theme) -> f64 {
        let rule = f64::from(theme.tokens.metrics.chrome_rule_px);
        match self {
            Self::Small => rule * 3.0,
            Self::Regular => rule * 6.0,
            Self::Large => rule * 10.0,
        }
    }

    fn roles(self) -> Option<(TextRole, TextRole)> {
        match self {
            Self::Small => Some((TextRole::Caption, TextRole::Caption)),
            Self::Regular => Some((TextRole::Title, TextRole::Caption)),
            Self::Large => Some((TextRole::Display, TextRole::Label)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RingFill {
    Progress,
    Level(GaugeThresholds),
    Tone(Tone),
}

/// Immediate-mode progress ring: a countdown or progress with an optional centred readout.
#[derive(Clone, Copy, Debug)]
pub struct ProgressRingFace<'a> {
    frac: f64,
    value: Option<&'a str>,
    caption: Option<&'a str>,
    size: ProgressRingSize,
    fill: RingFill,
}

impl<'a> ProgressRingFace<'a> {
    /// `frac` is how full the ring is, clamped to `0..=1`. A countdown
    /// passes the share of time left.
    #[must_use]
    pub fn new(frac: f64) -> Self {
        Self {
            frac: if frac.is_finite() {
                frac.clamp(0.0, 1.0)
            } else {
                0.0
            },
            value: None,
            caption: None,
            size: ProgressRingSize::Regular,
            fill: RingFill::Progress,
        }
    }

    /// The centred readout, in tabular figures ("23", "42%", "128 Mb/s").
    #[must_use]
    pub fn value(mut self, value: &'a str) -> Self {
        self.value = Some(value);
        self
    }

    /// What the value is, under it ("seconds", "Download").
    #[must_use]
    pub fn caption(mut self, caption: &'a str) -> Self {
        self.caption = Some(caption);
        self
    }

    #[must_use]
    pub fn size(mut self, size: ProgressRingSize) -> Self {
        self.size = size;
        self
    }

    /// See [`ProgressRingFace::level`].
    #[must_use]
    pub fn level(mut self, thresholds: GaugeThresholds) -> Self {
        self.fill = RingFill::Level(thresholds);
        self
    }

    /// See [`ProgressRingFace::tone`].
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.fill = RingFill::Tone(tone);
        self
    }

    fn fill_colour(&self, theme: &Theme) -> Color {
        match self.fill {
            RingFill::Progress => theme.tokens.colors.intent.value_fill,
            #[allow(
                clippy::cast_possible_truncation,
                reason = "a 0..=1 fraction narrows to the thresholds' f32 exactly enough"
            )]
            RingFill::Level(thresholds) => thresholds.color(theme, self.frac as f32),
            RingFill::Tone(tone) => tone.colour(theme),
        }
    }

    /// The ring's diameter: a small ring with a value grows to hold it.
    pub fn diameter(&self, theme: &Theme) -> f64 {
        self.size.diameter_with_readout(theme, self.value.is_some())
    }

    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        let theme = ctx.theme;
        let side = self.diameter(theme).min(rect.width()).min(rect.height());
        if side <= 0.0 {
            return;
        }
        let thickness = self.size.thickness(theme).min(side / 4.0);
        let radius = (side - thickness) / 2.0;
        let center = rect.center();
        let fill = self.fill_colour(theme);
        let track = theme.tokens.colors.intent.value_track;
        ctx.scene.stroke(
            &Stroke::new(thickness),
            ctx.transform,
            track,
            None,
            &Circle::new(center, radius),
        );
        if self.frac > 0.0 {
            let arc = Arc::new(center, (radius, radius), -FRAC_PI_2, self.frac * TAU, 0.0);
            let stroke = Stroke::new(thickness)
                .with_caps(Cap::Round)
                .with_join(Join::Round);
            ctx.scene.stroke(&stroke, ctx.transform, fill, None, &arc);
        }
        let Some((value_role, caption_role)) = self.size.roles() else {
            return;
        };
        let small = self.size == ProgressRingSize::Small;
        // A small ring holds its numeric value only; its caption is the
        // accessible name.
        let caption_text = if small { None } else { self.caption };
        let caption_style = theme.text(caption_role);
        let air = if small {
            theme.tokens.spacing.s1 / 2.0
        } else {
            theme.tokens.spacing.s2
        };
        let clear = (radius - thickness / 2.0 - f64::from(air)).max(1.0);
        let caption_h = caption_text.map_or(0.0, |c| {
            f64::from(ctx.text.measure_style(c, None, &caption_style).1)
        });
        let chord = |block_h: f64| {
            let half = (block_h / 2.0).min(clear);
            2.0 * (clear * clear - half * half).max(0.0).sqrt()
        };
        let value_style = self.value.map_or_else(
            || theme.text(value_role).numeric(),
            |v| {
                [value_role, TextRole::Heading, TextRole::Label]
                    .into_iter()
                    .map(|role| theme.text(role).numeric())
                    .find(|style| {
                        let (w, h) = ctx.text.measure_style(v, None, style);
                        f64::from(w) <= chord(f64::from(h) + caption_h)
                    })
                    .unwrap_or_else(|| theme.text(TextRole::Label).numeric())
            },
        );
        let value_h = self.value.map_or(0.0, |v| {
            f64::from(ctx.text.measure_style(v, None, &value_style).1)
        });
        let inner = tilo_ui_base::num::f32_of_f64(chord(value_h + caption_h).max(1.0));
        let value = self
            .value
            .map(|v| ctx.text.elide_to_width_style(v, inner, &value_style));
        let caption = caption_text.map(|c| ctx.text.elide_to_width_style(c, inner, &caption_style));
        let mut y = center.y - (value_h + caption_h) / 2.0;
        if let Some(value) = value {
            let w = f64::from(ctx.text.measure_style(&value, None, &value_style).0);
            let ink = theme.text_primary;
            ctx.text(
                &value,
                &value_style,
                ink,
                Point::new(center.x - w / 2.0, y),
                None,
            );
            y += value_h;
        }
        if let Some(caption) = caption {
            let w = f64::from(ctx.text.measure_style(&caption, None, &caption_style).0);
            let ink = theme.text_dim;
            ctx.text(
                &caption,
                &caption_style,
                ink,
                Point::new(center.x - w / 2.0, y),
                None,
            );
        }
    }
}

/// What a state-bound ring shows ([`ProgressRing::from_state`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RingReading {
    pub frac: f64,
    pub value: String,
    pub caption: Option<String>,
}

impl RingReading {
    pub fn new(frac: f64, value: impl Into<String>) -> Self {
        Self {
            frac,
            value: value.into(),
            caption: None,
        }
    }

    /// See [`ProgressRingFace::caption`].
    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = Some(caption.into());
        self
    }
}

/// A retained progress ring.
pub struct ProgressRing {
    /// Where the ring is going: what the reading says now.
    frac: f64,
    /// What the ring is drawn at: it follows `frac` on the motion a reading settles on, so a value
    /// that steps (a speed test's dial, a scan's progress) eases there instead of jumping.
    drawn: tilo_ui_base::motion::MotionValue<f64>,
    value: String,
    caption: String,
    size: ProgressRingSize,
    fill: RingFill,
    rect: Rect,
    dirty: bool,
    layout_dirty: bool,
    source: Option<Box<dyn FnMut() -> Option<RingReading>>>,
}

impl ProgressRing {
    /// `frac` is how full the ring is, clamped to `0..=1`.
    pub fn new(frac: f64) -> Self {
        Self {
            frac: if frac.is_finite() {
                frac.clamp(0.0, 1.0)
            } else {
                0.0
            },
            drawn: {
                let at = if frac.is_finite() {
                    frac.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                tilo_ui_base::motion::MotionValue::new(at)
            },
            value: String::new(),
            caption: String::new(),
            size: ProgressRingSize::Regular,
            fill: RingFill::Progress,
            rect: Rect::ZERO,
            dirty: true,
            layout_dirty: true,
            source: None,
        }
    }

    /// A ring bound to `state`: `read` turns the state into what the ring shows, and the
    /// ring follows every change on its own.
    pub fn from_state<T: 'static>(
        state: &tilo_ui_base::LocalState<T>,
        mut read: impl FnMut(&T) -> RingReading + 'static,
    ) -> Self {
        let first = state.with(&mut read);
        let mut ring = Self::new(first.frac).value(first.value);
        if let Some(caption) = first.caption {
            ring.caption = caption;
        }
        let state = state.clone();
        let mut observed = state.revision();
        ring.source = Some(Box::new(move || {
            let revision = state.revision();
            if revision == observed {
                return None;
            }
            observed = revision;
            Some(state.with(&mut read))
        }));
        ring
    }

    /// Change what the value is ("seconds" to "minutes").
    pub fn set_caption(&mut self, caption: impl Into<String>) {
        let caption = caption.into();
        if caption != self.caption {
            self.caption = caption;
            self.dirty = true;
        }
    }

    /// See [`ProgressRingFace::value`].
    #[must_use]
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    /// See [`ProgressRingFace::caption`].
    #[must_use]
    pub fn caption(mut self, caption: impl Into<String>) -> Self {
        self.caption = caption.into();
        self
    }

    #[must_use]
    pub fn size(mut self, size: ProgressRingSize) -> Self {
        self.size = size;
        self
    }

    /// See [`ProgressRingFace::level`].
    #[must_use]
    pub fn level(mut self, thresholds: GaugeThresholds) -> Self {
        self.fill = RingFill::Level(thresholds);
        self
    }

    /// See [`ProgressRingFace::tone`].
    #[must_use]
    pub fn tone(mut self, tone: Tone) -> Self {
        self.fill = RingFill::Tone(tone);
        self
    }

    /// Update the ring's tone live (for example, shifting a short countdown to danger in its
    /// final seconds), or `None` to return to the default progress colour.
    pub fn set_tone(&mut self, tone: Option<Tone>) {
        let fill = match tone {
            Some(tone) => RingFill::Tone(tone),
            None => RingFill::Progress,
        };
        if self.fill != fill {
            self.fill = fill;
            self.dirty = true;
        }
    }

    /// Update the fill and readout (a ticking countdown).
    pub fn set(&mut self, frac: f64, value: impl Into<String>) {
        let at = if frac.is_finite() {
            frac.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.frac = at;
        let value = value.into();
        if value.is_empty() != self.value.is_empty() {
            self.layout_dirty = true;
        }
        self.value = value;
        self.dirty = true;
    }

    fn apply_reading(&mut self, reading: RingReading) {
        self.set(reading.frac, reading.value);
        if let Some(caption) = reading.caption {
            self.set_caption(caption);
        }
    }

    fn face(&self) -> ProgressRingFace<'_> {
        let mut face = ProgressRingFace::new(self.drawn.get(tilo_ui_base::motion::frame_now()))
            .size(self.size);
        face.fill = self.fill;
        if !self.value.is_empty() {
            face = face.value(&self.value);
        }
        if !self.caption.is_empty() {
            face = face.caption(&self.caption);
        }
        face
    }
}

impl Widget for ProgressRing {
    tilo_ui_base::described!();

    fn sync(
        &mut self,
        _state: &tilo_ui_base::widget::AppModel,
        _path: &tilo_ui_base::widget::ModelPath,
    ) {
        if let Some(reading) = self.source.as_mut().and_then(|read| read()) {
            self.apply_reading(reading);
        }
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let side = tilo_ui_base::num::f32_of_f64(self.face().diameter(theme));
        let style = Style {
            // A ring is its size while its column has the room for it, and narrows with the
            // column when it has not: it stays square, and the paint centres its circle in the
            // box it is given.
            size: Size {
                width: length(side),
                height: taffy::Dimension::auto(),
            },
            aspect_ratio: Some(1.0_f32),
            max_size: Size {
                width: percent(1.0_f32),
                height: taffy::Dimension::auto(),
            },
            min_size: Size {
                width: length(0.0_f32),
                height: length(0.0_f32),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        let rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        if rect != self.rect {
            self.dirty = true;
        }
        self.rect = rect;
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        if env.should_cull(self.rect) {
            return;
        }
        // A value that stepped eases to where it is going, so a dial that lands a sample a second
        // moves between them as a reading does rather than jumping.
        if !self.drawn.target().total_cmp(&self.frac).is_eq() {
            self.drawn.set(
                self.frac,
                tilo_ui_base::motion::Follow::READING.timing(
                    tilo_ui_base::motion::Direction::of(self.frac >= self.drawn.target()),
                    theme.motion(),
                    tilo_ui_base::tokens::MotionSource::Pointer,
                ),
                tilo_ui_base::motion::frame_now(),
            );
        }
        self.face().paint(
            &mut PaintCtx::new(scene, transform, text_renderer, theme),
            self.rect,
        );
    }

    tilo_ui_base::redraw_flag!();

    fn needs_animation_frame(&self) -> bool {
        // The ring keeps asking for frames while its fill is on its way to the value it shows.
        self.drawn.is_moving(tilo_ui_base::motion::frame_now())
            || tilo_ui_base::widget::defaults::needs_animation_frame(&|visit| {
                self.for_each_child(visit)
            })
    }

    fn name(&self) -> &'static str {
        "ProgressRing"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        #[allow(
            clippy::cast_possible_truncation,
            reason = "a 0..=1 fraction narrows to f32 for the percentage"
        )]
        let pct = pct(self.frac as f32);
        let name = [&self.caption, &self.value]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned();
        let value = if self.value.is_empty() {
            format!("{pct}%")
        } else {
            self.value.clone()
        };
        Some(
            AccessNode::new(Role::ProgressBar)
                .with_optional_name(name)
                .with_value(value),
        )
    }

    fn is_layout_dirty(&self) -> bool {
        self.layout_dirty || self.rect == Rect::ZERO
    }

    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }
}

/// Labelled horizontal bar gauge — a rounded track with a left-anchored fill, a top-left
/// label and a right-aligned value readout.
pub struct BarGauge {
    frac: f32,
    /// Where the fill is drawn: with `eases`, it follows `frac` on the motion a reading settles
    /// on, so a reading that steps eases there instead of jumping, and a reversal turns from
    /// where it is; otherwise it stands at `frac`.
    drawn: tilo_ui_base::motion::MotionValue<f64>,
    eases: bool,
    fill: Fillcolor,
    label: String,
    value: String,
    /// How the label and the value are set.
    look: GaugeLook,
    /// The widest value the reading ever shows: the column the bar keeps for it, so a reading
    /// gaining a digit never changes the bar's width.
    widest: String,
    /// The bar is as wide as its label and its value column rather than its parent's width, and
    /// gives way when the parent caps it: a pill sized to its reading.
    fit_width: bool,
    /// The theme the last build sized against: `size_before_solve` and `measure` have none.
    layout_theme: Theme,
    height: f32,
    style: GaugeStyle,
    rect: Rect,

    dirty: bool,
}

impl BarGauge {
    /// `frac` is clamped to `0..1`.
    pub fn new(frac: f32) -> Self {
        let at = frac.clamp(0.0, 1.0);
        Self {
            dirty: true,
            frac: at,
            drawn: tilo_ui_base::motion::MotionValue::new(f64::from(at)),
            eases: false,
            fill: Fillcolor::Threshold(GaugeThresholds::default()),
            label: String::new(),
            value: String::new(),
            look: GaugeLook::PAGE,
            widest: String::new(),
            fit_width: false,
            layout_theme: Theme::dark(),
            height: 32.0,
            style: GaugeStyle::default(),
            rect: Rect::ZERO,
        }
    }

    /// A new reading fills where it stands: the bar eases from the share it is drawn at to this
    /// one, and a reading it reverses turns from there rather than cutting.
    pub fn set(&mut self, frac: f32, label: impl Into<String>, value: impl Into<String>) {
        let at = frac.clamp(0.0, 1.0);
        if !at.total_cmp(&self.frac).is_eq() {
            self.frac = at;
            self.dirty = true;
        }
        let label = label.into();
        if label != self.label {
            self.label = label;
            self.dirty = true;
        }
        let value = value.into();
        if value != self.value {
            self.value = value;
            self.dirty = true;
        }
    }

    /// How the label and the value are set: see [`GaugeLook`].
    pub fn set_look(&mut self, look: GaugeLook) {
        if look != self.look {
            self.look = look;
            self.dirty = true;
        }
    }

    #[must_use]
    pub fn with_look(mut self, look: GaugeLook) -> Self {
        self.look = look;
        self
    }

    #[must_use]
    pub fn with_widest(mut self, widest: impl Into<String>) -> Self {
        self.widest = widest.into();
        self
    }

    pub fn set_widest(&mut self, widest: impl Into<String>) {
        let widest = widest.into();
        if widest != self.widest {
            self.widest = widest;
            self.dirty = true;
        }
    }

    /// A level that steps eases to the next reading rather than jumping, as a readout's does.
    #[must_use]
    pub fn with_easing(mut self) -> Self {
        self.eases = true;
        self
    }

    #[must_use]
    pub fn with_fit(mut self) -> Self {
        self.fit_width = true;
        self
    }

    fn fitted_width(&self, text: &mut TextRenderer) -> f64 {
        let theme = &self.layout_theme;
        let label_style = theme.text(TextRole::Label);
        let value_style = self.look.value_style(theme);
        let (label, _) = text.measure_style(&self.label, None, &label_style);
        let mut value = 0.0_f64;
        for widest in [&self.value, &self.widest] {
            if widest.is_empty() {
                continue;
            }
            let (width, _) = text.measure_style(widest, None, &value_style);
            value = value.max(f64::from(width));
        }
        let label = f64::from(label);
        let width = if value > 0.0 {
            label + f64::from(theme.tokens.spacing.s3) + value
        } else {
            label
        };
        // A short word still leaves a bar long enough to read as a level rather than a dash.
        width.max(f64::from(theme.tokens.metrics.icon_lg) * 5.0)
    }

    /// How full the fill is drawn at `now`.
    #[must_use]
    pub fn filled_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        self.drawn.get(now)
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.label = label.into();
        self.value = value.into();
        self
    }

    #[must_use]
    pub fn with_thresholds(mut self, thresholds: GaugeThresholds) -> Self {
        self.fill = Fillcolor::Threshold(thresholds);
        self
    }

    /// A share with no status (storage by kind, a quota not yet full): the
    /// inverted fill, never a status colour.
    #[must_use]
    pub fn neutral(mut self) -> Self {
        self.fill = Fillcolor::Neutral;
        self
    }

    /// A level that is the reading itself, as a readout's is: filled in the ground's primary
    /// ink, never a status colour or the person's own.
    #[must_use]
    pub fn inked(mut self) -> Self {
        self.fill = Fillcolor::Ink;
        self
    }

    /// Bypasses the threshold bands.
    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.fill = Fillcolor::Fixed(color);
        self
    }

    #[must_use]
    pub fn with_style(mut self, style: GaugeStyle) -> Self {
        self.style = style;
        self
    }

    #[must_use]
    pub fn with_height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    fn resolve_color(&self, theme: &Theme) -> Color {
        match self.fill {
            Fillcolor::Threshold(t) => t.color(theme, self.frac),
            Fillcolor::Fixed(c) => c,
            Fillcolor::Neutral => theme.tokens.colors.intent.value_fill,
            Fillcolor::Ink => theme.tokens.colors.text_primary,
        }
    }

    /// Paint `reading.label` top-left and `reading.value` top-right of `rect`, over a track
    /// along its bottom filled to `reading.frac`.
    ///
    /// Each line takes its ink from the reading's [`GaugeLook`]; where the value leads, it keeps
    /// its own column at the end of the label's line and the label is elided a gap short of it,
    /// so a long label ends in an ellipsis rather than running into the reading.
    pub fn draw_at(ctx: &mut PaintCtx<'_>, rect: Rect, reading: &GaugeReading<'_>) {
        if rect.width() <= 0.0 {
            return;
        }
        let PaintCtx {
            scene,
            transform,
            text: text_renderer,
            theme,
        } = ctx.reborrow();
        let GaugeReading {
            frac,
            color,
            label,
            value,
            look,
        } = *reading;
        let label_style = theme.text(TextRole::Label);
        let value_style = look.value_style(theme);
        let lines = Self::lines_of(
            rect,
            theme,
            text_renderer,
            (label, value),
            look.value_leads,
            &label_style,
            &value_style,
        );
        if let Some((shown, line)) = &lines.label {
            text_renderer.draw_style(
                scene,
                shown.as_ref(),
                look.label.colour(theme),
                transform.pre_translate(Vec2::new(line.x0, line.y0)),
                None,
                &label_style,
            );
        }
        if let Some((shown, line)) = &lines.value {
            text_renderer.draw_style(
                scene,
                shown.as_ref(),
                look.value.colour(theme),
                transform.pre_translate(Vec2::new(line.x0, line.y0)),
                None,
                &value_style,
            );
        }

        let track = Self::track_of(rect);
        let radius = BAR_TRACK_H / 2.0;
        scene.fill(
            Fill::NonZero,
            transform,
            theme.tokens.colors.intent.value_track,
            None,
            &RoundedRect::from_rect(track, radius),
        );
        // A leading reading's trough reads by its edge: the wash alone stands too near the
        // panel it floats on to be seen, so the edge carries the non-text floor and the fill
        // stands on the wash.
        if look.value_leads {
            scene.stroke(
                &vello::kurbo::Stroke::new(1.0),
                transform,
                theme.tokens.colors.text_tertiary,
                None,
                &RoundedRect::from_rect(track.inset(0.5), radius),
            );
        }

        let frac = f64::from(frac.clamp(0.0, 1.0));
        if frac > 0.0 {
            let fill = Rect::new(
                track.x0,
                track.y0,
                track.x0 + track.width() * frac,
                track.y1,
            );
            scene.fill(
                Fill::NonZero,
                transform,
                color,
                None,
                &RoundedRect::from_rect(fill, radius),
            );
        }
    }

    /// The track a gauge's bar fills: the last [`BAR_TRACK_H`] of `rect`.
    fn track_of(rect: Rect) -> Rect {
        Rect::new(rect.x0, rect.y1 - BAR_TRACK_H, rect.x1, rect.y1)
    }

    /// The label and the value where a gauge draws them in `rect`: the label at the line's start,
    /// and the value right-aligned at its end; with `kept`, the value keeps its own column and the
    /// label is elided short of it.
    fn lines_of<'a>(
        rect: Rect,
        theme: &Theme,
        text: &mut TextRenderer,
        (label, value): (&'a str, &'a str),
        kept: bool,
        label_style: &TextStyle,
        value_style: &TextStyle,
    ) -> GaugeLines<'a> {
        let gap = f64::from(theme.tokens.spacing.s3);
        let (vw, vh) = if value.is_empty() {
            (0.0, 0.0)
        } else {
            let (w, h) = text.measure_style(value, None, value_style);
            (f64::from(w), f64::from(h))
        };
        let value = (!value.is_empty()).then(|| {
            let line = Rect::new(rect.x1 - vw, rect.y0, rect.x1, rect.y0 + vh);
            (std::borrow::Cow::Borrowed(value), line)
        });
        let label = (!label.is_empty()).then(|| {
            let room = if vw > 0.0 {
                (rect.width() - vw - gap).max(0.0)
            } else {
                rect.width()
            };
            let (lw, lh) = text.measure_style(label, None, label_style);
            let (shown, w) = if kept && f64::from(lw) > room {
                let shown = text.elide_to_width_style(
                    label,
                    tilo_ui_base::num::f32_of_f64(room),
                    label_style,
                );
                let (w, _) = text.measure_style(&shown, None, label_style);
                (std::borrow::Cow::Owned(shown), f64::from(w))
            } else {
                (std::borrow::Cow::Borrowed(label), f64::from(lw))
            };
            let line = Rect::new(rect.x0, rect.y0, rect.x0 + w, rect.y0 + f64::from(lh));
            (shown, line)
        });
        GaugeLines { label, value }
    }

    /// A label-less span gauge: `track` is the full rounded track and the
    /// fill covers `from..=to` of it (fractions, clamped and ordered) — a
    /// day's low–high on the week's range, an interval on a scale. `fill` is
    /// any brush, so a caller can lay one gradient across the whole track and
    /// let each span show its slice of it. An empty span still paints as a
    /// round dot the track's height wide, so a single value stays visible.
    pub fn draw_span(
        scene: &mut Scene,
        transform: Affine,
        track: Rect,
        theme: &Theme,
        (from, to): (f32, f32),
        fill: &Brush,
    ) {
        if track.width() <= 0.0 || track.height() <= 0.0 {
            return;
        }
        let radius = track.height() / 2.0;
        scene.fill(
            Fill::NonZero,
            transform,
            theme.tokens.colors.intent.value_track,
            None,
            &RoundedRect::from_rect(track, radius),
        );
        let (lo, hi) = {
            let (a, b) = (
                f64::from(from.clamp(0.0, 1.0)),
                f64::from(to.clamp(0.0, 1.0)),
            );
            (a.min(b), a.max(b))
        };
        let x0 = track.x0 + track.width() * lo;
        let x1 = (track.x0 + track.width() * hi).max(x0 + track.height());
        scene.fill(
            Fill::NonZero,
            transform,
            fill,
            None,
            &RoundedRect::new(x0, track.y0, x1, track.y1, radius),
        );
    }
}

/// Where a [`BarGauge`] draws its label and its value, as the last frame placed them.
#[derive(Clone, Copy, Debug)]
pub struct BarParts {
    /// The label's line, elided where the value's column needs the room.
    pub label: Rect,
    /// The value's line, right-aligned at the track's end.
    pub value: Rect,
}

impl BarGauge {
    /// The parts of the gauge as the last frame placed it.
    pub fn parts(&self, theme: &Theme, text: &mut TextRenderer) -> BarParts {
        let lines = Self::lines_of(
            self.rect,
            theme,
            text,
            (&self.label, &self.value),
            self.look.value_leads,
            &theme.text(TextRole::Label),
            &self.look.value_style(theme),
        );
        BarParts {
            label: lines.label.map_or(Rect::ZERO, |(_, line)| line),
            value: lines.value.map_or(Rect::ZERO, |(_, line)| line),
        }
    }
}

impl Widget for BarGauge {
    tilo_ui_base::described!();

    /// A leaf as wide as its parent and `self.height` tall, dirty until first placed.
    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &tilo_ui_base::theme::Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.layout_theme = theme.clone();
        let style = Style {
            size: Size {
                width: if self.fit_width {
                    taffy::Dimension::auto()
                } else {
                    taffy::Dimension::percent(1.0)
                },
                height: taffy::Dimension::length(self.height),
            },
            ..Default::default()
        };
        tilo_ui_base::widget::TaffyTreeExt::widget_leaf(taffy, style, node_map, self)
    }

    /// A fitted bar is as wide as its label and its value column, but no wider than the room it
    /// is given: a parent that caps it (the readout's pill) gets it at its own width, and the
    /// label elides inside rather than running past the parent. Its least is five glyphs, so a
    /// short word still leaves a bar long enough to read as a level.
    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        if !self.fit_width {
            return Size::ZERO;
        }
        let height = known.height.unwrap_or(self.height);
        let fitted = tilo_ui_base::num::f32_of_f64(self.fitted_width(text));
        let least = self.layout_theme.tokens.metrics.icon_lg * MIN_BAR_GLYPHS;
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::MinContent => fitted.min(least),
            taffy::AvailableSpace::MaxContent => fitted,
            taffy::AvailableSpace::Definite(room) => fitted.min(room),
        });
        Size { width, height }
    }

    tilo_ui_base::rect_geometry!();

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text_renderer, theme, mut env) = ctx.parts();
        // A reading that stepped eases to where it is going, so a bar that lands a level a key
        // pressed moves between them as a reading does rather than jumping.
        if !self.eases {
            self.drawn = tilo_ui_base::motion::MotionValue::new(f64::from(self.frac));
        } else if !self.drawn.target().total_cmp(&f64::from(self.frac)).is_eq() {
            self.drawn.set(
                f64::from(self.frac),
                tilo_ui_base::motion::Follow::READING.timing(
                    tilo_ui_base::motion::Direction::of(
                        f64::from(self.frac) >= self.drawn.target(),
                    ),
                    theme.motion(),
                    tilo_ui_base::tokens::MotionSource::Pointer,
                ),
                tilo_ui_base::motion::frame_now(),
            );
        }
        let reading = GaugeReading {
            frac: tilo_ui_base::num::f32_of_f64(self.drawn.get(tilo_ui_base::motion::frame_now())),
            color: self.resolve_color(theme),
            label: &self.label,
            value: &self.value,
            look: self.look,
        };
        BarGauge::draw_at(
            &mut PaintCtx::new(scene, transform, text_renderer, theme),
            self.rect,
            &reading,
        );
    }

    fn needs_redraw(&self) -> bool {
        // The bar keeps asking for frames while its fill is on its way to the value it shows.
        tilo_ui_base::widget::redraw_or_children(self.dirty, self)
            || self.drawn.is_moving(tilo_ui_base::motion::frame_now())
    }

    fn needs_animation_frame(&self) -> bool {
        self.drawn.is_moving(tilo_ui_base::motion::frame_now())
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        tilo_ui_base::widget::Widget::mark_children_drawn(self);
    }

    fn name(&self) -> &'static str {
        "BarGauge"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        // `label` names it; `value` is the caller's readout when present
        // (e.g. "3.2 GB"), else the fraction as a percentage. Both are
        // display strings, not FTL keys, so no lookup.
        let pct = pct(self.frac);
        let value = if self.value.is_empty() {
            format!("{pct}%")
        } else {
            self.value.clone()
        };
        let name = (!self.label.is_empty()).then(|| self.label.clone());
        Some(
            AccessNode::new(Role::ProgressBar)
                .with_optional_name(name)
                .with_value(value),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::text_render::TextRenderer;
    use vello_encoding::DrawTag;

    fn count_color_tags(scene: &Scene) -> usize {
        scene
            .encoding()
            .draw_tags
            .iter()
            .filter(|t| **t == DrawTag::COLOR)
            .count()
    }

    tilo_test_env::scenario! {
        fn gauges_and_progress_rings_paint_their_tracks_and_readouts;

        phase gauge_ring_and_bar_paint_tracks_labels_and_threshold_bands;
        {
            fn thresholds_pick_semantic_bands() {
                let theme = Theme::dark();
                let t = GaugeThresholds::default(); // warning 0.6, danger 0.85
                let s = &theme.tokens.colors.semantic;
                assert_eq!(t.color(&theme, 0.10), s.success);
                assert_eq!(t.color(&theme, 0.59), s.success);
                assert_eq!(t.color(&theme, 0.60), s.warning, "boundary is inclusive");
                assert_eq!(t.color(&theme, 0.84), s.warning);
                assert_eq!(t.color(&theme, 0.85), s.danger, "boundary is inclusive");
                assert_eq!(t.color(&theme, 1.0), s.danger);
            }

            thresholds_pick_semantic_bands();
        }

        phase a_progress_fill_reads_against_its_track_and_the_page_on_every_preset;
        {
            // What a person reads is the indicator: the fill. The track is one light neutral
            // under every bar, ring and gauge; the fill stands out from it and from the page.
            let min = tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST;
            for theme in [Theme::dark(), Theme::light(), Theme::high_contrast()] {
                let ground = theme.tokens.colors.surfaces.content;
                let track = theme.tokens.colors.intent.value_track;
                assert_ne!(track, ground, "{}: the track shows the extent", theme.name);
                for (what, fill) in [
                    ("ring", ProgressRingFace::new(0.5).fill_colour(&theme)),
                    ("bar", theme.tokens.colors.intent.value_fill),
                    (
                        "success ring",
                        ProgressRingFace::new(0.5)
                            .tone(Tone::Success)
                            .fill_colour(&theme),
                    ),
                    (
                        "level ring",
                        ProgressRingFace::new(0.9)
                            .level(GaugeThresholds::default())
                            .fill_colour(&theme),
                    ),
                ] {
                    for (on, against) in [("track", track), ("page", ground)] {
                        let ratio = tilo_ui_paint::color::contrast_ratio(fill, against);
                        assert!(
                            ratio >= min,
                            "{}: the {what}'s fill reads on the {on} at only {ratio:.2}:1",
                            theme.name
                        );
                    }
                }
            }
        }

        phase a_troughs_edge_reads_at_the_non_text_floor_on_every_ground;
        {
            use tilo_ui_base::a11y::contrast_ratio;
            let min = tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST;
            for theme in [Theme::dark(), Theme::light(), Theme::high_contrast()] {
                let s = &theme.tokens.colors.surfaces;
                for ground in [s.content, s.raised, s.overlay] {
                    let on = theme.on_ground(ground);
                    let edge = on.tokens.colors.text_tertiary;
                    let ratio = contrast_ratio(edge, ground);
                    assert!(
                        ratio >= min,
                        "{}: the trough's edge reads on {ground:?} at only {ratio:.2}:1",
                        theme.name
                    );
                }
            }
        }

        phase a_small_ring_holds_a_numeric_readout_and_follows_its_state;
        {
            let theme = Theme::dark();
            let plain = ProgressRingFace::new(0.5).size(ProgressRingSize::Small);
            let counting = plain.value("23");
            assert!(counting.diameter(&theme) > plain.diameter(&theme));
            let mut tr = TextRenderer::new();
            let mut scene = Scene::new();
            let side = counting.diameter(&theme);
            counting.paint(
                &mut PaintCtx::new(&mut scene, Affine::IDENTITY, &mut tr, &theme),
                Rect::new(0.0, 0.0, side, side),
            );
            assert!(
                !scene.encoding().resources.glyph_runs.is_empty(),
                "the seconds paint inside a small ring"
            );

            let state = tilo_ui_base::LocalState::new(30_u32);
            let mut ring = ProgressRing::from_state(&state, |left| {
                RingReading::new(f64::from(*left) / 30.0, left.to_string()).caption("seconds")
            })
            .size(ProgressRingSize::Small);
            assert_eq!(ring.value, "30");
            state.set(12);
            let doc = automerge::AutoCommit::new();
            ring.sync(&doc, &automerge::ROOT);
            assert_eq!(ring.value, "12");
            assert_eq!(ring.caption, "seconds");
            ring.set_caption("minutes");
            assert_eq!(ring.caption, "minutes");
        }

        phase progress_ring_sizes_readouts_and_semantics;
        {
            let theme = Theme::dark();
            assert!(
                ProgressRingSize::Small.diameter(&theme) < ProgressRingSize::Regular.diameter(&theme)
            );
            assert!(
                ProgressRingSize::Regular.diameter(&theme) < ProgressRingSize::Large.diameter(&theme)
            );
            let mut tr = TextRenderer::new();
            let mut empty = Scene::new();
            ProgressRingFace::new(0.0).paint(
                &mut PaintCtx::new(&mut empty, Affine::IDENTITY, &mut tr, &theme),
                Rect::new(0.0, 0.0, 120.0, 120.0),
            );
            let mut half = Scene::new();
            ProgressRingFace::new(0.5)
                .value("23")
                .caption("seconds")
                .paint(
                    &mut PaintCtx::new(&mut half, Affine::IDENTITY, &mut tr, &theme),
                    Rect::new(0.0, 0.0, 120.0, 120.0),
                );
            assert!(count_color_tags(&half) > count_color_tags(&empty));
            assert!(!half.encoding().resources.glyph_runs.is_empty());
            let hot = ProgressRingFace::new(0.9).level(GaugeThresholds::default());
            assert_eq!(hot.fill_colour(&theme), theme.tokens.colors.semantic.danger);
            let ring = ProgressRing::new(0.42).value("42%").caption("CPU");
            let node = Widget::accessibility(&ring).unwrap();
            assert_eq!(node.role, tilo_ui_base::a11y::Role::ProgressBar);
            assert_eq!(node.name.as_deref(), Some("CPU"));
            assert_eq!(node.value.as_deref(), Some("42%"));
        }

        phase a_bars_level_eases_to_the_next_and_turns_from_where_it_is;
        {
            fn draw_bar(bar: &mut BarGauge, theme: &Theme) {
                let mut scene = Scene::new();
                let mut text = TextRenderer::new();
                bar.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                    &mut scene,
                    Affine::IDENTITY,
                    &mut text,
                    theme,
                    tilo_ui_base::draw::DrawEnv::default(),
                ));
            }
            fn at(t0: tilo_ui_base::time::Instant, ms: u64) -> tilo_ui_base::time::Instant {
                t0.checked_add(tilo_ui_base::time::Duration::from_millis(ms))
                    .expect("in range")
            }
            let theme = Theme::dark();
            let mut bar = BarGauge::new(0.2).with_easing();
            tilo_ui_base::widget::layout::lay_out_detached(
                &mut bar,
                Rect::new(0.0, 0.0, 300.0, 40.0),
                &theme,
                &mut TextRenderer::new(),
            )
            .expect("the bar lays out");
            let t0 = tilo_ui_base::time::Instant::now();
            {
                let _at = tilo_ui_base::motion::pin_frame_at(t0);
                draw_bar(&mut bar, &theme);
                assert!((bar.filled_at(t0) - 0.2).abs() < 1e-6);
            }
            {
                let _at = tilo_ui_base::motion::pin_frame_at(at(t0, 10));
                bar.set(0.8, "Volume", "80%");
                draw_bar(&mut bar, &theme);
                assert!(bar.needs_animation_frame());
            }
            let drawn = {
                let _at = tilo_ui_base::motion::pin_frame_at(at(t0, 40));
                draw_bar(&mut bar, &theme);
                let filled = bar.filled_at(at(t0, 40));
                assert!(filled > 0.2 && filled < 0.8);
                assert!(bar.needs_redraw());
                filled
            };
            {
                let _at = tilo_ui_base::motion::pin_frame_at(at(t0, 800));
                draw_bar(&mut bar, &theme);
                assert!((bar.filled_at(at(t0, 800)) - 0.8).abs() < 1e-3);
                assert!(!bar.needs_animation_frame());
            }
            {
                let _at = tilo_ui_base::motion::pin_frame_at(at(t0, 810));
                bar.set(0.1, "Volume", "10%");
                draw_bar(&mut bar, &theme);
                assert!(
                    bar.filled_at(at(t0, 810)) > drawn.max(0.8) - 0.05
                );
            }
        }

        phase a_page_gauge_stands_at_its_reading;
        {
            // A gauge on a page shows the reading it is given at once: only a readout asks its
            // level to ease.
            let theme = Theme::dark();
            let mut bar = BarGauge::new(0.2);
            tilo_ui_base::widget::layout::lay_out_detached(
                &mut bar,
                Rect::new(0.0, 0.0, 300.0, 40.0),
                &theme,
                &mut TextRenderer::new(),
            )
            .expect("the bar lays out");
            bar.set(0.8, "Storage", "80%");
            let mut scene = Scene::new();
            let mut text = TextRenderer::new();
            bar.draw(&mut tilo_ui_base::draw::DrawCtx::new(
                &mut scene,
                Affine::IDENTITY,
                &mut text,
                &theme,
                tilo_ui_base::draw::DrawEnv::default(),
            ));
            let now = tilo_ui_base::motion::frame_now();
            assert!((bar.filled_at(now) - 0.8).abs() < 1e-6);
            assert!(!bar.needs_animation_frame());
        }

        phase the_gauge_looks_name_the_ink_each_line_takes;
        {
            let theme = Theme::dark();
            for (ink, colour) in [
                (GaugeInk::Primary, theme.tokens.colors.text_primary),
                (GaugeInk::Dim, theme.tokens.colors.text_dim),
            ] {
                assert_eq!(ink.colour(&theme), colour);
            }
            for (look, label, value, leads) in [
                (GaugeLook::default(), GaugeInk::Primary, GaugeInk::Dim, false),
                (GaugeLook::READOUT, GaugeInk::Dim, GaugeInk::Primary, true),
            ] {
                assert_eq!(
                    (look.label, look.value, look.value_leads),
                    (label, value, leads)
                );
            }
            // A share with no status (storage by kind, a quota) keeps the value fill every page
            // gauge has.
            assert_eq!(
                BarGauge::new(0.5).neutral().resolve_color(&theme),
                theme.tokens.colors.intent.value_fill
            );
        }

        phase an_inked_level_fills_in_the_panels_ink_under_every_emphasis;
        {
            // The readout's level is the reading itself: it fills in the panel's primary ink, with
            // no hue of its own, whether the person's emphasis is their own colour or a tint,
            // and it reads on the trough it sits in.
            use tilo_ui_base::a11y::contrast_ratio;
            use tilo_ui_base::color::Oklch;
            use tilo_ui_base::theme::{Preset, PresetDesign as _};
            let tinted = |preset: Preset, hue: f32| {
                let mut document = preset.document();
                document.emphasis = tilo_ui_base::tokens::palette::Emphasis::Tinted { hue };
                Theme::from_document(&document).expect("the tinted theme builds")
            };
            for theme in [
                Theme::dark(),
                Theme::light(),
                tinted(Preset::Dark, 150.0),
                tinted(Preset::Light, 30.0),
                Theme::preset(Preset::MossDark),
                Theme::preset(Preset::PaperLight),
            ] {
                let panel = tilo_ui_base::chrome::shell::on_panel(&theme);
                assert!(
                    Oklch::from_color(panel.tokens.colors.intent.accent).c > 0.03,
                    "{}: the emphasis this theme is tested under has a hue",
                    theme.name
                );
                for level in [0.1_f32, 0.7, 0.95] {
                    let fill = BarGauge::new(level).inked().resolve_color(&panel);
                    assert_eq!(fill, panel.tokens.colors.text_primary);
                    let chroma = Oklch::from_color(fill).c;
                    assert!(
                        chroma < 0.03,
                        "{}: the level's fill carries a hue (chroma {chroma:.3})",
                        theme.name
                    );
                    let ratio = contrast_ratio(fill, panel.tokens.colors.intent.value_track);
                    assert!(
                        ratio >= tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST,
                        "{}: the drawn fill reads on the drawn trough at only {ratio:.2}:1",
                        theme.name
                    );
                }
            }
        }

        phase a_long_label_stops_clear_of_the_value;
        {
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let mut bar = BarGauge::new(0.5)
                .with_label(
                    "Studio monitoring headphones over there on the shelf beside the desk",
                    "65%",
                )
                .with_look(GaugeLook::READOUT);
            tilo_ui_base::widget::layout::lay_out_detached(
                &mut bar,
                Rect::new(0.0, 0.0, 180.0, 40.0),
                &theme,
                &mut text,
            )
            .expect("the bar lays out");
            let parts = bar.parts(&theme, &mut text);
            assert!(parts.label.width() > 0.0);
            assert!(
                parts.label.x1 <= parts.value.x0
            );
            assert_eq!(parts.value.x1, bar.rect.x1);
        }

        phase a_stepped_value_eases_to_the_next;
        {
            let mut ring = ProgressRing::new(0.0);
            assert_eq!(ring.face().frac, 0.0, "it starts where it is set");
            ring.set(0.8, "8.0");
            assert_eq!(ring.frac, 0.8, "the reading is what it is going to");
            // Drawing starts the motion, and the frames it asks for carry it there.
            let frame = tilo_ui_base::motion::pin_frame();
            let start = tilo_ui_base::motion::frame_now();
            let drawn = {
                ring.drawn.set(
                    ring.frac,
                    tilo_ui_base::motion::Follow::READING.timing(
                        tilo_ui_base::motion::Direction::Enter,
                        Theme::dark().motion(),
                        tilo_ui_base::tokens::MotionSource::Pointer,
                    ),
                    start,
                );
                ring.face().frac
            };
            assert!(drawn < 0.8, "it has not jumped to the value: {drawn}");
            drop(frame);
            let _later = tilo_ui_base::motion::pin_frame_at(start + tilo_process_services::time::Duration::from_millis(40));
            assert!(ring.face().frac > drawn, "it eases there");
        }

    }
}
