//! Where a scroll view whose content offers detents comes to rest: after a drag, a fling or a
//! wheel gesture ends, a key moves the view, or anything asks it to show something, it settles
//! on one of the offsets its content reports ([`tilo_ui_base::widget::Widget::snap_points`]) rather
//! than wherever the hand left it.

use vello::kurbo::Vec2;

use crate::widget::Scrollable;
use tilo_ui_base::{motion::ScrollJump, motion::Snap};
use tilo_ui_base::{tokens::EffectiveMotion, tokens::MotionSource};

/// Two detents closer than this (logical px) are one: a list's leading edge
/// and the end of the scrollable content are often the same place.
const SAME_DETENT_PX: f32 = 0.5;

impl Scrollable {
    pub(super) fn snaps(&self) -> bool {
        !self.snap_x.is_empty() || !self.snap_y.is_empty()
    }

    /// Read the offsets the content offers along the axes this view scrolls, in content
    /// coordinates, ascending and within what the view can show.
    pub(super) fn collect_snap_points(&mut self) {
        let mut across = std::mem::take(&mut self.snap_x);
        let mut down = std::mem::take(&mut self.snap_y);
        across.clear();
        down.clear();
        if let Some(child) = &self.child {
            let viewport = self.content_viewport_rect();
            let rect = child.get_rect();
            let lead = Vec2::new(
                rect.x0 - viewport.x0 + f64::from(self.offset_x),
                rect.y0 - viewport.y0 + f64::from(self.offset_y),
            );
            if self.axis_has_horizontal() {
                offered(
                    child.as_ref(),
                    tilo_ui_base::widget::ScrollAxis::Horizontal,
                    child.as_ref().get_rect().x0,
                    &mut across,
                );
                placed(
                    &mut across,
                    tilo_ui_base::num::f32_of_f64(lead.x),
                    (self.content_w - self.viewport_w).max(0.0),
                );
            }
            if self.axis_has_vertical() {
                offered(
                    child.as_ref(),
                    tilo_ui_base::widget::ScrollAxis::Vertical,
                    child.as_ref().get_rect().y0,
                    &mut down,
                );
                placed(
                    &mut down,
                    tilo_ui_base::num::f32_of_f64(lead.y),
                    self.max_offset_y(),
                );
            }
        }
        self.snap_x = across;
        self.snap_y = down;
    }

    /// `offset` along an axis, taken to the detent nearest it where the
    /// content offers any: what the view shows is arranged one detent at a
    /// time, so showing something out of view shows it from its detent.
    pub(super) fn snap_nearest(&self, points: &[f32], offset: f32) -> f32 {
        Snap::nearest(
            points.iter().map(|point| f64::from(*point)),
            f64::from(offset),
        )
        .map_or(offset, tilo_ui_base::num::f32_of_f64)
    }

    /// `offset` taken to the detent nearest it, where that detent still shows the rect at `at`
    /// by `size` in a `viewport` tall or wide view: what the view is asked to show stays shown,
    /// from the detent it rests on.
    pub(super) fn snap_showing(
        &self,
        points: &[f32],
        offset: f32,
        viewport: f32,
        at: f32,
        size: f32,
    ) -> f32 {
        let detent = self.snap_nearest(points, offset);
        let shown =
            detent <= at + super::FIT_EPS && at + size <= detent + viewport + super::FIT_EPS;
        if shown || size > viewport + super::FIT_EPS {
            detent
        } else {
            offset
        }
    }

    /// The hand let go at the offset the content is drawn at, moving at
    /// `velocity` (logical pixels per second, in content space): the view
    /// settles on the detent the release heads for, along every axis the
    /// content offers them.
    pub(super) fn settle_snap(&mut self, velocity: (f64, f64), source: MotionSource) {
        let now = tilo_ui_base::motion::frame_now();
        let drawn = Vec2::new(f64::from(self.offset_x), f64::from(self.offset_y));
        let across = settle_on(&self.snap_x, drawn.x, velocity.0, self.motion);
        let down = settle_on(&self.snap_y, drawn.y, velocity.1, self.motion);
        let target = Vec2::new(across.unwrap_or(drawn.x), down.unwrap_or(drawn.y));
        // An axis the content offers no detent on stays where it is, and its
        // velocity with it: a fling sideways in a list of lists must not
        // overshoot up and down.
        let carried = Vec2::new(
            if across.is_some() { velocity.0 } else { 0.0 },
            if down.is_some() { velocity.1 } else { 0.0 },
        );
        self.settle_at(target, carried, source, now);
    }

    /// The detent a step of `along` from `from` along the axis this view scrolls leads to, where
    /// the content offers detents: a view a host presents asks for it, so a wheel notch walks the
    /// detents as it does where the view scrolls itself.
    pub(super) fn step_detent(&self, from: f32, along: f32) -> Option<f32> {
        let points = if self.axis_has_horizontal() {
            &self.snap_x
        } else {
            &self.snap_y
        };
        step_on(points, f64::from(from), f64::from(along)).map(tilo_ui_base::num::f32_of_f64)
    }

    /// A step of `dx`, `dy` (a wheel notch, a key): to the detent the step
    /// leads to from where the view is going, so keys and wheel notches walk
    /// the detents one at a time.
    pub(super) fn settle_step(&mut self, dx: f32, dy: f32, source: MotionSource) {
        let now = tilo_ui_base::motion::frame_now();
        let drawn = Vec2::new(f64::from(self.offset_x), f64::from(self.offset_y));
        let going = self.scroll_to.target().unwrap_or(drawn);
        let across = step_on(&self.snap_x, going.x, f64::from(dx))
            .or_else(|| Snap::nearest(self.snap_x.iter().map(|p| f64::from(*p)), going.x))
            .unwrap_or(drawn.x);
        let down = step_on(&self.snap_y, going.y, f64::from(dy))
            .or_else(|| Snap::nearest(self.snap_y.iter().map(|p| f64::from(*p)), going.y))
            .unwrap_or(drawn.y);
        let target = Vec2::new(across, down);
        self.settle_at(target, Vec2::ZERO, source, now);
    }

    /// Move the content onto the detent at `target` by the motion a release
    /// takes there ([`tilo_ui_base::motion::ScrollTo::settle`]).
    fn settle_at(
        &mut self,
        target: Vec2,
        velocity: Vec2,
        source: MotionSource,
        now: tilo_process_services::time::Instant,
    ) {
        let drawn = Vec2::new(f64::from(self.offset_x), f64::from(self.offset_y));
        self.glide.stop();
        if (target - drawn).hypot() < f64::from(SAME_DETENT_PX) {
            return;
        }
        match self
            .scroll_to
            .settle(drawn, target, velocity, self.motion, source, now)
        {
            ScrollJump::Glide => self.follow_scroll_to(now),
            ScrollJump::Land | ScrollJump::FadeIn => self.move_by(
                tilo_ui_base::num::f32_of_f64(target.x) - self.offset_x,
                tilo_ui_base::num::f32_of_f64(target.y) - self.offset_y,
            ),
        }
        if self.scroll_to.is_moving(now) {
            self.scroll_dirty = true;
        }
        self.wake();
    }
}

/// Every detent `widget` and what it holds offer along `axis`, each measured from `widget`'s own
/// leading edge: a row of windows settles on one window's edge, however deeply each frame nests
/// in its row's cells.
fn offered(
    widget: &dyn tilo_ui_base::widget::Widget,
    axis: tilo_ui_base::widget::ScrollAxis,
    origin: f64,
    out: &mut Vec<f32>,
) {
    let mut own = Vec::new();
    widget.snap_points(axis, &mut own);
    let rect = widget.get_rect();
    let at = match axis {
        tilo_ui_base::widget::ScrollAxis::Horizontal => rect.x0,
        _ => rect.y0,
    } - origin;
    out.extend(
        own.into_iter()
            .map(|point| point + tilo_ui_base::num::f32_of_f64(at)),
    );
    for child in widget.children() {
        offered(child, axis, origin, out);
    }
}

/// `points` (each measured from the content's leading edge) as the detents
/// the view scrolls to: moved to `lead`, kept within `0..=max`, ascending,
/// one where two land together.
fn placed(points: &mut Vec<f32>, lead: f32, max: f32) {
    for point in points.iter_mut() {
        *point = (lead + *point).clamp(0.0, max);
    }
    points.sort_by(f32::total_cmp);
    points.dedup_by(|a, b| (*a - *b).abs() < SAME_DETENT_PX);
}

/// The detent a release at `from`, moving at `velocity` (logical pixels per second along the
/// axis), settles on: the one nearest where the fling projects ([`Snap::rest_for`]), never
/// behind the way it was thrown, so a fling that is still moving never snaps the content back
/// against it.
fn settle_on(points: &[f32], from: f64, velocity: f64, motion: EffectiveMotion) -> Option<f64> {
    if points.is_empty() {
        return None;
    }
    let rest = Snap::rest_for(from, velocity, motion);
    let flinging = f64::from(tilo_ui_base::virtual_viewport::KINETIC_MIN_VELOCITY);
    let heads_for = points
        .iter()
        .map(|point| f64::from(*point))
        .filter(|point| {
            if velocity >= flinging {
                *point >= from - f64::from(SAME_DETENT_PX)
            } else if velocity <= -flinging {
                *point <= from + f64::from(SAME_DETENT_PX)
            } else {
                true
            }
        });
    Snap::nearest(heads_for, rest)
}

/// The detent a step into `direction` (`+` toward the end) leads to from
/// `from`: the first one past it, or none at the end of the content.
fn step_on(points: &[f32], from: f64, direction: f64) -> Option<f64> {
    let gap = f64::from(SAME_DETENT_PX);
    if direction > 0.0 {
        points
            .iter()
            .map(|point| f64::from(*point))
            .find(|point| *point > from + gap)
    } else if direction < 0.0 {
        points
            .iter()
            .rev()
            .map(|point| f64::from(*point))
            .find(|point| *point < from - gap)
    } else {
        None
    }
}
