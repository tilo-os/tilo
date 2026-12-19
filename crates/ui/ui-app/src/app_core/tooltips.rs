//! An app host's hover tooltips: the widget under the pointer offers one, the host feeds the dwell from
//! its own input, and the frame paints the chip over everything. Both hosts drive the same layer from
//! here.

use vello::Scene;
use vello::kurbo::{Affine, Point, Rect};

use crate::widget::tooltip::TooltipHost;
use tilo_process_services::time::{Duration, Instant};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::TooltipSide;
use tilo_ui_base::widget::Widget;

/// Let the pointer cross the padding between adjacent controls in one sweep.
const GAP: Duration = Duration::from_millis(90);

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
    side: TooltipSide,
    left_at: Option<Instant>,
    redraw: bool,
    drawn: Option<(String, Rect)>,
}

impl TooltipLayer {
    /// Resolve a pending reveal or a completed crossing before painting.
    pub(crate) fn tick(&mut self) {
        let now = tilo_process_services::time::now();
        self.expire_gap(now);
        self.host.tick(now);
    }

    fn expire_gap(&mut self, now: Instant) -> bool {
        if let Some(left) = self.left_at
            && now.saturating_duration_since(left) >= GAP
        {
            self.left_at = None;
            // Count the crossing from when the pointer left, including on a late frame.
            return self.host.on_pointer(None, left);
        }
        false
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

    pub(crate) fn next_wake(&self) -> Option<Instant> {
        self.left_at
            .map(|left| left + GAP)
            .or_else(|| self.host.reveal_at())
    }

    /// Hide the shown tooltip, if any.
    pub(crate) fn dismiss(&mut self) -> bool {
        self.left_at = None;
        let went = self.host.dismiss();
        self.redraw |= went;
        went
    }

    /// Settle the pointer over `target`, or off any tooltip, at `now`.
    pub(crate) fn on_pointer(
        &mut self,
        point: Point,
        target: Option<(Rect, String, TooltipSide)>,
        now: Instant,
    ) -> bool {
        let expired = self.expire_gap(now);
        if target.is_none()
            && let Some((_, anchor)) = self.host.visible()
        {
            // Keep a painted hint only along its row or rail. Leaving across
            // the short axis, or moving into the workspace, hides it at once.
            let reach = (anchor.width().min(anchor.height()) * 0.5).min(16.0);
            let strip = match self.side {
                TooltipSide::Below => anchor.inflate(reach, 0.0),
                TooltipSide::Beside => anchor.inflate(0.0, reach),
            };
            if strip.contains(point) && !anchor.contains(point) {
                // Multiple samples in the gutter must not postpone dismissal.
                self.left_at.get_or_insert(now);
                return false;
            }
        }
        self.left_at = None;
        let target = target.map(|(anchor, label, side)| {
            self.side = side;
            (anchor, label)
        });
        let changed = self.host.on_pointer(target, now) || expired;
        self.redraw |= changed;
        changed
    }
}
