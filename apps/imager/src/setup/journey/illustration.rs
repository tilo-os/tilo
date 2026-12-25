//! The workspace illustration and the direct installer's partition preview.
use super::*;
use tilo_ui_base::paint::with_alpha_scaled;
use tilo_ui_base::widget::TaffyTreeExt;
use vello::kurbo::{BezPath, Circle, RoundedRect, Stroke};
use vello::peniko::Fill;

use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum DiskSpace {
    Existing,
    Tilo,
    Setup,
    Unallocated,
}

impl DiskSpace {
    fn color(self, theme: &Theme) -> vello::peniko::Color {
        let palette = &theme.tokens.colors;
        match self {
            Self::Existing => with_alpha_scaled(palette.text_primary, 0.46),
            Self::Tilo => palette.semantic.info,
            Self::Setup => with_alpha_scaled(palette.semantic.info, 0.48),
            Self::Unallocated => with_alpha_scaled(palette.text_primary, 0.12),
        }
    }
}

enum Picture {
    Key(DiskSpace),
    Workspace,
    Drive(Vec<(Range<f64>, DiskSpace)>),
}

pub(super) struct SetupArt {
    rect: Rect,
    picture: Picture,
}

impl SetupArt {
    pub(super) fn key(space: DiskSpace) -> Self {
        Self {
            rect: Rect::ZERO,
            picture: Picture::Key(space),
        }
    }

    pub(super) fn workspace() -> Self {
        Self {
            rect: Rect::ZERO,
            picture: Picture::Workspace,
        }
    }

    /// Both tracks use the same physical offsets, including gaps and recovery
    /// partitions. The planner places the installer immediately after Tilo.
    pub(super) fn drive(plan: &crate::backend::plan::Plan, proposed: bool) -> Self {
        let disk = &plan.basis.disk;
        let scale = disk.sector_bytes as f64 / disk.size_bytes as f64;
        let mut spans: Vec<_> = disk
            .partitions
            .iter()
            .map(|part| {
                let start = part.first_lba as f64 * scale;
                let end = match &plan.shrink {
                    Some(shrink)
                        if proposed
                            && crate::backend::same_guid(&part.guid, &shrink.partition_guid) =>
                    {
                        start + shrink.to_bytes as f64 / disk.size_bytes as f64
                    }
                    _ => (part.last_lba as f64 + 1.) * scale,
                };
                (start..end, DiskSpace::Existing)
            })
            .collect();
        if proposed {
            let start = plan.target_extent.first_lba as f64 * scale;
            let setup = plan.staging_esp.first_lba as f64 * scale;
            let end = (plan.staging_root.last_lba as f64 + 1.) * scale;
            spans.push((start..setup, DiskSpace::Tilo));
            spans.push((setup..end, DiskSpace::Setup));
        }
        Self {
            rect: Rect::ZERO,
            picture: Picture::Drive(spans),
        }
    }
}

impl Widget for SetupArt {
    fn name(&self) -> &'static str {
        "SetupArt"
    }

    fn build_layout(
        &mut self,
        tree: &mut TaffyTree<()>,
        _: &Theme,
        nodes: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let (width, height) = match self.picture {
            Picture::Key(_) => (Dimension::length(10.0), 10.0),
            Picture::Workspace => (Dimension::percent(1.0), 120.0),
            Picture::Drive(_) => (Dimension::percent(1.0), 16.0),
        };
        tree.widget_leaf(
            Style {
                size: Size {
                    width,
                    height: Dimension::length(height),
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
        if let Picture::Key(space) = self.picture {
            scene.fill(
                Fill::NonZero,
                transform,
                space.color(theme),
                None,
                &Circle::new(self.rect.center(), self.rect.width() / 2.),
            );
            return;
        }
        if let Picture::Drive(spans) = &self.picture {
            let mut segment = |span: &Range<f64>, ink| {
                let x = |fraction| self.rect.x0 + self.rect.width() * fraction;
                let start = x(span.start);
                let end = x(span.end);
                if end > start {
                    let shape = RoundedRect::new(start, self.rect.y0, end, self.rect.y1, 4.);
                    scene.fill(Fill::NonZero, transform, ink, None, &shape);
                }
            };
            segment(&(0.0..1.0), DiskSpace::Unallocated.color(theme));
            for (span, space) in spans {
                segment(span, space.color(theme));
            }
            return;
        }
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
}
