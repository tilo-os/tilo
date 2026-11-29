//! `Charge`: a battery's charge, drawn as a gauge at its level — the bar's own battery face,
//! for the surfaces outside a bar that say how much power is left.

use std::collections::HashMap;

use taffy::{NodeId, Size, Style, TaffyTree};
use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, Fill};

use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::colors::Colors;
use tilo_ui_base::{icons::LUCIDE_DEFAULT_STROKE_PX, widget::TaffyTreeExt, widget::Widget};

use crate::widget::IconSize;

#[path = "charge_component.rs"]
mod component;
pub use component::ChargeProps;

/// Below this the charge reads in the danger ink: the person needs to plug in.
pub const CRITICAL: u8 = 5;
/// Below this the charge reads in the warning ink: it is running out.
pub const LOW: u8 = 15;

/// The gauge painted into a rect: lucide's `battery` body and its terminal nub, with a charge
/// fill inset inside the body, and a bolt while it is charging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChargeFace {
    percent: u8,
    charging: bool,
}

impl ChargeFace {
    /// A charge of `percent` (0 to 100), charging or not.
    #[must_use]
    pub const fn new(percent: u8, charging: bool) -> Self {
        Self {
            percent: if percent > 100 { 100 } else { percent },
            charging,
        }
    }

    #[must_use]
    pub const fn percent(self) -> u8 {
        self.percent
    }

    #[must_use]
    pub const fn charging(self) -> bool {
        self.charging
    }

    /// The ink the gauge reads in: danger while it gives out, warning while it is low, success
    /// while charging, the quiet tier at rest.
    #[must_use]
    pub fn ink(self, colors: &Colors) -> Color {
        if self.percent <= CRITICAL {
            colors.semantic.danger
        } else if self.percent <= LOW {
            colors.semantic.warning
        } else if self.charging {
            colors.semantic.success
        } else {
            colors.text_dim
        }
    }

    pub fn paint(&self, scene: &mut Scene, transform: Affine, theme: &Theme, rect: Rect) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        let colors = &theme.tokens.colors;
        paint_battery_gauge(
            scene,
            transform,
            rect,
            self.percent,
            self.charging,
            self.ink(colors),
            colors,
        );
    }
}

/// The ink a charge is drawn in, from the four tiers a surface reads it in: danger, warning,
/// success while charging, and the quiet tier at rest.
pub(crate) fn battery_ink(
    percent: u8,
    charging: bool,
    (low, danger, success, dim): (Color, Color, Color, Color),
) -> Color {
    if percent <= CRITICAL {
        danger
    } else if percent <= LOW {
        low
    } else if charging {
        success
    } else {
        dim
    }
}

/// The battery gauge: lucide's `battery` body and its terminal nub, with a
/// charge fill inset one stroke inside the body, and a bolt while charging.
pub(crate) fn paint_battery_gauge(
    scene: &mut vello::Scene,
    transform: vello::kurbo::Affine,
    rect: Rect,
    percent: u8,
    charging: bool,
    hue: Color,
    colors: &Colors,
) {
    // lucide's battery is a 16×12 body at x=2, y=6 in a 24 box, with the
    // nub from x=22. Keep those ratios so the gauge lines up optically with
    // the neighbouring stroked glyphs.
    let s = rect.width().min(rect.height()) / 24.0;
    let ox = rect.x0 + (rect.width() - 24.0 * s) / 2.0;
    let oy = rect.y0 + (rect.height() - 24.0 * s) / 2.0;
    let px = |x: f64| ox + x * s;
    let py = |y: f64| oy + y * s;
    let stroke_w = LUCIDE_DEFAULT_STROKE_PX.max(1.0);
    let body = vello::kurbo::RoundedRect::new(px(2.0), py(6.0), px(18.0), py(18.0), 2.0 * s);
    scene.stroke(
        &vello::kurbo::Stroke::new(stroke_w),
        transform,
        colors.text_dim,
        None,
        &body,
    );
    scene.stroke(
        &vello::kurbo::Stroke::new(stroke_w).with_caps(vello::kurbo::Cap::Round),
        transform,
        colors.text_dim,
        None,
        &vello::kurbo::Line::new(
            Point::new(px(21.0), py(10.0)),
            Point::new(px(21.0), py(14.0)),
        ),
    );
    let inset = stroke_w + 0.5;
    let x0 = px(2.0) + inset;
    let x1 = px(18.0) - inset;
    let frac = (f64::from(percent) / 100.0).clamp(0.0, 1.0);
    if frac > 0.0 {
        // A hairline at 1 % would disappear; give any nonzero charge at
        // least a visible sliver, so "nearly empty" and "empty" differ.
        let w = ((x1 - x0) * frac).max(1.5);
        let fill = vello::kurbo::RoundedRect::new(
            x0,
            py(6.0) + inset,
            (x0 + w).min(x1),
            py(18.0) - inset,
            1.0 * s,
        );
        scene.fill(Fill::NonZero, transform, hue, None, &fill);
    }
    if charging {
        let mut bolt = vello::kurbo::BezPath::new();
        bolt.move_to((px(11.5), py(7.5)));
        bolt.line_to((px(8.0), py(12.6)));
        bolt.line_to((px(11.0), py(12.6)));
        bolt.line_to((px(9.5), py(16.5)));
        bolt.line_to((px(13.5), py(11.0)));
        bolt.line_to((px(10.5), py(11.0)));
        bolt.close_path();
        scene.fill(Fill::NonZero, transform, colors.text_primary, None, &bolt);
        scene.stroke(
            &vello::kurbo::Stroke::new(0.75),
            transform,
            colors.surfaces.raised,
            None,
            &bolt,
        );
    }
}

/// A battery's charge as a gauge: the body, the fill at its level and a bolt while charging.
pub struct Charge {
    face: ChargeFace,
    size: IconSize,
    description: Option<String>,
    rect: Rect,
    dirty: bool,
}

impl Charge {
    /// The gauge of `percent`, charging or not.
    #[must_use]
    pub const fn new(percent: u8, charging: bool) -> Self {
        Self {
            face: ChargeFace::new(percent, charging),
            size: IconSize::Regular,
            description: None,
            rect: Rect::ZERO,
            dirty: true,
        }
    }

    /// Draw it at `size` (the theme's small, regular or large glyph edge).
    #[must_use]
    pub const fn sized(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    /// What the reading is, where the gauge stands without words beside it.
    #[must_use]
    pub fn describing(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub const fn face(&self) -> ChargeFace {
        self.face
    }

    /// Show `percent` from now on, charging or not.
    pub fn set_charge(&mut self, percent: u8, charging: bool) {
        let face = ChargeFace::new(percent, charging);
        if self.face != face {
            self.face = face;
            self.dirty = true;
        }
    }

    pub fn set_size(&mut self, size: IconSize) {
        if self.size != size {
            self.size = size;
            self.dirty = true;
        }
    }

    pub fn set_description(&mut self, description: Option<String>) {
        if self.description != description {
            self.description = description;
            self.dirty = true;
        }
    }
}

impl Widget for Charge {
    tilo_ui_base::described!();

    fn build_layout(
        &mut self,
        taffy: &mut TaffyTree<()>,
        theme: &Theme,
        node_map: &mut HashMap<NodeId, *mut dyn Widget>,
    ) -> NodeId {
        let edge = self.size.px(theme);
        let style = Style {
            size: Size::from_lengths(edge, edge),
            flex_shrink: 0.0,
            ..Default::default()
        };
        taffy.widget_leaf(style, node_map, self)
    }

    tilo_ui_base::rect_geometry!();

    fn draw(&mut self, ctx: &mut tilo_ui_base::draw::DrawCtx<'_>) {
        #[allow(
            unused_variables,
            unused_mut,
            reason = "a draw binds only the parts it uses"
        )]
        let (scene, transform, _text_renderer, theme, mut env) = ctx.parts();
        self.face.paint(scene, transform, theme, self.rect);
    }

    tilo_ui_base::redraw_flag!();

    fn name(&self) -> &'static str {
        "Charge"
    }

    fn is_layout_dirty(&self) -> bool {
        self.rect == Rect::ZERO
    }

    fn accessibility(&self) -> Option<tilo_ui_base::a11y::AccessNode> {
        use tilo_ui_base::{a11y::AccessNode, a11y::Role};
        let reading = format!("{}%", self.face.percent());
        let name = self
            .description
            .clone()
            .filter(|it| !it.trim().is_empty())
            .unwrap_or_else(|| reading.clone());
        Some(
            AccessNode::new(Role::Image)
                .with_name(name)
                .with_value(reading),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_ui_base::a11y::contrast_ratio;

    #[test]
    fn a_charge_reads_in_its_levels_ink() {
        let theme = Theme::dark();
        let colors = &theme.tokens.colors;
        assert_eq!(
            ChargeFace::new(2, false).ink(colors),
            colors.semantic.danger,
            "a charge about to give out is danger"
        );
        assert_eq!(
            ChargeFace::new(10, false).ink(colors),
            colors.semantic.warning,
            "a low charge warns"
        );
        assert_eq!(
            ChargeFace::new(82, true).ink(colors),
            colors.semantic.success,
            "charging reads as success"
        );
        assert_eq!(
            ChargeFace::new(82, false).ink(colors),
            colors.text_dim,
            "a full charge at rest is quiet"
        );
    }

    #[test]
    fn a_charge_draws_a_fill_at_its_level() {
        use vello_encoding::DrawTag;
        let theme = Theme::dark();
        for percent in [1, 50, 100] {
            let mut scene = Scene::new();
            ChargeFace::new(percent, false).paint(
                &mut scene,
                Affine::IDENTITY,
                &theme,
                Rect::new(0.0, 0.0, 14.0, 14.0),
            );
            let fills = scene
                .encoding()
                .draw_tags
                .iter()
                .filter(|tag| **tag == DrawTag::COLOR)
                .count();
            assert!(
                fills >= 1,
                "a charge of {percent}% draws a fill, not an empty outline"
            );
        }
        assert_eq!(ChargeFace::new(140, false).percent(), 100);
    }

    #[test]
    fn the_gauge_reads_on_its_grounds() {
        let theme = Theme::light();
        let colors = &theme.tokens.colors;
        for ground in [colors.surfaces.raised, colors.surfaces.content] {
            assert!(
                contrast_ratio(colors.text_dim, ground) >= 3.0,
                "the gauge's body line stands out on the surface it lands on"
            );
        }
    }
}
