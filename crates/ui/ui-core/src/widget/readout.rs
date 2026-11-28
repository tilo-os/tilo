//! Readout widget — the transient pill that answers something that just changed and is invisible
//! or unreadable in itself: a volume or brightness key, a mode a chord switched, a transport key.
//!
//! It is composed from the pieces every other view is: a [`IconWidget`] leading a [`BarGauge`] that
//! reads the level and its value in one shape, or a [`Text`] and the [`InputHint`] of the chord
//! that asked for a mode. The pill itself owns only its panel, its coming and going and its
//! placement: the bar's spring, the label's and value's inks and the keycaps are the shared
//! pieces' own.
//!
//! Two properties of the pill are the point of it:
//! - its width does not change with its reading: the value keeps a column as wide as the widest
//!   reading the caller ever shows (so 9% and 100% are one pill), and a muted level keeps the bar
//!   it had while its fill empties, so the shape still agrees with a crossed-out glyph;
//! - its motion is one interruptible spring: a readout changed while it stands goes on from the
//!   level it is drawn at, and a hide it reverses closes and opens from where it is drawn.

use std::collections::HashMap;

use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::a11y::{AccessNode, Politeness, Role};
use tilo_ui_base::component::Described as _;
use tilo_ui_base::icons::{Icon, LUCIDE_DEFAULT_STROKE_PX};
use tilo_ui_base::input::{InputBinding, KeyboardBinding};
use tilo_ui_base::interaction::InteractionEnvironment;
use tilo_ui_base::motion::{Presence, Transient};
use tilo_ui_base::platform::PlatformConventions;
use tilo_ui_base::text_render::{TextRenderer, TextWeight};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::{EffectiveMotion, MotionSource, TextRole};
use tilo_ui_base::widget::{TaffyTreeExt as _, Tone, Widget, layout_rect};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{BlendMode, Fill};

use crate::widget::icon::{IconProps, IconSize, IconWidget};
use crate::widget::input_hint::LegendConventions;
use crate::widget::text::{Text, TextProps};
use crate::widget::{BarGauge, GaugeInk, GaugeInks, InputHint, Row};

#[path = "readout_component.rs"]
mod component;
pub use component::{GlyphInk, ReadoutProps};

/// How wide the pill's content grows, in glyphs, before it stops and cuts the words with an
/// ellipsis instead: a long device name widens the pill to a point, never across the display.
pub const WIDEST_GLYPHS: f64 = 12.0;

/// The shortest the bar is: a short word still leaves a bar long enough to read as a level rather
/// than a dash.
const BAR: f64 = tilo_ui_base::tokens::Metrics::BASE.icon_lg as f64 * 5.0;

/// The spacing and sizes a pill's geometry is made of, read once from the theme.
#[derive(Clone, Copy, Debug)]
struct Metrics {
    icon: f64,
    pad: f64,
    gap: f64,
    vpad: f64,
    bar_gap: f64,
    bar: f64,
}

impl Metrics {
    fn of(theme: &Theme) -> Self {
        let spacing = &theme.tokens.spacing;
        let bar_gap = f64::from(spacing.s2);
        Self {
            icon: f64::from(theme.tokens.metrics.icon_lg),
            pad: f64::from(spacing.s4),
            gap: f64::from(spacing.s3),
            vpad: f64::from(spacing.s3),
            bar_gap,
            bar: bar_gap.max(6.0),
        }
    }
}

/// What the pill reads, measured: its words, its value, and the chord that asked for it.
struct Words {
    /// The height of the words' line.
    line_h: f64,
    /// The width the widest line needs: what the bar spans and the pill is as wide as.
    content: f64,
    /// The chord's own size, where one asked: the keycaps the hint draws.
    chord: Option<(f64, f64)>,
}

impl Words {
    /// `props`' lines, measured: a level's words and value above a bar as wide as the widest
    /// reading, or a mode's words and its chord.
    fn of(props: &ReadoutProps, theme: &Theme, text: &mut TextRenderer, metrics: Metrics) -> Self {
        // A level's name is the bar's own label; a mode's words are the larger line beside its
        // chord, so they are measured as that line is set.
        let mut label_style = theme.text(TextRole::Label);
        if props.level.is_none() {
            label_style = label_style.with_weight(TextWeight::Medium);
        }
        let (name_w, _) = text.measure_style(&props.name, None, &label_style);
        let name_w = f64::from(name_w);
        let line_h = f64::from(label_style.line_height_px());
        let value_style = theme.text(TextRole::Caption).numeric();
        let mut content = name_w;
        let chord = props
            .chord
            .as_ref()
            .filter(|chord| !chord.is_empty())
            .map(|chord| {
                let w = InputHint::measure_width(
                    &InputBinding::Keyboard(chord_binding(chord)),
                    conventions(),
                    text,
                    theme,
                );
                content += metrics.gap + w;
                (w, InputHint::keycap_height(theme))
            });
        let mut slot = 0.0_f64;
        if props.level.is_some() {
            for widest in [&props.value_widest, &props.value].into_iter().flatten() {
                let (w, _) = text.measure_style(widest, None, &value_style);
                slot = slot.max(f64::from(w));
            }
            content = (name_w + metrics.gap + slot).max(BAR);
        }
        Self {
            line_h,
            content,
            chord,
        }
    }

    /// The width the pill takes with these words.
    fn pill_width(&self, metrics: Metrics) -> f64 {
        let cap = metrics.icon * WIDEST_GLYPHS;
        2.0 * metrics.pad + metrics.icon + metrics.gap + self.content.min(cap)
    }

    /// The height the pill takes: two rows for a level (the words and the value over the bar), one
    /// for a mode.
    fn pill_height(&self, metrics: Metrics, levels: bool) -> f64 {
        let body = if levels {
            metrics.icon.max(self.line_h) + metrics.bar_gap + metrics.bar
        } else {
            metrics
                .icon
                .max(self.line_h)
                .max(self.chord.map_or(0.0, |(_, h)| h))
        };
        body + 2.0 * metrics.vpad
    }
}

/// What the pill is made of: a change of these rebuilds its children, while a change of what they
/// say updates them where they stand, so the bar's spring goes on from where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    glyph: bool,
    level: bool,
    chord: bool,
}

impl Shape {
    fn of(props: &ReadoutProps) -> Self {
        Self {
            glyph: props.glyph.is_some(),
            level: props.level.is_some(),
            chord: props.chord.as_ref().is_some_and(|chord| !chord.is_empty()),
        }
    }
}

/// The transient readout: a glyph, what it read, and, where it reads an amount, a bar and its value.
pub struct Readout {
    props: ReadoutProps,
    /// Its coming and going, on the readout's motion: one spring for both, so a hide it reverses
    /// starts from where it is drawn.
    presence: Presence,
    /// The motion the last frame drew with.
    motion: Option<EffectiveMotion>,
    /// The row the pill is made of: its glyph and its reading, or its words and its chord.
    child: Option<Row>,
    metrics: Option<Metrics>,
    /// The theme the last build measured against: `size_before_solve` and `measure` have none.
    layout_theme: Option<Theme>,
    rect: Rect,
    laid_out: bool,
    /// The reading as it last changed, so a changed one repaints and a repeated frame does not.
    revision: u64,
    /// What the last frame drew: the reading's revision, and how open it was.
    drawn: Option<(u64, bool)>,
}

impl Default for Readout {
    fn default() -> Self {
        Self::new()
    }
}

impl Readout {
    #[must_use]
    pub fn new() -> Self {
        Self {
            props: ReadoutProps::default(),
            presence: Presence::closed(),
            motion: None,
            child: None,
            metrics: None,
            layout_theme: None,
            rect: Rect::ZERO,
            laid_out: false,
            revision: 0,
            drawn: None,
        }
    }

    /// The readout `props` describe: it comes in on its first frame, so a reading raised the moment
    /// its widget is built is still a pill arriving rather than one appearing whole.
    pub(crate) fn take(props: ReadoutProps) -> Self {
        let mut readout = Self::new();
        readout.set_props(props);
        readout
    }

    /// Where the bar is headed: the level, or nothing while it reads words only.
    fn target(&self) -> f64 {
        self.props.level.map_or(0.0, |level| level.clamp(0.0, 1.0))
    }

    /// How open the pill is drawn at `now`, `0..=1`: its show and hide are one interruptible
    /// spring, never a fresh fade.
    #[must_use]
    pub fn openness_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        self.presence.progress(now)
    }

    /// How full the bar is drawn at `now`, as its own spring carries it.
    #[must_use]
    pub fn filled_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        self.bar()
            .map_or(0.0, |bar| bar.filled_at(now).clamp(0.0, 1.0))
    }

    /// How far the pill is drawn below its place at `now`: it rises into place as it comes and
    /// sinks as it goes, on the same spring. Reduced motion draws it where it belongs.
    #[must_use]
    pub fn slide_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        if self.motion.is_some_and(|motion| !motion.moves()) {
            return 0.0;
        }
        let rise = f64::from(tilo_ui_base::tokens::Spacing::BASE.s2);
        rise * (1.0 - self.openness_at(now).clamp(0.0, 1.0))
    }

    /// Whether the pill is drawn at `now`.
    #[must_use]
    pub fn is_up(&self, now: tilo_ui_base::time::Instant) -> bool {
        self.presence.is_visible(now)
    }

    /// The width the pill takes, `0` before a frame measured it.
    #[must_use]
    pub fn pill_width(&self) -> f64 {
        self.rect.width()
    }

    /// The pill's rect, as the last frame laid it out.
    #[must_use]
    pub fn pill_rect(&self) -> Rect {
        self.rect
    }

    /// The inks the glyph child takes for what it reads: lit where the thing it names is on,
    /// dimmed where it is off, and warning where it asks for the person's attention.
    #[must_use]
    pub fn glyph_ink(&self, theme: &Theme) -> vello::peniko::Color {
        let colors = &theme.tokens.colors;
        match self.props.glyph_ink {
            GlyphInk::Lit => colors.text_primary,
            GlyphInk::Dim => colors.text_dim,
            GlyphInk::Warn => colors.semantic.warning,
        }
    }

    /// The inks a level's label and value take: the label recedes under the glyph, and the value
    /// leads unless it stands for nothing (a muted output).
    fn inks(&self) -> GaugeInks {
        GaugeInks {
            label: GaugeInk::Dim,
            value: if self.props.value_dim {
                GaugeInk::Dim
            } else {
                GaugeInk::Primary
            },
        }
    }

    /// The line a person who cannot see it is told, while it stands.
    #[must_use]
    pub fn spoken(&self) -> Option<String> {
        if let Some(spoken) = &self.props.spoken {
            return Some(spoken.clone());
        }
        Some(match &self.props.value {
            Some(value) if !value.is_empty() => format!("{}, {value}", self.props.name),
            _ => self.props.name.clone(),
        })
    }

    /// The row the pill is built from: the glyph leading a level's bar, or a mode's words and the
    /// chord that asked for them.
    fn build_body(&self, theme: &Theme) -> Row {
        let metrics = self.metrics.unwrap_or_else(|| Metrics::of(theme));
        let mut row = Row::new()
            .with_padding(
                tilo_ui_base::num::f32_of_f64(metrics.pad),
                tilo_ui_base::num::f32_of_f64(metrics.vpad),
            )
            .with_gap(tilo_ui_base::num::f32_of_f64(metrics.gap))
            .no_wrap();
        if let Some(glyph) = self.props.glyph {
            row = row.push(Box::new(icon_widget(glyph, self.props.glyph_ink)));
        }
        if self.props.level.is_some() {
            let line_h = f64::from(theme.text(TextRole::Label).line_height_px());
            let height = metrics.icon.max(line_h) + metrics.bar_gap + metrics.bar;
            let bar = BarGauge::new(tilo_ui_base::num::f32_of_f64(self.target()))
                .with_label(
                    self.props.name.as_str(),
                    self.props.value.as_deref().unwrap_or(""),
                )
                .with_height(tilo_ui_base::num::f32_of_f64(height))
                .with_ink()
                .with_inks(self.inks());
            row = row.push(Box::new(bar));
        } else {
            row = row.push(Box::new(words(self.props.name.as_str())));
            if let Some(chord) = self.props.chord.as_ref().filter(|chord| !chord.is_empty()) {
                row = row.push(Box::new(InputHint::keyboard(chord_binding(chord))));
            }
        }
        row
    }

    /// Take the reading that changed into the children that stand: a new level feeds the bar's
    /// spring, new words a text, a new chord its keycaps, and a new glyph its ink. The pieces stay
    /// where they are, so the bar goes on from the share it is drawn at.
    fn refresh(&mut self) {
        let Some(child) = self.child.as_mut() else {
            return;
        };
        let props = &self.props;
        let ink = props.glyph_ink;
        let level = props.level.map(|level| {
            (
                tilo_ui_base::num::f32_of_f64(level.clamp(0.0, 1.0)),
                props.name.clone(),
                props.value.clone().unwrap_or_default(),
            )
        });
        let inks = GaugeInks {
            label: GaugeInk::Dim,
            value: if props.value_dim {
                GaugeInk::Dim
            } else {
                GaugeInk::Primary
            },
        };
        let chord = props
            .chord
            .as_ref()
            .filter(|chord| !chord.is_empty())
            .map(|chord| chord_binding(chord));
        let words = level.is_none().then(|| props.name.clone());
        for widget in child.children_mut() {
            if let Some(widget) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<IconWidget>())
                && let Some(icon) = props.glyph
            {
                widget.set_props(IconProps {
                    icon,
                    size: Some(IconSize::Large),
                    secondary: ink == GlyphInk::Dim,
                    accent: false,
                    tone: (ink == GlyphInk::Warn).then_some(Tone::Warning),
                    description: None,
                });
            } else if let Some(widget) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<BarGauge>())
                && let Some((frac, label, value)) = &level
            {
                widget.set(*frac, label, value);
                widget.set_inks(inks);
            } else if let Some(widget) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<Text>())
                && let Some(words) = &words
            {
                widget.set_props(TextProps {
                    value: words.clone(),
                    role: TextRole::Label,
                    truncate: true,
                    ..TextProps::default()
                });
            } else if let Some(widget) = widget
                .as_any_mut()
                .and_then(|any| any.downcast_mut::<InputHint>())
                && let Some(chord) = &chord
            {
                widget.set_binding(InputBinding::Keyboard(chord.clone()));
            }
        }
    }

    /// Take the readout's own coming and going into account at `now`: start its show or hide where
    /// the caller asked.
    fn follow(&mut self, now: tilo_ui_base::time::Instant) {
        let Some(motion) = self.motion else {
            return;
        };
        self.presence.show(
            self.props.visible,
            Transient::READOUT,
            motion,
            MotionSource::Pointer,
            now,
        );
    }

    /// Whether a frame is owed: the pill is going, or the bar is still moving.
    fn is_moving(&self, now: tilo_ui_base::time::Instant) -> bool {
        self.presence.is_moving(now)
            || self
                .child
                .as_ref()
                .is_some_and(|child| child.needs_animation_frame())
    }

    /// Paint the panel and draw the pills' pieces on it as far as it has come.
    fn paint(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        now: tilo_ui_base::time::Instant,
        env: &tilo_ui_base::draw::DrawEnv<'_>,
    ) {
        let openness = self.presence.progress(now);
        let alpha = tilo_ui_base::motion::unit_opacity(openness);
        if alpha <= 0.0 || !self.presence.is_visible(now) {
            return;
        }
        let slide = self.slide_at(now);
        let transform = transform.then_translate((0.0, slide).into());
        let faded = alpha < 0.999;
        if faded {
            scene.push_layer(
                Fill::NonZero,
                BlendMode::default(),
                alpha,
                transform,
                &self.rect,
            );
        }
        let painted =
            tilo_ui_base::chrome::shell::paint_panel(scene, transform, self.rect, theme, 1.0);
        if let Some(child) = self.child.as_mut() {
            tilo_ui_base::widget::draw_child(child, scene, transform, text, &painted.theme, env);
        }
        if faded {
            scene.pop_layer();
        }
    }

    /// The bar the pill draws, where it reads a level.
    fn bar(&self) -> Option<&BarGauge> {
        let child = self.child.as_ref()?;
        Widget::children(child)
            .into_iter()
            .find_map(|widget| widget.as_any()?.downcast_ref::<BarGauge>())
    }

    /// What the next frame must draw that the last one did not.
    fn drawn_key(&self) -> (u64, bool) {
        (
            self.revision,
            self.presence.is_visible(tilo_ui_base::motion::frame_now()),
        )
    }
}

/// A widget that leads a level's reading: the glyph at the pill's own size and stroke, inked for
/// what it says.
fn icon_widget(icon: Icon, ink: GlyphInk) -> IconWidget {
    let widget = IconWidget::new(icon)
        .sized(IconSize::Large)
        .with_stroke(LUCIDE_DEFAULT_STROKE_PX * 1.4);
    match ink {
        GlyphInk::Lit => widget,
        GlyphInk::Dim => widget.dim(),
        GlyphInk::Warn => widget.tone(Tone::Warning),
    }
}

/// A mode's words: the line a person reads, elided at the cap rather than running past the chord.
fn words(name: &str) -> Text {
    Text::new(name)
        .with_role(TextRole::Label)
        .with_weight(TextWeight::Medium)
        .with_truncate(true)
}

/// The platform the pill's keycaps are labelled for: the host sets the real one on the tree.
fn conventions() -> LegendConventions {
    LegendConventions::new(
        PlatformConventions::default(),
        &InteractionEnvironment::default(),
    )
}

/// The chord `text` names, as the shared keycap legend reads it: the display's own symbols
/// (`⌃`, `⌥`, `⇧`, `⌘`) and spelled modifiers alike, separated by `+` where a caller spells them.
fn chord_binding(text: &str) -> KeyboardBinding {
    let mut tokens: Vec<String> = Vec::new();
    let mut key = String::new();
    let mut flush = |tokens: &mut Vec<String>, key: &mut String| {
        if !key.is_empty() {
            tokens.push(std::mem::take(key));
        }
    };
    for symbol in text.chars() {
        match symbol {
            '⌃' => {
                flush(&mut tokens, &mut key);
                tokens.push("Ctrl".to_owned());
            }
            '⌥' => {
                flush(&mut tokens, &mut key);
                tokens.push("Alt".to_owned());
            }
            '⇧' => {
                flush(&mut tokens, &mut key);
                tokens.push("Shift".to_owned());
            }
            '⌘' => {
                flush(&mut tokens, &mut key);
                tokens.push("Super".to_owned());
            }
            '+' => flush(&mut tokens, &mut key),
            other if other.is_whitespace() => flush(&mut tokens, &mut key),
            other => key.push(other),
        }
    }
    flush(&mut tokens, &mut key);
    if tokens.is_empty() {
        tokens.push(text.to_owned());
    }
    KeyboardBinding::from_keys(tokens.iter().map(String::as_str))
}

impl Widget for Readout {
    tilo_ui_base::described!();

    fn name(&self) -> &'static str {
        "Readout"
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.metrics = Some(Metrics::of(theme));
        self.layout_theme = Some(theme.clone());
        self.laid_out = false;
        if self.child.is_none() {
            self.child = Some(self.build_body(theme));
        } else {
            self.refresh();
        }
        let style = Style {
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Row,
            align_items: Some(taffy::AlignItems::Stretch),
            ..Default::default()
        };
        let Some(child) = self.child.as_mut() else {
            return taffy.widget_leaf(style, node_map, self);
        };
        let child = child.build_layout(taffy, theme, node_map);
        taffy.widget_node(style, &[child], node_map, self)
    }

    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        let (Some(metrics), Some(theme)) = (self.metrics, self.layout_theme.as_ref()) else {
            return;
        };
        let words = Words::of(&self.props, theme, text, metrics);
        let size = Size {
            width: Dimension::length(tilo_ui_base::num::f32_of_f64(words.pill_width(metrics))),
            height: Dimension::length(tilo_ui_base::num::f32_of_f64(
                words.pill_height(metrics, self.props.level.is_some()),
            )),
        };
        let Ok(style) = taffy.style(node) else {
            return;
        };
        if style.size == size {
            return;
        }
        let mut style = style.clone();
        style.size = size;
        let _ = taffy.set_style(node, style);
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        _available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        let (Some(metrics), Some(theme)) = (self.metrics, self.layout_theme.clone()) else {
            return Size::ZERO;
        };
        let words = Words::of(&self.props, &theme, text, metrics);
        Size {
            width: known
                .width
                .unwrap_or_else(|| tilo_ui_base::num::f32_of_f64(words.pill_width(metrics))),
            height: known.height.unwrap_or_else(|| {
                tilo_ui_base::num::f32_of_f64(
                    words.pill_height(metrics, self.props.level.is_some()),
                )
            }),
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = layout_rect(taffy, node, origin);
        let children = taffy.children(node).unwrap_or_default();
        if let (Some(child), Some(&child_node)) = (self.child.as_mut(), children.first()) {
            child.apply_layout(taffy, child_node, self.rect.origin());
        }
        self.laid_out = true;
    }

    fn is_layout_dirty(&self) -> bool {
        !self.laid_out
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.motion = Some(self.props.motion.over(theme.motion()));
        let now = tilo_ui_base::motion::frame_now();
        self.follow(now);
        self.refresh();
        if self.presence.is_visible(now) && !self.props.name.is_empty() {
            self.paint(scene, transform, text, theme, now, &env);
        }
        self.drawn = Some(self.drawn_key());
    }

    fn needs_redraw(&self) -> bool {
        let now = tilo_ui_base::motion::frame_now();
        self.drawn != Some(self.drawn_key()) || self.is_moving(now)
    }

    fn needs_animation_frame(&self) -> bool {
        self.is_moving(tilo_ui_base::motion::frame_now())
    }

    /// A polite message with the readout's line, while it stands: a person who cannot see the pill
    /// is told what changed as it changes, and nothing once it is gone. The pieces it is made of
    /// say nothing of their own, so the line is heard once.
    fn accessibility(&self) -> Option<AccessNode> {
        if !self.presence.is_visible(tilo_ui_base::motion::frame_now()) {
            return None;
        }
        let spoken = self.spoken().filter(|spoken| !spoken.is_empty())?;
        Some(
            AccessNode::new(Role::Label)
                .with_name(spoken)
                .with_live(Politeness::Polite)
                .with_bounds(self.rect),
        )
    }

    /// The pills' pieces are the words the readout already says, so they are not exported again
    /// beside it: assistive technology hears the line once.
    fn accessibility_represents_child(&self, _child_index: usize) -> bool {
        true
    }
}

#[cfg(test)]
impl Readout {
    /// The part of the pill named `name`, as the last frame placed it.
    pub(crate) fn part_rect(&self, name: &str) -> Option<Rect> {
        let child = self.child.as_ref()?;
        Widget::children(child)
            .into_iter()
            .find(|widget| widget.name() == name)
            .map(Widget::get_rect)
    }
}

#[cfg(test)]
#[path = "readout_tests.rs"]
mod tests;
