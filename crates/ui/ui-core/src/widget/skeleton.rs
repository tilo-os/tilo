//! `Skeleton`: the shape of content that is still loading.

use std::collections::HashMap;

use crate::widget::RowShapeFace;
use tilo_ui_controls::{
    widget::arrival_face::LAST_LINE_SHARE, widget::arrival_face::Silhouette,
    widget::arrival_face::TITLE_SHARE, widget::arrival_face::TextLines,
    widget::arrival_face::paint_bar, widget::arrival_face::skeleton_tone,
};

use taffy::style_helpers::{auto, length, percent};
use taffy::{NodeId, Size, Style, TaffyTree};
use vello::kurbo::{Rect, RoundedRect};
use vello::peniko::Fill;

use tilo_ui_base::paint::PaintCtx;

use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{
    widget::MediaAspect, widget::RowShape, widget::SkeletonShape, widget::TaffyTreeExt,
    widget::Widget,
};

#[path = "skeleton_component.rs"]
mod component;
pub use component::{SkeletonForm, SkeletonProps};

// One heading and two paragraphs. Leave a line of breathing room above
// and below the page, even when a well fills a much taller window.
pub(crate) const PAGE_WIDTHS: [u8; 10] = [43, 0, 96, 100, 89, 57, 0, 92, 98, 66];
const PAGE_LINES: u8 = 12;

#[derive(Clone, Copy, Debug)]
pub struct SkeletonFace {
    shape: SkeletonShape,
}

impl SkeletonFace {
    #[must_use]
    pub fn new(shape: SkeletonShape) -> Self {
        Self { shape }
    }

    /// The height the replaced content will take at `width`.
    pub fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64 {
        match self.shape {
            SkeletonShape::Ground => 0.0,
            SkeletonShape::Text { lines } => TextLines::new(lines).height(text, theme, width),
            SkeletonShape::Row(row) => row.height(text, theme),
            SkeletonShape::Page => {
                let line = f64::from(
                    text.measure_style("Ag", None, &theme.text(TextRole::Body))
                        .1,
                );
                f64::from(PAGE_LINES) * line
            }
            SkeletonShape::Media(aspect) => {
                crate::widget::MediaCardFace::new(crate::widget::MediaArt::Placeholder)
                    .aspect(aspect)
                    .title(" ")
                    .meta(" ")
                    .height(text, theme, width)
            }
            SkeletonShape::Chip => tilo_ui_controls::widget::ChipFace::height(theme),
            SkeletonShape::Block { height } => height.max(0.0),
        }
    }

    /// The rect a retained widget paints the skeleton in, from its layout box: the box the
    /// content it stands for paints in.
    #[must_use]
    pub fn painted_rect(&self, layout: Rect, theme: &Theme) -> Rect {
        match self.shape {
            SkeletonShape::Row(_) => layout.inflate(tilo_ui_base::chrome::row_bleed(theme), 0.0),
            _ => layout,
        }
    }

    /// Paint the skeleton in `rect`.
    pub fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let theme = ctx.theme;
        let tone = skeleton_tone(theme.tokens.colors.surfaces.content);
        let body = f64::from(
            ctx.text
                .measure_style("Ag", None, &theme.text(TextRole::Body))
                .1,
        );
        let caption_line = f64::from(
            ctx.text
                .measure_style("Ag", None, &theme.text(TextRole::Caption))
                .1,
        );
        match self.shape {
            SkeletonShape::Ground => {}
            SkeletonShape::Text { lines } => TextLines::new(lines).paint(ctx, rect),
            SkeletonShape::Page => {
                let inset = body.min(rect.width() / 10.0);
                let width = (rect.width() - 2.0 * inset).min(32.0 * body);
                let left = rect.x0 + (rect.width() - width) / 2.0;
                let mut top = rect.y0 + body.min((rect.height() - body).max(0.0) / 2.0);
                for share in PAGE_WIDTHS {
                    if top + body > rect.y1 {
                        break;
                    }
                    paint_bar(ctx, left, top, width * f64::from(share) / 100.0, body);
                    top += body;
                }
            }
            SkeletonShape::Row(row) => row.face().paint_skeleton(ctx, rect),
            SkeletonShape::Media(aspect) => {
                let art_h = (rect.width() / aspect.ratio()).min(rect.height());
                let art = Rect::new(rect.x0, rect.y0, rect.x1, rect.y0 + art_h);
                let art_radius = if aspect == MediaAspect::Circle {
                    art.width().min(art.height()) / 2.0
                } else {
                    f64::from(theme.tokens.radii.control)
                };
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    tone,
                    None,
                    &RoundedRect::from_rect(art, art_radius),
                );
                let top = art.y1 + f64::from(theme.tokens.spacing.s2);
                paint_bar(ctx, rect.x0, top, rect.width() * TITLE_SHARE, body);
                paint_bar(
                    ctx,
                    rect.x0,
                    top + body,
                    rect.width() * LAST_LINE_SHARE,
                    caption_line,
                );
            }
            SkeletonShape::Block { .. } => ctx.scene.fill(
                Fill::NonZero,
                ctx.transform,
                tone,
                None,
                &RoundedRect::from_rect(rect, f64::from(theme.tokens.radii.control)),
            ),
            SkeletonShape::Chip => {
                let h = rect
                    .height()
                    .min(tilo_ui_controls::widget::ChipFace::height(theme));
                let w = rect.width().min(f64::from(CHIP_WIDTH_IN_LINES) * body);
                let pill = Rect::new(rect.x0, rect.y0, rect.x0 + w, rect.y0 + h);
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    tone,
                    None,
                    &RoundedRect::from_rect(pill, h / 2.0),
                );
            }
        }
    }
}

const CHIP_WIDTH_IN_LINES: u8 = 6;

impl SkeletonFace {
    /// The silhouette `shape` draws as a read's placeholder: none on the ground.
    #[must_use]
    pub fn silhouette(shape: SkeletonShape) -> Option<Self> {
        (shape != SkeletonShape::Ground).then(|| Self::new(shape))
    }
}

impl Silhouette for SkeletonFace {
    fn height(&self, text: &mut TextRenderer, theme: &Theme, width: f64) -> f64 {
        SkeletonFace::height(self, text, theme, width)
    }

    fn paint(&self, ctx: &mut PaintCtx<'_>, rect: Rect) {
        SkeletonFace::paint(self, ctx, rect);
    }
}

pub struct Skeleton {
    props: SkeletonProps,
    rect: Rect,
    theme: Option<Theme>,
    dirty: bool,
    layout_dirty: bool,
}

impl Skeleton {
    #[must_use]
    pub fn new(shape: SkeletonShape) -> Self {
        Self {
            props: SkeletonProps {
                resolved: shape,
                ..SkeletonProps::default()
            },
            rect: Rect::ZERO,
            theme: None,
            dirty: true,
            layout_dirty: true,
        }
    }

    /// Stand in for `shape` from now on: a skeleton that says what waits changed, and the
    /// space it keeps with it.
    pub fn set_shape(&mut self, shape: SkeletonShape) {
        if self.props.resolved == shape {
            return;
        }
        self.props.resolved = shape;
        self.dirty = true;
        self.layout_dirty = true;
    }

    #[must_use]
    pub fn text(lines: u8) -> Self {
        Self::new(SkeletonShape::Text { lines })
    }

    #[must_use]
    pub fn row(shape: RowShape) -> Self {
        Self::new(SkeletonShape::Row(shape))
    }
}

impl Widget for Skeleton {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        self.theme = Some(theme.clone());
        let style = Style {
            size: Size {
                width: percent(1.0_f32),
                height: auto(),
            },
            min_size: Size {
                width: length(0.0_f32),
                height: auto(),
            },
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
        text_renderer: &mut TextRenderer,
    ) -> taffy::Size<f32> {
        let Some(theme) = &self.theme else {
            return taffy::Size::ZERO;
        };
        let width = known.width.unwrap_or(match available.width {
            taffy::AvailableSpace::Definite(w) => w,
            _ => 0.0,
        });
        let height =
            SkeletonFace::new(self.props.resolved).height(text_renderer, theme, f64::from(width));
        taffy::Size {
            width,
            height: tilo_ui_base::num::f32_of_f64(height),
        }
    }

    tilo_ui_base::rect_geometry!(measured);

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
        let face = SkeletonFace::new(self.props.resolved);
        face.paint(
            &mut PaintCtx::new(scene, transform, text_renderer, theme),
            face.painted_rect(self.rect, theme),
        );
    }

    tilo_ui_base::redraw_flag!();

    fn name(&self) -> &'static str {
        "Skeleton"
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        Some(
            AccessNode::new(Role::Generic)
                // "Loading" is a fallback the skeleton found for itself: a parent that names the
                // block (an app's own card, drawn over it) says its own words instead.
                .with_found_name(tilo_ui_base::i18n::widget_format("widget-loading", &[]))
                .with_state(AccessState::new().busy(true)),
        )
    }
}
