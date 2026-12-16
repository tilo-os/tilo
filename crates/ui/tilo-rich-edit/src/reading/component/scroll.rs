//! Continuous reading. The moving column is presentation state. Publish a
//! position and its leading word together when the column comes to rest.
use super::{Affine, Color, Gesture, Reading, ReadingMode, Rect};
use tilo_ui_base::{
    icons::Icon,
    motion::frame_now,
    tokens::EffectiveMotion,
    virtual_viewport::{ScrollMomentum, WheelStep},
};
use winit::event::{MouseScrollDelta, TouchPhase};

#[derive(Default)]
pub(super) struct Column {
    momentum: ScrollMomentum,
    position: Option<f64>,
    motion: EffectiveMotion,
    brake: bool,
    // Only a gesture that began at the boundary can change chapters.
    pull: f64,
}

impl Column {
    pub(super) fn moving(&self) -> bool {
        self.momentum.is_active() || self.momentum.give_needs_frame(frame_now())
    }

    fn shift(&mut self, place: f64, extent: f64, delta: f64) -> f64 {
        if extent <= 0.0 || delta == 0.0 {
            return 0.0;
        }
        let from = self.position.unwrap_or(place);
        let to = (from + delta / extent).clamp(0.0, 1.0);
        let moved = (to - from) * extent;
        if moved != 0.0 {
            self.position = Some(to);
        }
        moved
    }
}

impl Reading {
    pub(super) fn column_place(&self) -> f64 {
        self.column
            .as_ref()
            .and_then(|c| c.position)
            .unwrap_or(self.place)
    }

    pub(super) fn column_give(&self) -> f64 {
        self.column
            .as_ref()
            .map_or(0.0, |c| c.momentum.give(frame_now()))
    }

    // A glide has a displayed position ahead of the saved one. Resolve it
    // while both the line breaks and the viewport still describe that frame.
    // Only present_page publishes the resulting location after reflow.
    pub(super) fn preserve_column_anchor(&mut self) {
        let Some(column) = self.column.take() else {
            return;
        };
        if let Some(position) = column.position {
            self.anchor = self
                .laid
                .as_ref()
                .and_then(|laid| self.location_at(laid, 0, position));
        } else if self.anchor.is_none() {
            self.anchor = self.location_of(0);
        }
    }

    fn publish_column(&mut self) {
        if let Some(position) = self.column.as_mut().and_then(|c| c.position.take()) {
            self.scroll_to(position);
        }
    }

    pub(super) fn stop_column(&mut self) {
        if let Some(column) = &mut self.column {
            self.dirty |= column.moving() || column.pull != 0.0;
            column.momentum = ScrollMomentum::new();
            column.pull = 0.0;
            self.publish_column();
        }
    }

    // Stop at the displayed word on contact, before the platform decides
    // whether the finger tapped, dragged or held to select a passage.
    pub(super) fn catch_column(&mut self) {
        if let Some(column) = &mut self.column {
            column.brake = column.momentum.is_active();
            if column.brake {
                self.stop_column();
            }
        }
    }

    pub(super) fn brake_tap(&mut self) -> bool {
        self.column
            .as_mut()
            .is_some_and(|c| std::mem::take(&mut c.brake))
    }

    pub(super) fn step_column(&mut self, motion: EffectiveMotion) {
        if self.mode != ReadingMode::Continuous || self.sample {
            return;
        }
        let extent = self
            .laid
            .as_ref()
            .map_or(0.0, |laid| self.scroll_extent(laid));
        let column = self.column.get_or_insert_with(Default::default);
        column.motion = motion;
        if motion.reduced() {
            column.momentum.set_view(0.0, false, motion);
        }
        if column.momentum.is_active() {
            if column.motion.reduced() {
                column.momentum.stop();
            } else {
                let delta = column.momentum.advance(frame_now());
                let moved = column.shift(self.place, extent, delta);
                if (delta - moved).abs() > 1e-6 {
                    column.momentum.stop();
                }
            }
            if !column.momentum.is_active() {
                self.publish_column();
            }
        }
    }

    fn pull_distance(&self) -> f64 {
        (self.rect.height() * 0.12).clamp(40.0, 72.0)
    }

    pub(super) fn scroll_column(
        &mut self,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        scale: f64,
    ) -> bool {
        let extent = self
            .laid
            .as_ref()
            .map_or(0.0, |laid| self.scroll_extent(laid));
        let pixels = match delta {
            MouseScrollDelta::LineDelta(_, 0.0) => return false,
            MouseScrollDelta::PixelDelta(position) => {
                if position.y == 0.0 && matches!(phase, TouchPhase::Started | TouchPhase::Moved) {
                    return false;
                }
                true
            }
            MouseScrollDelta::LineDelta(..) => false,
        };
        let first = phase == TouchPhase::Started || matches!(self.gesture, Gesture::Idle);
        let threshold = self.pull_distance();
        let scrolls = extent > 0.0 || self.can_cross(false) || self.can_cross(true);
        let height = self.content_rect().height();
        let Some(column) = &mut self.column else {
            return false;
        };
        column.brake = false;
        column.momentum.set_view(height, scrolls, column.motion);
        column.momentum.set_device_scale(scale);
        let step = column.momentum.wheel(delta, phase, column.motion.reduced());
        if pixels && matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let pull = std::mem::take(&mut column.pull);
            let held = !matches!(std::mem::take(&mut self.gesture), Gesture::Idle);
            self.dirty |= held;
            if !column.momentum.is_active() {
                self.publish_column();
            }
            if phase == TouchPhase::Ended && pull.abs() >= threshold && self.can_cross(pull > 0.0) {
                return self.advance(pull);
            }
            return held;
        }
        let WheelStep::Scroll(distance) = step else {
            return false;
        };
        let moved = column.shift(self.place, extent, distance);
        let applied = column.momentum.wheel_applied(distance, moved);
        if pixels {
            if first {
                column.pull = if moved == 0.0 { distance } else { 0.0 };
            } else if column.pull != 0.0 {
                // Count the actual finger travel, including motion the band
                // took back when the reader reversed direction.
                if let MouseScrollDelta::PixelDelta(at) = delta {
                    let net = column.pull - at.y / scale.max(f64::EPSILON);
                    column.pull = if moved == 0.0 && net.signum() == column.pull.signum() {
                        net
                    } else {
                        0.0
                    };
                }
            }
            self.gesture = Gesture::Vertical(0.0);
            self.dirty = true;
            return true;
        }
        self.dirty |= applied;
        if !column.momentum.is_active() {
            self.publish_column();
        }
        applied || (distance != 0.0 && self.advance(distance))
    }

    /// The chevron grows into the margin as the reader pulls. Once the
    /// threshold is reached its full weight signals that release will turn.
    pub(super) fn draw_pull(&self, scene: &mut vello::Scene, transform: Affine, ink: Color) {
        let Some(column) = &self.column else { return };
        let pull = column.pull;
        if pull == 0.0 || !self.can_cross(pull > 0.0) {
            return;
        }
        let progress = (pull.abs() / self.pull_distance()).min(1.0);
        let size = if column.motion.reduced() {
            18.0
        } else {
            12.0 + 8.0 * progress
        };
        let (icon, y) = if pull > 0.0 {
            (Icon::ChevronDown, self.rect.y1 - 14.0)
        } else {
            (Icon::ChevronUp, self.rect.y0 + 14.0)
        };
        let alpha = if progress >= 1.0 { 1.0 } else { 0.6 * progress };
        icon.draw(
            scene,
            transform,
            Rect::from_center_size((self.rect.center().x, y), (size, size)),
            ink.with_alpha(tilo_ui_base::num::f32_of_f64(alpha)),
        );
    }
}
