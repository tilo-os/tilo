//! Readout widget — the transient pill that answers something that just changed and is invisible
//! or unreadable in itself: a volume or brightness key, a mode a chord switched.
//! It is composed from the pieces every other view is: a [`IconWidget`] leading a [`BarGauge`], or
//! a [`Text`] and the [`InputHint`] of the chord. The pill owns only its panel, its coming and
//! going and its placement; the bar's spring and inks and the keycaps are the shared pieces' own.

use std::collections::HashMap;

use taffy::{Dimension, NodeId, Style, TaffyTree};
use tilo_ui_base::a11y::{AccessNode, AccessState, Politeness, Role};
use tilo_ui_base::component::Described as _;
use tilo_ui_base::icons::{Icon, LUCIDE_DEFAULT_STROKE_PX};
use tilo_ui_base::input::{InputBinding, KeyboardBinding};
use tilo_ui_base::motion::{Presence, Transient};
use tilo_ui_base::text_render::{TextRenderer, TextWeight};
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::{EffectiveMotion, MotionSource, TextRole};
use tilo_ui_base::widget::{TaffyTreeExt as _, Tone, Widget, layout_rect};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};

use crate::widget::InputHint;
use crate::widget::icon::{IconProps, IconSize, IconWidget};
use tilo_ui_controls::widget::text::{Text, TextProps};
use tilo_ui_controls::widget::{BarGauge, GaugeInk, GaugeLook, Row};

#[path = "readout_component.rs"]
mod component;
pub use component::{GlyphInk, ReadoutProps};

/// How wide the pill's content grows, in glyphs, before it elides.
pub const WIDEST_GLYPHS: f64 = 12.0;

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

    fn cap(&self) -> f64 {
        self.icon * WIDEST_GLYPHS
    }
}

/// The transient readout: a glyph, what it read, and, where it reads an amount, a bar and its value.
pub struct Readout {
    props: ReadoutProps,
    /// Its one coming-and-going spring; a hide it reverses starts from where it is drawn.
    presence: Presence,
    /// The motion the last frame drew with.
    motion: Option<EffectiveMotion>,
    /// The row the pill is made of: its glyph and its reading, or its words and its chord.
    child: Option<Row>,
    metrics: Option<Metrics>,
    rect: Rect,
    /// The pixels the panel and its shadow may paint: what a frame repaints when the pill moves.
    bounds: Rect,
    laid_out: bool,
    /// The reading as it last changed, so a changed one repaints and a repeated frame does not.
    revision: u64,
    /// What the last frame drew: the reading's revision, and how open it was.
    drawn: Option<(u64, bool)>,
    /// The last frame's host composited the pill itself ([`crate::lift::over_windows`]): the
    /// frame holds none of it, so its rise and fade damage nothing there.
    left_the_frame: bool,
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
            rect: Rect::ZERO,
            bounds: Rect::ZERO,
            laid_out: false,
            revision: 0,
            drawn: None,
            left_the_frame: false,
        }
    }

    /// The readout `props` describe, arriving from its first frame.
    pub(crate) fn take(props: ReadoutProps) -> Self {
        let mut readout = Self::new();
        readout.set_props(props);
        readout
    }

    fn target(&self) -> f64 {
        self.props.level.map_or(0.0, |level| level.clamp(0.0, 1.0))
    }

    /// How open the pill is drawn at `now`, `0..=1`.
    #[must_use]
    pub fn openness_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        self.presence.progress(now)
    }

    #[must_use]
    pub fn filled_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        self.bar()
            .map_or(0.0, |bar| bar.filled_at(now).clamp(0.0, 1.0))
    }

    /// How far below its place it is drawn: it rises in and sinks out, never under reduced motion.
    #[must_use]
    pub fn slide_at(&self, now: tilo_ui_base::time::Instant) -> f64 {
        if self.motion.is_some_and(|motion| !motion.moves()) {
            return 0.0;
        }
        let rise = f64::from(tilo_ui_base::tokens::Spacing::BASE.s2);
        rise * (1.0 - self.openness_at(now).clamp(0.0, 1.0))
    }

    #[must_use]
    pub fn is_up(&self, now: tilo_ui_base::time::Instant) -> bool {
        self.presence.is_visible(now)
    }

    #[must_use]
    pub fn pill_width(&self) -> f64 {
        self.rect.width()
    }

    #[must_use]
    pub fn glyph_ink(&self, theme: &Theme) -> vello::peniko::Color {
        let colors = &theme.tokens.colors;
        match self.props.glyph_ink {
            GlyphInk::Lit => colors.text_primary,
            GlyphInk::Dim => colors.text_dim,
            GlyphInk::Warn => colors.semantic.warning,
        }
    }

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

    fn build_body(&self, theme: &Theme) -> Row {
        let metrics = self.metrics.unwrap_or_else(|| Metrics::of(theme));
        let mut row = Row::new()
            .with_padding(
                tilo_ui_base::num::f32_of_f64(metrics.pad),
                tilo_ui_base::num::f32_of_f64(metrics.vpad),
            )
            .with_gap(tilo_ui_base::num::f32_of_f64(metrics.gap))
            .with_intrinsic_width()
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
                .with_widest(self.props.value_widest.as_deref().unwrap_or(""))
                .with_fit()
                .with_easing()
                .with_height(tilo_ui_base::num::f32_of_f64(height))
                .inked()
                .with_look(look(self.props.value_dim));
            row = row.push(Box::new(bar));
        } else {
            row = row.push(Box::new(words(self.props.name.as_str())));
            if let Some(chord) = self.props.chord.as_ref().filter(|chord| !chord.is_empty()) {
                row = row.push(Box::new(InputHint::keyboard(chord_binding(chord))));
            }
        }
        row
    }

    fn refresh(&mut self) {
        let props = &self.props;
        let ink = props.glyph_ink;
        let level = props.level.map(|level| {
            (
                tilo_ui_base::num::f32_of_f64(level.clamp(0.0, 1.0)),
                props.name.clone(),
                props.value.clone().unwrap_or_default(),
            )
        });
        let widest = props.value_widest.clone().unwrap_or_default();
        let look = look(props.value_dim);
        let chord = props
            .chord
            .as_ref()
            .filter(|chord| !chord.is_empty())
            .map(|chord| chord_binding(chord));
        let words = level.is_none().then(|| props.name.clone());
        let glyph = props.glyph;
        let Some(row) = self.child.as_mut() else {
            return;
        };
        if let Some(glyph) = glyph
            && let Some(icon) = row.child_mut::<IconWidget>()
        {
            icon.set_props(icon_props(glyph, ink));
        }
        if let Some((frac, label, value)) = &level
            && let Some(bar) = row.child_mut::<BarGauge>()
        {
            bar.set(*frac, label, value);
            bar.set_widest(widest);
            bar.set_look(look);
        }
        if let Some(words) = &words
            && let Some(text) = row.child_mut::<Text>()
        {
            text.set_props(TextProps {
                value: words.clone(),
                role: TextRole::Label,
                truncate: true,
                ..TextProps::default()
            });
        }
        if let Some(chord) = &chord
            && let Some(hint) = row.child_mut::<InputHint>()
        {
            hint.set_binding(InputBinding::Keyboard(chord.clone()));
        }
    }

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

    fn is_moving(&self, now: tilo_ui_base::time::Instant) -> bool {
        self.presence.is_moving(now)
            || self
                .child
                .as_ref()
                .is_some_and(|child| child.needs_animation_frame())
    }

    /// Paint the panel and draw its pieces, at rest: its rise and fade are the pose it is drawn
    /// in.
    fn paint(
        &mut self,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        env: &tilo_ui_base::draw::DrawEnv<'_>,
    ) {
        let painted =
            tilo_ui_base::chrome::shell::paint_panel(scene, transform, self.rect, theme, 1.0);
        if let Some(child) = self.child.as_mut() {
            tilo_ui_base::widget::draw_child(child, scene, transform, text, &painted.theme, env);
        }
    }

    fn bar(&self) -> Option<&BarGauge> {
        let child = self.child.as_ref()?;
        Widget::children(child)
            .into_iter()
            .find_map(|widget| widget.as_any()?.downcast_ref::<BarGauge>())
    }

    fn drawn_key(&self) -> (u64, bool) {
        (
            self.revision,
            self.presence.is_visible(tilo_ui_base::motion::frame_now()),
        )
    }
}

/// How the readout's bar sets its two lines: its value leads, dimmed where what it reads stands
/// for nothing.
fn look(value_dim: bool) -> GaugeLook {
    GaugeLook {
        value: if value_dim {
            GaugeInk::Dim
        } else {
            GaugeInk::Primary
        },
        ..GaugeLook::READOUT
    }
}

/// The chord of `keys`, modifiers first, as the shared keycaps draw it.
fn chord_binding(keys: &[String]) -> KeyboardBinding {
    KeyboardBinding::from_keys(keys.iter().map(String::as_str))
}

/// The glyph at the pill's own size and stroke, inked for what it says.
fn icon_props(icon: Icon, ink: GlyphInk) -> IconProps {
    IconProps {
        icon,
        tile: false,
        file_name: None,
        size: Some(IconSize::Large),
        secondary: ink == GlyphInk::Dim,
        accent: false,
        tone: (ink == GlyphInk::Warn).then_some(Tone::Warning),
        description: None,
    }
}

/// A widget that leads a level's reading: the glyph at the pill's own size and stroke, inked for
/// what it says.
fn icon_widget(icon: Icon, ink: GlyphInk) -> IconWidget {
    let mut widget = IconWidget::new(icon).with_stroke(LUCIDE_DEFAULT_STROKE_PX * 1.4);
    widget.set_props(icon_props(icon, ink));
    widget
}

/// A mode's words: the line a person reads, elided at the cap rather than running past the chord.
fn words(name: &str) -> Text {
    Text::new(name)
        .with_role(TextRole::Label)
        .with_weight(TextWeight::Medium)
        .with_truncate(true)
}

impl Widget for Readout {
    tilo_ui_base::described!();

    fn name(&self) -> &'static str {
        "Readout"
    }

    fn children(&self) -> Vec<&dyn Widget> {
        self.child
            .as_ref()
            .map_or_else(Vec::new, |child| vec![child as &dyn Widget])
    }

    fn children_mut(&mut self) -> Vec<&mut (dyn Widget + '_)> {
        self.child
            .as_mut()
            .map_or_else(Vec::new, |child| vec![child as &mut dyn Widget])
    }

    fn for_each_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) {
        if let Some(child) = self.child.as_ref() {
            visitor(child);
        }
    }

    /// The one node the pill lays out; the walk reaches it, and the row its children, here.
    fn for_each_layout_child(&self, visitor: &mut dyn FnMut(&dyn Widget)) -> bool {
        if let Some(child) = self.child.as_ref() {
            visitor(child);
        }
        true
    }

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.metrics = Some(Metrics::of(theme));
        self.laid_out = false;
        if self.child.is_none() {
            self.child = Some(self.build_body(theme));
        } else {
            self.refresh();
        }
        let metrics = self.metrics.unwrap_or_else(|| Metrics::of(theme));
        let cap = 2.0 * metrics.pad + metrics.icon + metrics.gap + metrics.cap();
        // The pill stands its inset clear of the screen edge it rests at, whichever edge that is,
        // and a gutter clear of the sides: the layer that holds it is the screen's edge, so a
        // dock or a bar along it stays in sight and a narrow screen keeps its gutters.
        let (stand, gutter) = (
            taffy::LengthPercentageAuto::length(theme.tokens.spacing.s16),
            taffy::LengthPercentageAuto::length(theme.tokens.spacing.s4),
        );
        let style = Style {
            margin: taffy::Rect {
                left: gutter,
                right: gutter,
                top: stand,
                bottom: stand,
            },
            display: taffy::Display::Flex,
            flex_direction: taffy::FlexDirection::Row,
            align_items: Some(taffy::AlignItems::Stretch),
            max_size: taffy::Size {
                width: Dimension::length(tilo_ui_base::num::f32_of_f64(cap)),
                height: Dimension::auto(),
            },
            ..Default::default()
        };
        let Some(child) = self.child.as_mut() else {
            return taffy.widget_leaf(style, node_map, self);
        };
        let child = child.build_layout(taffy, theme, node_map);
        taffy.widget_node(style, &[child], node_map, self)
    }

    fn get_rect(&self) -> Rect {
        self.rect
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

    /// The panel and its lifted shadow, so a frame that repaints where the pill is leaves no
    /// edge of the shadow behind.
    fn paint_bounds(&self) -> Rect {
        self.bounds
    }

    fn collect_damage(&self, regions: &mut Vec<Rect>) {
        if !self.left_the_frame && (self.needs_redraw() || self.needs_animation_frame()) {
            regions.push(self.bounds);
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, text, theme, mut env) = ctx.parts();
        self.motion = Some(self.props.motion.over(theme.motion()));
        self.bounds = tilo_ui_base::chrome::shell::panel_bounds(self.rect, theme);
        let now = tilo_ui_base::motion::frame_now();
        self.follow(now);
        self.refresh();
        self.left_the_frame = false;
        if self.presence.is_visible(now) && !self.props.name.is_empty() {
            // A readout answers a key whatever the person looks at, a window filling the screen
            // included: it stands over the windows, as a shell drawn under them composites it.
            // It is drawn at rest and its rise and fade are its pose, so a host that composites it
            // moves and fades the same picture rather than drawing it again each frame. Its part
            // reaches as far below its rest as it slides in from.
            let rise = f64::from(tilo_ui_base::tokens::Spacing::BASE.s2);
            let reach = Rect::new(
                self.bounds.x0,
                self.bounds.y0,
                self.bounds.x1,
                self.bounds.y1 + rise,
            );
            let pose = crate::lift::Pose {
                offset: (0.0, self.slide_at(now)).into(),
                ..crate::lift::Pose::faded(tilo_ui_base::motion::unit_opacity(
                    self.presence.progress(now),
                ))
            };
            let key = tilo_ui_base::scene_parts::PartKey::new("ui.readout", ());
            self.left_the_frame = crate::lift::over_windows(
                scene,
                transform,
                (key, reach),
                pose,
                |scene, transform| self.paint(scene, transform, text, theme, &env),
            );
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

    fn accessibility(&self) -> Option<AccessNode> {
        let node = AccessNode::new(Role::Label);
        if self.is_up(tilo_ui_base::motion::frame_now())
            && let Some(spoken) = self.spoken().filter(|spoken| !spoken.is_empty())
        {
            return Some(
                node.with_name(spoken)
                    .with_live(Politeness::Polite)
                    .with_bounds(self.rect),
            );
        }
        // Returning None would expose the retained row's text after the pill fades out.
        Some(node.with_state(AccessState {
            hidden: true,
            ..Default::default()
        }))
    }

    /// Its pieces already say its words, so they are not exported again: the line is heard once.
    fn accessibility_represents_child(&self, _child_index: usize) -> bool {
        true
    }
}

#[cfg(test)]
impl Readout {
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
