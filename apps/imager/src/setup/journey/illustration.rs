//! Setup illustrations share a laptop and landscape. The foreground shows
//! the other device for identity setup or the local disk for installation.
use super::*;
use tilo_ui_base::paint::with_alpha_scaled;
use tilo_ui_base::widget::TaffyTreeExt;
use vello::kurbo::{BezPath, Circle, RoundedRect, Stroke};
use vello::peniko::Fill;

#[derive(Clone, Copy)]
pub(super) enum Foreground {
    Phone,
    Disk,
}

pub(super) struct WorkspaceArt {
    rect: Rect,
    foreground: Foreground,
}

impl WorkspaceArt {
    pub(super) fn new(foreground: Foreground) -> Self {
        Self {
            rect: Rect::ZERO,
            foreground,
        }
    }
}

impl Widget for WorkspaceArt {
    fn name(&self) -> &'static str {
        "WorkspaceArt"
    }

    fn build_layout(
        &mut self,
        tree: &mut TaffyTree<()>,
        _: &Theme,
        nodes: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        tree.widget_leaf(
            Style {
                size: Size {
                    width: Dimension::percent(1.0),
                    height: Dimension::length(120.0),
                },
                flex_shrink: 0.0,
                ..Style::default()
            },
            nodes,
            self,
        )
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::DrawCtx<'_>) {
        let (scene, transform, _, theme, _) = ctx.parts();
        let scale = (self.rect.width() / 248.0).min(self.rect.height() / 120.0);
        if scale <= 0.0 {
            return;
        }
        let at = transform
            * Affine::translate((self.rect.center().x, self.rect.center().y))
            * Affine::scale(scale);
        let palette = &theme.tokens.colors;
        let blue = palette.intent.accent_ink;
        let paper = palette.surfaces.content;
        let ink = palette.text_primary;
        let tint = |opacity| with_alpha_scaled(blue, opacity);
        for (radius, alpha) in [(119.0, 0.08), (101.0, 0.16)] {
            scene.stroke(
                &Stroke::new(1.0),
                at,
                tint(alpha),
                None,
                &vello::kurbo::Ellipse::new((0., 0.), (radius, 39.), -0.23),
            );
        }
        for (x, y, r) in [(-112., 36., 3.), (80., -48., 2.5), (113., -11., 3.5)] {
            scene.fill(Fill::NonZero, at, blue, None, &Circle::new((x, y), r));
        }
        let laptop = RoundedRect::new(-83., -44., 59., 40., 8.);
        let outline = |scene: &mut Scene, device: RoundedRect| {
            scene.fill(Fill::NonZero, at, paper, None, &device);
            scene.fill(Fill::NonZero, at, tint(0.12), None, &device);
            scene.stroke(&Stroke::new(2.), at, ink, None, &device);
        };
        outline(scene, laptop);
        scene.fill(
            Fill::NonZero,
            at,
            ink,
            None,
            &RoundedRect::new(-95., 39., 39., 45., 3.),
        );
        scene.fill(
            Fill::NonZero,
            at,
            blue,
            None,
            &Circle::new((-44., -18.), 11.),
        );
        let landscape = |scene: &mut Scene, left: f64, right: f64, bottom: f64| {
            let mut ridge = BezPath::new();
            ridge.move_to((left, bottom - 5.));
            ridge.line_to((left, 17.));
            let span = right - left;
            ridge.curve_to(
                (left + span * 0.37, 24.),
                (left + span * 0.56, -29.),
                (right, -7.),
            );
            ridge.line_to((right, bottom - 5.));
            ridge.quad_to((right, bottom), (right - 5., bottom));
            ridge.line_to((left + 5., bottom));
            ridge.quad_to((left, bottom), (left, bottom - 5.));
            ridge.close_path();
            scene.fill(Fill::NonZero, at, tint(0.44), None, &ridge);
            let mut wave = BezPath::new();
            wave.move_to((left, bottom - 5.));
            wave.line_to((left, 11.));
            wave.curve_to(
                (left + span * 0.31, -4.),
                (left + span * 0.66, 34.),
                (right, 13.),
            );
            wave.line_to((right, bottom - 5.));
            wave.quad_to((right, bottom), (right - 5., bottom));
            wave.line_to((left + 5., bottom));
            wave.quad_to((left, bottom), (left, bottom - 5.));
            wave.close_path();
            scene.fill(Fill::NonZero, at, blue, None, &wave);
        };
        match self.foreground {
            Foreground::Phone => {
                landscape(scene, -79., 37., 36.);
                outline(scene, RoundedRect::new(41., -21., 88., 54., 9.));
                landscape(scene, 45., 84., 50.);
                scene.fill(
                    Fill::NonZero,
                    at,
                    ink,
                    None,
                    &RoundedRect::new(58., -17., 71., -14., 1.5),
                );
            }
            Foreground::Disk => {
                landscape(scene, -79., 55., 36.);
                outline(scene, RoundedRect::new(12., 2., 100., 54., 9.));
                outline(scene, RoundedRect::new(12., 30., 100., 54., 9.));
                scene.fill(Fill::NonZero, at, blue, None, &Circle::new((85., 42.), 4.));
                scene.fill(
                    Fill::NonZero,
                    at,
                    ink,
                    None,
                    &RoundedRect::new(23., 40., 54., 44., 2.),
                );
            }
        }
    }
}
