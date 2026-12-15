//! A finger and a precision trackpad both send phased pixel deltas. Keep the
//! spread under the finger until release. Only a committed turn moves the bookmark.
use super::{Affine, Laid, Pose, Reading, ReadingMode, Spread, TextRenderer};
use vello::kurbo::{Line, Stroke};
use winit::event::{MouseScrollDelta, TouchPhase};

#[derive(Default)]
pub(super) enum Gesture {
    #[default]
    Idle,
    Deciding {
        x: f64,
        y: f64,
    },
    Vertical(f64),
    Across(f64),
    Consumed,
}

impl Reading {
    pub(super) fn wheel(
        &mut self,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        scale: f64,
    ) -> bool {
        let line = tilo_ui_base::widget::line_of_wheel();
        if let MouseScrollDelta::LineDelta(_, y) = delta {
            return *y != 0.0 && self.advance(-f64::from(*y) * line);
        }
        let MouseScrollDelta::PixelDelta(position) = delta else {
            return false;
        };
        if phase == TouchPhase::Started {
            self.cancel_gesture();
        }
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let gesture = std::mem::take(&mut self.gesture);
            if let Gesture::Across(distance) = gesture {
                self.release_swipe(distance, phase == TouchPhase::Ended);
            }
            return !matches!(gesture, Gesture::Idle);
        }
        if matches!(self.gesture, Gesture::Consumed) {
            return true;
        }
        let scale = scale.max(f64::EPSILON);
        let (dx, dy) = (-position.x / scale, -position.y / scale);
        if self.mode == ReadingMode::Continuous {
            if dy == 0.0 {
                return false;
            }
            let before = self.place;
            let handled = self.advance(dy);
            if handled && self.place.to_bits() == before.to_bits() {
                self.gesture = Gesture::Consumed;
            }
            return handled;
        }
        // Lock the axis after the initial slop. A diagonal swipe must never
        // change from a preview into a vertical page step halfway through.
        let (x, y) = match self.gesture {
            Gesture::Across(x) => (x + dx, 0.0),
            Gesture::Vertical(y) => (0.0, y + dy),
            Gesture::Deciding { x, y } => (x + dx, y + dy),
            Gesture::Idle | Gesture::Consumed => (dx, dy),
        };
        if matches!(self.gesture, Gesture::Across(_)) || x.abs() > y.abs() && x.abs() >= 6.0 {
            self.gesture = Gesture::Across(x);
            self.pending_turn = 0.0;
            self.turn = None;
            self.dirty = true;
        } else if y.abs() >= line {
            self.gesture = Gesture::Consumed;
            return self.advance(y);
        } else if y.abs() >= 6.0 || matches!(self.gesture, Gesture::Vertical(_)) {
            self.gesture = Gesture::Vertical(y);
        } else {
            self.gesture = Gesture::Deciding { x, y };
        }
        true
    }

    pub(super) fn cancel_gesture(&mut self) {
        self.dirty |= matches!(self.gesture, Gesture::Across(_));
        self.gesture = Gesture::Idle;
    }

    /// A chapter can arrive before the tail of a vertical scroll. Keep that
    /// gesture consumed until the fingers lift, even across a layout change.
    pub(super) fn end_preview(&mut self) {
        if !matches!(self.gesture, Gesture::Consumed) {
            self.cancel_gesture();
        }
    }

    fn neighbour(&self, distance: f64) -> Option<usize> {
        if distance > 0.0 {
            (self.page < self.bound()).then(|| self.page + 1)
        } else {
            self.page.checked_sub(1)
        }
    }

    fn offset_for(&self, distance: f64) -> f64 {
        let fraction = distance / self.rect.width().max(1.0);
        if self.neighbour(distance).is_some() {
            fraction.clamp(-1.0, 1.0)
        } else {
            // The next chapter has not arrived yet. Resist the pull at the
            // binding rather than drawing an empty page in its place.
            0.055 * (fraction * 4.0).tanh()
        }
    }

    fn release_swipe(&mut self, distance: f64, released: bool) {
        let threshold = (self.rect.width() * 0.18).clamp(36.0, 108.0);
        let mut offset = self.offset_for(distance);
        self.dirty = true;
        if released && distance.abs() >= threshold && self.neighbour(distance).is_some() {
            self.advance(distance);
            // The destination is now the current page. Start it exactly where
            // the drag left it, the old page just beside it.
            offset -= distance.signum();
        } else {
            if released && distance.abs() >= threshold {
                self.advance(distance);
            }
            self.begin_turn(self.first_page(), distance > 0.0, None);
        }
        if let Some(turn) = &mut self.turn {
            turn.slide = Some(offset);
        }
    }

    pub(super) fn slide_offset(&self, progress: f64) -> Option<f64> {
        if !self.animate_turns {
            return None;
        }
        if let Gesture::Across(distance) = self.gesture {
            return Some(self.offset_for(distance));
        }
        self.turn
            .as_ref()?
            .slide
            .map(|offset| offset * (1.0 - progress))
    }

    pub(super) fn draw_slide(
        &self,
        scene: &mut vello::Scene,
        transform: Affine,
        text: &mut TextRenderer,
        spread: &Spread<'_>,
        laid: &Laid,
        offset: f64,
    ) {
        let width = self.rect.width();
        let pose = |page: f64| Pose {
            transform: Affine::translate(((page - offset) * width, 0.0)),
            ..Pose::REST
        };
        scene.push_clip_layer(vello::peniko::Fill::NonZero, transform, &self.rect);
        self.draw_spread(
            scene,
            transform,
            text,
            spread,
            self.first_page(),
            pose(0.0),
            laid,
        );
        if let Some(page) = self.neighbour(offset) {
            self.draw_spread(
                scene,
                transform,
                text,
                spread,
                self.spread_start(page),
                pose(offset.signum()),
                laid,
            );
            let edge = if offset > 0.0 {
                self.rect.x1
            } else {
                self.rect.x0
            };
            let x = edge - offset * width;
            scene.stroke(
                &Stroke::new(1.0),
                transform,
                spread.ink.with_alpha(0.13),
                None,
                &Line::new((x, self.rect.y0), (x, self.rect.y1)),
            );
        }
        scene.pop_layer();
    }
}
