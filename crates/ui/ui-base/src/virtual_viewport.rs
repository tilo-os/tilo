//! Shared one-dimensional virtualization geometry for lists, trees, and tables.
//! [`VirtualViewport`] keeps stable item keys, lazily measured heights, a Fenwick
//! prefix-sum index, and the scroll position in one place. Collection widgets use it for
//! four operations that must agree exactly: visible-range calculation, row placement, hit
//! testing, and scrollbar metrics.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "bounded usize index arithmetic and finite pixel sums are the core of this geometry index"
)]

use crate::num::f64_of_usize;
use crate::time::{Duration, Instant};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use tilo_sort::CompactSort as _;

pub const PAGE_FRACTION: f64 = 0.9;
const DRAG_SCROLL_THRESHOLD: f64 = 4.0;
const MAX_DRAG_FLING_VELOCITY: f64 = 6_000.0;
const KINETIC_WINDOW: Duration = Duration::from_millis(100);
/// The shortest interval one sample is assumed to span. Devices report at 60-240 Hz; a
/// burst delivered faster than that (event coalescing, replay, a test driver) must not
/// read as an unbounded velocity.
const KINETIC_MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(8);
/// Below this release speed a lift is a deliberate stop, not a throw.
pub const KINETIC_MIN_VELOCITY: f64 = 60.0;

/// Where an item should land when explicitly scrolled into view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAlignment {
    Start,
    Center,
    End,
    /// Move only when the item is clipped; otherwise preserve the offset.
    #[default]
    Nearest,
}

impl ScrollAlignment {
    fn offset_for(self, top: f64, height: f64, offset: f64, viewport: f64) -> f64 {
        let bottom = top + height;
        match self {
            Self::Start => top,
            Self::Center => top - (viewport - height) / 2.0,
            Self::End => bottom - viewport,
            Self::Nearest if height >= viewport && top <= offset && bottom >= offset + viewport => {
                offset
            }
            Self::Nearest if top < offset => top,
            Self::Nearest if bottom > offset + viewport => bottom - viewport,
            Self::Nearest => offset,
        }
    }
}

/// How quickly a fling slows, per second: velocity decays as `v(t) = v₀·e^(−k·t)`.
pub const FLING_DECAY_PER_SECOND: f64 = 9.0;

/// Below this speed (logical px/s) a glide has come to rest.
pub const GLIDE_REST_SPEED: f64 = 2.0;

/// Advance a fling by `seconds`: the distance it covers and the velocity it keeps.
#[must_use]
pub fn glide_step(velocity: f64, seconds: f64) -> (f64, f64) {
    let velocity = finite_or_zero(velocity);
    if seconds.is_nan() || seconds <= 0.0 || velocity == 0.0 {
        return (0.0, velocity);
    }
    let k = FLING_DECAY_PER_SECOND;
    let keep = (-k * seconds).exp();
    let displacement = velocity * (1.0 - keep) / k;
    let remaining = velocity * keep;
    if remaining.abs() < GLIDE_REST_SPEED {
        // Coming to rest, it covers the rest of the decay too: a glide lands where it was
        // always going ([`glide_rest_distance`]).
        return (velocity / k, 0.0);
    }
    (displacement, remaining)
}

/// How far a glide at `velocity` travels before it rests: the whole integral of the
/// decay, `v₀/k`, which its steps ([`glide_step`]) cover exactly whatever the frame rate.
#[must_use]
pub fn glide_rest_distance(velocity: f64) -> f64 {
    finite_or_zero(velocity) / FLING_DECAY_PER_SECOND
}

/// Deterministic single-axis momentum used by virtualized collection widgets.
#[derive(Clone, Debug)]
pub struct ScrollMomentum {
    velocity: f64,
    /// When the glide was last advanced, or started: the next [`Self::advance`] covers
    /// the time since, never an idle gap before the glide began.
    last_step: Option<Instant>,
    max_velocity: f64,
    kinetic: KineticSampler,
    pending_pixel: bool,
    /// Device pixels per logical pixel ([`Self::set_device_scale`]).
    device_per_unit: f64,
    /// What [`Self::advance`] has not yet moved: less than a device pixel.
    carry: f64,
    band: crate::motion::RubberBand,
    /// The view the give is measured against, whether the content scrolls along it at all
    /// (no give otherwise), and the motion the person allows ([`Self::set_view`]).
    view: f64,
    scrolls: bool,
    motion: crate::tokens::EffectiveMotion,
    /// The pixel delta the fingers moved in the event being applied, and whether the give
    /// took some of it in.
    hand: f64,
    taken_in: bool,
}

impl Default for ScrollMomentum {
    fn default() -> Self {
        Self {
            velocity: 0.0,
            last_step: None,
            max_velocity: 6_000.0,
            kinetic: KineticSampler::new(),
            pending_pixel: false,
            device_per_unit: 1.0,
            carry: 0.0,
            band: crate::motion::RubberBand::new(),
            view: 0.0,
            scrolls: false,
            motion: crate::tokens::EffectiveMotion::default(),
            hand: 0.0,
            taken_in: false,
        }
    }
}

impl ScrollMomentum {
    /// The view `extent` long the give past the ends is measured against, whether the
    /// content `scrolls` along it (content that fits gives nowhere), and the `motion` the
    /// person allows (reduced: no give).
    pub fn set_view(&mut self, extent: f64, scrolls: bool, motion: crate::tokens::EffectiveMotion) {
        self.view = extent.max(0.0);
        self.scrolls = scrolls;
        self.motion = motion;
        if motion.reduced() || !scrolls {
            self.band.stop();
        }
    }

    /// How far past an end the content is drawn at `now`, in whole device pixels:
    /// negative before the start.
    #[must_use]
    pub fn give(&self, now: Instant) -> f64 {
        self.band.give(now, self.device_per_unit).y
    }

    /// Whether the give wants a frame: it springs back, or was drawn otherwise than it
    /// stands now.
    #[must_use]
    pub fn give_needs_frame(&self, now: Instant) -> bool {
        self.band.needs_frame(now, self.device_per_unit)
    }

    fn band_view(&self) -> vello::kurbo::Vec2 {
        vello::kurbo::Vec2::new(0.0, self.view)
    }

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a logical-pixel wheel impulse. Return the immediate delta so the caller can
    /// apply it in the same input frame.
    pub fn push(&mut self, delta: f64) -> f64 {
        let delta = finite_or_zero(delta);
        self.start_clock();
        self.velocity = (self.velocity + delta * 18.0).clamp(-self.max_velocity, self.max_velocity);
        delta
    }

    fn start_clock(&mut self) {
        if !self.is_active() {
            self.last_step = Some(crate::motion::frame_now());
            self.carry = 0.0;
        }
    }

    /// Continue from a content-space drag velocity after pointer release.
    pub fn fling(&mut self, velocity: f64) {
        self.start_clock();
        self.velocity = finite_or_zero(velocity).clamp(-self.max_velocity, self.max_velocity);
    }

    /// How many device pixels one logical pixel is on the display the owner draws to (its
    /// event context's scale factor).
    pub fn set_device_scale(&mut self, device_per_unit: f64) {
        self.device_per_unit = if device_per_unit.is_finite() && device_per_unit > 0.0 {
            device_per_unit
        } else {
            1.0
        };
    }

    /// Advance the glide to `now` (the frame's time) and return the logical-pixel
    /// displacement since the last step or since it started, in whole device pixels,
    /// carrying the rest to the next frame.
    pub fn advance(&mut self, now: Instant) -> f64 {
        if !self.is_active() {
            self.last_step = None;
            self.carry = 0.0;
            return 0.0;
        }
        let elapsed = self
            .last_step
            .replace(now)
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        self.advance_by(elapsed)
    }

    /// Advance the glide by `elapsed` and return the logical-pixel displacement, in whole
    /// device pixels like [`Self::advance`]: for a driver that keeps its own frame clock.
    pub fn advance_by(&mut self, elapsed: Duration) -> f64 {
        if !self.is_active() {
            self.carry = 0.0;
            return 0.0;
        }
        let exact = self.tick(elapsed) + self.carry;
        let scale = self.device_per_unit;
        let whole = (exact * scale).round() / scale;
        self.carry = if self.is_active() { exact - whole } else { 0.0 };
        whole
    }

    /// How much further the glide moves before it rests, in logical pixels, as
    /// [`Self::advance`] moves it: in whole device pixels, so what was moved plus this is
    /// where it lands. 0 at rest.
    #[must_use]
    pub fn rest_distance(&self) -> f64 {
        if !self.is_active() {
            return 0.0;
        }
        let scale = self.device_per_unit;
        ((glide_rest_distance(self.velocity) + self.carry) * scale).round() / scale
    }

    /// The glide's speed, in logical pixels per second; 0 at rest.
    #[must_use]
    pub fn velocity(&self) -> f64 {
        if self.is_active() { self.velocity } else { 0.0 }
    }

    /// Advance the curve by `elapsed` and return the logical-pixel displacement
    /// ([`glide_step`]).
    fn tick(&mut self, elapsed: Duration) -> f64 {
        if !self.is_active() {
            return 0.0;
        }
        let (displacement, velocity) = glide_step(self.velocity, elapsed.as_secs_f64());
        self.velocity = velocity;
        displacement
    }

    pub fn stop(&mut self) {
        self.velocity = 0.0;
        self.last_step = None;
        self.carry = 0.0;
    }

    /// Classify one vertical wheel event.
    pub fn wheel(
        &mut self,
        delta: &winit::event::MouseScrollDelta,
        phase: winit::event::TouchPhase,
        reduce_motion: bool,
    ) -> WheelStep {
        use winit::event::{MouseScrollDelta, TouchPhase};
        self.pending_pixel = false;
        match delta {
            MouseScrollDelta::LineDelta(_, y) => {
                self.kinetic.reset();
                let delta = f64::from(*y) * -crate::widget::line_of_wheel();
                if reduce_motion {
                    self.stop();
                    WheelStep::Scroll(delta)
                } else {
                    WheelStep::Scroll(self.push(delta))
                }
            }
            MouseScrollDelta::PixelDelta(position) => match phase {
                TouchPhase::Ended => {
                    // One wheel packet gives us distance but no interval
                    // to estimate a fling. Keep the movement at finger scale.
                    let release = self.kinetic.release_with_minimum(crate::time::now(), 2);
                    let now = crate::motion::frame_now();
                    if self.band.is_stretched(now) {
                        let velocity = release.map_or(0.0, |(_, velocity)| velocity);
                        self.band.release(
                            vello::kurbo::Vec2::new(0.0, velocity),
                            self.band_view(),
                            self.motion,
                            now,
                        );
                        return WheelStep::Fling;
                    }
                    match release {
                        Some((_, velocity)) if !reduce_motion => {
                            self.fling(velocity);
                            WheelStep::Fling
                        }
                        _ => WheelStep::Ignored,
                    }
                }
                TouchPhase::Cancelled => {
                    self.kinetic.reset();
                    let now = crate::motion::frame_now();
                    if self.band.is_stretched(now) {
                        self.band.release(
                            vello::kurbo::Vec2::ZERO,
                            self.band_view(),
                            self.motion,
                            now,
                        );
                    }
                    WheelStep::Ignored
                }
                TouchPhase::Started | TouchPhase::Moved => {
                    if phase == TouchPhase::Started {
                        self.kinetic.reset();
                    }
                    self.stop();
                    // A pixel delta is in the display's pixels; the content moves in
                    // logical ones, 1:1 with the fingers at any scale
                    // ([`Self::set_device_scale`]).
                    let delta = -finite_or_zero(position.y) / self.device_per_unit;
                    if delta == 0.0 {
                        return WheelStep::Ignored;
                    }
                    self.pending_pixel = true;
                    self.hand = delta;
                    let rest = self
                        .band
                        .take_in(
                            vello::kurbo::Vec2::new(0.0, delta),
                            self.band_view(),
                            self.motion,
                            crate::motion::frame_now(),
                        )
                        .y;
                    self.taken_in = rest.to_bits() != delta.to_bits();
                    WheelStep::Scroll(rest)
                }
            },
        }
    }

    /// Report how far the [`WheelStep::Scroll`] delta moved the content; returns whether
    /// the view moved, the content or its give.
    pub fn wheel_applied(&mut self, delta: f64, moved: f64) -> bool {
        let pixel = std::mem::take(&mut self.pending_pixel);
        let mut gave = std::mem::take(&mut self.taken_in);
        let excess = delta - moved;
        if pixel && self.scrolls && excess.abs() > 1e-9 {
            let now = crate::motion::frame_now();
            self.band.pull(
                vello::kurbo::Vec2::new(0.0, excess),
                self.band_view(),
                self.motion,
                now,
            );
            gave |= self.band.is_stretched(now);
        }
        if moved == 0.0 && !gave {
            self.stop();
            self.kinetic.reset();
            return false;
        }
        if pixel {
            self.kinetic.record(0.0, self.hand, crate::time::now());
        }
        true
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.velocity.abs() >= GLIDE_REST_SPEED
    }
}

/// The glide of a scroll view that pans both ways (a document, a canvas, a wide table):
/// one [`ScrollMomentum`] per axis, so it decays as every list glides ([`glide_step`])
/// and steps in whole device pixels, which a host that copies what a scroll keeps on
/// screen copies.
#[derive(Clone, Debug, Default)]
pub struct ScrollGlide {
    x: ScrollMomentum,
    y: ScrollMomentum,
}

impl ScrollGlide {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Glide on from a release `velocity` (logical pixels per second, in content space).
    pub fn fling(&mut self, vx: f64, vy: f64) {
        for (axis, velocity) in [(&mut self.x, vx), (&mut self.y, vy)] {
            if velocity == 0.0 {
                axis.stop();
            } else {
                axis.fling(velocity);
            }
        }
    }

    pub fn stop(&mut self) {
        self.x.stop();
        self.y.stop();
    }

    /// Stop the glide across, and along it is left as it is.
    pub fn stop_x(&mut self) {
        self.x.stop();
    }

    /// Stop the glide up or down, and across it is left as it is.
    pub fn stop_y(&mut self) {
        self.y.stop();
    }

    /// How many device pixels one logical pixel is on the display drawn to.
    pub fn set_device_scale(&mut self, device_per_unit: f64) {
        self.x.set_device_scale(device_per_unit);
        self.y.set_device_scale(device_per_unit);
    }

    /// Advance to `now` (the frame's time): the displacement since the last step, in
    /// whole device pixels per axis.
    pub fn advance(&mut self, now: Instant) -> (f64, f64) {
        (self.x.advance(now), self.y.advance(now))
    }

    /// Advance by `elapsed`, for a driver with its own frame clock.
    pub fn advance_by(&mut self, elapsed: Duration) -> (f64, f64) {
        (self.x.advance_by(elapsed), self.y.advance_by(elapsed))
    }

    /// The glide's velocity per axis, logical pixels per second.
    #[must_use]
    pub fn velocity(&self) -> (f64, f64) {
        (self.x.velocity(), self.y.velocity())
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.x.is_active() || self.y.is_active()
    }
}

/// Release-velocity estimator for continuous (pixel) scrolling.
#[derive(Clone, Debug, Default)]
pub struct KineticSampler {
    samples: VecDeque<(Instant, f64, f64)>,
}

impl KineticSampler {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one consumed content-space delta.
    pub fn record(&mut self, dx: f64, dy: f64, now: Instant) {
        self.prune(now);
        self.samples
            .push_back((now, finite_or_zero(dx), finite_or_zero(dy)));
    }

    /// Record a drag delta measured since the preceding pointer position.
    /// Without a recent position the interval is unknown. Establish a new
    /// baseline so the first move after a pause cannot launch a fling.
    pub fn record_drag(&mut self, dx: f64, dy: f64, now: Instant) {
        if self
            .samples
            .back()
            .is_some_and(|(at, _, _)| now.saturating_duration_since(*at) <= KINETIC_WINDOW)
        {
            self.record(dx, dy, now);
        } else {
            self.record(0.0, 0.0, now);
        }
    }

    /// Forget the gesture, e.g. when the view stopped consuming it.
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// End the gesture and return its content-space velocity in logical pixels per
    /// second, or `None` when the fingers had come to rest.
    pub fn release(&mut self, now: Instant) -> Option<(f64, f64)> {
        self.release_with_minimum(now, 1)
    }

    fn release_with_minimum(&mut self, now: Instant, minimum: usize) -> Option<(f64, f64)> {
        self.prune(now);
        let samples = std::mem::take(&mut self.samples);
        if samples.len() < minimum {
            return None;
        }
        let first = samples.front()?.0;
        let count = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        let span = now
            .saturating_duration_since(first)
            .max(KINETIC_MIN_SAMPLE_INTERVAL.saturating_mul(count))
            .as_secs_f64();
        let (dx, dy) = samples
            .iter()
            .fold((0.0, 0.0), |(x, y), &(_, dx, dy)| (x + dx, y + dy));
        let (vx, vy) = (dx / span, dy / span);
        (vx.hypot(vy) >= KINETIC_MIN_VELOCITY).then_some((
            vx.clamp(-MAX_DRAG_FLING_VELOCITY, MAX_DRAG_FLING_VELOCITY),
            vy.clamp(-MAX_DRAG_FLING_VELOCITY, MAX_DRAG_FLING_VELOCITY),
        ))
    }

    fn prune(&mut self, now: Instant) {
        while self
            .samples
            .front()
            .is_some_and(|&(at, _, _)| now.saturating_duration_since(at) > KINETIC_WINDOW)
        {
            self.samples.pop_front();
        }
    }
}

/// What a vertical collection should do with one wheel event, decided by
/// [`ScrollMomentum::wheel`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WheelStep {
    /// Move the content by this many logical pixels now, then report how far it moved
    /// through [`ScrollMomentum::wheel_applied`].
    Scroll(f64),
    Fling,
    Ignored,
}

/// Result of moving a pointer tracked by [`DragScroller`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragScrollUpdate {
    pub target_offset: f64,
    /// `true` only on the update that crosses the drag threshold.
    pub began: bool,
}

/// Result of releasing a pointer tracked by [`DragScroller`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragScrollFinish {
    pub dragged: bool,
    pub velocity: f64,
}

/// Thresholded, single-axis pointer panning shared by virtual collections.
#[derive(Clone, Debug, Default)]
pub struct DragScroller {
    gesture: Option<DragGesture>,
}

#[derive(Clone, Debug)]
struct DragGesture {
    start_axis: f64,
    start_offset: f64,
    last_axis: f64,
    last_at: crate::time::Instant,
    velocity: f64,
    active: bool,
}

impl DragScroller {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin(&mut self, axis: f64, offset: f64, now: crate::time::Instant) {
        self.gesture = Some(DragGesture {
            start_axis: finite_or_zero(axis),
            start_offset: finite_or_zero(offset),
            last_axis: finite_or_zero(axis),
            last_at: now,
            velocity: 0.0,
            active: false,
        });
    }

    pub fn update(&mut self, axis: f64, now: crate::time::Instant) -> Option<DragScrollUpdate> {
        let gesture = self.gesture.as_mut()?;
        let axis = finite_or_zero(axis);
        let distance = axis - gesture.start_axis;
        let began = !gesture.active && distance.abs() >= DRAG_SCROLL_THRESHOLD;
        if !gesture.active && !began {
            gesture.last_axis = axis;
            gesture.last_at = now;
            return None;
        }
        gesture.active = true;

        let seconds = now.saturating_duration_since(gesture.last_at).as_secs_f64();
        if seconds > 0.0 {
            let sample = (-(axis - gesture.last_axis) / seconds)
                .clamp(-MAX_DRAG_FLING_VELOCITY, MAX_DRAG_FLING_VELOCITY);
            gesture.velocity = gesture.velocity * 0.65 + sample * 0.35;
        }
        gesture.last_axis = axis;
        gesture.last_at = now;
        Some(DragScrollUpdate {
            target_offset: gesture.start_offset - distance,
            began,
        })
    }

    pub fn finish(&mut self, now: crate::time::Instant) -> Option<DragScrollFinish> {
        let gesture = self.gesture.take()?;
        let idle = now.saturating_duration_since(gesture.last_at).as_secs_f64();
        let release_velocity = if idle >= 0.12 {
            0.0
        } else {
            gesture.velocity * (-12.0 * idle).exp()
        };
        Some(DragScrollFinish {
            dragged: gesture.active,
            velocity: if gesture.active {
                release_velocity
            } else {
                0.0
            },
        })
    }

    pub fn cancel(&mut self) -> bool {
        self.gesture.take().is_some()
    }

    #[must_use]
    pub fn is_tracking(&self) -> bool {
        self.gesture.is_some()
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.gesture.as_ref().is_some_and(|gesture| gesture.active)
    }
}

/// A key appeared more than once in a reconciliation input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileError {
    DuplicateKey,
}

#[derive(Clone, Debug)]
struct Item<K> {
    key: K,
    height: f64,
    measured: bool,
}

#[derive(Clone, Debug)]
struct Anchor<K> {
    primary: K,
    within: f64,
    fallback: Option<AnchorFallback<K>>,
}

#[derive(Clone, Debug)]
enum AnchorFallback<K> {
    Successor(K),
    Predecessor(K),
}

/// How tall a view not yet given its height is taken to be when it says which
/// items it shows: as tall as a tall screen, in logical pixels. A list is built
/// before its first layout tells it its height; holding the items a screen
/// this tall shows, rather than every item, keeps its first frame as cheap
/// for a hundred thousand items as for a hundred. The height its layout then
/// gives it narrows or widens what it holds, as a resize does.
pub const UNPLACED_VIEWPORT: f64 = 2160.0;

fn held_viewport(viewport: f64) -> f64 {
    if viewport > 0.0 {
        viewport
    } else {
        UNPLACED_VIEWPORT
    }
}

/// Variable-height virtual collection geometry, keyed by model identity.
#[derive(Clone, Debug)]
pub struct VirtualViewport<K> {
    items: Vec<Item<K>>,
    index_by_key: HashMap<K, usize>,
    sums: Vec<f64>,
    estimated_height: f64,
    viewport: f64,
    offset: f64,
    overscan: f64,
}

impl<K> VirtualViewport<K>
where
    K: Clone + Eq + Hash,
{
    #[must_use]
    pub fn new(estimated_height: f64) -> Self {
        Self {
            items: Vec::new(),
            index_by_key: HashMap::new(),
            sums: vec![0.0],
            estimated_height: valid_height(estimated_height),
            viewport: 0.0,
            offset: 0.0,
            overscan: 0.0,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    #[must_use]
    pub fn estimated_height(&self) -> f64 {
        self.estimated_height
    }

    /// Change the fallback height for rows that have not been measured.
    pub fn set_estimated_height(&mut self, height: f64) {
        let next = valid_height(height);
        if next.to_bits() == self.estimated_height.to_bits() {
            return;
        }
        let anchor = self.capture_anchor();
        self.estimated_height = next;
        for item in &mut self.items {
            if !item.measured {
                item.height = next;
            }
        }
        self.rebuild_sums();
        self.restore_anchor(anchor.as_ref());
    }

    pub fn set_viewport(&mut self, height: f64) {
        self.viewport = finite_non_negative(height);
        self.clamp_offset();
    }

    #[must_use]
    pub fn viewport(&self) -> f64 {
        self.viewport
    }

    pub fn set_overscan(&mut self, pixels: f64) {
        self.overscan = finite_non_negative(pixels);
    }

    #[must_use]
    pub fn overscan(&self) -> f64 {
        self.overscan
    }

    #[must_use]
    pub fn content_extent(&self) -> f64 {
        self.prefix_sum(self.items.len())
    }

    #[must_use]
    pub fn max_offset(&self) -> f64 {
        scroll_range(self.content_extent(), self.viewport)
    }

    #[must_use]
    pub fn offset(&self) -> f64 {
        self.offset
    }

    pub fn set_offset(&mut self, offset: f64) {
        self.offset = finite_non_negative(offset).min(self.max_offset());
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.set_offset(self.offset + finite_or_zero(delta));
    }

    /// Replace model order while retaining measurements and the visible anchor by stable
    /// key. Returns [`ReconcileError::DuplicateKey`] without changing the viewport when
    /// `keys` contains duplicates.
    pub fn reconcile<I>(&mut self, keys: I) -> Result<(), ReconcileError>
    where
        I: IntoIterator<Item = K>,
    {
        let keys: Vec<K> = keys.into_iter().collect();
        let mut unique = HashSet::with_capacity(keys.len());
        if keys.iter().any(|key| !unique.insert(key.clone())) {
            return Err(ReconcileError::DuplicateKey);
        }

        let mut anchor = self.capture_anchor();
        // Choose a surviving neighbour before replacing the old order.
        if let Some(anchor) = &mut anchor
            && !unique.contains(&anchor.primary)
            && let Some(index) = self.index_of(&anchor.primary)
        {
            anchor.fallback = self
                .items
                .iter()
                .skip(index.saturating_add(1))
                .find(|item| unique.contains(&item.key))
                .map(|item| AnchorFallback::Successor(item.key.clone()))
                .or_else(|| {
                    self.items
                        .iter()
                        .take(index)
                        .rev()
                        .find(|item| unique.contains(&item.key))
                        .map(|item| AnchorFallback::Predecessor(item.key.clone()))
                });
        }
        let old: HashMap<K, (f64, bool)> = self
            .items
            .drain(..)
            .map(|item| (item.key, (item.height, item.measured)))
            .collect();
        self.items = keys
            .into_iter()
            .map(|key| {
                let (height, measured) = old
                    .get(&key)
                    .copied()
                    .unwrap_or((self.estimated_height, false));
                Item {
                    key,
                    height,
                    measured,
                }
            })
            .collect();
        self.rebuild_index();
        self.rebuild_sums();
        self.restore_anchor(anchor.as_ref());
        Ok(())
    }

    #[must_use]
    pub fn key(&self, index: usize) -> Option<&K> {
        self.items.get(index).map(|item| &item.key)
    }

    #[must_use]
    pub fn index_of(&self, key: &K) -> Option<usize> {
        self.index_by_key.get(key).copied()
    }

    #[must_use]
    pub fn item_height(&self, index: usize) -> Option<f64> {
        self.items.get(index).map(|item| item.height)
    }

    #[must_use]
    pub fn item_top(&self, index: usize) -> Option<f64> {
        (index < self.items.len()).then(|| self.prefix_sum(index))
    }

    /// Top of an item in viewport coordinates (`0` is the viewport's top).
    #[must_use]
    pub fn item_view_top(&self, index: usize) -> Option<f64> {
        self.item_top(index).map(|top| top - self.offset)
    }

    pub fn measure_index(&mut self, index: usize, height: f64) -> bool {
        let next = valid_height(height);
        let Some(item) = self.items.get(index) else {
            return false;
        };
        if item.measured && item.height.to_bits() == next.to_bits() {
            return false;
        }
        let anchor = self.capture_anchor();
        let previous = item.height;
        if let Some(item) = self.items.get_mut(index) {
            item.height = next;
            item.measured = true;
        }
        self.add_sum(index, next - previous);
        self.restore_anchor(anchor.as_ref());
        true
    }

    /// Cache a measured height by stable key.
    pub fn measure(&mut self, key: &K, height: f64) -> bool {
        self.index_of(key)
            .is_some_and(|index| self.measure_index(index, height))
    }

    /// Half-open item range intersecting the viewport plus pixel overscan.
    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        if self.items.is_empty() {
            return 0..0;
        }
        let viewport = held_viewport(self.viewport);
        let start_y = (self.offset - self.overscan).max(0.0);
        let end_y = (self.offset + viewport + self.overscan).min(self.content_extent());
        let start = self.index_at_content_offset(start_y).unwrap_or(0);
        let end = if end_y >= self.content_extent() {
            self.items.len()
        } else {
            self.index_at_content_offset(end_y)
                .map_or(self.items.len(), |index| index.saturating_add(1))
        };
        start..end.max(start)
    }

    /// Resolve a y coordinate relative to the viewport top to an item index.
    #[must_use]
    pub fn hit_test(&self, viewport_y: f64) -> Option<usize> {
        if viewport_y < 0.0 || (self.viewport > 0.0 && viewport_y >= self.viewport) {
            return None;
        }
        self.index_at_content_offset(self.offset + viewport_y)
    }

    pub fn scroll_to_index(&mut self, index: usize, alignment: ScrollAlignment) -> bool {
        let (Some(top), Some(height)) = (self.item_top(index), self.item_height(index)) else {
            return false;
        };
        // The first item is shown with the list's leading edge over it: revealing it brings the
        // list back to its start, not to a gutter short of it.
        let (top, height) = if index == 0 {
            (0.0, top + height)
        } else {
            (top, height)
        };
        let previous = self.offset;
        self.set_offset(alignment.offset_for(top, height, self.offset, self.viewport));
        self.offset.to_bits() != previous.to_bits()
    }

    fn index_at_content_offset(&self, offset: f64) -> Option<usize> {
        if self.items.is_empty() || offset < 0.0 || offset >= self.content_extent() {
            return None;
        }
        let mut lo = 0_usize;
        let mut hi = self.items.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.prefix_sum(mid.saturating_add(1)) <= offset {
                lo = mid.saturating_add(1);
            } else {
                hi = mid;
            }
        }
        (lo < self.items.len()).then_some(lo)
    }

    fn capture_anchor(&self) -> Option<Anchor<K>> {
        let index = self
            .index_at_content_offset(self.offset)
            .or_else(|| self.items.len().checked_sub(1))?;
        let primary = self.items.get(index)?.key.clone();
        let within = (self.offset - self.prefix_sum(index)).max(0.0);
        Some(Anchor {
            primary,
            within,
            fallback: None,
        })
    }

    fn restore_anchor(&mut self, anchor: Option<&Anchor<K>>) {
        let Some(anchor) = anchor else {
            self.clamp_offset();
            return;
        };
        if let Some(index) = self.index_of(&anchor.primary) {
            self.offset = self.prefix_sum(index) + anchor.within;
            self.clamp_offset();
            return;
        }
        match &anchor.fallback {
            Some(AnchorFallback::Successor(key)) => {
                if let Some(index) = self.index_of(key) {
                    self.offset = self.prefix_sum(index);
                }
            }
            Some(AnchorFallback::Predecessor(key)) => {
                if let Some(index) = self.index_of(key) {
                    self.offset = self.prefix_sum(index.saturating_add(1)) - self.viewport;
                }
            }
            None => {}
        }
        self.clamp_offset();
    }

    fn clamp_offset(&mut self) {
        self.offset = finite_non_negative(self.offset).min(self.max_offset());
    }

    fn rebuild_index(&mut self) {
        self.index_by_key.clear();
        self.index_by_key.reserve(self.items.len());
        for (index, item) in self.items.iter().enumerate() {
            self.index_by_key.insert(item.key.clone(), index);
        }
    }

    fn rebuild_sums(&mut self) {
        self.sums.clear();
        self.sums.resize(self.items.len().saturating_add(1), 0.0);
        for index in 0..self.items.len() {
            if let Some(height) = self.items.get(index).map(|item| item.height) {
                self.add_sum(index, height);
            }
        }
    }

    fn add_sum(&mut self, index: usize, delta: f64) {
        let mut slot = index.saturating_add(1);
        while slot < self.sums.len() {
            if let Some(value) = self.sums.get_mut(slot) {
                *value += delta;
            }
            let low_bit = slot & slot.wrapping_neg();
            slot += low_bit;
        }
    }

    fn prefix_sum(&self, end: usize) -> f64 {
        let mut slot = end.min(self.items.len());
        let mut total = 0.0;
        while slot > 0 {
            total += self.sums.get(slot).copied().unwrap_or(0.0);
            slot &= slot - 1;
        }
        total
    }
}

/// Stable scroll anchor captured from a model-resolved sparse viewport.
#[derive(Clone, Debug)]
pub struct SparseAnchor<K> {
    key: K,
    index: usize,
    within: f64,
}

impl<K> SparseAnchor<K> {
    #[must_use]
    pub fn key(&self) -> &K {
        &self.key
    }

    #[must_use]
    pub fn with_key<N>(self, key: N) -> SparseAnchor<N> {
        SparseAnchor {
            key,
            index: self.index,
            within: self.within,
        }
    }
}

/// Virtual geometry for collections whose logical item count is much larger than the set
/// of resident keys.
#[derive(Clone, Debug)]
pub struct SparseVirtualViewport<K> {
    count: usize,
    estimated_height: f64,
    minimum_height: f64,
    viewport: f64,
    offset: f64,
    overscan: f64,
    measurements: HashMap<K, f64>,
    positions: HashMap<K, usize>,
    measured_indices: Vec<usize>,
    prefix_deltas: Vec<f64>,
    height_by_index: HashMap<usize, f64>,
    lead: f64,
    trail: f64,
    /// The row the view reads from, kept through [`Self::forget_measured`]: when it is measured
    /// again, the view stays as far into it as it was read, by its share of the row.
    reread: Option<K>,
}

impl<K> SparseVirtualViewport<K>
where
    K: Clone + Eq + Hash,
{
    #[must_use]
    pub fn new(estimated_height: f64) -> Self {
        Self {
            count: 0,
            estimated_height: valid_height(estimated_height),
            minimum_height: 1.0,
            viewport: 0.0,
            offset: 0.0,
            overscan: 0.0,
            measurements: HashMap::new(),
            positions: HashMap::new(),
            measured_indices: Vec::new(),
            prefix_deltas: vec![0.0],
            height_by_index: HashMap::new(),
            lead: 0.0,
            trail: 0.0,
            reread: None,
        }
    }

    /// Leave `lead` above the first item and `trail` below the last, as a page's padding
    /// is: the content's, scrolled with the items, and hitting none.
    pub fn set_edges(&mut self, lead: f64, trail: f64) -> bool {
        let (lead, trail) = (finite_non_negative(lead), finite_non_negative(trail));
        if lead.to_bits() == self.lead.to_bits() && trail.to_bits() == self.trail.to_bits() {
            return false;
        }
        let anchor = (self.offset > self.lead)
            .then(|| self.capture_numeric_anchor())
            .flatten();
        self.lead = lead;
        self.trail = trail;
        self.restore_numeric_anchor(anchor);
        true
    }

    /// The space above the first item and below the last.
    #[must_use]
    pub const fn edges(&self) -> (f64, f64) {
        (self.lead, self.trail)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.count
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    #[must_use]
    pub fn resident_measurements(&self) -> usize {
        self.measurements.len()
    }

    #[must_use]
    pub fn estimated_height(&self) -> f64 {
        self.effective_estimated_height()
    }

    pub fn set_estimated_height(&mut self, height: f64) {
        let next = valid_height(height);
        if next.to_bits() == self.estimated_height.to_bits() {
            return;
        }
        let anchor = self.capture_numeric_anchor();
        self.estimated_height = next;
        self.rebuild_prefix();
        self.restore_numeric_anchor(anchor);
    }

    /// Set a geometry floor without discarding authored estimates or stable measured
    /// heights.
    pub fn set_minimum_height(&mut self, height: f64) {
        let next = valid_height(height);
        if next.to_bits() == self.minimum_height.to_bits() {
            return;
        }
        let anchor = self.capture_numeric_anchor();
        self.minimum_height = next;
        self.rebuild_prefix();
        self.restore_numeric_anchor(anchor);
    }

    #[must_use]
    pub fn minimum_height(&self) -> f64 {
        self.minimum_height
    }

    /// The rows measured, each by its key and the index it was measured at.
    pub fn measured(&self) -> impl Iterator<Item = (&K, usize)> {
        self.positions.iter().map(|(key, index)| (key, *index))
    }

    /// Forget the measured heights `forget` names, never a row folded away: what holds them laid
    /// them at a height that no longer stands (a floor it held them up to and has lowered), and
    /// measures each again where it lays it out next. The row the view reads from keeps its
    /// height until then, so nothing moves now, and when it is measured again the view stays as
    /// far into it as it was read, by its share of the row.
    pub fn forget_measured(&mut self, forget: impl Fn(&K) -> bool) {
        let anchor = self.capture_numeric_anchor();
        let read = anchor.and_then(|(index, _)| {
            self.positions
                .iter()
                .find(|(_, at)| **at == index)
                .map(|(key, _)| key.clone())
        });
        let positions = &mut self.positions;
        let mut reread = None;
        self.measurements.retain(|key, height| {
            if *height <= 0.0 || !forget(key) {
                return true;
            }
            if read.as_ref() == Some(key) {
                reread = Some(key.clone());
                return true;
            }
            positions.remove(key);
            false
        });
        self.reread = reread;
        self.rebuild_prefix();
        self.restore_numeric_anchor(anchor);
    }

    /// Whether a row kept by [`Self::forget_measured`] waits to be measured again.
    #[cfg(test)]
    fn reread_pending(&self) -> bool {
        self.reread.is_some()
    }

    fn effective_estimated_height(&self) -> f64 {
        self.estimated_height.max(self.minimum_height)
    }

    pub fn set_viewport(&mut self, height: f64) {
        self.viewport = finite_non_negative(height);
        self.clamp_offset();
    }

    #[must_use]
    pub fn viewport(&self) -> f64 {
        self.viewport
    }

    pub fn set_overscan(&mut self, pixels: f64) {
        self.overscan = finite_non_negative(pixels);
    }

    #[must_use]
    pub fn overscan(&self) -> f64 {
        self.overscan
    }

    #[must_use]
    pub fn offset(&self) -> f64 {
        self.offset
    }

    pub fn set_offset(&mut self, offset: f64) {
        self.offset = finite_non_negative(offset).min(self.max_offset());
    }

    pub fn scroll_by(&mut self, delta: f64) {
        self.set_offset(self.offset + finite_or_zero(delta));
    }

    #[must_use]
    pub fn content_extent(&self) -> f64 {
        self.lead
            + f64_of_usize(self.count) * self.effective_estimated_height()
            + self.prefix_deltas.last().copied().unwrap_or(0.0)
            + self.trail
    }

    #[must_use]
    pub fn max_offset(&self) -> f64 {
        scroll_range(self.content_extent(), self.viewport)
    }

    /// Capture the first visible stable key before a model mutation.
    ///
    /// A viewport at its start captures nothing: rows that arrive above it are what the top
    /// shows now, and following the row that was first would scroll the view down from the
    /// start the person opened it at (a list reading a collection whose older parts arrive
    /// after the newest).
    pub fn capture_anchor<F>(&self, mut key_at: F) -> Option<SparseAnchor<K>>
    where
        F: FnMut(usize) -> Option<K>,
    {
        if self.offset <= self.lead {
            return None;
        }
        let index = self
            .index_at_content_offset(self.offset)
            .or_else(|| self.count.checked_sub(1))?;
        let key = key_at(index)?;
        Some(SparseAnchor {
            key,
            index,
            within: self.offset - self.item_top(index)?,
        })
    }

    /// Reconcile a new logical count. `index_of` is called only for resident measured
    /// keys and the captured anchor, never for every logical row.
    pub fn reconcile<F>(&mut self, count: usize, mut index_of: F, anchor: Option<&SparseAnchor<K>>)
    where
        F: FnMut(&K) -> Option<usize>,
    {
        self.count = count;
        self.positions.clear();
        self.measurements.retain(|key, _| {
            let Some(index) = index_of(key).filter(|index| *index < count) else {
                return false;
            };
            self.positions.insert(key.clone(), index);
            true
        });
        // A row kept to be measured again that the model no longer holds is not read again.
        if self
            .reread
            .as_ref()
            .is_some_and(|key| !self.positions.contains_key(key))
        {
            self.reread = None;
        }
        self.rebuild_prefix();

        if let Some(anchor) = anchor {
            let stable_index = index_of(&anchor.key).filter(|index| *index < count);
            let index =
                stable_index.or_else(|| count.checked_sub(1).map(|last| anchor.index.min(last)));
            if let Some(index) = index {
                self.offset = self.item_top(index).unwrap_or(0.0)
                    + if stable_index == Some(index) {
                        anchor.within
                    } else {
                        0.0
                    };
            }
        }
        self.clamp_offset();
    }

    /// Whether `key` has a measured height: a row that has been laid out, as against one
    /// that stands at the estimate.
    #[must_use]
    pub fn is_measured(&self, key: &K) -> bool {
        self.measurements.contains_key(key)
    }

    /// Store a measured height for the stable key currently at `index`.
    pub fn measure(&mut self, index: usize, key: K, height: f64) -> bool {
        self.measure_all([(index, key, height)])
    }

    /// Store the heights a layout pass measured, each for the stable key at its index, and place
    /// the items after them once: a pass that measures a screenful of rows costs one walk of the
    /// heights kept, not one for each row, however far down a long collection it stands.
    pub fn measure_all(&mut self, rows: impl IntoIterator<Item = (usize, K, f64)>) -> bool {
        let mut anchor = self.capture_numeric_anchor();
        let mut changed = false;
        for (index, key, height) in rows {
            if index >= self.count {
                continue;
            }
            let next = valid_height(height);
            let reread = self.reread.as_ref() == Some(&key);
            if reread {
                self.reread = None;
            }
            if self
                .measurements
                .get(&key)
                .is_some_and(|old| old.to_bits() == next.to_bits())
                && self.positions.get(&key) == Some(&index)
            {
                continue;
            }
            if reread
                && let Some((at, within)) = anchor.as_mut()
                && *at == index
                && let Some(old) = self.measurements.get(&key).copied()
                && old > 0.0
                && (0.0..=old).contains(within)
            {
                *within *= next / old;
            }
            self.measurements.insert(key.clone(), next);
            self.positions.insert(key, index);
            changed = true;
        }
        if changed {
            self.rebuild_prefix();
            self.restore_numeric_anchor(anchor);
        }
        changed
    }

    /// Cache a row folded away as taking up nothing at all: a closed group's rows stand on
    /// the same offset, under their heading's band.
    pub fn collapse(&mut self, index: usize, key: K) -> bool {
        if index >= self.count {
            return false;
        }
        if self.measurements.get(&key) == Some(&0.0) && self.positions.get(&key) == Some(&index) {
            return false;
        }
        let anchor = self.capture_numeric_anchor();
        self.measurements.insert(key.clone(), 0.0);
        self.positions.insert(key, index);
        self.rebuild_prefix();
        self.restore_numeric_anchor(anchor);
        true
    }

    /// Forget a row's folded-away measurement: it takes its measured size again, as a
    /// row that was never folded does.
    pub fn expand(&mut self, index: usize, key: &K) -> bool {
        if index >= self.count
            || self
                .measurements
                .get(key)
                .is_none_or(|height| *height != 0.0)
        {
            return false;
        }
        let anchor = self.capture_numeric_anchor();
        self.measurements.remove(key);
        self.positions.remove(key);
        self.rebuild_prefix();
        self.restore_numeric_anchor(anchor);
        true
    }

    /// Move a resident measurement to a replacement stable key without changing its
    /// logical position.
    pub fn remap_key(&mut self, old: &K, new: K) -> bool {
        if old == &new {
            return false;
        }
        let measurement = self.measurements.remove(old);
        let position = self.positions.remove(old);
        if self.reread.as_ref() == Some(old) {
            self.reread = Some(new.clone());
        }
        let changed = measurement.is_some() || position.is_some();
        if let Some(height) = measurement {
            self.measurements.insert(new.clone(), height);
        }
        if let Some(index) = position {
            self.positions.insert(new, index);
        }
        if changed {
            self.rebuild_prefix();
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn item_height(&self, index: usize) -> Option<f64> {
        (index < self.count).then(|| {
            self.height_by_index
                .get(&index)
                .copied()
                .unwrap_or_else(|| self.effective_estimated_height())
        })
    }

    #[must_use]
    pub fn item_top(&self, index: usize) -> Option<f64> {
        (index < self.count).then(|| {
            self.lead
                + f64_of_usize(index) * self.effective_estimated_height()
                + self.delta_before(index)
        })
    }

    #[must_use]
    pub fn item_view_top(&self, index: usize) -> Option<f64> {
        self.item_top(index).map(|top| top - self.offset)
    }

    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        self.range_around(self.overscan, self.overscan)
    }

    /// Half-open item range intersecting the viewport stretched `above` pixels up and
    /// `below` pixels down.
    #[must_use]
    pub fn range_around(&self, above: f64, below: f64) -> Range<usize> {
        if self.count == 0 {
            return 0..0;
        }
        let viewport = held_viewport(self.viewport);
        self.range_between(
            self.offset - finite_non_negative(above),
            self.offset + viewport + finite_non_negative(below),
        )
    }

    /// Half-open item range reaching into `top..bottom` of the content, wherever the view
    /// stands: the items a scroll view around the whole collection shows of it.
    #[must_use]
    pub fn range_between(&self, top: f64, bottom: f64) -> Range<usize> {
        if self.count == 0 {
            return 0..0;
        }
        let start_y = finite_or_zero(top).max(0.0);
        let end_y = finite_or_zero(bottom).min(self.content_extent());
        // A band wholly above or below the content reaches none of it.
        if finite_or_zero(bottom) < 0.0 {
            return 0..0;
        }
        if start_y >= self.content_extent() {
            return self.count..self.count;
        }
        let start = self.index_at_content_offset(start_y).unwrap_or(0);
        let end = if end_y >= self.content_extent() {
            self.count
        } else {
            self.index_at_content_offset(end_y)
                .map_or(self.count, |index| index.saturating_add(1))
        };
        start..end.max(start)
    }

    #[must_use]
    pub fn hit_test(&self, viewport_y: f64) -> Option<usize> {
        if viewport_y < 0.0 || (self.viewport > 0.0 && viewport_y >= self.viewport) {
            return None;
        }
        let at = self.offset + viewport_y;
        self.index_at_content_offset(at)
            .filter(|index| self.item_top(*index).is_some_and(|top| top <= at))
    }

    pub fn scroll_to_index(&mut self, index: usize, alignment: ScrollAlignment) -> bool {
        let (Some(top), Some(height)) = (self.item_top(index), self.item_height(index)) else {
            return false;
        };
        // The first item is shown with the list's leading edge over it: revealing it brings the
        // list back to its start, not to a gutter short of it.
        let (top, height) = if index == 0 {
            (0.0, top + height)
        } else {
            (top, height)
        };
        let previous = self.offset;
        self.set_offset(alignment.offset_for(top, height, self.offset, self.viewport));
        self.offset.to_bits() != previous.to_bits()
    }

    /// Scroll one page while keeping the focused row's screen position as the navigation
    /// anchor.
    pub fn page_from(&mut self, index: usize, forward: bool) -> Option<(usize, bool)> {
        if self.count == 0 || self.viewport <= 0.0 || index >= self.count {
            return None;
        }
        let anchor_y = self
            .item_view_top(index)?
            .clamp(0.0, (self.viewport - 1.0).max(0.0));
        let previous = self.offset;
        let distance = self.viewport * PAGE_FRACTION * if forward { 1.0 } else { -1.0 };
        self.scroll_by(distance);
        let edge = if forward {
            self.count.saturating_sub(1)
        } else {
            0
        };
        let cut_short = if forward {
            self.offset < previous + distance
        } else {
            self.offset > previous + distance
        };
        let target = if cut_short {
            edge
        } else {
            self.hit_test(anchor_y).unwrap_or(edge)
        };
        Some((target, self.offset.to_bits() != previous.to_bits()))
    }

    fn rebuild_prefix(&mut self) {
        crate::widget::counts::prefix_rebuilt();
        let estimated = self.effective_estimated_height();
        let mut rows: Vec<(usize, f64)> = self
            .measurements
            .iter()
            .filter_map(|(key, height)| {
                self.positions
                    .get(key)
                    .copied()
                    .filter(|index| *index < self.count)
                    .map(|index| (index, *height))
            })
            .collect();
        rows.compact_sort_by_key(|(index, _)| *index);

        self.measured_indices.clear();
        self.prefix_deltas.clear();
        self.prefix_deltas.push(0.0);
        self.height_by_index.clear();
        for (index, authored_height) in rows {
            // A row folded away takes up nothing: the minimum keeps the rows a person can
            // see and press reachable, and a folded row is neither.
            let height = if authored_height <= 0.0 {
                0.0
            } else {
                authored_height.max(self.minimum_height)
            };
            self.measured_indices.push(index);
            self.height_by_index.insert(index, height);
            let previous = self.prefix_deltas.last().copied().unwrap_or(0.0);
            self.prefix_deltas.push(previous + height - estimated);
        }
    }

    fn delta_before(&self, index: usize) -> f64 {
        let position = self
            .measured_indices
            .partition_point(|measured| *measured < index);
        self.prefix_deltas.get(position).copied().unwrap_or(0.0)
    }

    fn index_at_content_offset(&self, offset: f64) -> Option<usize> {
        if self.count == 0 || offset < 0.0 || offset >= self.content_extent() {
            return None;
        }
        let mut lo = 0_usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let bottom = self.item_top(mid)? + self.item_height(mid)?;
            if bottom <= offset {
                lo = mid.saturating_add(1);
            } else {
                hi = mid;
            }
        }
        (lo < self.count).then_some(lo)
    }

    fn capture_numeric_anchor(&self) -> Option<(usize, f64)> {
        let index = self
            .index_at_content_offset(self.offset)
            .or_else(|| self.count.checked_sub(1))?;
        Some((index, self.offset - self.item_top(index)?))
    }

    fn restore_numeric_anchor(&mut self, anchor: Option<(usize, f64)>) {
        if let Some((index, within)) = anchor
            && let Some(top) = self.item_top(index)
        {
            self.offset = top + within;
        }
        self.clamp_offset();
    }

    fn clamp_offset(&mut self) {
        self.offset = finite_non_negative(self.offset).min(self.max_offset());
    }
}

fn valid_height(value: f64) -> f64 {
    if value.is_finite() {
        value.max(1.0)
    } else {
        1.0
    }
}

/// How far rows that come to `extent` scroll in a view `viewport` tall. Rows that end within
/// [`FIT_EPS`](crate::widget::FIT_EPS) of the view fit it, as a scroll view's content does: a box
/// rounded onto the pixel grid ends half a pixel short of rows that stand at their own
/// fractional heights, and a range of that half pixel would take a wheel the view around the
/// list should have, to move nothing a person sees.
fn scroll_range(extent: f64, viewport: f64) -> f64 {
    let over = extent - viewport;
    if over <= crate::widget::FIT_EPS {
        0.0
    } else {
        over
    }
}

fn finite_non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn finite_or_zero(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario, one labelled phase per merged case"
    )]
    fn wheel_and_drag_scrolling_preserve_clicks_and_settle() {
        {
            let start = crate::time::now();
            let mut sampler = KineticSampler::new();
            for step in 0..6_u64 {
                sampler.record(0.0, 10.0, start + Duration::from_millis(step * 16));
            }
            let (vx, vy) = sampler
                .release(start + Duration::from_millis(96))
                .expect("a moving lift flings");
            assert_eq!(vx, 0.0);
            // 60 px over the 96 ms the samples span.
            assert!((vy - 625.0).abs() < 1.0, "{vy}");
            assert_eq!(sampler.release(start + Duration::from_millis(96)), None);
        }

        {
            let start = crate::time::now();
            let mut sampler = KineticSampler::new();
            sampler.record(0.0, 40.0, start);
            assert_eq!(sampler.release(start + Duration::from_millis(150)), None);
        }

        {
            let start = crate::time::now();
            let mut sampler = KineticSampler::new();
            for _ in 0..4 {
                sampler.record(0.0, 20.0, start);
            }
            let (_, vy) = sampler.release(start).expect("fling");
            // Four samples are assumed to span at least 32 ms.
            assert!((vy - 2_500.0).abs() < 1.0, "{vy}");
        }

        {
            use winit::dpi::PhysicalPosition;
            use winit::event::{MouseScrollDelta, TouchPhase};
            let pixel = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
            for reduce_motion in [false, true] {
                let mut momentum = ScrollMomentum::new();
                let _ = momentum.wheel(&pixel(-80.0), TouchPhase::Started, reduce_motion);
                momentum.wheel_applied(80.0, 80.0);
                let _ = momentum.wheel(&pixel(0.0), TouchPhase::Ended, reduce_motion);
                assert!(
                    !momentum.is_active(),
                    "a single movement ends where it landed"
                );
                for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Moved] {
                    let step = momentum.wheel(&pixel(-20.0), phase, reduce_motion);
                    assert_eq!(step, WheelStep::Scroll(20.0));
                    momentum.wheel_applied(20.0, 20.0);
                    assert!(!momentum.is_active(), "pixel deltas track the fingers 1:1");
                }
                let end = momentum.wheel(&pixel(0.0), TouchPhase::Ended, reduce_motion);
                if reduce_motion {
                    assert_eq!(end, WheelStep::Ignored);
                    assert!(!momentum.is_active());
                } else {
                    assert_eq!(end, WheelStep::Fling);
                    assert!(momentum.tick(Duration::from_millis(16)) > 0.0);
                }
            }
        }

        {
            use winit::dpi::PhysicalPosition;
            use winit::event::{MouseScrollDelta, TouchPhase};
            let pixel = |y| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
            let mut momentum = ScrollMomentum::new();
            let _ = momentum.wheel(&pixel(-20.0), TouchPhase::Started, false);
            momentum.wheel_applied(20.0, 20.0);
            let _ = momentum.wheel(&pixel(-20.0), TouchPhase::Moved, false);
            momentum.wheel_applied(20.0, 0.0);
            let end = momentum.wheel(&pixel(0.0), TouchPhase::Ended, false);
            assert_eq!(end, WheelStep::Ignored);
        }

        {
            // On a display of two device pixels per logical pixel, fingers that moved 40
            // device pixels move the content 20 logical ones.
            use winit::dpi::PhysicalPosition;
            use winit::event::{MouseScrollDelta, TouchPhase};
            let mut momentum = ScrollMomentum::new();
            momentum.set_device_scale(2.0);
            let step = momentum.wheel(
                &MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -40.0)),
                TouchPhase::Moved,
                false,
            );
            assert_eq!(step, WheelStep::Scroll(20.0));
        }

        {
            let travel = |hz: u32| {
                let mut momentum = ScrollMomentum::new();
                momentum.fling(3_000.0);
                let frames = hz / 2;
                let step = Duration::from_secs_f64(1.0 / f64::from(hz));
                (0..frames).map(|_| momentum.tick(step)).sum::<f64>()
            };
            let at_60 = travel(60);
            for hz in [24, 90, 120] {
                let other = travel(hz);
                assert!(
                    (other - at_60).abs() < 0.5,
                    "{hz} Hz covers {other:.2} px, 60 Hz {at_60:.2} px"
                );
            }
            let stalled = {
                let mut momentum = ScrollMomentum::new();
                momentum.fling(3_000.0);
                momentum.tick(Duration::from_millis(500))
            };
            assert!(
                (stalled - at_60).abs() < 0.5,
                "a stall is covered, not dropped"
            );
        }

        {
            let mut momentum = ScrollMomentum::new();
            momentum.fling(3_000.0);
            let started = momentum.last_step.expect("a fling starts its clock");
            let frame = started + Duration::from_millis(11);
            let first = momentum.advance(frame);
            let expected = glide_step(3_000.0, 0.011).0;
            assert!((first - expected).abs() <= 0.5, "{first} vs {expected}");
        }

        for scale in [1.0, 1.5, 2.0] {
            let mut exact = ScrollMomentum::new();
            let mut whole = ScrollMomentum::new();
            exact.fling(2_400.0);
            whole.fling(2_400.0);
            whole.set_device_scale(scale);
            let start = whole.last_step.expect("a fling starts its clock");
            let (mut far, mut moved) = (0.0, 0.0);
            for frame in 1..=40 {
                let now = start + Duration::from_micros(16_667 * frame);
                far += exact.tick(Duration::from_micros(16_667));
                let step = whole.advance(now);
                let device = step * scale;
                assert!(
                    (device - device.round()).abs() < 1e-9,
                    "frame {frame} at {scale}x moves {device} device pixels"
                );
                moved += step;
                assert!(
                    (far - moved).abs() <= 0.5 / scale + 1e-9,
                    "never more than half a pixel behind"
                );
            }
        }

        {
            let mut momentum = ScrollMomentum::new();
            assert_eq!(momentum.push(60.0), 60.0);
            let first = momentum.tick(Duration::from_millis(16));
            momentum.push(60.0);
            let accelerated = momentum.tick(Duration::from_millis(16));
            assert!(accelerated > first);

            for _ in 0..200 {
                momentum.tick(Duration::from_millis(16));
            }
            assert!(!momentum.is_active());
            assert_eq!(momentum.tick(Duration::from_millis(16)), 0.0);
        }

        {
            let start = crate::time::now();
            let mut drag = DragScroller::new();
            drag.begin(100.0, 250.0, start);
            assert_eq!(
                drag.update(102.0, start + Duration::from_millis(10)),
                None,
                "sub-threshold movement remains a click"
            );
            let update = drag
                .update(110.0, start + Duration::from_millis(20))
                .expect("crossing the threshold starts panning");
            assert!(update.began);
            assert_eq!(update.target_offset, 240.0);
            let update = drag
                .update(120.0, start + Duration::from_millis(30))
                .expect("active panning keeps producing offsets");
            assert!(!update.began);
            assert_eq!(update.target_offset, 230.0);
            let finish = drag
                .finish(start + Duration::from_millis(30))
                .expect("tracked gesture finishes once");
            assert!(finish.dragged);
            assert!(
                finish.velocity < 0.0,
                "dragging down flings content toward smaller offsets"
            );
            assert!(drag.finish(start + Duration::from_millis(30)).is_none());
        }

        {
            let now = crate::time::now();
            let mut drag = DragScroller::new();
            drag.begin(20.0, 80.0, now);
            drag.update(22.0, now + Duration::from_millis(16));
            assert_eq!(
                drag.finish(now + Duration::from_millis(16)),
                Some(DragScrollFinish {
                    dragged: false,
                    velocity: 0.0,
                })
            );
        }

        {
            let start = crate::time::now();
            let mut drag = DragScroller::new();
            drag.begin(100.0, 100.0, start);
            drag.update(80.0, start + Duration::from_millis(16));
            let finish = drag
                .finish(start + Duration::from_millis(200))
                .expect("gesture finishes");
            assert!(finish.dragged);
            assert_eq!(finish.velocity, 0.0);
        }
    }

    fn viewport() -> VirtualViewport<&'static str> {
        let mut view = VirtualViewport::new(20.0);
        view.reconcile(["a", "b", "c", "d", "e", "f"])
            .expect("unique keys");
        view.set_viewport(40.0);
        view
    }

    tilo_test_env::scenario! {
        /// `VirtualViewport`, the dense one.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_dense_viewport_places_hits_and_anchors_by_key;

        phase dense_placement_hit_testing_and_reveal_use_variable_heights;
        {
            {
                let mut view = viewport();
                assert!(view.measure(&"a", 10.0));
                assert!(view.measure(&"b", 30.0));
                assert!(view.measure(&"c", 50.0));
                view.set_offset(35.0);
                assert_eq!(view.visible_range(), 1..3);
                view.set_overscan(25.0);
                assert_eq!(view.visible_range(), 1..4);
            }

            {
                let mut view = viewport();
                view.measure(&"a", 10.0);
                view.measure(&"b", 30.0);
                view.measure(&"c", 50.0);
                view.set_offset(15.0);
                assert_eq!(view.item_view_top(1), Some(-5.0));
                assert_eq!(view.hit_test(0.0), Some(1));
                assert_eq!(view.hit_test(24.9), Some(1));
                assert_eq!(view.hit_test(25.0), Some(2));
                assert_eq!(view.hit_test(40.0), None, "bottom edge is outside");
            }

            {
                let mut view = viewport();
                assert!(!view.scroll_to_index(0, ScrollAlignment::Nearest));
                assert!(view.scroll_to_index(3, ScrollAlignment::Nearest));
                assert_eq!(view.offset(), 40.0);
                assert!(!view.scroll_to_index(2, ScrollAlignment::Nearest));
            }

            {
                let mut view = viewport();
                view.measure(&"a", 120.0);
                assert!(!view.scroll_to_index(0, ScrollAlignment::Nearest));
                view.set_offset(40.0);
                assert!(!view.scroll_to_index(0, ScrollAlignment::Nearest));
                assert_eq!(view.offset(), 40.0);
            }

            {
                let mut view = VirtualViewport::new(24.0);
                view.reconcile(0_u64..1_000_000).expect("unique keys");
                view.set_viewport(720.0);
                view.set_overscan(48.0);
                view.set_offset(view.max_offset() / 2.0);
                let range = view.visible_range();
                assert!(
                    range.len() <= 35,
                    "only viewport + overscan rows: {range:?}"
                );
                assert_eq!(view.content_extent(), 24_000_000.0);
            }
        }

        phase dense_anchor_and_measurements_follow_keys_through_edits;
        {
            {
                let mut view = viewport();
                view.set_offset(45.0); // c, five pixels below its top
                view.reconcile(["new-1", "new-2", "a", "b", "c", "d", "e", "f"])
                    .expect("unique keys");
                assert_eq!(view.key(view.hit_test(0.0).expect("top item")), Some(&"c"));
                let top = view
                    .item_view_top(view.index_of(&"c").expect("c"))
                    .expect("c geometry");
                assert!((top + 5.0).abs() < 0.001);
            }

            {
                let mut view = viewport();
                view.set_offset(45.0); // c at -5
                let before = view.item_view_top(view.index_of(&"c").expect("c"));
                view.measure(&"a", 80.0);
                let after = view.item_view_top(view.index_of(&"c").expect("c"));
                assert_eq!(before, after);
            }

            {
                let mut view = viewport();
                view.measure(&"b", 77.0);
                view.reconcile(["f", "b", "a", "c", "d", "e"])
                    .expect("unique keys");
                assert_eq!(
                    view.item_height(view.index_of(&"b").expect("b")),
                    Some(77.0)
                );
            }

            {
                let mut view = viewport();
                view.set_offset(45.0); // c
                view.reconcile(["a", "b", "d", "e", "f"])
                    .expect("unique keys");
                assert_eq!(view.key(view.hit_test(0.0).expect("top item")), Some(&"d"));
                assert_eq!(
                    view.item_view_top(view.index_of(&"d").expect("d")),
                    Some(0.0)
                );
            }

            {
                let mut view = viewport();
                let before = view.content_extent();
                assert_eq!(
                    view.reconcile(["a", "a"]),
                    Err(ReconcileError::DuplicateKey)
                );
                assert_eq!(view.len(), 6);
                assert_eq!(view.content_extent(), before);
            }
        }
    }

    tilo_test_env::scenario! {
        /// `SparseVirtualViewport`.
        /// Each phase was a test of its own and builds its own fixture.
        fn a_sparse_viewport_pages_hits_and_anchors_by_key;

        phase sparse_viewport_pages_places_and_hits_at_huge_row_counts;
        {
            {
                let mut view = SparseVirtualViewport::<u64>::new(24.0);
                view.reconcile(100_000_000, |_| None, None);
                view.set_viewport(720.0);
                view.set_overscan(48.0);
                view.set_offset(view.max_offset() / 2.0);

                assert_eq!(view.len(), 100_000_000);
                assert_eq!(view.resident_measurements(), 0);
                assert!(view.visible_range().len() <= 35);
                assert_eq!(view.content_extent(), 2_400_000_000.0);
            }

            {
                let mut view = SparseVirtualViewport::<u64>::new(24.0);
                view.reconcile(100_000_000, |_| None, None);
                view.set_viewport(720.0);
                let current = 50_000_000;
                view.set_offset(view.item_top(current).expect("middle row"));

                let (next, moved) = view.page_from(current, true).expect("page down");
                assert!(moved);
                assert_eq!(next, current + 27);
                assert_eq!(view.resident_measurements(), 0);

                let (previous, moved) = view.page_from(next, false).expect("page up");
                assert!(moved);
                assert_eq!(previous, current);
                assert_eq!(view.resident_measurements(), 0);
            }

            {
                let mut view = SparseVirtualViewport::<u64>::new(24.0);
                view.reconcile(5, |_| None, None);
                view.set_viewport(720.0);
                assert_eq!(view.page_from(0, true), Some((4, false)));
                assert_eq!(view.page_from(4, false), Some((0, false)));

                view.reconcile(100, |_| None, None);
                view.set_viewport(240.0);
                view.set_offset(view.max_offset() - 12.0);
                let top = view.hit_test(0.0).expect("a row at the top");
                let (next, moved) = view.page_from(top, true).expect("page down");
                assert!(moved);
                assert_eq!(next, 99, "the last page's last row");
                let (back, moved) = view.page_from(next, false).expect("page up");
                assert!(moved, "a full page back up still scrolls");
                assert_ne!(
                    back, 0,
                    "and keeps its place rather than leaping to the top"
                );
            }

            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(6, |_| None::<usize>, None);
                view.set_viewport(40.0);
                assert!(view.measure(0, "a", 10.0));
                assert!(view.measure(1, "b", 30.0));
                assert!(view.measure(2, "c", 50.0));
                view.set_offset(15.0);

                assert_eq!(view.item_view_top(1), Some(-5.0));
                assert_eq!(view.hit_test(0.0), Some(1));
                assert_eq!(view.hit_test(24.9), Some(1));
                assert_eq!(view.hit_test(25.0), Some(2));
            }

            {
                let mut view = SparseVirtualViewport::<usize>::new(20.0);
                view.reconcile(10, |_| None, None);
                view.set_viewport(50.0);
                assert!(view.set_edges(12.0, 8.0));
                assert!(!view.set_edges(12.0, 8.0));
                assert_eq!(view.item_top(0), Some(12.0));
                assert_eq!(view.content_extent(), 12.0 + 200.0 + 8.0);
                assert_eq!(view.hit_test(5.0), None, "the lead is no item's");
                assert_eq!(view.hit_test(12.0), Some(0));
                view.set_offset(view.max_offset());
                assert_eq!(view.item_view_top(9), Some(50.0 - 8.0 - 20.0));
                assert_eq!(view.hit_test(45.0), None, "nor is the trail");

                view.set_offset(100.0);
                let before = view.item_view_top(5);
                assert!(view.set_edges(20.0, 8.0));
                assert_eq!(view.item_view_top(5), before);

                view.set_offset(0.0);
                assert!(view.set_edges(30.0, 8.0));
                assert_eq!(view.offset(), 0.0);
                assert_eq!(view.item_view_top(0), Some(30.0));
            }

            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(3, |_| None::<usize>, None);
                assert!(view.measure(1, "custom", 12.0));

                view.set_minimum_height(48.0);
                assert_eq!(view.estimated_height(), 48.0);
                assert_eq!(view.item_height(0), Some(48.0));
                assert_eq!(view.item_height(1), Some(48.0));
                assert_eq!(view.content_extent(), 144.0);

                view.set_minimum_height(1.0);
                assert_eq!(view.estimated_height(), 20.0);
                assert_eq!(view.item_height(0), Some(20.0));
                assert_eq!(view.item_height(1), Some(12.0));
                assert_eq!(view.content_extent(), 52.0);

                assert!(view.collapse(2, "folded"));
                assert!(view.measure(0, "kept", 30.0));
                view.forget_measured(|key| *key != "kept");
                assert_eq!(view.item_height(0), Some(30.0), "a row it keeps stays measured");
                assert_eq!(view.item_height(1), Some(20.0), "measured again where laid out");
                assert_eq!(view.item_height(2), Some(0.0), "a folded row stays folded");
                assert_eq!(view.content_extent(), 50.0);
            }

            {
                // The row read at the top stays there, as far into it as it was read.
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(100, |_| None::<usize>, None);
                view.set_viewport(100.0);
                for index in 0..100 {
                    view.measure(index, index, 48.0);
                }
                view.set_offset(50.0 * 48.0 + 36.0);
                view.forget_measured(|_| true);
                assert_eq!(view.hit_test(0.0), Some(50), "nothing moves until it is measured");
                assert_eq!(view.item_view_top(50), Some(-36.0));
                assert_eq!(view.item_height(51), Some(20.0), "the rows after it are forgotten");
                view.measure(50, 50, 24.0);
                assert_eq!(view.hit_test(0.0), Some(50));
                assert_eq!(view.item_view_top(50), Some(-18.0), "its share of it read: 36 of 48");
            }

            {
                // A row kept to be read again follows its key when it is renamed, and is let go
                // when the model no longer holds it.
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(100, |key: &usize| Some(*key), None);
                view.set_viewport(100.0);
                for index in 0..100 {
                    view.measure(index, index, 48.0);
                }
                view.set_offset(50.0 * 48.0 + 36.0);
                view.forget_measured(|_| true);
                assert!(view.remap_key(&50, 500));
                view.measure(50, 500, 24.0);
                assert_eq!(view.item_view_top(50), Some(-18.0), "renamed, it is read again");

                view.measure(60, 60, 48.0);
                view.set_offset(view.item_top(60).expect("the row") + 30.0);
                view.forget_measured(|_| true);
                assert_eq!(view.hit_test(0.0), Some(60));
                // The model drops the row: the one that takes its place is a row of its own.
                view.reconcile(99, |key| (*key < 60).then_some(*key), None);
                view.measure(60, 61, 48.0);
                assert!(!view.reread_pending(), "a row the model let go is not read again");
            }

            {
                // A view at its top, over its lead, stays there.
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(10, |_| None::<usize>, None);
                view.set_viewport(100.0);
                assert!(view.set_edges(12.0, 8.0));
                for index in 0..10 {
                    view.measure(index, index, 48.0);
                }
                view.forget_measured(|_| true);
                view.measure(0, 0, 24.0);
                assert_eq!(view.offset(), 0.0);
                assert_eq!(view.item_view_top(0), Some(12.0));
            }
        }

        phase sparse_anchor_and_measurements_follow_keys_through_edits;
        {
            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(100, |_| None::<usize>, None);
                view.set_viewport(40.0);
                view.set_offset(50.0 * 20.0 + 5.0);
                let anchor = view.capture_anchor(|index| u64::try_from(index).ok());
                let before = view.item_view_top(50);

                view.reconcile(
                    110,
                    |key| usize::try_from(*key).ok().map(|index| index + 10),
                    anchor.as_ref(),
                );

                assert_eq!(view.item_view_top(60), before);
            }

            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(10, |_| None::<usize>, None);
                assert!(view.measure(3, "measured", 73.0));
                view.reconcile(10, |key| (*key == "measured").then_some(7), None);

                assert_eq!(view.item_height(3), Some(20.0));
                assert_eq!(view.item_height(7), Some(73.0));
                assert_eq!(view.resident_measurements(), 1);
            }

            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(10, |_| None::<usize>, None);
                assert!(view.measure(3, "loading", 73.0));
                assert!(view.remap_key(&"loading", "loaded"));
                view.reconcile(10, |key| (*key == "loaded").then_some(3), None);

                assert_eq!(view.item_height(3), Some(73.0));
                assert_eq!(view.resident_measurements(), 1);
                assert!(!view.remap_key(&"missing", "unused"));
            }

            {
                // Rows that end half a pixel past the box they are laid in fit it: there is
                // nothing to scroll to.
                let mut view = SparseVirtualViewport::<u64>::new(20.5);
                view.reconcile(3, |_| None, None);
                view.set_viewport(61.0);
                assert_eq!(view.max_offset(), 0.0, "half a pixel over fits");
                view.set_offset(0.5);
                assert_eq!(view.offset(), 0.0, "and the view stays at its start");
                view.set_viewport(60.75);
                assert_eq!(view.max_offset(), 0.75, "more than half a pixel over scrolls it all");
            }

            {
                // At its start a viewport captures no anchor: rows that arrive above it are
                // what the top shows now, and following the row that was first would scroll
                // the view down from the start it was opened at.
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(100, |_| None::<usize>, None);
                view.set_viewport(40.0);
                assert!(
                    view.capture_anchor(|index| u64::try_from(index).ok())
                        .is_none(),
                    "the start keeps no anchor"
                );
                view.set_edges(12.0, 0.0);
                view.set_offset(6.0);
                assert!(
                    view.capture_anchor(|index| u64::try_from(index).ok())
                        .is_none(),
                    "nor does a scroll into the lead above the first row"
                );
                view.set_offset(32.0);
                let anchor = view
                    .capture_anchor(|index| u64::try_from(index).ok())
                    .expect("scrolled away from the start, the first row is kept");
                view.reconcile(
                    120,
                    |key| usize::try_from(*key).ok().map(|index| index + 20),
                    Some(&anchor),
                );
                assert_eq!(view.item_view_top(21), Some(0.0), "the kept row stays put");
            }

            {
                let mut view = SparseVirtualViewport::new(20.0);
                view.reconcile(100, |_| None::<usize>, None);
                view.set_viewport(40.0);
                view.set_offset(50.0 * 20.0 + 5.0);
                let anchor = view.capture_anchor(|index| u64::try_from(index).ok());

                view.reconcile(99, |_| None, anchor.as_ref());

                assert_eq!(view.hit_test(0.0), Some(50));
                assert_eq!(view.item_view_top(50), Some(0.0));
            }
        }
    }
}
