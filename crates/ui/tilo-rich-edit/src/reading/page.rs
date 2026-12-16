//! One page of a laid-out chapter, painted: its words at the styles the layout gave them, each
//! block's rule or bullet where the block's kind puts it, and the passages a reader marked as
//! bands under the words they cover.
//!
//! A page is the range the layout broke at [`ChapterLayout::pages`]: a block's line is drawn at
//! its distance below where the page begins. Nothing leaves the rect: the page is its own clip,
//! so a line a paragraph overhangs or a glyph's colour never paints over the page's neighbours.

use tilo_ui_base::motion::Pose;
use tilo_ui_base::{text_render::FontChoice, text_render::TextRenderer, text_render::TextWeight};
use vello::Scene;
use vello::kurbo::Affine;
use vello::kurbo::{Line, Point, Rect, Stroke};
use vello::peniko::{BlendMode, Color, Fill};

use super::layout::{ChapterLayout, LaidBlock, LaidLine, LayoutKind, LineRun};

/// How a page is painted: where, in what ink, and which passages are marked.
pub struct PagePaint<'a> {
    /// The area the page's text is set in: its left edge is the column's, its top the first
    /// line's.
    pub rect: Rect,
    /// The paper behind the words, in the reading theme the person chose.
    pub paper: Option<Color>,
    pub ink: Color,
    /// Secondary ink: a list's bullet, a section's rule.
    pub ink_dim: Color,
    /// The face the body is set in; a monospace run is set in the mono face whatever this is.
    pub base_family: &'a FontChoice,
    /// The passages marked, in the text's coordinates: block, first and last character, and the
    /// band's colour.
    pub marks: &'a [(usize, usize, usize, Color)],
    /// The current search result, in the same character coordinates as a mark.
    pub active_match: Option<(usize, usize, usize)>,
    /// How far down the flow the column stands: the continuous mode's scroll, `0` at the top.
    pub offset: f32,
}

/// A page owns lines starting before the next page break. A scrolled
/// viewport also includes the partially visible line above its top edge.
pub(super) struct PageWindow {
    pub rect: Rect,
    start: f32,
    end: f32,
    offset: f32,
}

impl PageWindow {
    pub fn new(layout: &ChapterLayout, page: usize, rect: Rect, offset: f32) -> Option<Self> {
        let (start, end) = if page == usize::MAX {
            (0.0, layout.total_height)
        } else {
            (
                *layout.pages.get(page)?,
                layout
                    .pages
                    .get(page + 1)
                    .copied()
                    .unwrap_or(layout.total_height),
            )
        };
        Some(Self {
            rect,
            start,
            end,
            offset,
        })
    }

    fn y(&self, flow: f32) -> f64 {
        self.rect.y0 + f64::from(flow - self.start) - f64::from(self.offset)
    }

    fn before_bottom(&self, top: f32) -> bool {
        top < self.end && self.y(top) < self.rect.y1
    }

    pub fn blocks<'a>(&self, layout: &'a ChapterLayout) -> &'a [LaidBlock] {
        let blocks = &layout.blocks;
        let first = blocks.partition_point(|b| self.y(b.bottom) <= self.rect.y0);
        let rest = &blocks[first..];
        &rest[..rest.partition_point(|b| self.before_bottom(b.top))]
    }

    pub fn lines<'a>(&self, block: &'a LaidBlock) -> &'a [LaidLine] {
        let first = block.lines.partition_point(|line| {
            line.y < self.start || self.y(line.y) + f64::from(block.line_height) <= self.rect.y0
        });
        let rest = &block.lines[first..];
        &rest[..rest.partition_point(|line| self.before_bottom(line.y))]
    }

    pub fn runs<'a>(&self, block: &'a LaidBlock) -> impl Iterator<Item = (&'a LineRun, Rect)> {
        let left = self.rect.x0 + f64::from(block.indent);
        self.lines(block).iter().flat_map(move |line| {
            let y = self.y(line.y);
            line.runs.iter().filter_map(move |run| {
                let x = left + f64::from(run.x);
                let bounds = Rect::new(
                    x,
                    y,
                    x + f64::from(run.width),
                    y + f64::from(block.line_height),
                )
                .intersect(self.rect);
                (bounds.area() > 0.0 && run.char_len > 0).then_some((run, bounds))
            })
        })
    }

    pub fn math_bounds(&self, block: &LaidBlock) -> Option<Rect> {
        let math = block.math.as_ref()?;
        let x = self.rect.x0 + f64::from(math.x);
        let y = self.y(block.top + math.y_offset);
        let rect =
            Rect::new(x, y, x + math.layout.width, y + math.layout.height).intersect(self.rect);
        (rect.area() > 0.0).then_some(rect)
    }
}

/// Paint page `page` of `layout` into `paint.rect`; `usize::MAX` paints the flow from the top
/// the paint's `offset` names, which is the continuous mode.
pub fn draw_blocks(
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    layout: &ChapterLayout,
    page: usize,
    paint: &PagePaint<'_>,
) {
    draw_blocks_with_body(scene, transform, text, layout, page, paint, Pose::REST);
}

pub(super) fn draw_blocks_with_body(
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    layout: &ChapterLayout,
    page: usize,
    paint: &PagePaint<'_>,
    body: Pose,
) {
    let Some(window) = PageWindow::new(layout, page, paint.rect, paint.offset) else {
        return;
    };
    if let Some(paper) = paint.paper {
        scene.fill(Fill::NonZero, transform, paper, None, &paint.rect);
    }
    scene.push_layer(
        Fill::NonZero,
        BlendMode::default(),
        1.0,
        transform,
        &paint.rect,
    );
    let y = |flow| window.y(flow);
    for block in window.blocks(layout) {
        if let Some(math) = &block.math {
            tilo_ui_math::draw_layout(
                scene,
                transform
                    * Affine::translate((
                        paint.rect.x0 + f64::from(math.x),
                        y(block.top + math.y_offset),
                    )),
                text,
                &math.layout,
                Point::ZERO,
                paint.ink,
            );
        }
        draw_decoration(scene, transform, text, block, window.start, &y, paint);
        if block.kind == LayoutKind::Paragraph && !body.is_rest() {
            // Fade only the excerpt ink. A translucent layer over the whole
            // page would composite the stationary heading on every frame.
            let moving = PagePaint {
                ink: paint.ink.multiply_alpha(body.opacity),
                ..*paint
            };
            draw_lines(
                scene,
                body.applied_to(transform),
                text,
                block,
                &window,
                &moving,
            );
        } else {
            draw_lines(scene, transform, text, block, &window, paint);
        }
    }
    scene.pop_layer();
}

fn draw_decoration(
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    block: &LaidBlock,
    start: f32,
    y: &impl Fn(f32) -> f64,
    paint: &PagePaint<'_>,
) {
    let Some(first) = block.lines.first() else {
        return;
    };
    let left = paint.rect.x0;
    match block.kind {
        LayoutKind::Quote | LayoutKind::Verse { quoted: true } => {
            let top = y(block.top.max(start));
            let bottom = y(block.bottom);
            let rule = Line::new(
                Point::new(left - 12.0, top),
                Point::new(left - 12.0, bottom),
            );
            scene.stroke(&Stroke::new(2.0), transform, paint.ink_dim, None, &rule);
        }
        LayoutKind::Separator => {
            let at = y(block.top + (block.bottom - block.top) / 2.0);
            let rule = Line::new(
                Point::new(paint.rect.x0 + paint.rect.width() * 0.2, at),
                Point::new(paint.rect.x0 + paint.rect.width() * 0.8, at),
            );
            scene.stroke(&Stroke::new(1.0), transform, paint.ink_dim, None, &rule);
        }
        _ => {}
    }
    if let Some(bullet) = &block.bullet {
        let at = y(first.y);
        text.draw_style(
            scene,
            bullet,
            paint.ink_dim,
            transform * Affine::translate((left + f64::from(block.indent) - 22.0, at)),
            None,
            &tilo_ui_base::text_render::TextStyle::new(block.size),
        );
    }
}

fn draw_lines(
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    block: &LaidBlock,
    window: &PageWindow,
    paint: &PagePaint<'_>,
) {
    for line in window.lines(block) {
        let line_y = window.y(line.y);
        let origin = (paint.rect.x0 + f64::from(block.indent), line_y);
        let mut highlight = |from, to, colour, current| {
            line_bands(text, block, line, paint.base_family, from..to, |rect| {
                let mut band = (rect + vello::kurbo::Vec2::from(origin)).inflate(1.0, 0.0);
                if current {
                    // Keep the underline below descenders, even at small text sizes.
                    band.y1 += 2.5;
                }
                scene.fill(
                    Fill::NonZero,
                    transform,
                    colour,
                    None,
                    &band.to_rounded_rect(3.0),
                );
                if current {
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        paint.ink,
                        None,
                        &Rect::new(band.x0, band.y1 - 2.0, band.x1, band.y1),
                    );
                }
            });
        };
        for &(index, from, to, colour) in paint.marks {
            if index == block.index {
                highlight(from, to, colour, false);
            }
        }
        if let Some((index, from, to)) = paint.active_match
            && index == block.index
        {
            highlight(
                from,
                to,
                Color::from_rgb8(255, 175, 35).with_alpha(0.45),
                true,
            );
        }
        for run in &line.runs {
            let weight = if run.bold {
                TextWeight::Bold
            } else {
                TextWeight::Regular
            };
            let family = if run.mono {
                FontChoice::Monospace
            } else {
                paint.base_family.clone()
            };
            let x = paint.rect.x0 + f64::from(block.indent) + f64::from(run.x);
            let run_y = line_y + f64::from(run.y);
            if run.mono && !matches!(paint.base_family, FontChoice::Monospace) && run.math.is_none()
            {
                let width = f64::from(run.width);
                let chip = Rect::new(
                    x - 3.0,
                    run_y - 1.0,
                    x + width + 3.0,
                    run_y + f64::from(block.size) + 3.0,
                );
                scene.fill(
                    Fill::NonZero,
                    transform,
                    paint.ink.with_alpha(0.06),
                    None,
                    &chip,
                );
            }
            if let Some(math) = &run.math {
                tilo_ui_math::draw_layout(
                    scene,
                    transform
                        * Affine::translate((x, run_y))
                        * Affine::scale_non_uniform(f64::from(line.glyph_scale), 1.0),
                    text,
                    math,
                    Point::ZERO,
                    paint.ink,
                );
                continue;
            }
            text.draw_style(
                scene,
                &run.display_text,
                paint.ink,
                transform
                    * Affine::translate((x, run_y))
                    * Affine::scale_non_uniform(f64::from(line.glyph_scale), 1.0),
                None,
                &tilo_ui_base::text_render::TextStyle::new(block.size)
                    .with_weight(weight)
                    .with_italic(run.italic)
                    .with_family(family),
            );
        }
    }
}

/// Join the spaces inside a marked phrase. A visual neighbour can be outside
/// the source range on a bidirectional line, so stop at each unmarked gap.
pub(super) fn line_bands(
    text: &mut TextRenderer,
    block: &LaidBlock,
    line: &LaidLine,
    base: &FontChoice,
    range: std::ops::Range<usize>,
    mut paint: impl FnMut(Rect),
) {
    let mut pending: Option<Rect> = None;
    for run in &line.runs {
        let start = range.start.saturating_sub(run.char_start);
        let end = range.end.saturating_sub(run.char_start).min(run.char_len);
        let (left, right) = if run.rtl { (end, start) } else { (start, end) };
        let begins_inside = left != 0 && left != run.char_len;
        if (start >= end || begins_inside)
            && let Some(previous) = pending.take()
        {
            paint(previous);
        }
        if start >= end {
            continue;
        }
        let mut edge = |at| {
            let advance = run_advance(text, block, run, line.glyph_scale, base, at);
            f64::from(run.x)
                + if run.rtl {
                    f64::from(run.width) - advance
                } else {
                    advance
                }
        };
        let x = edge(left);
        let size = f64::from(block.size);
        let y = f64::from(run.y) + size * 0.08;
        let band = Rect::new(x, y, edge(right).max(x + 1.0), y + size * 1.12);
        let joined = pending.take().map_or(band, |prior| prior.union(band));
        if right != 0 && right != run.char_len {
            paint(joined);
        } else {
            pending = Some(joined);
        }
    }
    if let Some(last) = pending {
        paint(last);
    }
}

/// A character boundary within a run. Reuse whole runs from layout and measure
/// partial words in their own face so a narrow letter and a wide one differ.
fn run_advance(
    text: &mut TextRenderer,
    block: &LaidBlock,
    run: &super::layout::LineRun,
    glyph_scale: f32,
    base: &FontChoice,
    chars: usize,
) -> f64 {
    if chars == 0 {
        return 0.0;
    }
    if chars >= run.char_len || run.math.is_some() {
        return f64::from(run.width);
    }
    let prefix = run.text.chars().take(chars).collect::<String>();
    let weight = if run.bold {
        TextWeight::Bold
    } else {
        TextWeight::Regular
    };
    let family = if run.mono {
        FontChoice::Monospace
    } else {
        base.clone()
    };
    f64::from(
        text.measure_font(&prefix, block.size, None, weight, run.italic, &family)
            .0,
    ) * f64::from(glyph_scale)
}
