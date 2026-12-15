//! One page of a laid-out chapter, painted: its words at the styles the layout gave them, each
//! block's rule or bullet where the block's kind puts it, and the passages a reader marked as
//! bands under the words they cover.
//!
//! A page is the range the layout broke at [`ChapterLayout::pages`]: a block's line is drawn at
//! its distance below where the page begins. Nothing leaves the rect: the page is its own clip,
//! so a line a paragraph overhangs or a glyph's colour never paints over the page's neighbours.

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
        draw_lines(scene, transform, text, block, &window, paint);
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
        // The marks first, under the words they cover.
        for run in &line.runs {
            if run.char_len == 0 {
                continue;
            }
            let width = run_width(text, block, run, line.glyph_scale, paint.base_family);
            for (mark_block, from, to, colour) in paint.marks {
                if *mark_block != block.index {
                    continue;
                }
                let run_from = run.char_start;
                let run_to = run.char_start + run.char_len;
                let lo = (*from).max(run_from);
                let hi = (*to).min(run_to);
                if lo >= hi {
                    continue;
                }
                let (x0, x1) = if width > 0.5 {
                    let scale = width / f64::from(u32::try_from(run.char_len).unwrap_or(1));
                    (
                        f64::from(block.indent)
                            + f64::from(run.x)
                            + scale * (lo.saturating_sub(run_from)) as f64,
                        f64::from(block.indent)
                            + f64::from(run.x)
                            + scale * (hi.saturating_sub(run_from)) as f64,
                    )
                } else {
                    (
                        f64::from(block.indent) + f64::from(run.x),
                        f64::from(block.indent) + f64::from(run.x) + 4.0,
                    )
                };
                let band = Rect::new(
                    paint.rect.x0 + x0,
                    line_y - 1.0,
                    paint.rect.x0 + x1,
                    line_y + f64::from(block.size) + 2.0,
                );
                scene.fill(
                    Fill::NonZero,
                    transform,
                    colour.with_alpha(0.45),
                    None,
                    &band,
                );
            }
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
                let width = run_width(text, block, run, line.glyph_scale, paint.base_family);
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

/// A run's painted width, in points.
fn run_width(
    text: &mut TextRenderer,
    block: &LaidBlock,
    run: &super::layout::LineRun,
    glyph_scale: f32,
    base: &FontChoice,
) -> f64 {
    if let Some(math) = &run.math {
        return f64::from(math.width) * f64::from(glyph_scale);
    }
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
        text.measure_font(
            &run.display_text,
            block.size,
            None,
            weight,
            run.italic,
            &family,
        )
        .0,
    ) * f64::from(glyph_scale)
}
