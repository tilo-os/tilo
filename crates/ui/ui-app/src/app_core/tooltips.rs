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

const DOCK_DWELL: Duration = Duration::from_millis(190);
/// Let the pointer cross the padding between adjacent controls in one sweep.
const GAP: Duration = Duration::from_millis(90);

pub(super) fn is_strip(widget: &dyn Widget) -> bool {
    widget
        .as_any()
        .and_then(|any| any.downcast_ref::<crate::widget::Scrollable>())
        .is_some_and(crate::widget::Scrollable::is_strip)
}

/// The divider stays short while its neighbours rise. Keep its caption
/// clear of the strip without shifting the tip along the dock.
pub(super) fn clear_strip(anchor: &mut Rect, side: TooltipSide, strip: Rect) {
    match side {
        TooltipSide::DockAbove => anchor.y0 = anchor.y0.min(strip.y0),
        TooltipSide::DockBelow => anchor.y1 = anchor.y1.max(strip.y1),
        TooltipSide::DockLeft => anchor.x0 = anchor.x0.min(strip.x0),
        TooltipSide::DockRight => anchor.x1 = anchor.x1.max(strip.x1),
        _ => {}
    }
}

/// Every tooltip `widget` and the shown widgets under `point` within it offer there.
pub(super) fn targets_under(
    widget: &dyn Widget,
    point: Point,
    out: &mut Vec<(Rect, String, TooltipSide)>,
    dock: Option<TooltipSide>,
) {
    let Ok(_entry) = tilo_ui_base::widget::bound_nodes::enter_widget(widget) else {
        return;
    };
    out.extend(crate::widget::tooltip::placed_target_at(widget, point));
    let clip = widget.child_clip_rect();
    if clip.is_some_and(|clip| !clip.contains(point)) {
        return;
    }
    let placement = widget.tooltip_side();
    let dock = placement.is_dock().then_some(placement).or(dock);
    let first = out.len();
    for child in widget.children() {
        let rect = child.get_rect();
        if rect.contains(point) || rect.area() <= 0.0 {
            targets_under(child, point, out, dock);
        }
    }
    for (anchor, _, side) in &mut out[first..] {
        if let (Some(dock), Some(strip)) = (dock, clip)
            && is_strip(widget)
        {
            clear_strip(anchor, dock, strip);
        }
        *side = side.within(placement);
    }
}

/// What a host keeps of its tooltip layer between frames.
#[derive(Debug, Default)]
pub(crate) struct TooltipLayer {
    host: TooltipHost,
    side: TooltipSide,
    pointer: Point,
    left_at: Option<(Instant, Point)>,
    redraw: bool,
    animating: bool,
    keyboard: bool,
    drawn: Option<(String, Rect)>,
}

impl TooltipLayer {
    pub(crate) fn keyboard(&self) -> bool {
        self.keyboard
    }

    pub(crate) fn navigate(&mut self) {
        if !self.side.is_dock() {
            self.dismiss();
        }
        self.left_at = None;
        self.keyboard = true;
    }

    /// Keyboard focus has already picked a shortcut. Skip pointer dwell,
    /// keeping one chip alive while the shelf grows and scrolls under it.
    pub(crate) fn focus_caption(
        &mut self,
        target: Option<(Rect, String, TooltipSide, bool)>,
    ) -> Option<(Rect, String, TooltipSide)> {
        let Some((anchor, label, side, clipped)) = target else {
            self.dismiss();
            return None;
        };
        if clipped {
            self.host.dismiss();
            return None;
        }
        self.side = side;
        if self.host.visible().is_none() {
            let now = tilo_process_services::time::now();
            self.host.on_pointer(None, now);
            self.host.set_dwell(Duration::ZERO);
            self.host.on_dock_pointer(anchor, label.clone(), now);
            self.host.set_dwell(DOCK_DWELL);
        }
        Some((anchor, label, side))
    }

    /// Resolve a pending reveal or a completed crossing before painting.
    pub(crate) fn tick(&mut self) {
        self.tick_at(tilo_process_services::time::now());
    }

    fn tick_at(&mut self, now: Instant) {
        self.expire_gap(now);
        // Never reveal the previous shortcut while the pointer is in a gap.
        if self.left_at.is_none() {
            self.host.tick(now);
        }
    }

    fn expire_gap(&mut self, now: Instant) -> bool {
        if let Some((left, _)) = self.left_at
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
        mut current: Option<(Rect, String, TooltipSide)>,
        text: &mut TextRenderer,
        theme: &Theme,
        scene: &mut Scene,
        transform: Affine,
        viewport: Rect,
    ) -> Option<(String, Rect, Rect, bool)> {
        self.redraw = false;
        let was_drawn = self.drawn.take().is_some();
        // A moving gap can pass under a stationary pointer. Apply the
        // same short grace period as for a pointer crossing a still gap.
        if self.side.is_dock()
            && let Some((label, anchor)) = self.host.visible()
        {
            if current.is_some() {
                self.left_at = None;
            } else if was_drawn && self.in_strip(anchor) {
                self.left_at
                    .get_or_insert_with(|| (tilo_process_services::time::now(), self.pointer));
                current = Some((anchor, label.to_owned(), self.side));
            }
        }
        let painted = self
            .host
            .paint_shown(current, text, theme, scene, transform, viewport);
        // Hold the next frame until we actually paint the end of a fade
        // or a glide, even if its deadline passes between frames.
        self.animating = painted.is_some() && self.host.is_moving();
        // Only what this frame put on screen.
        if let Some((text, chip, _, true)) = painted.as_ref() {
            self.drawn = Some((text.clone(), *chip));
        }
        painted
    }

    /// A dock can move a different shortcut under a stationary pointer.
    pub(crate) fn probe(&self) -> Option<Point> {
        let (_, anchor) = self.visible()?;
        Some(if self.side.is_dock() {
            self.pointer
        } else {
            anchor.center()
        })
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

    pub(crate) fn animating(&self) -> bool {
        self.animating
    }

    #[cfg(feature = "native")]
    pub(crate) fn needs_frame(&self) -> bool {
        self.redraw || self.host.needs_frame()
    }

    pub(crate) fn next_wake(&self) -> Option<Instant> {
        self.left_at
            .map(|(left, _)| left + GAP)
            .or_else(|| self.host.reveal_at())
    }

    /// A wheel moves the shortcuts beneath a resting pointer. Wait for
    /// the last wheel sample before naming the shortcut that arrives.
    pub(crate) fn on_wheel(&mut self) -> bool {
        if self.keyboard || !self.side.is_dock() || self.host.anchor().is_none() {
            return self.dismiss();
        }
        self.left_at = None;
        self.host.restart_dwell(tilo_process_services::time::now());
        self.redraw = true;
        true
    }

    /// Hide the shown tooltip, if any.
    pub(crate) fn dismiss(&mut self) -> bool {
        self.keyboard = false;
        self.left_at = None;
        let went = self.host.dismiss();
        self.redraw |= went;
        went
    }

    fn in_strip(&self, anchor: Rect) -> bool {
        let reach = (anchor.width().min(anchor.height()) * 0.5).min(16.0);
        let strip = if self.side.beside() {
            anchor.inflate(0.0, reach)
        } else {
            anchor.inflate(reach, 0.0)
        };
        strip.contains(self.pointer)
    }

    /// Settle the pointer over `target`, or off any tooltip, at `now`.
    pub(crate) fn on_pointer(
        &mut self,
        point: Point,
        target: Option<(Rect, String, TooltipSide)>,
        now: Instant,
    ) -> bool {
        let from_keyboard = std::mem::take(&mut self.keyboard);
        if from_keyboard && target.as_ref().is_none_or(|(_, _, side)| !side.is_dock()) {
            self.host.dismiss();
            self.host.on_pointer(None, now);
        }
        self.pointer = point;
        let expired = self.expire_gap(now);
        if target.is_none()
            && (self.side.is_dock() || self.host.visible().is_some())
            && let Some(anchor) = self.host.anchor()
        {
            // Keep a hint only along its row or rail. Leaving across
            // the short axis, or moving into the workspace, hides it at once.
            if self.in_strip(anchor) && !anchor.contains(point) {
                // Count deliberate travel along a dock from the last
                // renewal. Subpixel jitter and a moving icon underneath
                // a still pointer must not keep a caption awake.
                let (since, start) = self.left_at.get_or_insert((now, point));
                let travel = if self.side.beside() {
                    point.y - start.y
                } else {
                    point.x - start.x
                };
                if travel.abs() >= 1. && self.side.is_dock() && self.host.visible().is_some() {
                    *since = now;
                    *start = point;
                }
                return false;
            }
        }
        self.left_at = None;
        let previous = self.side;
        let target = target.map(|(anchor, label, side)| {
            if self.side.is_dock() != side.is_dock() {
                // Match the web dock's discovery delay. Keep ordinary
                // hints on the slower dwell when leaving the shelf.
                self.host.set_dwell(if side.is_dock() {
                    DOCK_DWELL
                } else {
                    crate::widget::tooltip::HOVER_DWELL
                });
            }
            self.side = side;
            (anchor, label)
        });
        let changed = match target {
            Some((anchor, label)) if self.side.is_dock() && self.side == previous => {
                self.host.on_dock_pointer(anchor, label, now)
            }
            other => self.host.on_pointer(other, now),
        } || expired
            || from_keyboard;
        self.redraw |= changed;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dock_caption_follows_a_slow_crossing_until_the_pointer_pauses() {
        let start = tilo_process_services::time::now();
        let at = |ms| start + Duration::from_millis(ms);
        for side in [TooltipSide::DockAbove, TooltipSide::DockRight] {
            let point = |along, across| {
                if side.beside() {
                    Point::new(across, along)
                } else {
                    Point::new(along, across)
                }
            };
            let mut layer = TooltipLayer::default();
            let files = (Rect::new(0., 0., 48., 48.), "Files".to_owned(), side);
            layer.on_pointer(point(24., 24.), Some(files), at(0));
            layer.tick_at(at(200));
            for (ms, x) in [(220, 49.), (280, 52.), (340, 55.)] {
                layer.on_pointer(point(x, 24.), None, at(ms));
                layer.tick_at(at(ms + 50));
                assert_eq!(layer.visible().map(|(name, _)| name), Some("Files"));
            }
            let wake = layer.next_wake().expect("dismissal after crossing");
            layer.on_pointer(point(55.1, 24.), None, at(395));
            layer.on_pointer(point(55., 25.), None, at(400));
            assert_eq!(layer.next_wake(), Some(wake));
            layer.tick_at(wake);
            assert!(layer.visible().is_none());
        }
    }

    #[test]
    fn a_sweep_discovers_the_current_dock_shortcut_even_across_a_gap() {
        let start = tilo_process_services::time::now();
        let at = |ms| start + Duration::from_millis(ms);
        let item =
            |x, label: &str, side| Some((Rect::new(x, 0., x + 48., 48.), label.to_owned(), side));
        let mut layer = TooltipLayer::default();
        let dock = TooltipSide::DockAbove;
        layer.on_pointer(Point::new(24., 24.), item(0., "Mail", dock), at(0));
        let reveal = layer.next_wake();
        layer.on_pointer(Point::new(76., 24.), item(52., "Files", dock), at(100));
        assert_eq!(layer.next_wake(), reveal);
        layer.on_pointer(Point::new(102., 24.), None, at(175));
        layer.tick_at(at(200));
        assert!(layer.visible().is_none());
        layer.on_pointer(Point::new(120., 24.), item(104., "Notes", dock), at(210));
        assert_eq!(layer.visible().unwrap().0, "Notes");

        layer.dismiss();
        layer.on_pointer(Point::new(24., 24.), item(0., "Mail", dock), at(300));
        layer.on_pointer(Point::new(50., 24.), None, at(400));
        layer.on_pointer(Point::new(76., 24.), item(52., "Files", dock), at(510));
        assert!(layer.visible().is_none(), "a long pause ends the sweep");
        layer.on_pointer(
            Point::new(120., 24.),
            item(104., "Copy", TooltipSide::Below),
            at(620),
        );
        layer.tick_at(at(900));
        assert!(
            layer.visible().is_none(),
            "ordinary controls keep their own dwell"
        );
    }
}
