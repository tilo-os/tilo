//! A read's placeholder painted in a rect: the step it is at, the skeleton of what is coming, and
//! how much of it has come ([`tilo_ui_base::arriving`]).

use vello::kurbo::{Point, Rect, RoundedRect};
use vello::peniko::{Color, Fill};

use tilo_process_services::time::Instant;
use tilo_ui_base::arriving::{ArrivalClock, Progress, Step};
use tilo_ui_base::format::{Units, sized};
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;

/// What a read's skeleton step draws in the place of the content it waits for.
pub trait Silhouette {
    /// The height the content will take at `width`.
    fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64;

    /// Paint it in `rect`.
    fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect);
}

/// Lines of text still on their way: a bar for each, the last one shorter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextLines {
    lines: u8,
}

impl TextLines {
    /// `lines` lines of body text (at least one).
    #[must_use]
    pub fn new(lines: u8) -> Self {
        Self { lines }
    }

    /// Paint `count` lines of body text from the top of `rect`.
    pub fn paint_count(ctx: &mut PaintCtx<'_>, rect: Rect, count: usize) {
        let body = f64::from(
            ctx.text
                .measure_style("Ag", None, &ctx.theme.text(TextRole::Body))
                .1,
        );
        for i in 0..count {
            let top = rect.y0 + tilo_ui_base::num::f64_of_usize(i) * body;
            let w = if i + 1 == count && count > 1 {
                rect.width() * LAST_LINE_SHARE
            } else {
                rect.width()
            };
            paint_bar(ctx, rect.x0, top, w, body);
        }
    }
}

impl Silhouette for TextLines {
    fn height(&self, text: &mut TextRenderer, theme: &Theme, _width: f64) -> f64 {
        let line = f64::from(
            text.measure_style("Ag", None, &theme.text(TextRole::Body))
                .1,
        );
        f64::from(self.lines.max(1)) * line
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        Self::paint_count(ctx, rect, usize::from(self.lines.max(1)));
    }
}

/// The skeleton tone on `ground`: a derived wash that registers even on a
/// near-black ground.
#[must_use]
pub fn skeleton_tone(ground: Color) -> Color {
    tilo_ui_base::tokens::colors::composite(
        tilo_ui_base::tokens::colors::tier_on(ground, TONE_ALPHA),
        ground,
    )
}

const TONE_ALPHA: u8 = 32;

const BAR_SHARE: f64 = 0.6;
pub const LAST_LINE_SHARE: f64 = 0.6;
pub const TITLE_SHARE: f64 = 0.7;

/// A skeleton bar for a line box `line` tall at `top`, `w` wide from `x0`:
/// the line's x-height band, not the whole box.
pub fn paint_bar(ctx: &mut PaintCtx<'_>, x0: f64, top: f64, w: f64, line: f64) {
    if w <= 0.0 {
        return;
    }
    let theme = ctx.theme;
    let tone = skeleton_tone(theme.tokens.colors.surfaces.content);
    let radius = f64::from(theme.tokens.radii.detail);
    let h = (line * BAR_SHARE).round();
    let r = Rect::new(x0, top + (line - h) / 2.0, x0 + w, top + (line + h) / 2.0);
    ctx.scene.fill(
        Fill::NonZero,
        ctx.transform,
        tone,
        None,
        &RoundedRect::from_rect(r, radius),
    );
}

/// `caption` in the caption style, dim, in the line box `line` tall at
/// (`x0`, `top`), at most `width` wide.
pub fn paint_caption(
    ctx: &mut PaintCtx<'_>,
    caption: &str,
    (x0, top): (f64, f64),
    width: f64,
    line: f64,
) {
    let theme = ctx.theme;
    let own = f64::from(
        ctx.text
            .measure_style("Ag", None, &theme.text(TextRole::Caption))
            .1,
    );
    #[allow(
        clippy::cast_possible_truncation,
        reason = "a laid-out width is far below f32::MAX"
    )]
    let spare = width.max(0.0) as f32;
    ctx.text_role(
        caption,
        TextRole::Caption,
        theme.tokens.colors.text_dim,
        Point::new(x0, top + (line - own) / 2.0),
        Some(spare),
    );
}

/// The placeholder steps of a read, painted in a rect: the immediate-mode counterpart of
/// an arriving view, for a painter that draws its own rows.
#[derive(Clone, Debug)]
pub struct ArrivalFace<S> {
    /// What the skeleton step draws in the content's place; none on the ground.
    silhouette: Option<S>,
    step: Step,
    /// How much of what it waits on has come, when that measures itself.
    progress: Option<Progress>,
}

impl<S: Silhouette> ArrivalFace<S> {
    /// What `clock`'s read shows at `now`, as `silhouette`.
    #[must_use]
    pub fn new(silhouette: Option<S>, clock: &ArrivalClock, now: Instant) -> Self {
        Self::at_step(silhouette, clock.step(now))
    }

    /// The face of `step` itself, for the placeholder an arrival fades out.
    #[must_use]
    pub fn at_step(silhouette: Option<S>, step: Step) -> Self {
        Self {
            silhouette,
            step,
            progress: None,
        }
    }

    /// Say how much of the data has come, when what it waits on measures itself: from the skeleton on,
    /// a line says the amount, over a bar when the whole is known, under the skeleton.
    #[must_use]
    pub fn with_progress(mut self, progress: Option<Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// The step it paints.
    #[must_use]
    pub fn step(&self) -> Step {
        self.step
    }

    /// The height the content will take at `width`: the space a painter reserves for it.
    pub fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64 {
        self.silhouette
            .as_ref()
            .map_or(0.0, |silhouette| silhouette.height(text, theme, width))
    }

    /// How much has come, once the placeholder shows a skeleton.
    #[must_use]
    pub fn amount(&self) -> Option<String> {
        if self.step != Step::Skeleton {
            return None;
        }
        let progress = self.progress?;
        let mut args = fluent::FluentArgs::new();
        args.set("received", sized(progress.received, Units::Decimal));
        let key = match progress.total.filter(|total| *total > 0) {
            Some(total) => {
                args.set("total", sized(total, Units::Decimal));
                "arriving-received-of"
            }
            None => "arriving-received",
        };
        Some(tilo_ui_base::i18n::I18nManager::lookup(key, Some(&args)))
    }

    /// What it says, for a screen reader: how much of the data has come, or that it is loading.
    #[must_use]
    pub fn description(&self) -> String {
        self.amount()
            .unwrap_or_else(|| tilo_ui_base::i18n::I18nManager::lookup_plain("arriving-loading"))
    }

    /// Paint the step in `rect`: nothing on the ground; the skeleton, and under it how much has come,
    /// over its bar.
    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        if matches!(self.step, Step::Ground | Step::Shown) {
            return;
        }
        let line = ctx.line_box(TextRole::Caption);
        let gap = f64::from(ctx.theme.tokens.spacing.s1);
        let mut top = match &self.silhouette {
            None => rect.y0,
            Some(skeleton) => {
                skeleton.paint(ctx, rect);
                rect.y0 + skeleton.height(ctx.text, ctx.theme, rect.width()) + gap
            }
        };
        let Some(amount) = self.amount() else {
            return;
        };
        paint_caption(ctx, &amount, (rect.x0, top), rect.width(), line);
        top += line + gap;
        if let Some(fraction) = self.progress.and_then(|progress| progress.fraction()) {
            let height = crate::widget::ProgressBarFace::height(ctx.theme);
            let width = rect
                .width()
                .min(f64::from(ctx.theme.tokens.metrics.menu_min_width));
            let bar = Rect::new(rect.x0, top, rect.x0 + width, top + height);
            crate::widget::ProgressBarFace::new(fraction).paint(ctx, bar);
        }
    }
}
