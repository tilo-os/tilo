//! What the pointer and the keyboard do to a scroll view: dragging a thumb,
//! paging a track, the wheel and its momentum, the keys that move the view, a
//! pan, and the view those gestures are measured against.

use super::{
    CursorMoveOutcome, FIT_EPS, HOLD_INITIAL_MS, LINE_STEP, PAGE_FRACTION, Scrollable, TrackHold,
    deadline_after, f32_of_f64,
};
use tilo_ui_base::scroll::scrollbar::PressOutcome;
use tilo_ui_base::widget::Widget;
use vello::kurbo::{Point, Rect};
use winit::event::{MouseScrollDelta, TouchPhase};
use winit::keyboard::{Key, NamedKey};

impl Scrollable {
    /// Cursor motion: continues an active drag, or refreshes bar hover/fade state.
    pub(super) fn on_cursor_moved(
        &mut self,
        position: winit::dpi::PhysicalPosition<f64>,
        scale_factor: f64,
    ) -> CursorMoveOutcome {
        let cur = Point::new(position.x / scale_factor, position.y / scale_factor);
        // A duplicate position carries no hover information. Coalesce it at the viewport
        // instead of routing it through every retained child.
        if self.cursor_initialized
            && cur == self.last_cursor
            && !self.vbar.is_dragging()
            && !self.hbar.is_dragging()
        {
            return CursorMoveOutcome::Coalesced;
        }
        self.cursor_initialized = true;
        self.last_cursor = cur;
        if self.vbar.is_dragging() {
            if let Some(track) = self.vertical_track()
                && let Some(target) = self.vbar.drag_to(track, self.v_metrics(), cur)
            {
                self.scroll_by(0.0, f32_of_f64(target) - self.offset_y);
            }
            return CursorMoveOutcome::DragConsumed;
        }
        if self.hbar.is_dragging() {
            if let Some(track) = self.horizontal_track()
                && let Some(target) = self.hbar.drag_to(track, self.h_metrics(), cur)
            {
                self.scroll_by(f32_of_f64(target) - self.offset_x, 0.0);
            }
            return CursorMoveOutcome::DragConsumed;
        }
        self.update_bar_hover(cur);
        CursorMoveOutcome::Forward
    }

    pub(super) fn update_bar_hover(&mut self, cur: Point) {
        let mut changed = false;
        if let Some(track) = self.vertical_track() {
            changed |= self.vbar.update_hover(track, self.v_metrics(), cur);
        } else {
            changed |= self.vbar.set_hover(false);
        }
        if let Some(track) = self.horizontal_track() {
            changed |= self.hbar.update_hover(track, self.h_metrics(), cur);
        } else {
            changed |= self.hbar.set_hover(false);
        }
        let near = [
            self.vertical_hover_zone().is_some_and(|z| z.contains(cur)),
            self.horizontal_hover_zone()
                .is_some_and(|z| z.contains(cur)),
        ];
        if near != self.pointer_near_bar {
            self.pointer_near_bar = near;
            self.wake();
            changed = true;
        }
        if changed {
            self.bar_dirty = true;
        }
    }

    /// Thumb press begins a drag; track press pages toward the click and, if it actually moved,
    /// arms a hold for auto-repeat.
    pub(super) fn on_track_or_thumb_press(&mut self, cur: Point) -> bool {
        if let Some(track) = self.vertical_track() {
            match self.vbar.press(track, self.v_metrics(), cur) {
                PressOutcome::Thumb => {
                    self.scroll_dirty = true;
                    self.wake();
                    return true;
                }
                PressOutcome::Page(target) => {
                    let dir = (target - f64::from(self.offset_y)).signum();
                    self.scroll_by(0.0, f32_of_f64(target) - self.offset_y);
                    if dir != 0.0 {
                        self.hold = Some(TrackHold {
                            vertical: true,
                            dir,
                            anchor: cur,
                            next_at: deadline_after(
                                tilo_process_services::time::now(),
                                HOLD_INITIAL_MS,
                            ),
                        });
                    }
                    return true;
                }
                PressOutcome::Miss => {}
            }
        }
        if let Some(track) = self.horizontal_track() {
            match self.hbar.press(track, self.h_metrics(), cur) {
                PressOutcome::Thumb => {
                    self.scroll_dirty = true;
                    self.wake();
                    return true;
                }
                PressOutcome::Page(target) => {
                    let dir = (target - f64::from(self.offset_x)).signum();
                    self.scroll_by(f32_of_f64(target) - self.offset_x, 0.0);
                    if dir != 0.0 {
                        self.hold = Some(TrackHold {
                            vertical: false,
                            dir,
                            anchor: cur,
                            next_at: deadline_after(
                                tilo_process_services::time::now(),
                                HOLD_INITIAL_MS,
                            ),
                        });
                    }
                    return true;
                }
                PressOutcome::Miss => {}
            }
        }
        false
    }

    fn advance_strip(&mut self, delta: f32, source: tilo_ui_base::tokens::MotionSource) -> bool {
        let from = self.scroll_to.target().map_or_else(
            || self.offset_along_axis(),
            |at| {
                f32_of_f64(if self.axis_has_horizontal() {
                    at.x
                } else {
                    at.y
                })
            },
        );
        let to = self.clamp_along_axis(from + delta);
        if (to - from).abs() <= f32::EPSILON {
            return false;
        }
        self.kinetic.reset();
        self.move_along_axis(to, source, tilo_ui_base::motion::frame_now());
        true
    }

    /// Bring a clipped control into a scrolling strip after a hover pause.
    /// Preserve a small rim without moving the control past the pointer.
    pub fn reveal_hovered_control(&mut self, face: Rect, at: Point) -> bool {
        if !self.strip
            || self.moving()
            || self.held_by_a_gesture()
            || self.motion.reduced()
            || self.wants_pointer_capture()
            || self.has_held_press()
        {
            return false;
        }
        let clip = self.content_viewport_rect();
        let (start, end, low, high, point, room) = if self.horizontal_strip() {
            (face.x0, face.x1, clip.x0, clip.x1, at.x, self.viewport_w)
        } else {
            (face.y0, face.y1, clip.y0, clip.y1, at.y, self.viewport_h)
        };
        if self.strip_rest <= room + FIT_EPS
            || end - start > high - low
            || point < start + 2.0
            || point > end - 2.0
        {
            return false;
        }
        let delta = if start < low {
            (start - low - 4.0).max(start - point + 2.0)
        } else if end > high {
            (end - high + 4.0).min(end - point - 2.0)
        } else {
            return false;
        };
        self.advance_strip(
            f32_of_f64(delta),
            tilo_ui_base::tokens::MotionSource::Pointer,
        )
    }

    /// Page/Home/End/Arrow navigation while focused. Returns `true` when
    /// the key moved the view; a non-nav key falls through to the child.
    pub(super) fn on_navigation_key(&mut self, key: &Key) -> bool {
        let page_v = self.effective_viewport_h() * PAGE_FRACTION;
        let page_h = self.viewport_w * PAGE_FRACTION;
        // A step big enough that `clamp` caps it at the content edge.
        let full = self.content_h.max(self.content_w);
        let has_v = self.axis_has_vertical();
        let (dx, dy) = match key {
            Key::Named(NamedKey::PageDown) if has_v => (0.0, page_v),
            Key::Named(NamedKey::PageUp) if has_v => (0.0, -page_v),
            Key::Named(NamedKey::PageDown) => (page_h, 0.0),
            Key::Named(NamedKey::PageUp) => (-page_h, 0.0),
            Key::Named(NamedKey::Home) if has_v => (0.0, -full),
            Key::Named(NamedKey::End) if has_v => (0.0, full),
            Key::Named(NamedKey::Home) => (-full, 0.0),
            Key::Named(NamedKey::End) => (full, 0.0),
            Key::Named(NamedKey::ArrowDown) if has_v => (0.0, LINE_STEP),
            Key::Named(NamedKey::ArrowUp) if has_v => (0.0, -LINE_STEP),
            Key::Named(NamedKey::ArrowRight) if self.axis_has_horizontal() => (LINE_STEP, 0.0),
            Key::Named(NamedKey::ArrowLeft) if self.axis_has_horizontal() => (-LINE_STEP, 0.0),
            _ => return false,
        };
        if self.strip && !self.snaps() {
            return self.advance_strip(
                if has_v { dy } else { dx },
                tilo_ui_base::tokens::MotionSource::Keyboard,
            );
        }
        self.scroll_by(dx, dy);
        if self.snaps() {
            self.settle_step(dx, dy, tilo_ui_base::tokens::MotionSource::Keyboard);
        }
        true
    }

    /// Wheel delta → scroll offset; shift remaps vertical onto X for a plain wheel (a tilt
    /// wheel's own X delta passes through untouched).
    pub(super) fn on_wheel(
        &mut self,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        shift: bool,
        scale_factor: f64,
    ) -> bool {
        // winit y-positive means "scroll up", but content is drawn at
        // (… − offset), so wheel-up must DECREASE offset_y — negate.
        let line = tilo_ui_base::tokens::Metrics::BASE.wheel_line;
        self.device_scale = scale_factor;
        // A view of a host's offset asks that host for the travel instead of moving itself: the
        // offset it presents draws the view there.
        if self.bound.is_some() {
            return self.on_bound_wheel(delta, phase, shift, scale_factor);
        }
        // A notched wheel advances a strip along its one axis. Accumulate
        // from the pending destination so successive ticks never get lost.
        // Trackpad pixels and touch keep the direct pan and kinetic path.
        if self.strip
            && !self.snaps()
            && let MouseScrollDelta::LineDelta(x, y) = *delta
        {
            let across = self.axis_has_horizontal();
            let ticks = if across && x.abs() >= y.abs() { x } else { y };
            return self.advance_strip(-ticks * line, tilo_ui_base::tokens::MotionSource::Pointer);
        }
        self.scroll_to.take_over(tilo_ui_base::motion::frame_now());
        let pixel = matches!(delta, MouseScrollDelta::PixelDelta(_));
        if pixel {
            match phase {
                TouchPhase::Ended => {
                    let release = self.kinetic.release(tilo_process_services::time::now());
                    let now = tilo_ui_base::motion::frame_now();
                    if self.band.is_stretched(now) {
                        let (vx, vy) = release.unwrap_or_default();
                        self.band.release(
                            vello::kurbo::Vec2::new(vx, vy),
                            self.band_viewport(),
                            self.motion,
                            now,
                        );
                        self.scroll_dirty = true;
                        return true;
                    }
                    if self.snaps() {
                        self.settle_snap(
                            release.unwrap_or_default(),
                            tilo_ui_base::tokens::MotionSource::Gesture,
                        );
                        return true;
                    }
                    return match release {
                        Some((vx, vy)) if !self.reduce_motion_active => {
                            self.fling(f32_of_f64(vx), f32_of_f64(vy));
                            true
                        }
                        _ => false,
                    };
                }
                TouchPhase::Cancelled => {
                    self.kinetic.reset();
                    if self.band.is_stretched(tilo_ui_base::motion::frame_now()) {
                        self.band.release(
                            vello::kurbo::Vec2::ZERO,
                            self.band_viewport(),
                            self.motion,
                            tilo_ui_base::motion::frame_now(),
                        );
                        self.scroll_dirty = true;
                    }
                    return false;
                }
                TouchPhase::Started => self.kinetic.reset(),
                TouchPhase::Moved => {}
            }
        } else {
            self.kinetic.reset();
        }
        self.fling(0.0, 0.0);
        let (mut dx, mut dy) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (*x * -line, *y * -line),
            MouseScrollDelta::PixelDelta(pp) => (
                -f32_of_f64(pp.x / scale_factor),
                -f32_of_f64(pp.y / scale_factor),
            ),
        };
        // A trackpad often reports a little sideways drift during a
        // vertical stroke. Feed the stronger component to a horizontal
        // control strip, including the samples used for its release velocity.
        // Leave a surrounding page the gesture when there is no more strip.
        if pixel && self.horizontal_strip() && !self.snaps() && dy.abs() > dx.abs() {
            let can_move = if dy > 0.0 {
                self.offset_x + self.viewport_w < self.content_w - FIT_EPS
            } else {
                self.offset_x > FIT_EPS
            };
            if !can_move && !self.band.is_stretched(tilo_ui_base::motion::frame_now()) {
                self.kinetic.reset();
                return false;
            }
            dx = dy;
            dy = 0.0;
        } else if shift && self.axis_has_horizontal() && dx == 0.0 {
            dx = dy;
            dy = 0.0;
        }
        if pixel {
            return self.pan(dx, dy);
        }
        let before = (self.offset_x, self.offset_y);
        self.scroll_by(dx, dy);
        let moved = self.offset_x.to_bits() != before.0.to_bits()
            || self.offset_y.to_bits() != before.1.to_bits();
        if moved && self.snaps() {
            self.settle_step(dx, dy, tilo_ui_base::tokens::MotionSource::Pointer);
        }
        moved
    }

    /// Fingers moved the content by `dx`, `dy`: one to one inside, and past
    /// an end through the rubber band; moving back takes the give in first.
    /// Returns whether anything moved.
    pub(super) fn pan(&mut self, dx: f32, dy: f32) -> bool {
        if self.bound.is_some() {
            // The host owns the offset: the fingers ask for the travel, and the offset it presents
            // draws the view where they went.
            self.kinetic.record(
                f64::from(dx),
                f64::from(dy),
                tilo_process_services::time::now(),
            );
            let along = if self.axis_has_horizontal() { dx } else { dy };
            self.ask_hand(along);
            return true;
        }
        let now = tilo_ui_base::motion::frame_now();
        let drawn_before = self.drawn_offset();
        let hand = vello::kurbo::Vec2::new(f64::from(dx), f64::from(dy));
        let viewport = self.band_viewport();
        let rest = self.band.take_in(hand, viewport, self.motion, now);
        let took_in = rest != hand;
        let before = (self.offset_x, self.offset_y);
        self.scroll_by(f32_of_f64(rest.x), f32_of_f64(rest.y));
        let moved = vello::kurbo::Vec2::new(
            f64::from(self.offset_x - before.0),
            f64::from(self.offset_y - before.1),
        );
        let excess = vello::kurbo::Vec2::new(
            if self.axis_has_horizontal() && self.content_w > self.viewport_w + FIT_EPS {
                rest.x - moved.x
            } else {
                0.0
            },
            if self.axis_has_vertical() && self.max_offset_y() > 0.0 {
                rest.y - moved.y
            } else {
                0.0
            },
        );
        if excess != vello::kurbo::Vec2::ZERO {
            self.band.pull(excess, viewport, self.motion, now);
        }
        // The give moves what the content is placed at, as a scroll does.
        if self.drawn_offset() != drawn_before {
            self.scroll_unplaced = true;
        }
        let gave = took_in || self.band.is_stretched(now);
        if gave {
            self.scroll_dirty = true;
            self.cursor_initialized = false;
            self.wake();
        }
        if moved == vello::kurbo::Vec2::ZERO && !gave {
            self.kinetic.reset();
            return false;
        }
        self.kinetic
            .record(hand.x, hand.y, tilo_process_services::time::now());
        true
    }

    /// A view of a host's offset under the wheel or a lifting hand: the travel it asks for goes to
    /// the host, and a release's glide is asked for as the travel it would cover.
    fn on_bound_wheel(
        &mut self,
        delta: &MouseScrollDelta,
        phase: TouchPhase,
        shift: bool,
        scale_factor: f64,
    ) -> bool {
        let line = tilo_ui_base::tokens::Metrics::BASE.wheel_line;
        let pixel = matches!(delta, MouseScrollDelta::PixelDelta(_));
        if pixel {
            match phase {
                TouchPhase::Ended => {
                    let release = self.kinetic.release(tilo_process_services::time::now());
                    self.kinetic.reset();
                    let Some((vx, vy)) = release else {
                        return false;
                    };
                    let velocity = if self.axis_has_horizontal() { vx } else { vy };
                    let travel = Scrollable::gliding_on(velocity);
                    if travel == 0.0 {
                        return false;
                    }
                    self.ask_hand(travel);
                    return true;
                }
                TouchPhase::Cancelled | TouchPhase::Started => {
                    self.kinetic.reset();
                    return false;
                }
                TouchPhase::Moved => {}
            }
        } else {
            self.kinetic.reset();
        }
        let (mut dx, mut dy) = match delta {
            MouseScrollDelta::LineDelta(x, y) => (*x * -line, *y * -line),
            MouseScrollDelta::PixelDelta(pp) => (
                -f32_of_f64(pp.x / scale_factor),
                -f32_of_f64(pp.y / scale_factor),
            ),
        };
        if shift && self.axis_has_horizontal() && dx == 0.0 {
            dx = dy;
            dy = 0.0;
        }
        let along = if self.axis_has_horizontal() { dx } else { dy };
        if along == 0.0 {
            return false;
        }
        // A notch of a wheel walks the detents of content that offers them, as it does where the
        // view scrolls itself: the host presents the edge the notch leads to, so a row of windows
        // comes to rest with one at its edge rather than wherever the step stopped. A finger's
        // travel is no notch: it asks for the ground it covered, and the release settles it.
        if !pixel && self.snaps() {
            let base = self
                .last_asked
                .or(self.bound)
                .unwrap_or_else(|| self.offset_along_axis());
            if let Some(edge) = self.step_detent(base + along, along) {
                // A notch that lands on an edge ends the hand's run: a pan that follows counts
                // its travel from the edge, not from where a gesture before the wheel began.
                self.hand_at = None;
                self.ask_offset(edge);
                return true;
            }
        }
        self.ask_hand(along);
        true
    }

    pub(super) fn band_viewport(&self) -> vello::kurbo::Vec2 {
        vello::kurbo::Vec2::new(
            f64::from(self.viewport_w),
            f64::from(self.effective_viewport_h()),
        )
    }
}
