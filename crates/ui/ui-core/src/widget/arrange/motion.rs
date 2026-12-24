//! How a container's parts move when what it holds changes (`motion::ListChange`): a part the person
//! added fades in while the others slide aside to open its slot, a part taken away fades out where it
//! stood while the others close the gap, and a part moved slides from where it was drawn. The
//! container's [`Feel`] paces it; [`Feel::Still`], a change nobody's hand made (a sync, a shortcut, an
//! agent) and reduced motion land at once.

use vello::Scene;
use vello::kurbo::{Affine, Rect, Vec2};

use tilo_process_services::time::Instant;
use tilo_ui_base::collection_transition::RowMotions;
use tilo_ui_base::draw::DrawEnv;
use tilo_ui_base::motion::{Direction, Feel, ListChange, MotionValue};
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::tokens::{EffectiveMotion, MotionSource};
use tilo_ui_base::{widget::Element, widget::Widget};

/// A part taken out of the container, painted where it stood while it fades out: never hit-tested and
/// not in the accessibility tree, since the container no longer holds it.
struct Leaver {
    key: u64,
    element: Element,
    /// Where it stood, from the container's origin.
    at: Vec2,
    /// A centred or end-aligned container moved as it resized during the fade.
    origin_shift: Vec2,
}

/// What a part looks like at an instant: where it is drawn and how opaque.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnPart {
    /// The part's box as drawn, offset from where it is laid out while it slides.
    pub rect: Rect,
    pub opacity: f32,
    /// Whether the part has left the container and is fading out where it stood.
    pub leaving: bool,
}

// Allocated only while a pointer carries one of the parts. Keep its
// neighbours on the same clock as a committed move.
struct Preview {
    held: u64,
    raised: bool,
    offsets: std::collections::HashMap<u64, MotionValue<Vec2>>,
}

pub(super) struct PartMotions {
    preview: Option<Box<Preview>>,
    feel: Feel,
    rows: RowMotions<u64, Vec2>,
    leavers: Vec<Leaver>,
    /// A change waits for the next layout to start moving.
    pending: bool,
    /// The motion the theme and the person allow, at this container's pace.
    motion: EffectiveMotion,
    /// Each moving part and leaver where this frame drew it, and where the frame before did: what
    /// the next frame repaints.
    painted: Vec<Rect>,
    painted_before: Vec<Rect>,
}

impl Default for PartMotions {
    fn default() -> Self {
        Self {
            preview: None,
            feel: Feel::Standard,
            rows: RowMotions::default().fading_out_leavers(),
            leavers: Vec::new(),
            pending: false,
            motion: EffectiveMotion::default(),
            painted: Vec::new(),
            painted_before: Vec::new(),
        }
    }
}

impl PartMotions {
    pub(super) fn set_feel(&mut self, feel: Feel) {
        self.feel = feel;
    }

    pub(super) const fn feel(&self) -> Feel {
        self.feel
    }

    /// The motion the theme allows (`theme`): what the next change moves with, at this container's
    /// pace.
    pub(super) fn set_motion(&mut self, theme: EffectiveMotion) {
        self.motion = self.feel.over(theme);
        if self.motion.reduced() && !self.at_rest() {
            self.rows.clear();
            self.leavers.clear();
            self.pending = false;
            if let Some(preview) = &mut self.preview {
                for offset in preview.offsets.values_mut() {
                    offset.snap(offset.target());
                }
            }
        }
    }

    pub(super) fn held(&self) -> Option<u64> {
        self.preview.as_ref().map(|p| p.held)
    }

    pub(super) fn raised(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.raised)
    }

    pub(super) fn preview(
        &mut self,
        held: u64,
        raised: bool,
        shifts: impl Iterator<Item = (u64, Vec2)>,
    ) {
        let now = tilo_ui_base::motion::frame_now();
        let timing = ListChange::MOVE.timing(Direction::Enter, self.motion, MotionSource::Gesture);
        let preview = self.preview.get_or_insert_with(|| {
            Box::new(Preview {
                held,
                raised,
                offsets: std::collections::HashMap::new(),
            })
        });
        for (key, shift) in shifts {
            if key != held
                && shift == Vec2::ZERO
                && !preview.offsets.contains_key(&key)
                && self.rows.get(&key).is_none()
            {
                continue;
            }
            let offset = preview
                .offsets
                .entry(key)
                .or_insert_with(|| MotionValue::new(self.rows.pose(&key, now).0));
            if key == held {
                offset.snap(shift);
            } else {
                offset.set(shift, timing, now);
            }
        }
        self.rows.clear();
    }

    // Rebase onto the existing row transition. If the app accepts the
    // drop, the keyed move retargets this same motion on the next layout.
    pub(super) fn release(&mut self) {
        let Some(mut preview) = self.preview.take() else {
            return;
        };
        let now = tilo_ui_base::motion::frame_now();
        self.rows.capture(
            preview.offsets.iter_mut().map(|(&key, offset)| {
                let at = offset.get(now);
                offset.snap(at);
                (key, at)
            }),
            false,
            Some(MotionSource::Gesture),
        );
        self.rows.start(
            preview.offsets.keys().map(|&key| (key, Vec2::ZERO)),
            self.motion,
            now,
        );
    }

    /// Before the parts change: note where each part (`key`, its place from the container's origin)
    /// stands, when the person's hand made the change. The first change of a frame notes them; the
    /// rest of that frame's changes join it.
    pub(super) fn before_change(&mut self, parts: impl Iterator<Item = (u64, Vec2)>) {
        if self.pending {
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        let Some(source) = RowMotions::<u64, Vec2>::caused_by_hand(now, self.motion.reduced())
        else {
            return;
        };
        self.pending = true;
        self.rows.capture(parts, true, Some(source));
    }

    /// A part (`key`, `element`, standing `at` from the container's origin) left with the change being
    /// made: it fades out where it stood when the change moves.
    pub(super) fn leave(&mut self, key: u64, element: Element, at: Vec2) {
        if !self.pending {
            return;
        }
        self.leavers.retain(|leaver| leaver.key != key);
        self.leavers.push(Leaver {
            key,
            element,
            at,
            origin_shift: Vec2::ZERO,
        });
    }

    pub(super) fn pending(&self) -> bool {
        self.pending
    }

    /// After the parts were laid out again: start the motion of the change noted before, from where
    /// each part was drawn to where it is laid out now (`shown`).
    pub(super) fn start(
        &mut self,
        shown: impl Iterator<Item = (u64, Vec2)>,
        before: Rect,
        after: Rect,
        growing: impl Iterator<Item = u64>,
    ) {
        if !std::mem::take(&mut self.pending) {
            return;
        }
        let now = tilo_ui_base::motion::frame_now();
        // Compare both arrangements in the same coordinates. A dock with
        // another preview still has the same centre, but its origin moved.
        // Ignore unrelated travel such as a parent scrolling or moving.
        let shift = Vec2::new(
            anchored_shift(before.x0, before.x1, after.x0, after.x1),
            anchored_shift(before.y0, before.y1, after.y0, after.y1),
        );
        let growing: std::collections::HashSet<_> = growing
            .chain(
                self.leavers
                    .iter()
                    .filter(|p| grows_in_place(&*p.element))
                    .map(|p| p.key),
            )
            .collect();
        self.rows.start_with_growth(
            shown.map(|(key, pos)| (key, pos + shift)),
            self.motion,
            now,
            |key| growing.contains(key),
        );
        for leaver in &mut self.leavers {
            leaver.origin_shift += shift;
        }
        let leaving: Vec<u64> = self.rows.leaving(now).map(|(key, _, _)| *key).collect();
        self.leavers.retain(|leaver| leaving.contains(&leaver.key));
    }

    /// Forget every motion: the parts stand where they are laid out.
    pub(super) fn clear(&mut self) {
        self.preview = None;
        self.rows.clear();
        self.leavers.clear();
        self.pending = false;
    }

    /// Whether anything is on its way at `now`.
    pub(super) fn is_moving(&self, now: Instant) -> bool {
        self.rows.is_moving(now)
            || self
                .preview
                .as_ref()
                .is_some_and(|p| p.offsets.values().any(|o| o.is_moving(now)))
    }

    /// Whether nothing moves or waits to, and the last frame drew nothing moving: the container
    /// draws as laid out.
    pub(super) fn at_rest(&self) -> bool {
        self.preview.is_none()
            && self.painted.is_empty()
            && self.leavers.is_empty()
            && !self.pending
            && self.rows.is_empty()
    }

    /// Whether the next frame draws something other than the last: a part on its way, or one the last
    /// frame drew on its way that now rests.
    pub(super) fn needs_redraw(&self, now: Instant) -> bool {
        (self.preview.is_none() && !self.painted.is_empty()) || self.is_moving(now)
    }

    /// How far from its laid-out place part `key` is drawn at `now`, and its opacity.
    pub(super) fn pose(&self, key: u64, now: Instant) -> (Vec2, f32) {
        if let Some(offset) = self.preview.as_ref().and_then(|p| p.offsets.get(&key)) {
            return (offset.get(now), 1.0);
        }
        self.rows.pose(&key, now)
    }

    /// The parts fading out at `now`: each one's index among the leavers, the place it stood from the
    /// container's origin, and its opacity.
    fn leaving(&self, now: Instant) -> Vec<(usize, Vec2, f32)> {
        self.rows
            .leaving(now)
            .filter_map(|(key, at, opacity)| {
                let index = self.leavers.iter().position(|leaver| leaver.key == *key)?;
                Some((index, at, opacity))
            })
            .collect()
    }

    /// The leavers at `now`, as drawn from a container whose origin is `origin`.
    pub(super) fn drawn_leavers(&self, origin: Vec2, now: Instant) -> Vec<DrawnPart> {
        self.leaving(now)
            .into_iter()
            .filter_map(|(index, at, opacity)| {
                let leaver = self.leavers.get(index)?;
                Some(DrawnPart {
                    rect: leaver_rect(leaver, origin, at),
                    opacity,
                    leaving: true,
                })
            })
            .collect()
    }

    /// Forget what has arrived and faded out.
    pub(super) fn settle(&mut self, now: Instant) {
        self.rows.settle(now);
        if self.leaving(now).is_empty() {
            self.leavers.clear();
        }
    }

    /// Paint the parts fading out, beneath the parts the container holds, from a container whose
    /// origin is `origin`.
    pub(super) fn draw_leavers(
        &mut self,
        origin: Vec2,
        now: Instant,
        scene: &mut Scene,
        transform: Affine,
        text: &mut TextRenderer,
        theme: &Theme,
        env: &DrawEnv<'_>,
    ) {
        let leaving = self.leaving(now);
        for (index, at, opacity) in leaving {
            let Some(leaver) = self.leavers.get_mut(index) else {
                continue;
            };
            let rect = leaver_rect(leaver, origin, at);
            let by = rect.origin() - leaver.element.get_rect().origin();
            self.painted.push(rect);
            draw_posed(
                leaver.element.as_mut(),
                (by, opacity),
                scene,
                transform,
                text,
                theme,
                env,
            );
        }
    }

    /// Note that a part was drawn at `rect`, moving: the next frame repaints it there.
    pub(super) fn painted(&mut self, rect: Rect) {
        self.painted.push(rect);
    }

    /// A frame begins drawing.
    pub(super) fn begin_frame(&mut self) {
        self.painted_before = std::mem::take(&mut self.painted);
    }

    /// Where the last two frames drew the moving parts and the leavers.
    pub(super) fn last_painted(&self) -> impl Iterator<Item = &Rect> {
        self.painted.iter().chain(&self.painted_before)
    }

    /// The pose of every moving part at `now` for damage: each part's key and laid-out box.
    pub(super) fn moving_boxes(
        &self,
        parts: impl Iterator<Item = (u64, Rect)>,
        now: Instant,
    ) -> Vec<Rect> {
        parts
            .filter_map(|(key, rect)| {
                let (by, opacity) = self.pose(key, now);
                (by != Vec2::ZERO || opacity < 1.0).then(|| rect + by)
            })
            .collect()
    }

    pub(super) fn leaver_bounds(&self, origin: Vec2) -> Option<Rect> {
        self.leavers
            .iter()
            .map(|leaver| leaver_rect(leaver, origin, leaver.at))
            .reduce(|whole, rect| whole.union(rect))
    }
}

// Either the midpoint or the far edge stayed fixed, within layout rounding.
fn anchored_shift(start: f64, end: f64, next_start: f64, next_end: f64) -> f64 {
    let shift = next_start - start;
    let far = next_end - end;
    if shift.abs() > 0.5 && (far.abs() <= 0.5 || (shift + far).abs() <= 1.0) {
        shift
    } else {
        0.0
    }
}

/// Where `leaver` is drawn from a container whose origin is `origin`, having stood `at` from it.
fn leaver_rect(leaver: &Leaver, origin: Vec2, at: Vec2) -> Rect {
    let size = leaver.element.get_rect().size();
    Rect::from_origin_size((origin + at - leaver.origin_shift).to_point(), size)
}

pub(super) fn grows_in_place(child: &dyn Widget) -> bool {
    child
        .marks()
        .contains(tilo_ui_base::widget::Marks::GROW_IN_PLACE)
}

/// Draw `child` at `pose`: moved `by` from where it is laid out, at `opacity`.
pub(super) fn draw_posed(
    child: &mut dyn Widget,
    (by, opacity): (Vec2, f32),
    scene: &mut Scene,
    transform: Affine,
    text: &mut TextRenderer,
    theme: &Theme,
    env: &DrawEnv<'_>,
) {
    if opacity <= 0.0 {
        return;
    }
    let drawn = child.paint_bounds() + by;
    if env.should_cull(drawn) {
        return;
    }
    let faded = opacity < 1.0;
    // Let the neighbouring controls clear the slot before its face
    // fills it. Drive both effects from the row fade so even a reversal
    // continues from the painted size, without another clock or layout.
    let grow = faded && !theme.motion().reduced() && grows_in_place(child);
    let progress = opacity;
    let opacity = if grow { progress * progress } else { progress };
    if faded {
        scene.push_layer(
            vello::peniko::Fill::NonZero,
            vello::peniko::BlendMode::default(),
            opacity,
            transform,
            // What a part paints past its box (a shadow, a focus ring) fades with it.
            &drawn.inflate(16.0, 16.0),
        );
    }
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "kurbo Affine composition is floating-point matrix math"
    )]
    let moved = {
        let shifted = transform * Affine::translate(by);
        if grow {
            let scale = 0.04 + 0.96 * f64::from(opacity * progress);
            shifted * Affine::scale_about(scale, child.get_rect().center())
        } else {
            shifted
        }
    };
    tilo_ui_base::widget::draw_child_unculled(child, None, scene, moved, text, theme, env);
    if faded {
        scene.pop_layer();
    }
}
