//! The capture button: the shutter, over a camera's picture or on the shell's capture bar.

use vello::kurbo::{Circle, Point, Rect, RoundedRect, Stroke};
use vello::peniko::Fill;

use crate::ColorCompat;
use tilo_ui_base::paint::PaintCtx;
use tilo_ui_base::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaptureKind {
    Photo,
    Video,
    Recording,
    Pip,
}

impl CaptureKind {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Photo => "Take photo",
            Self::Video => "Start recording",
            Self::Recording => "Stop recording",
            Self::Pip => "Create picture in picture",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureButtonFace {
    kind: CaptureKind,
    live: bool,
    hovered: bool,
    pressed: bool,
    focused: bool,
    /// Inked from the theme's ground rather than from the media palette.
    on_chrome: bool,
}

impl CaptureButtonFace {
    #[must_use]
    pub fn new(kind: CaptureKind) -> Self {
        Self {
            kind,
            live: true,
            hovered: false,
            pressed: false,
            focused: false,
            on_chrome: false,
        }
    }

    #[must_use]
    pub fn on_chrome(mut self, on_chrome: bool) -> Self {
        self.on_chrome = on_chrome;
        self
    }

    #[must_use]
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    #[must_use]
    pub fn hovered(mut self, hovered: bool) -> Self {
        self.hovered = hovered;
        self
    }

    #[must_use]
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    #[must_use]
    pub fn diameter(theme: &Theme) -> f64 {
        f64::from(theme.tokens.metrics.min_pointer_target) * 2.0
    }

    #[must_use]
    pub fn rect(center: Point, theme: &Theme) -> Rect {
        let side = Self::diameter(theme);
        Rect::from_center_size(center, (side, side))
    }

    pub fn paint(&self, ctx: &mut PaintCtx<'_>, center: Point) -> Rect {
        let theme = ctx.theme;
        let colors = &theme.tokens.colors;
        let spacing = &theme.tokens.spacing;
        let rect = Self::rect(center, theme);
        let radius = rect.width() / 2.0;
        let ring = f64::from(spacing.s1);
        let ink = match (self.on_chrome, self.live) {
            (false, true) => colors.media.ink,
            (false, false) => colors.media.ink_dim,
            (true, true) => colors.text_primary,
            (true, false) => colors
                .text_primary
                .with_alpha_factor(tilo_ui_base::widget::DISABLED_ALPHA),
        };
        let danger = colors.semantic.danger;
        let recording = self.kind == CaptureKind::Recording;
        ctx.scene.stroke(
            &Stroke::new(ring),
            ctx.transform,
            if recording { danger } else { ink },
            None,
            &Circle::new(center, radius - ring / 2.0),
        );
        let gap = f64::from(spacing.s1);
        let mut core = radius - ring - gap;
        if self.pressed {
            core -= gap;
        } else if self.hovered && self.live {
            core += gap / 2.0;
        }
        match self.kind {
            CaptureKind::Recording => {
                let half = core / 2.0;
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    danger,
                    None,
                    &RoundedRect::from_rect(
                        Rect::from_center_size(center, (half * 2.0, half * 2.0)),
                        f64::from(theme.tokens.radii.detail),
                    ),
                );
            }
            CaptureKind::Video => {
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    danger,
                    None,
                    &Circle::new(center, core),
                );
            }
            CaptureKind::Photo => {
                ctx.scene.fill(
                    Fill::NonZero,
                    ctx.transform,
                    ink,
                    None,
                    &Circle::new(center, core),
                );
            }
            CaptureKind::Pip => {
                let edge = core * std::f64::consts::SQRT_2;
                tilo_ui_base::icons::draw_icon(
                    ctx.scene,
                    ctx.transform,
                    Rect::from_center_size(center, (edge, edge)),
                    tilo_ui_base::icons::Icon::PictureInPicture2,
                    ink,
                    tilo_ui_base::icons::LUCIDE_DEFAULT_STROKE_PX,
                );
            }
        }
        if self.focused {
            tilo_ui_controls::widget::paint_focus_ring(
                ctx.scene,
                ctx.transform,
                rect,
                radius,
                theme,
            );
        }
        rect
    }

    pub fn accessibility(&self, rect: Rect) -> tilo_ui_base::a11y::AccessNode {
        use tilo_ui_base::{a11y::AccessNode, a11y::AccessState, a11y::Role};
        AccessNode::new(Role::Button)
            .with_name(self.kind.name().to_owned())
            .with_bounds(rect)
            .with_state(
                AccessState::new()
                    .focusable(true)
                    .focused(self.focused)
                    .disabled(!self.live),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::text_render::TextRenderer;
    use vello::Scene;
    use vello::kurbo::Affine;

    #[test]
    fn the_capture_button_names_what_it_does_and_rings_its_focus() {
        let theme = Theme::dark();
        let mut text = TextRenderer::new();
        let center = Point::new(100.0, 100.0);
        let paint = |face: CaptureButtonFace, text: &mut TextRenderer| {
            let mut scene = Scene::new();
            let rect = face.paint(
                &mut PaintCtx::new(&mut scene, Affine::IDENTITY, text, &theme),
                center,
            );
            (rect, scene.encoding().draw_tags.len())
        };
        let (rect, plain) = paint(CaptureButtonFace::new(CaptureKind::Photo), &mut text);
        let (_, focused) = paint(
            CaptureButtonFace::new(CaptureKind::Photo).focused(true),
            &mut text,
        );
        assert!(focused > plain, "focus adds its ring");
        assert!((rect.width() - CaptureButtonFace::diameter(&theme)).abs() < 1e-9);
        let node = CaptureButtonFace::new(CaptureKind::Recording).accessibility(rect);
        assert_eq!(node.name.as_deref(), Some("Stop recording"));
    }
}
