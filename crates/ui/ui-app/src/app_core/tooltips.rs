//! An app host's hover tooltips: the widget under the pointer offers one, the host feeds the dwell from
//! its own input, and the frame paints the chip over everything. Both hosts drive the same layer from
//! here.

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};

use crate::widget::tooltip::TooltipHost;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TooltipSide;
use tilo_ui_base::widget::Widget;

/// Every tooltip `widget` and the shown widgets under `point` within it offer there.
pub(super) fn targets_under(
    widget: &dyn Widget,
    point: Point,
    out: &mut Vec<(Rect, String, TooltipSide)>,
) {
    let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
        return;
    };
    out.extend(crate::widget::tooltip::placed_target_at(widget, point));
    if widget
        .child_clip_rect()
        .is_some_and(|clip| !clip.contains(point))
    {
        return;
    }
    let first = out.len();
    for child in widget.children() {
        let rect = child.get_rect();
        if rect.contains(point) || rect.area() <= 0.0 {
            targets_under(child, point, out);
        }
    }
    if widget.tooltip_side() == TooltipSide::Beside {
        for (_, _, side) in out.iter_mut().skip(first) {
            *side = TooltipSide::Beside;
        }
    }
}

/// What a host keeps of its tooltip layer between frames.
#[derive(Debug, Default)]
pub(crate) struct TooltipLayer {
    host: TooltipHost,
    redraw: bool,
    drawn: Option<(String, Rect)>,
}

impl TooltipLayer {
    /// Run the layer's clock up to now: a pending tooltip's dwell runs out and the chip it was showing
    /// arrives.
    pub(crate) fn tick(&mut self) {
        self.host.tick(tilo_process_services::time::now());
    }

    /// Paint the shown tooltip into the frame's scene, read again from the widget under it (`current`,
    /// with the side it prefers): a control rebuilt since the pointer settled shows what it says now.
    /// Returns the resolved text, the chip, every pixel it may paint and whether it is on screen yet.
    pub(crate) fn paint(
        &mut self,
        current: Option<(Rect, String, TooltipSide)>,
        text: &mut TextRenderer,
        theme: &Theme,
        scene: &mut Scene,
        transform: Affine,
        viewport: Rect,
    ) -> Option<(String, Rect, Rect, bool)> {
        self.redraw = false;
        self.drawn = None;
        let painted = self
            .host
            .paint_shown(current, text, theme, scene, transform, viewport);
        // Only what this frame put on screen.
        if let Some((text, chip, _, true)) = painted.as_ref() {
            self.drawn = Some((text.clone(), *chip));
        }
        painted
    }

    /// The painted tooltip: its text and where its chip stands (logical).
    pub(crate) fn drawn(&self) -> Option<(&str, Rect)> {
        self.drawn
            .as_ref()
            .map(|(text, chip)| (text.as_str(), *chip))
    }

    pub(crate) fn visible(&self) -> Option<(&str, Rect)> {
        self.host.visible()
    }

    #[cfg(feature = "native")]
    pub(crate) fn needs_frame(&self) -> bool {
        self.redraw || self.host.needs_frame()
    }

    pub(crate) fn reveal_at(&self) -> Option<tilo_process_services::time::Instant> {
        self.host.reveal_at()
    }

    /// Hide the shown tooltip, if any.
    pub(crate) fn dismiss(&mut self) -> bool {
        let went = self.host.dismiss();
        self.redraw |= went;
        went
    }

    /// Settle the pointer over `target`, or off any tooltip, at `now`.
    pub(crate) fn on_pointer(
        &mut self,
        target: Option<(Rect, String)>,
        now: tilo_process_services::time::Instant,
    ) -> bool {
        let changed = self.host.on_pointer(target, now);
        self.redraw |= changed;
        changed
    }
}
