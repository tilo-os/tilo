//! A finger and a precision trackpad both send phased pixel deltas. Keep the
//! spread under the finger until release. Only a committed turn moves the bookmark.
use super::{Affine, Pose, Reading, ReadingMode, Spread, TextRenderer};
use tilo_ui_base::{
    motion::{Snap, frame_now},
    tokens::EffectiveMotion,
    virtual_viewport::KineticSampler,
};
use vello::kurbo::{Line, Rect, Stroke};
use vello::peniko::{Brush, Color, Fill, Gradient};
use winit::event::{MouseScrollDelta, TouchPhase};

// The sheet under the moving page travels only a fraction of its width.
const PARALLAX: f64 = 0.18;
// Once the direction is clear, a vertical stroke is a page step.
const AXIS_SLOP: f64 = 6.0;

#[derive(Default)]
pub(super) enum Gesture {
    #[default]
    Idle,
    Deciding {
        x: f64,
        y: f64,
    },
    Vertical,
    Across {
        distance: f64,
        samples: KineticSampler,
    },
    Consumed(tilo_ui_base::time::Instant),
}

impl Reading {
    pub(super) fn wheel(
        &mut self,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        scale: f64,
    ) -> bool {
        // A trackpad can send the last motion (even the entire stroke)
        // together with lift. Apply it before releasing the page or column.
        // A turn already committed owns its tail, however late it arrives.
        if phase == TouchPhase::Ended
            && let MouseScrollDelta::PixelDelta(at) = delta
            && (at.x != 0.0 || at.y != 0.0)
            && !matches!(self.gesture, Gesture::Consumed(_))
        {
            let motion = if matches!(self.gesture, Gesture::Idle) {
                TouchPhase::Started
            } else {
                TouchPhase::Moved
            };
            self.wheel_step(delta, motion, scale);
            return self.wheel_step(
                &MouseScrollDelta::PixelDelta(Default::default()),
                phase,
                scale,
            );
        }
        self.wheel_step(delta, phase, scale)
    }

    fn wheel_step(&mut self, delta: &MouseScrollDelta, phase: TouchPhase, scale: f64) -> bool {
        if self.mode == ReadingMode::Continuous && !self.sample {
            return self.scroll_column(delta, phase, scale);
        }
        if let MouseScrollDelta::LineDelta(_, y) = delta {
            self.cancel_gesture();
            if self.sample || *y == 0.0 {
                return false;
            }
            // Line deltas are signed fractions of a detent. A single
            // physical click may span many reports or share one with
            // another click. Count travel, independent of frame timing.
            let pages = self.notches.take(-*y);
            return pages == 0 || self.turn_pages(pages);
        }
        let MouseScrollDelta::PixelDelta(position) = delta else {
            return false;
        };
        if phase == TouchPhase::Started {
            self.cancel_gesture();
        }
        let scale = scale.max(f64::EPSILON);
        let (dx, dy) = (-position.x / scale, -position.y / scale);
        if matches!(phase, TouchPhase::Started | TouchPhase::Moved) {
            return self.move_wheel(dx, dy);
        }
        let released = phase == TouchPhase::Ended;
        match std::mem::take(&mut self.gesture) {
            Gesture::Idle => false,
            Gesture::Vertical => !self.sample,
            Gesture::Across { distance, samples } => {
                self.release_swipe(distance, samples, released);
                true
            }
            Gesture::Deciding { .. } | Gesture::Consumed(_) => true,
        }
    }

    fn move_wheel(&mut self, dx: f64, dy: f64) -> bool {
        // Some wheels report only pixel motion, with no lift between
        // notches. Suppress the tail of a flick, then accept the next one.
        let now = frame_now();
        if let Gesture::Consumed(last) = &mut self.gesture {
            if now.saturating_duration_since(*last) < tilo_ui_base::widget::WHEEL_GESTURE_GAP {
                *last = now;
                return true;
            }
            self.gesture = Gesture::Idle;
        }
        // A preview lives inside a scrolling sheet. Leave vertical input to
        // the sheet, even when the preview has more text than it can show.
        if self.sample
            && (matches!(self.gesture, Gesture::Vertical)
                || (!matches!(self.gesture, Gesture::Across { .. }) && dy.abs() >= dx.abs()))
        {
            if dy != 0.0 {
                self.gesture = Gesture::Vertical;
            }
            return false;
        }
        // Lock the axis after the initial slop. A diagonal swipe must never
        // change from a preview into a vertical page step halfway through.
        let (x, y) = match self.gesture {
            Gesture::Across { distance, .. } => (distance + dx, 0.0),
            Gesture::Vertical => return false,
            Gesture::Deciding { x, y } => (x + dx, y + dy),
            Gesture::Idle | Gesture::Consumed(_) => (dx, dy),
        };
        if matches!(self.gesture, Gesture::Across { .. })
            || x.abs() > y.abs() && x.abs() >= AXIS_SLOP
        {
            self.drag_across(x);
        } else if y.abs() >= AXIS_SLOP {
            self.gesture = Gesture::Consumed(now);
            return self.advance(y);
        } else {
            self.gesture = Gesture::Deciding { x, y };
        }
        true
    }

    pub(super) fn cancel_gesture(&mut self) {
        self.dirty |= matches!(self.gesture, Gesture::Across { .. });
        self.gesture = Gesture::Idle;
    }

    /// A chapter can arrive before the tail of a vertical scroll. Keep that
    /// gesture consumed until the fingers lift, even across a layout change.
    pub(super) fn end_preview(&mut self) {
        if !matches!(self.gesture, Gesture::Consumed(_)) {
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

    fn adjacent_index(&self, distance: f64) -> Option<usize> {
        let forward = distance > 0.0;
        let index = usize::from(forward);
        (self.can_cross(forward) && self.adjacent[index].value.is_some()).then_some(index)
    }

    /// The sheet beneath a drag has no input or accessibility presence.
    /// On release its section replaces the current one through the app.
    fn adjacent_spread<'a>(
        &'a self,
        offset: f64,
        text: &mut TextRenderer,
        current: Spread<'a>,
    ) -> Option<Spread<'a>> {
        let index = self.adjacent_index(offset)?;
        let sheet = &self.adjacent[index];
        let laid = sheet.laid.get_or_init(|| {
            Box::new(self.typeset(
                sheet.value.as_deref(),
                current.laid.width,
                current.laid.height,
                text,
            ))
        });
        let start = if !self.sample && offset < 0.0 {
            self.spread_start(self.pages_in(laid).saturating_sub(1))
        } else {
            0
        };
        Some(Spread {
            laid,
            start,
            bands: &sheet.bands,
            active_match: None,
            offset: 0.0,
            ..current
        })
    }

    fn offset_for(&self, distance: f64) -> f64 {
        let fraction = distance / self.rect.width().max(1.0);
        if self.neighbour(distance).is_some() || self.adjacent_index(distance).is_some() {
            fraction.clamp(-1.0, 1.0)
        } else {
            // The next chapter has not arrived yet. Resist the pull at the
            // binding rather than drawing an empty page in its place.
            0.055 * (fraction * 4.0).tanh()
        }
    }

    pub(super) fn drag_across(&mut self, x: f64) {
        let now = frame_now();
        if let Gesture::Across { distance, samples } = &mut self.gesture {
            samples.record_drag(x - *distance, 0.0, now);
            *distance = x;
        } else {
            // The first event establishes a position. It may represent a long,
            // slow pull, so never infer a flick from that event alone.
            let mut samples = KineticSampler::new();
            samples.record(0.0, 0.0, now);
            self.gesture = Gesture::Across {
                distance: x,
                samples,
            };
            self.turn = None;
        }
        self.dirty = true;
    }

    pub(super) fn release_swipe(
        &mut self,
        distance: f64,
        mut samples: KineticSampler,
        released: bool,
    ) {
        let velocity = samples.release(frame_now()).map_or(0.0, |(x, _)| x);
        let projected = Snap::rest_for(distance, velocity, EffectiveMotion::default());
        let threshold = (self.rect.width() * 0.18).clamp(36.0, 108.0);
        // Require deliberate travel even when two events arrive very close
        // together. A flick back can withdraw a turn but never turn the other way.
        let commit =
            released && distance.abs() >= 18.0 && projected * distance.signum() >= threshold;
        let mut offset = self.offset_for(distance);
        self.dirty = true;
        if commit && self.neighbour(distance).is_some() {
            self.advance(distance);
            // The destination is now the current page. Start it exactly where
            // the drag left it, the old page just beside it.
            offset -= distance.signum();
        } else {
            let crossing = commit && self.advance(distance);
            self.begin_turn(self.first_page(), distance > 0.0, None);
            if crossing
                && self.adjacent_index(distance).is_some()
                && let Some(turn) = &mut self.turn
            {
                turn.pending = Some(distance.signum());
                offset -= distance.signum();
            }
        }
        if let Some(turn) = &mut self.turn {
            turn.offset = offset;
            turn.release = Some(if released {
                velocity / self.rect.width().max(1.0)
            } else {
                0.0
            });
        }
    }

    pub(super) fn slide_offset(&self, progress: f64) -> Option<f64> {
        if !self.animate_turns {
            return None;
        }
        if let Gesture::Across { distance, .. } = self.gesture {
            return Some(self.offset_for(distance));
        }
        let turn = self.turn.as_ref()?;
        Some(turn.pending.unwrap_or_default() + turn.offset * (1.0 - progress))
    }

    /// The earlier page moves over the next one in both directions. On release
    /// the current page can change, but the two sheets stay at the same pixels.
    pub(super) fn draw_slide(
        &self,
        scene: &mut vello::Scene,
        transform: Affine,
        text: &mut TextRenderer,
        current: Spread<'_>,
        offset: f64,
    ) {
        let other = match &self.turn {
            Some(turn) if turn.previous.is_some() || turn.from_page != current.start => {
                Some(turn.leaving(current))
            }
            _ => self
                .neighbour(offset)
                .map(|page| Spread {
                    start: self.spread_start(page),
                    ..current
                })
                .or_else(|| self.adjacent_spread(offset, text, current)),
        };
        let width = self.rect.width();
        let pose = |fraction: f64| Pose {
            transform: Affine::translate((fraction * width, 0.0)),
            ..Pose::REST
        };
        if let Some(other) = other {
            let (top, below, progress) = if offset > 0.0 {
                (current, other, offset)
            } else {
                (other, current, 1.0 + offset)
            };
            let edge = self.rect.x1 - width * progress;
            if edge > self.rect.x0 {
                self.draw_spread(scene, transform, text, top, pose(-progress));
            }
            if edge < self.rect.x1 {
                // Only expose the part of the underlying page past the moving edge.
                let exposed = Rect {
                    x0: edge,
                    ..self.rect
                };
                scene.push_clip_layer(Fill::NonZero, transform, &exposed);
                self.draw_spread(
                    scene,
                    transform,
                    text,
                    below,
                    pose(PARALLAX * (1.0 - progress)),
                );
                paper_edge(scene, transform, exposed, progress, current.ink);
                scene.pop_layer();
            }
        } else {
            // The chapter beyond the binding has not been loaded yet.
            let shift = if self.sample || offset > 0.0 {
                -offset
            } else {
                -offset * PARALLAX
            };
            self.draw_spread(scene, transform, text, current, pose(shift));
        }
    }
}

/// A shallow shadow at the edge of the lifted sheet. It disappears as the
/// sheet settles so a resting page always has its original paper colour.
fn paper_edge(
    scene: &mut vello::Scene,
    transform: Affine,
    exposed: Rect,
    progress: f64,
    ink: Color,
) {
    let lift = tilo_ui_base::num::f32_of_f64((4.0 * progress * (1.0 - progress)).sqrt());
    let x = exposed.x0;
    let depth = 32.0 * f64::from(lift);
    if depth <= 0.0 {
        return;
    }
    let shadow = Gradient::new_linear((x, exposed.y0), (x + depth, exposed.y0)).with_stops([
        (0.0_f32, Color::BLACK.with_alpha(0.22 * lift)),
        (0.28, Color::BLACK.with_alpha(0.09 * lift)),
        (1.0, Color::BLACK.with_alpha(0.0)),
    ]);
    scene.fill(
        Fill::NonZero,
        transform,
        &Brush::Gradient(shadow),
        None,
        &Rect {
            x1: x + depth,
            ..exposed
        },
    );
    scene.stroke(
        &Stroke::new(1.0),
        transform,
        ink.with_alpha(0.23 * lift),
        None,
        &Line::new((x, exposed.y0), (x, exposed.y1)),
    );
}
