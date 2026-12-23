//! Badge widget — the non-interactive member of the chip family: a small pill typically anchored over
//! another element (avatar, icon, row).

use crate::widget::chip::{ChipStyle, PillPaint, paint_pill};
use taffy::{Dimension, NodeId, Size, Style, TaffyTree};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::widget::TaffyTreeExt;
use tilo_ui_base::widget::Widget;
use vello::Scene;
use vello::kurbo::{Affine, Circle, Point, Rect};

#[path = "badge_component.rs"]
mod component;
pub use component::BadgeProps;

#[derive(Clone, Debug)]
pub enum BadgeContent {
    Dot,
    Modified,
    Count(u32),
    Text(String),
}

/// The status shared by an icon button and its drag preview.
pub fn count_content(count: Option<i64>, dot: bool) -> Option<BadgeContent> {
    match count {
        Some(n) if n > 0 => Some(BadgeContent::Count(u32::try_from(n).unwrap_or(u32::MAX))),
        _ if dot => Some(BadgeContent::Dot),
        _ => None,
    }
}

/// Alerts keep the same warning tone on every icon.
pub fn count_style(alert: bool) -> ChipStyle {
    if alert {
        ChipStyle::Tinted(tilo_ui_base::widget::Tone::Warning)
    } else {
        ChipStyle::Live
    }
}

/// A dot is a mark standing straight on its ground, in its style's own colour (never a tinted
/// chip's pale wash, which is a ground for words). That ground may be a material's glass, which
/// shows what is under it within its band, so the dot clears the non-text floor at the far end of
/// the widest band a material may take ([`MATERIAL_SPREAD`] off its ground).
///
/// [`MATERIAL_SPREAD`]: tilo_ui_base::tokens::finish::MATERIAL_SPREAD
fn dot_colour(style: ChipStyle, modified: bool, theme: &Theme) -> vello::peniko::Color {
    if modified {
        return theme.text_primary;
    }
    let colors = &theme.tokens.colors;
    let ground = colors.surfaces.content;
    let tone = match style {
        ChipStyle::Neutral => colors.text_dim,
        ChipStyle::Tinted(tone) => tone.colour(theme),
        ChipStyle::Identity(identity) => identity,
        ChipStyle::Live | ChipStyle::Accent => style.colors(theme, ground, false, false).fill,
    };
    colors.ink_on(
        ground,
        tone,
        tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST
            * tilo_ui_base::tokens::finish::MATERIAL_SPREAD,
    )
}

fn paint_dot(
    scene: &mut Scene,
    transform: Affine,
    rect: Rect,
    style: ChipStyle,
    modified: bool,
    theme: &Theme,
) {
    let radius = BadgeMetrics::of(theme).dot / 2.0;
    scene.fill(
        vello::peniko::Fill::NonZero,
        transform,
        dot_colour(style, modified, theme),
        None,
        &Circle::new(rect.center(), radius),
    );
}

/// The theme inputs a badge's paint reads, so a theme switch that keeps the
/// layout (dark to light, a new presence colour) repaints a cached badge.
type ThemeKey = (
    vello::peniko::Color,
    vello::peniko::Color,
    vello::peniko::Color,
    Option<vello::peniko::Color>,
    vello::peniko::Color,
);

fn theme_key(style: ChipStyle, theme: &Theme) -> ThemeKey {
    let colors = style.colors(theme, theme.tokens.colors.surfaces.content, false, false);
    (
        colors.fill,
        colors.ink,
        theme.text_primary,
        colors.edge,
        theme.tokens.colors.surfaces.content,
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct BadgeMetrics {
    height: f64,
    pad_x: f64,
    dot: f64,
    caption: tilo_ui_base::text_render::TextStyle,
}

impl BadgeMetrics {
    pub fn of(theme: &Theme) -> Self {
        let line = f64::from(theme.text(TextRole::Caption).line_height_px());
        let height = (line + 2.0 * f64::from(theme.tokens.spacing.s0)).ceil();
        Self {
            height,
            pad_x: f64::from(theme.tokens.spacing.s2).max((height / 3.0).round()),
            dot: f64::from(theme.tokens.spacing.s2),
            caption: theme.text(TextRole::Caption),
        }
    }

    /// The badge `factor` times larger: it grows with the face it stands on (a dock item under
    /// the pointer) rather than staying a caption's size on a large tile.
    #[must_use]
    pub fn scaled(mut self, factor: f64) -> Self {
        let factor = if factor.is_finite() && factor > 0.0 {
            factor
        } else {
            1.0
        };
        if (factor - 1.0).abs() < 1e-6 {
            return self;
        }
        self.height *= factor;
        self.pad_x *= factor;
        self.dot *= factor;
        self.caption.size = tilo_ui_base::num::f32_of_f64(f64::from(self.caption.size) * factor);
        self.caption.line_height =
            tilo_ui_base::num::f32_of_f64(f64::from(self.caption.line_height) * factor);
        self
    }

    fn width(&self, label: &str, text: &mut TextRenderer) -> f64 {
        if label.is_empty() {
            return self.dot;
        }
        // One character stands in a circle; more grow the circle into a pill.
        if label.chars().count() == 1 {
            return self.height;
        }
        let (w, _) = text.measure_style(label, None, &self.caption);
        (f64::from(w) + 2.0 * self.pad_x).ceil().max(self.height)
    }
}

pub struct BadgeFace<'a> {
    rect: Rect,
    label: &'a str,
    style: ChipStyle,
    /// A dot rather than a pill.
    dot: bool,
    modified: bool,
}

impl<'a> BadgeFace<'a> {
    pub fn new(rect: Rect, label: &'a str) -> Self {
        Self {
            rect,
            label,
            style: ChipStyle::Neutral,
            dot: false,
            modified: false,
        }
    }

    #[must_use]
    pub fn dot(rect: Rect) -> Self {
        Self {
            rect,
            label: "",
            style: ChipStyle::Live,
            dot: true,
            modified: false,
        }
    }

    #[must_use]
    pub fn modified(rect: Rect) -> Self {
        Self {
            modified: true,
            ..Self::dot(rect)
        }
    }

    #[must_use]
    pub fn style(mut self, style: ChipStyle) -> Self {
        self.style = style;
        self
    }

    pub fn height(theme: &Theme) -> f64 {
        BadgeMetrics::of(theme).height
    }
    pub fn intrinsic_width(label: &str, text: &mut TextRenderer, theme: &Theme) -> f64 {
        BadgeMetrics::of(theme).width(label, text)
    }
    pub fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
    ) {
        if self.dot {
            paint_dot(
                scene,
                transform,
                self.rect,
                self.style,
                self.modified,
                theme,
            );
            return;
        }
        if self.label.is_empty() {
            return;
        }
        // The pill is the badge's own height wherever the caller's rect is
        // taller, so its padding comes from its metrics, not the rect.
        let height = BadgeMetrics::of(theme).height.min(self.rect.height());
        let cy = self.rect.center().y;
        let rect = Rect::new(
            self.rect.x0,
            cy - height / 2.0,
            self.rect.x1,
            cy + height / 2.0,
        );
        paint_pill(
            &badge_pill(rect, self.label, self.style, false, 1.0),
            scene,
            transform,
            text_renderer,
            theme,
        );
    }
}

fn badge_pill(
    rect: Rect,
    label: &str,
    style: ChipStyle,
    bare: bool,
    opacity: f32,
) -> PillPaint<'_> {
    PillPaint {
        bare,
        opacity,
        role: TextRole::Caption,
        centred: true,
        ..PillPaint::new(rect, label, style)
    }
}

pub struct Badge {
    content: BadgeContent,
    style: ChipStyle,
    rect: Rect,
    face: tilo_ui_base::widget::CachedPaint,
    dirty: bool,
    metrics: Option<BadgeMetrics>,
    cache_theme: Option<ThemeKey>,
    label: tilo_ui_base::motion::CrossFade<Option<String>>,
    leaving: Option<BadgeContent>,
    presence: tilo_ui_base::motion::Presence,
    /// A frame with the badge in it has been presented: only a badge on
    /// screen moves when its count changes.
    on_screen: bool,
    drawing: bool,
    /// The last frame drew the badge on its way, so its resting look is
    /// still to be painted (and cached).
    moved_drawn: bool,
    layout_dirty: bool,
    laid_out: bool,
    /// The layout keeps the badge's width until it has gone.
    laid_out_leaving: bool,
    motion: Option<tilo_ui_base::tokens::EffectiveMotion>,
    feel: tilo_ui_base::motion::Feel,
    /// A view that builds the badge anew on each change: the one built in
    /// its place goes on from it (`motion::keep`), as if its count had
    /// been set.
    hand_on: tilo_ui_base::motion::HandOn<KeptBadge>,
}

struct KeptBadge {
    content: BadgeContent,
    label: tilo_ui_base::motion::CrossFade<Option<String>>,
    leaving: Option<BadgeContent>,
    presence: tilo_ui_base::motion::Presence,
    on_screen: bool,
}

impl Badge {
    fn with_content(content: BadgeContent, style: ChipStyle) -> Self {
        let shows = shows(&content);
        Self {
            label: tilo_ui_base::motion::CrossFade::new(label_of(&content)),
            content,
            style,
            rect: Rect::ZERO,
            face: tilo_ui_base::widget::CachedPaint::default(),
            dirty: true,
            metrics: None,
            cache_theme: None,
            leaving: None,
            presence: if shows {
                tilo_ui_base::motion::Presence::opened()
            } else {
                tilo_ui_base::motion::Presence::closed()
            },
            on_screen: false,
            drawing: false,
            moved_drawn: false,
            layout_dirty: false,
            laid_out: false,
            laid_out_leaving: false,
            motion: None,
            feel: tilo_ui_base::motion::Feel::Standard,
            hand_on: tilo_ui_base::motion::HandOn::default(),
        }
    }

    /// Go on from the badge a rebuild dropped, as that badge would have
    /// gone on had its content been set to this one's: a count changed on
    /// screen cross-fades, one from or to nothing appears or leaves.
    fn take_up(&mut self, kept: KeptBadge) {
        let content = std::mem::replace(&mut self.content, kept.content);
        self.label = kept.label;
        self.leaving = kept.leaving;
        self.presence = kept.presence;
        self.on_screen = kept.on_screen;
        self.set_content(content);
        self.dirty = true;
    }

    /// Show `n` new things. On screen, a changed count cross-fades the old
    /// number out and the new one in, and a badge coming from or going to
    /// nothing appears or leaves from its centre (`motion::Appear`); off
    /// screen, or after a key or an assistive action, it changes at once. It
    /// never pulses or rolls.
    pub fn set_count(&mut self, n: u32) {
        self.set_content(BadgeContent::Count(n));
    }

    /// Show `content` instead, as [`Self::set_count`] does.
    pub fn set_content(&mut self, content: BadgeContent) {
        let (was, will) = (shows(&self.content), shows(&content));
        let label = label_of(&content);
        let unchanged = was == will && (!will || *self.label.shown() == label) && {
            let modified = |c: &BadgeContent| matches!(c, BadgeContent::Modified);
            modified(&self.content) == modified(&content)
        };
        if unchanged {
            self.content = content;
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        let motion = self.motion.unwrap_or_else(|| {
            tilo_ui_base::tokens::EffectiveMotion::new(
                tilo_ui_base::tokens::Motion::default(),
                false,
            )
        });
        // A change moves only on screen, and lands after a key or an action;
        // a count ticking while the person looks at it cross-fades.
        let source = if self.on_screen {
            tilo_ui_base::motion::recent_input(now)
                .unwrap_or(tilo_ui_base::tokens::MotionSource::Pointer)
        } else {
            tilo_ui_base::tokens::MotionSource::Action
        };
        match (was, will) {
            (true, true) => self.label.show(label, motion, source, now),
            (false, true) => {
                self.leaving = None;
                self.label = tilo_ui_base::motion::CrossFade::new(label);
                self.presence.show(
                    true,
                    tilo_ui_base::motion::Appear::SPEC,
                    motion,
                    source,
                    now,
                );
            }
            (true, false) => {
                self.leaving = Some(std::mem::replace(&mut self.content, content.clone()));
                self.presence.show(
                    false,
                    tilo_ui_base::motion::Appear::SPEC,
                    motion,
                    source,
                    now,
                );
            }
            (false, false) => {}
        }
        if let Some(until) = self
            .presence
            .settles_at()
            .into_iter()
            .chain(self.label.settles_at())
            .max()
        {
            tilo_ui_base::motion::want_frames_until(until);
        }
        if !self.presence.is_visible(now) {
            self.leaving = None;
        }
        self.content = content;
        self.dirty = true;
        self.layout_dirty = true;
    }

    fn is_moving(&self, now: tilo_process_services::time::Instant) -> bool {
        self.presence.is_moving(now) || self.label.is_moving(now)
    }

    fn drawn_content(&self) -> &BadgeContent {
        self.leaving.as_ref().unwrap_or(&self.content)
    }

    /// The badge on its way at `now`: scaled and faded about its centre as
    /// it comes or goes, its old label fading out over the new one. The
    /// pill stays put under a changing count; only the numbers cross-fade.
    fn paint_moving(
        &self,
        scene: &mut Scene,
        transform: Affine,
        text_renderer: &mut TextRenderer,
        theme: &Theme,
        now: tilo_process_services::time::Instant,
    ) {
        let content = self.drawn_content();
        let motion = self.feel.over(theme.motion());
        let pose = tilo_ui_base::motion::Appear::pose(
            self.presence.progress(now),
            tilo_ui_base::motion::Direction::of(self.presence.is_open()),
            self.rect,
            self.rect.center(),
            motion,
        );
        let modified = matches!(content, BadgeContent::Modified);
        let bounds = self.rect.inflate(1.0, 1.0);
        let style = self.style;
        let rect = self.rect;
        let incoming = self.label.incoming(now);
        let outgoing = self.label.outgoing(now);
        let shown = self.label.shown().clone();
        pose.paint(scene, transform, bounds, |scene, xform| {
            let pill = |label, bare, opacity| badge_pill(rect, label, style, bare, opacity);
            match (&shown, outgoing) {
                (None, _) => paint_dot(scene, xform, rect, style, modified, theme),
                (Some(label), None) if incoming >= 1.0 => {
                    paint_pill(&pill(label, false, 1.0), scene, xform, text_renderer, theme);
                }
                (shown, outgoing) => {
                    paint_pill(&pill("", false, 1.0), scene, xform, text_renderer, theme);
                    if let Some((Some(old), opacity)) = outgoing {
                        paint_pill(
                            &pill(old, true, opacity),
                            scene,
                            xform,
                            text_renderer,
                            theme,
                        );
                    }
                    if let Some(label) = shown {
                        paint_pill(
                            &pill(label, true, incoming),
                            scene,
                            xform,
                            text_renderer,
                            theme,
                        );
                    }
                }
            }
        });
    }

    pub fn modified() -> Self {
        Self::with_content(BadgeContent::Modified, ChipStyle::Neutral)
    }

    pub fn dot() -> Self {
        Self::with_content(BadgeContent::Dot, ChipStyle::Live)
    }

    pub fn count(n: u32) -> Self {
        Self::with_content(BadgeContent::Count(n), ChipStyle::Live)
    }

    pub fn text(s: impl Into<String>) -> Self {
        Self::with_content(BadgeContent::Text(s.into()), ChipStyle::Neutral)
    }

    #[must_use]
    pub fn style(mut self, style: ChipStyle) -> Self {
        self.style = style;
        self
    }

    /// Play its count changing at `feel` rather than the theme's pace.
    #[must_use]
    pub fn with_feel(mut self, feel: tilo_ui_base::motion::Feel) -> Self {
        self.feel = feel;
        self
    }

    pub fn set_feel(&mut self, feel: tilo_ui_base::motion::Feel) {
        self.feel = feel;
    }

    /// `None` when no text should be drawn (the dot variant, or the
    /// zero-count "nothing to show" case). Centralising the clamp/"99+"
    /// logic here lets tests pin the contract without rendering.
    pub fn display_text(&self) -> Option<String> {
        label_of(&self.content)
    }
}

/// A count or dot on a control's icon ([`crate::widget::Button::with_count`]): the
/// badge's own face, placed by the control rather than laid out beside it.
#[derive(Clone, Debug)]
pub struct CountBadge {
    pub content: BadgeContent,
    pub style: ChipStyle,
    pub metrics: Option<BadgeMetrics>,
}

/// A count on an icon is this share of a row badge's height: small enough that most of it stands
/// past the glyph's corner, with its digits set to fit.
const ON_ICON_SHARE: f64 = 0.6;

/// The lightness a count on an icon is filled at, in every theme: one amber, one blue, whatever
/// ground the icon is on, lettered in whichever ink reads on it.
const ON_ICON_FILL_LIGHTNESS: f32 = 0.78;

impl CountBadge {
    /// Paint a non-interactive icon's activity mark without changing its
    /// layout. Tile previews use the same metrics and keyline as buttons.
    pub fn paint_icon(
        ctx: &mut tilo_ui_base::draw::DrawCtx<'_>,
        rect: Rect,
        count: Option<i64>,
        dot: bool,
        alert: bool,
        tile: bool,
        scale: f32,
    ) {
        let Some(content) = count_content(count, dot) else {
            return;
        };
        let (scene, transform, text, theme, _) = ctx.parts();
        let side = rect.width().min(rect.height());
        if side <= 0.0 {
            return;
        }
        let mut badge = CountBadge {
            content,
            style: count_style(alert),
            metrics: None,
        };
        let scale = if tile {
            badge.tile_scale(f64::from(scale))
        } else {
            1.0
        };
        badge.metrics = Some(BadgeMetrics::of(theme).scaled(scale));
        if tile {
            let size = badge.size_on_tile(text, CountBadge::tile_count_width(side));
            badge.paint_tile(
                scene,
                transform,
                CountBadge::tile_rect(rect, size),
                text,
                theme,
            );
        } else {
            let size = badge.size(text);
            let corner = (rect.x1, rect.y0);
            badge.paint(
                scene,
                transform,
                Rect::from_center_size(corner, size),
                text,
                theme,
            );
        }
    }

    pub(super) fn tile_count_width(side: f64) -> f64 {
        side - 2.0 * ((side * 0.05).min(3.0) + 2.0)
    }

    pub(super) fn tile_rect(rect: Rect, size: vello::kurbo::Size) -> Rect {
        // Anchor the round end just inside the tile's curved corner.
        // Leave room for the separator when the tile is small.
        let side = rect.width().min(rect.height());
        let inset = (0.12 * side - size.height / 2.0).max(2.0);
        Rect::from_origin_size(
            ((rect.x1 - inset - size.width).max(rect.x0), rect.y0 + inset),
            size,
        )
    }

    pub(super) fn tile_scale(&self, scale: f64) -> f64 {
        // Keep the caption at a readable size on small tiles and let
        // the artwork grow past it as the pointer lifts a large tile.
        if matches!(self.content, crate::widget::BadgeContent::Count(_)) {
            scale.clamp(1.0, 1.5) + 0.25
        } else {
            (scale * 1.25).min(1.5)
        }
    }

    fn height(metrics: &BadgeMetrics) -> f64 {
        (metrics.height * ON_ICON_SHARE).round()
    }

    fn label_style(metrics: &BadgeMetrics) -> tilo_ui_base::text_render::TextStyle {
        let height = Self::height(metrics);
        let mut style = metrics
            .caption
            .clone()
            .with_weight(tilo_ui_base::text_render::TextWeight::Semibold);
        style.size = tilo_ui_base::num::f32_of_f64((height * 0.8).round());
        style.line_height = 1.0;
        style.letter_spacing = 0.0;
        style
    }

    pub fn size(&self, text: &mut TextRenderer) -> vello::kurbo::Size {
        let Some(metrics) = &self.metrics else {
            return vello::kurbo::Size::ZERO;
        };
        let height = Self::height(metrics);
        match label_of(&self.content) {
            Some(label) if label.chars().count() > 1 => {
                let (w, _) = text.measure_style(&label, None, &Self::label_style(metrics));
                vello::kurbo::Size::new((f64::from(w) + height * 0.6).ceil().max(height), height)
            }
            Some(_) => vello::kurbo::Size::new(height, height),
            None => vello::kurbo::Size::new(metrics.dot, metrics.dot),
        }
    }

    /// Only a wide label (usually 99+) on a small tile needs a second
    /// measurement. Paint with the fitted metrics so the ink fits too.
    pub(super) fn size_on_tile(
        &mut self,
        text: &mut TextRenderer,
        width: f64,
    ) -> vello::kurbo::Size {
        let size = self.size(text);
        if size.width <= width || width <= 0.0 {
            return size;
        }
        self.metrics = self
            .metrics
            .take()
            .map(|metrics| metrics.scaled(width / size.width));
        let mut fitted = self.size(text);
        fitted.width = fitted.width.min(width);
        fitted
    }

    /// The count's fill and its ink: its tone filled outright at one lightness in every theme.
    fn colors(&self, theme: &Theme) -> (vello::peniko::Color, vello::peniko::Color) {
        let colors = &theme.tokens.colors;
        let tone = match self.style {
            ChipStyle::Tinted(tone) => tone.colour(theme),
            _ => colors.intent.you,
        };
        let tone = tilo_ui_paint::color::Oklch::from_color(tone);
        let fill = tilo_ui_paint::color::oklch(ON_ICON_FILL_LIGHTNESS, tone.c, tone.h);
        let ink = colors
            .on_surface_at(fill, tilo_ui_base::tokens::colors::ON_FILL_MIN_CONTRAST)
            .ink;
        (fill, ink)
    }

    fn tile_colors(&self, theme: &Theme) -> (vello::peniko::Color, vello::peniko::Color) {
        let colors = &theme.tokens.colors;
        // Tile artwork stays colourful in either theme. Give the small digits
        // and their separator the same light ink against a deeper tone.
        if theme.colors_are_forced() {
            (colors.intent.accent, colors.intent.on_accent)
        } else if matches!(self.content, BadgeContent::Dot)
            && matches!(self.style, ChipStyle::Tinted(_))
        {
            // An attention dot has no digits. Keep the bright icon tone and
            // contrast its rim against it instead of darkening amber for text.
            self.colors(theme)
        } else {
            let tone = match self.style {
                ChipStyle::Tinted(tone) => tone.colour(theme),
                _ => colors.intent.accent,
            };
            let ink = colors.media.ink;
            let fill = colors.ink_on(
                ink,
                tone,
                tilo_ui_base::tokens::colors::SMALL_TEXT_MIN_CONTRAST,
            );
            (fill, ink)
        }
    }

    /// Separate the badge from the artwork even when both share the accent.
    pub(super) fn paint_tile(
        &self,
        scene: &mut Scene,
        transform: Affine,
        rect: Rect,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        let (fill, ink) = self.tile_colors(theme);
        let ring = (rect.height() * 0.08).clamp(1.0, 1.5);
        let outer = rect.inset(ring);
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            ink,
            None,
            &vello::kurbo::RoundedRect::from_rect(outer, outer.height() / 2.0),
        );
        self.paint_face(scene, transform, rect, text, (fill, ink));
    }

    pub fn paint(
        &self,
        scene: &mut Scene,
        transform: Affine,
        rect: Rect,
        text: &mut TextRenderer,
        theme: &Theme,
    ) {
        if matches!(
            self.content,
            BadgeContent::Dot | BadgeContent::Modified | BadgeContent::Count(0)
        ) {
            BadgeFace::dot(rect)
                .style(self.style)
                .paint(scene, transform, text, theme);
            return;
        }
        self.paint_face(scene, transform, rect, text, self.colors(theme));
    }

    fn paint_face(
        &self,
        scene: &mut Scene,
        transform: Affine,
        rect: Rect,
        text: &mut TextRenderer,
        (fill, ink): (vello::peniko::Color, vello::peniko::Color),
    ) {
        scene.fill(
            vello::peniko::Fill::NonZero,
            transform,
            fill,
            None,
            &vello::kurbo::RoundedRect::from_rect(rect, rect.height() / 2.0),
        );
        let (Some(metrics), Some(label)) = (&self.metrics, label_of(&self.content)) else {
            return;
        };
        let style = Self::label_style(metrics);
        let (w, h) = text.measure_style(&label, None, &style);
        let at = rect.center() - vello::kurbo::Vec2::new(f64::from(w) / 2.0, f64::from(h) / 2.0);
        text.draw_style(
            scene,
            &label,
            ink,
            transform.pre_translate(at.to_vec2()),
            None,
            &style,
        );
    }
}

fn label_of(content: &BadgeContent) -> Option<String> {
    match content {
        BadgeContent::Dot | BadgeContent::Modified | BadgeContent::Count(0) => None,
        BadgeContent::Count(n) if *n >= 100 => Some("99+".to_string()),
        BadgeContent::Count(n) => Some(n.to_string()),
        BadgeContent::Text(s) => Some(s.clone()),
    }
}

pub fn shows(content: &BadgeContent) -> bool {
    !matches!(content, BadgeContent::Count(0))
}

impl Widget for Badge {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut std::collections::HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let metrics = BadgeMetrics::of(theme);
        self.hand_on.build(None);
        self.laid_out_leaving = self.leaving.is_some();
        let (width, height) = match self.drawn_content() {
            BadgeContent::Dot | BadgeContent::Modified => (metrics.dot, metrics.dot),
            BadgeContent::Count(0) => (0.0, 0.0),
            _ => (-1.0, metrics.height),
        };
        if self.metrics.as_ref() != Some(&metrics) {
            self.dirty = true;
        }
        self.metrics = Some(metrics);
        // Layout dimensions are bounded logical-pixel measurements; the
        // f64->f32 narrowing for taffy's `Dimension` cannot lose meaningful
        // precision at UI scale.
        #[allow(
            clippy::cast_possible_truncation,
            reason = "bounded logical-pixel layout size; f32 precision is sufficient"
        )]
        let style = Style {
            size: Size {
                width: if width < 0.0 {
                    Dimension::auto()
                } else {
                    Dimension::length(width as f32)
                },
                height: Dimension::length(height as f32),
            },
            // Fixed target: never the item that gives in an overflowing row.
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn size_before_solve(
        &mut self,
        taffy: &mut TaffyTree<()>,
        node: NodeId,
        text: &mut TextRenderer,
    ) {
        let (Some(label), Some(metrics)) = (label_of(self.drawn_content()), self.metrics.as_ref())
        else {
            return;
        };
        #[allow(
            clippy::cast_possible_truncation,
            reason = "bounded logical-pixel width; f32 precision is sufficient"
        )]
        let width = Dimension::length(metrics.width(&label, text) as f32);
        let Ok(style) = taffy.style(node) else {
            return;
        };
        if style.size.width == width {
            return;
        }
        let mut style = style.clone();
        style.size.width = width;
        let _ = taffy.set_style(node, style);
    }

    fn measure(
        &mut self,
        known: Size<Option<f32>>,
        _available: Size<taffy::AvailableSpace>,
        text: &mut TextRenderer,
    ) -> Size<f32> {
        let (Some(label), Some(metrics)) = (label_of(self.drawn_content()), self.metrics.as_ref())
        else {
            return Size::ZERO;
        };
        #[allow(
            clippy::cast_possible_truncation,
            reason = "bounded logical-pixel size; f32 precision is sufficient"
        )]
        Size {
            width: known.width.unwrap_or(metrics.width(&label, text) as f32),
            height: known.height.unwrap_or(metrics.height as f32),
        }
    }

    fn apply_layout(&mut self, taffy: &TaffyTree<()>, node: NodeId, origin: Point) {
        self.rect = tilo_ui_base::widget::layout_rect(taffy, node, origin);
        self.laid_out = true;
        let at = self.rect;
        let left = self.hand_on.place_by(at, |was| {
            let near = |a: f64, b: f64| (a - b).abs() < 0.5;
            near(was.center().y, at.center().y)
                && (near(was.x0, at.x0)
                    || near(was.x1, at.x1)
                    || near(was.center().x, at.center().x))
        });
        if let Some((kept, _)) = left {
            self.take_up(kept);
        }
        if self.face.resized(self.rect) {
            self.dirty = true;
        }
    }

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (out_scene, out_transform, text_renderer, theme, mut env) = ctx.parts();
        let now = tilo_ui_base::motion::frame_now();
        self.motion = Some(self.feel.over(theme.motion()));
        if self.leaving.is_some() && !self.presence.is_visible(now) {
            self.leaving = None;
        }
        self.drawing = true;
        if !shows(self.drawn_content()) {
            return;
        }
        if self.is_moving(now) {
            // On its way: drawn fresh each frame, and cached once it rests.
            self.paint_moving(out_scene, out_transform, text_renderer, theme, now);
            self.moved_drawn = true;
            return;
        }
        let key = theme_key(self.style, theme);
        let needs_emit = self.dirty
            || std::mem::take(&mut self.moved_drawn)
            || self.face.is_empty()
            || self.cache_theme != Some(key);
        if !needs_emit {
            self.face.append(out_scene, out_transform, self.rect);
            return;
        }
        let mut face = std::mem::take(&mut self.face);
        let cached = face.repaint(self.rect);
        let transform = Affine::IDENTITY;
        match label_of(self.drawn_content()) {
            None => {
                let modified = matches!(self.drawn_content(), BadgeContent::Modified);
                paint_dot(cached, transform, self.rect, self.style, modified, theme);
            }
            Some(label) => {
                paint_pill(
                    &badge_pill(self.rect, &label, self.style, false, 1.0),
                    cached,
                    transform,
                    text_renderer,
                    theme,
                );
            }
        }
        face.append(out_scene, out_transform, self.rect);
        self.face = face;
        self.cache_theme = Some(key);
    }

    fn needs_redraw(&self) -> bool {
        self.dirty || self.moved_drawn || self.is_moving(tilo_ui_base::motion::frame_now())
    }

    fn mark_drawn(&mut self) {
        self.dirty = false;
        self.on_screen = std::mem::take(&mut self.drawing);
    }

    /// Frames only while the count cross-fades or the badge comes or goes.
    fn needs_animation_frame(&self) -> bool {
        self.is_moving(tilo_ui_base::motion::frame_now())
    }

    /// Placed once, a badge needs a layout again only for what changes its
    /// box, never for whether it was painted: one scrolled out of view, or
    /// a count of none, is never drawn, and asking again for it laid the
    /// whole window out (and repainted all of it) on every frame.
    fn is_layout_dirty(&self) -> bool {
        !self.laid_out
            || self.layout_dirty
            || self.laid_out_leaving && !self.presence.is_visible(tilo_ui_base::motion::frame_now())
    }

    /// The width a badge asked for is measured even when no frame draws it: a
    /// count of none or one scrolled out of view is laid out and never drawn.
    fn layout_measured(&mut self) {
        self.layout_dirty = false;
    }

    fn name(&self) -> &'static str {
        "Badge"
    }

    fn get_rect(&self) -> Rect {
        self.rect
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        // The dot variant and zero-count case have no text and so no value;
        // a modified mark says so.
        let value = match self.content {
            BadgeContent::Modified => Some("Modified".to_owned()),
            _ => self.display_text(),
        };
        // A status in words is named by them, as any text is: what a reader announces it by,
        // and what finds it ("Not responding" on a hung window's card).
        let name = match &self.content {
            BadgeContent::Text(words) => Some(words.clone()),
            _ => None,
        };
        Some(
            AccessNode::new(Role::StaticText)
                .with_optional_name(name)
                .with_optional_value(value),
        )
    }
}

impl Drop for Badge {
    fn drop(&mut self) {
        let kept = KeptBadge {
            content: std::mem::replace(&mut self.content, BadgeContent::Count(0)),
            label: std::mem::replace(&mut self.label, tilo_ui_base::motion::CrossFade::new(None)),
            leaving: self.leaving.take(),
            presence: self.presence,
            on_screen: self.on_screen,
        };
        self.hand_on.leave(kept);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::presence::PresenceCtx;
    use tilo_ui_base::widget::Tone;
    use vello_encoding::DrawTag;

    #[test]
    fn tile_attention_stands_out_from_its_rim() {
        use tilo_ui_base::a11y::contrast_ratio;
        use tilo_ui_base::tokens::colors::NON_TEXT_MIN_CONTRAST;

        for theme in [Theme::light(), Theme::dark(), Theme::high_contrast()] {
            let badge = CountBadge {
                content: BadgeContent::Dot,
                style: ChipStyle::Tinted(Tone::Warning),
                metrics: None,
            };
            let (fill, rim) = badge.tile_colors(&theme);
            assert!(contrast_ratio(fill, rim) >= NON_TEXT_MIN_CONTRAST);
            if !theme.colors_are_forced() {
                let count = CountBadge {
                    content: BadgeContent::Count(1),
                    ..badge
                };
                let (deep, _) = count.tile_colors(&theme);
                assert!(contrast_ratio(fill, deep) >= NON_TEXT_MIN_CONTRAST);
            }
        }
    }

    #[test]
    fn tile_counts_read_at_the_small_text_floor() {
        use tilo_ui_base::a11y::contrast_ratio;
        use tilo_ui_base::tokens::colors::SMALL_TEXT_MIN_CONTRAST;

        for theme in [Theme::light(), Theme::dark(), Theme::high_contrast()] {
            for style in [ChipStyle::Live, ChipStyle::Tinted(Tone::Warning)] {
                let badge = CountBadge {
                    content: BadgeContent::Count(3),
                    style,
                    metrics: None,
                };
                let (fill, ink) = badge.tile_colors(&theme);
                if theme.colors_are_forced() {
                    let intent = &theme.tokens.colors.intent;
                    assert_eq!((fill, ink), (intent.accent, intent.on_accent));
                } else {
                    assert!(contrast_ratio(fill, ink) >= SMALL_TEXT_MIN_CONTRAST);
                }
            }
        }
    }

    /// What stands on the shell's chrome (a dock item's glyph and label, its attention or live
    /// dot) reads over any wallpaper: the chrome's glass shows what is under it only within its
    /// material band, so each holds its floor against the band's darkest and lightest ends, in
    /// every theme and chrome material.
    #[test]
    fn what_stands_on_the_chrome_reads_over_any_wallpaper() {
        use tilo_ui_base::a11y::contrast_ratio;
        use tilo_ui_base::tokens::ChromeMaterial;
        use tilo_ui_base::tokens::colors::{NON_TEXT_MIN_CONTRAST, ON_FILL_MIN_CONTRAST};
        let mut failures = Vec::new();
        for theme in [Theme::dark(), Theme::light(), Theme::high_contrast()] {
            let ground = tilo_ui_base::chrome::panel_ground(&theme);
            let inside = theme.on_ground(ground);
            let ink = crate::widget::button::face_colors(
                &inside,
                crate::widget::button::ButtonRole::Plain,
                crate::widget::Interaction::default(),
            )
            .2;
            let dots = [
                ("live dot", dot_colour(ChipStyle::Live, false, &inside)),
                (
                    "attention dot",
                    dot_colour(ChipStyle::Tinted(Tone::Warning), false, &inside),
                ),
            ];
            for material in [
                ChromeMaterial::Bar,
                ChromeMaterial::Glass,
                ChromeMaterial::Calm,
            ] {
                let ends = if theme.chrome_material(material).translucent() {
                    let (dark, light) =
                        tilo_ui_base::tokens::finish::material_band(&theme.tokens.colors, ground);
                    [dark, light]
                } else {
                    [ground, ground]
                };
                for under in ends {
                    let mut check = |what: &str, colour, floor: f64| {
                        let ratio = contrast_ratio(colour, under);
                        if ratio < floor {
                            failures.push(format!(
                                "{} {material:?}: {what} {ratio:.2}:1 over {:?}",
                                theme.name,
                                under.to_rgba8()
                            ));
                        }
                    };
                    check("label and glyph", ink, ON_FILL_MIN_CONTRAST);
                    for (what, dot) in dots {
                        check(what, dot, NON_TEXT_MIN_CONTRAST);
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "on the chrome:\n  {}",
            failures.join("\n  ")
        );
    }

    /// COLOR is Vello's tag for a solid-colour fill — circles, rounded
    /// rects, and glyph runs all emit it, so a delta of zero proves nothing
    /// was painted at all.
    fn color_fill_count(badge: &mut Badge) -> usize {
        let theme = Theme::dark();
        let mut tr = TextRenderer::new();
        let presence = PresenceCtx::default();
        let mut scene = Scene::new();
        badge.rect = Rect::new(0.0, 0.0, 24.0, 16.0);
        badge.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut scene,
            Affine::IDENTITY,
            &mut tr,
            &theme,
            presence.draw_env(),
        ));
        scene
            .encoding()
            .draw_tags
            .iter()
            .filter(|t| **t == DrawTag::COLOR)
            .count()
    }

    tilo_test_env::scenario! {
        /// The badge at rest: variants, width, accessibility, theme and ink.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_badge_paints_measures_and_announces_itself;

        phase badge_paints_count_dot_and_text_variants;
        {
            let mut zero = Badge::count(0);
            assert_eq!(
                color_fill_count(&mut zero),
                0,
                "a zero count paints nothing"
            );

            assert_eq!(Badge::count(100).display_text().as_deref(), Some("99+"));
            assert_eq!(Badge::count(9_999).display_text().as_deref(), Some("99+"));
            assert_eq!(Badge::count(99).display_text().as_deref(), Some("99"));

            let mut dot = Badge::dot();
            assert_eq!(color_fill_count(&mut dot), 1, "a dot is one filled circle");

            let theme = Theme::dark();
            let mut tr = TextRenderer::new();
            let mut scene = Scene::new();
            BadgeFace::new(Rect::new(0.0, 0.0, 72.0, 20.0), "Owner")
                .style(ChipStyle::Tinted(Tone::Info))
                .paint(&mut scene, Affine::IDENTITY, &mut tr, &theme);
            assert!(scene.encoding().draw_tags.contains(&DrawTag::COLOR));
        }

        phase a_count_on_an_icon_is_small_round_and_one_colour_in_every_theme;
        // A count on an icon is a small circle, so most of it stands past the glyph's corner; an
        // alert's count is the same amber in light and dark, lettered in whichever ink reads on it.
        {
            let mut text = TextRenderer::new();
            let count = |theme: &Theme, n: u32| CountBadge {
                content: BadgeContent::Count(n),
                style: ChipStyle::Tinted(Tone::Warning),
                metrics: Some(BadgeMetrics::of(theme)),
            };
            let (light, dark) = (Theme::light(), Theme::dark());
            let row = BadgeMetrics::of(&dark).height;
            let one = count(&dark, 3).size(&mut text);
            assert_eq!(one.width, one.height, "one digit is a circle");
            assert!(
                one.height <= (row * 0.65).ceil(),
                "smaller than a row's badge: {one:?} vs {row}"
            );
            assert!(count(&dark, 12).size(&mut text).width > one.width);
            let (light_fill, light_ink) = count(&light, 3).colors(&light);
            let (dark_fill, dark_ink) = count(&dark, 3).colors(&dark);
            let close = |a: vello::peniko::Color, b: vello::peniko::Color| {
                let (a, b) = (
                    tilo_ui_paint::color::Oklch::from_color(a),
                    tilo_ui_paint::color::Oklch::from_color(b),
                );
                (a.l - b.l).abs() < 0.01 && (a.h - b.h).abs() < 6.0 && (a.c - b.c).abs() < 0.03
            };
            assert!(
                close(light_fill, dark_fill),
                "one amber: {light_fill:?} vs {dark_fill:?}"
            );
            for (fill, ink) in [(light_fill, light_ink), (dark_fill, dark_ink)] {
                assert!(
                    tilo_ui_base::a11y::contrast_ratio(ink, fill) >= tilo_ui_base::tokens::colors::ON_FILL_MIN_CONTRAST,
                    "its digit reads: {ink:?} on {fill:?}"
                );
            }
        }

        phase accessibility_reports_static_text_role_and_value;
        {
            use tilo_ui_base::a11y::Role;
            let b = Badge::count(3);
            let node = Widget::accessibility(&b).expect("badge is not presentational");
            assert_eq!(node.role, Role::StaticText);
            assert_eq!(node.value.as_deref(), Some("3"));
            assert!(!node.state.focusable, "a badge is not focusable");
            assert_eq!(
                Widget::accessibility(&Badge::count(250))
                    .unwrap()
                    .value
                    .as_deref(),
                Some("99+")
            );
            assert_eq!(Widget::accessibility(&Badge::dot()).unwrap().value, None);
            let status = Widget::accessibility(&Badge::text("Not responding")).unwrap();
            assert_eq!(status.name.as_deref(), Some("Not responding"));
            assert_eq!(status.value.as_deref(), Some("Not responding"));
        }

        phase dots_and_the_modified_mark_paint_in_their_ink;
        {
            let theme = Theme::dark();
            let mut text = TextRenderer::new();
            let rect = Rect::new(0.0, 0.0, 20.0, 20.0);
            let mut live = Scene::new();
            BadgeFace::dot(rect).paint(&mut live, Affine::IDENTITY, &mut text, &theme);
            let mut modified = Scene::new();
            BadgeFace::modified(rect).paint(&mut modified, Affine::IDENTITY, &mut text, &theme);
            assert!(!live.encoding().draw_tags.is_empty());
            assert_ne!(live.encoding().draw_data, modified.encoding().draw_data);
            assert_eq!(
                Widget::accessibility(&Badge::modified())
                    .unwrap()
                    .value
                    .as_deref(),
                Some("Modified")
            );
            let mut short = Scene::new();
            let mut tall = Scene::new();
            BadgeFace::new(Rect::new(0.0, 0.0, 60.0, BadgeFace::height(&theme)), "Beta").paint(
                &mut short,
                Affine::IDENTITY,
                &mut text,
                &theme,
            );
            BadgeFace::new(
                Rect::new(0.0, -20.0, 60.0, BadgeFace::height(&theme) + 20.0),
                "Beta",
            )
            .paint(&mut tall, Affine::IDENTITY, &mut text, &theme);
            assert_eq!(
                short.encoding().resources.glyph_runs.len(),
                tall.encoding().resources.glyph_runs.len()
            );
        }
    }

    fn present(badge: &mut Badge, theme: &Theme) {
        badge.rect = Rect::new(0.0, 0.0, 24.0, 16.0);
        badge.draw(&mut tilo_ui_base::draw::DrawCtx::new(
            &mut Scene::new(),
            Affine::IDENTITY,
            &mut TextRenderer::new(),
            theme,
            PresenceCtx::default().draw_env(),
        ));
        badge.mark_drawn();
    }

    #[test]
    fn a_count_on_screen_cross_fades_and_lands_off_screen_or_after_a_key() {
        use tilo_process_services::time::testing::with_monotonic_time;
        let ms = |t0: tilo_process_services::time::Instant, ms: u64| {
            t0 + tilo_process_services::time::Duration::from_millis(ms)
        };
        let theme = Theme::dark();
        // Never drawn: nobody sees it change.
        let mut unseen = Badge::count(3);
        unseen.set_count(4);
        assert!(!unseen.needs_animation_frame());
        assert_eq!(unseen.display_text().as_deref(), Some("4"));

        let mut badge = Badge::count(3);
        let t0 = tilo_process_services::time::now();
        // Every read stands at a frozen instant: the fade is timed, and a
        // loaded host must not let it end between the change and the check.
        with_monotonic_time(t0, || {
            present(&mut badge, &theme);
            assert!(
                !badge.needs_redraw() && !badge.needs_animation_frame(),
                "at rest"
            );
            badge.set_count(4);
            assert_eq!(
                badge.display_text().as_deref(),
                Some("4"),
                "the value is new at once"
            );
            assert!(badge.needs_animation_frame(), "the numbers cross-fade");
        });
        with_monotonic_time(ms(t0, 12), || {
            let (old, opacity) = badge
                .label
                .outgoing(ms(t0, 12))
                .expect("the old number fades");
            assert_eq!(old.as_deref(), Some("3"));
            assert!(opacity > 0.0 && opacity < 1.0);
            assert!(badge.label.incoming(ms(t0, 12)) < 1.0);
            assert!(!badge.presence.is_moving(ms(t0, 12)), "it never pulses");
            present(&mut badge, &theme);
            assert!(badge.needs_redraw());
        });
        with_monotonic_time(ms(t0, 1_000), || {
            assert!(!badge.needs_animation_frame(), "settled: no frames");
            assert!(badge.needs_redraw(), "the resting look is painted once");
            present(&mut badge, &theme);
            assert!(!badge.needs_redraw(), "and then nothing");
            tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Keyboard);
            badge.set_count(5);
            assert!(!badge.needs_animation_frame(), "after a key it lands");
        });
    }

    #[test]
    fn a_badge_appears_and_leaves_from_its_centre() {
        use tilo_process_services::time::testing::with_monotonic_time;
        let ms = |t0: tilo_process_services::time::Instant, ms: u64| {
            t0 + tilo_process_services::time::Duration::from_millis(ms)
        };
        let theme = Theme::dark();
        let mut badge = Badge::count(0);
        let t0 = tilo_process_services::time::now();
        with_monotonic_time(t0, || {
            present(&mut badge, &theme);
            badge.set_count(2);
        });
        let progress = badge.presence.progress(ms(t0, 40));
        assert!(progress > 0.0 && progress < 1.0, "appearing: {progress}");
        let pose = tilo_ui_base::motion::Appear::pose(
            progress,
            tilo_ui_base::motion::Direction::Enter,
            badge.rect,
            badge.rect.center(),
            theme.motion(),
        );
        assert!(
            pose.to_drawn(badge.rect.center())
                .distance(badge.rect.center())
                < 1e-9,
            "it grows from its centre"
        );
        with_monotonic_time(ms(t0, 1_000), || {
            present(&mut badge, &theme);
            badge.set_count(0);
        });
        assert!(badge.presence.is_moving(ms(t0, 1_040)), "it leaves");
        assert!(
            matches!(badge.drawn_content(), BadgeContent::Count(2)),
            "drawn, and laid out, as it was while it goes"
        );
        with_monotonic_time(ms(t0, 2_000), || present(&mut badge, &theme));
        assert!(badge.leaving.is_none(), "gone");
        assert!(badge.is_layout_dirty(), "its area is given back");
        // Reduced motion: only the fade.
        let calm = tilo_ui_base::motion::Appear::pose(
            0.5,
            tilo_ui_base::motion::Direction::Enter,
            badge.rect,
            badge.rect.center(),
            Theme::dark().with_reduce_motion(true).motion(),
        );
        assert_eq!(calm.transform, Affine::IDENTITY);
    }
}
