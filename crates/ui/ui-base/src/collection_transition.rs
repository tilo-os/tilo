//! The rows of a collection on their way after a structural change. Owners note only their shown
//! rows: survivors move from where they stood, arrivals fade in, and (for an owner that paints them)
//! the rows the change took away fade out where they stood. A row's place is a top (`f64`, a list's
//! rows) or a point (`Vec2`, the parts of a row or a grid).
//!
//! [`ListModelChange`] is that structural change, as a row model reports it to the widget showing
//! it.

use crate::motion::Animatable;
use crate::time::Instant;
use crate::tokens::{EffectiveMotion, MotionSource};

/// A structural change to a row model, against the rows the change before it left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListModelChange<K> {
    RowsInserted {
        index: usize,
        count: usize,
    },
    RowsRemoved {
        index: usize,
        count: usize,
    },
    /// `to` is the first destination index in the post-move order.
    RowsMoved {
        from: usize,
        to: usize,
        count: usize,
    },
    RowsChanged {
        keys: Vec<K>,
    },
    Reset,
}

fn zero<P: Animatable>() -> P {
    P::from_channels([0.0; 4])
}

/// `a - b`, channel by channel.
fn minus<P: Animatable>(a: P, b: P) -> P {
    let (a, b) = (a.to_channels(), b.to_channels());
    P::from_channels(std::array::from_fn(|at| a[at] - b[at]))
}

/// `a + b`, channel by channel.
fn plus<P: Animatable>(a: P, b: P) -> P {
    let (a, b) = (a.to_channels(), b.to_channels());
    P::from_channels(std::array::from_fn(|at| a[at] + b[at]))
}

/// Whether a row moved by `by` moved at all: more than half a pixel on some axis.
fn moved<P: Animatable>(by: P) -> bool {
    by.to_channels().iter().any(|channel| channel.abs() > 0.5)
}

/// A row on its way after a change the person made (`motion::ListChange`): moving from where it stood
/// to its new place, or fading in where it arrived.
#[derive(Clone, Copy, Debug)]
pub struct RowMotion<P: Animatable = f64> {
    /// How far from its laid-out place it is drawn (for a top: below it, negative above).
    offset: crate::motion::MotionValue<P>,
    /// Its opacity.
    fade: crate::motion::MotionValue<f64>,
}

impl<P: Animatable> RowMotion<P> {
    fn rest() -> Self {
        Self {
            offset: crate::motion::MotionValue::new(zero()).with_tolerance(0.25),
            fade: crate::motion::MotionValue::new(1.0),
        }
    }

    /// How far from its laid-out place it is drawn at `now`.
    #[must_use]
    pub fn offset(&self, now: Instant) -> P {
        self.offset.get(now)
    }

    /// Its opacity at `now`.
    #[must_use]
    pub fn opacity(&self, now: Instant) -> f32 {
        crate::motion::unit_opacity(self.fade.get(now))
    }

    #[must_use]
    pub fn is_moving(&self, now: Instant) -> bool {
        self.offset.is_moving(now) || self.fade.is_moving(now)
    }

    fn settles_at(&self) -> Option<Instant> {
        self.offset.settles_at().max(self.fade.settles_at())
    }
}

/// Where the shown rows stood just before a structural change the person made, by key, for the next
/// frame to move them from.
struct PendingRows<K, P> {
    before: Vec<(K, P)>,
    arrivals_fade: bool,
    source: MotionSource,
}

/// The rows of a virtualized list or table on their way after a change the person just made
/// (`motion::ListChange`): the owner notes where its shown rows stand before the change
/// ([`Self::capture`]), and the next frame moves the survivors from there to where they are laid out
/// now and fades arrivals in ([`Self::start`]).
pub struct RowMotions<K, P: Animatable = f64> {
    rows: std::collections::HashMap<K, RowMotion<P>>,
    pending: Option<PendingRows<K, P>>,
    /// Rows the change took out of the shown ones, fading out where they stood, for an owner that
    /// paints them ([`Self::fading_out_leavers`]).
    leaving: Option<Vec<LeavingRow<K, P>>>,
}

struct LeavingRow<K, P> {
    key: K,
    top: P,
    fade: crate::motion::MotionValue<f64>,
}

impl<K, P: Animatable> Default for RowMotions<K, P> {
    fn default() -> Self {
        Self {
            rows: std::collections::HashMap::new(),
            pending: None,
            leaving: None,
        }
    }
}

impl<K: Clone + Eq + std::hash::Hash, P: Animatable> RowMotions<K, P> {
    /// Rows a change takes out of the shown ones fade out where they stood ([`Self::leaving`]): an
    /// owner that keeps what they showed paints them, as a tree does the rows a collapse folds away.
    #[must_use]
    pub fn fading_out_leavers(mut self) -> Self {
        self.leaving = Some(Vec::new());
        self
    }

    /// The input a change happening at `now` moves for: the person's pointer or finger, a few hundred
    /// milliseconds ago.
    #[must_use]
    pub fn caused_by_hand(now: Instant, reduce_motion: bool) -> Option<MotionSource> {
        if reduce_motion {
            return None;
        }
        crate::motion::recent_input(now).filter(|source| !source.lands_at_once())
    }

    /// Before a structural change: note where the shown rows stand (`before`, each row's place).
    pub fn capture(
        &mut self,
        before: impl IntoIterator<Item = (K, P)>,
        arrivals_fade: bool,
        source: Option<MotionSource>,
    ) {
        let Some(source) = source else {
            self.pending = None;
            return;
        };
        if let Some(pending) = self.pending.as_mut() {
            pending.arrivals_fade |= arrivals_fade;
            return;
        }
        self.pending = Some(PendingRows {
            before: before.into_iter().collect(),
            arrivals_fade,
            source,
        });
    }

    /// Forget a change noted but not started: it takes effect at once.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Whether a change waits for the next frame to start moving.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Start the motion of a change noted before this frame, for the rows
    /// shown now (`shown`, each row's laid-out place), and forget rows that
    /// have arrived. A row already moving continues from where it is drawn.
    /// Asks the frame pump for frames until the last one rests.
    pub fn start(
        &mut self,
        shown: impl IntoIterator<Item = (K, P)>,
        motion: EffectiveMotion,
        now: Instant,
    ) {
        self.start_with_growth(shown, motion, now, |_| false);
    }

    /// As in [`Self::start`], but rows whose artwork grows into the gap
    /// follow their neighbours' movement on the same spring, in both directions.
    pub fn start_with_growth(
        &mut self,
        shown: impl IntoIterator<Item = (K, P)>,
        motion: EffectiveMotion,
        now: Instant,
        grows: impl Fn(&K) -> bool,
    ) {
        use crate::motion::{Direction, ListChange};
        if let Some(change) = self.pending.take() {
            let shift = ListChange::MOVE.timing(Direction::Enter, motion, change.source);
            let fade = ListChange::FADE.timing(Direction::Enter, motion, change.source);
            let shown: Vec<(K, P)> = shown.into_iter().collect();
            if let Some(leaving) = self.leaving.as_mut() {
                let fade_out = ListChange::FADE.timing(Direction::Exit, motion, change.source);
                let gone = change
                    .before
                    .iter()
                    .filter(|(key, _)| !shown.iter().any(|(now_shown, _)| now_shown == key));
                for (key, top) in gone {
                    // It fades from where and how it was drawn: a row still on its way in or
                    // across leaves from there, never from where it was laid out.
                    let (drawn, from) = self.rows.remove(key).map_or((zero(), 1.0), |row| {
                        (row.offset.get(now), row.fade.get(now))
                    });
                    let mut fade = crate::motion::MotionValue::new(from);
                    fade.set(0.0, if grows(key) { shift } else { fade_out }, now);
                    leaving.retain(|row| row.key != *key);
                    leaving.push(LeavingRow {
                        key: key.clone(),
                        top: plus(*top, drawn),
                        fade,
                    });
                }
            }
            for (key, top) in shown {
                let was = change
                    .before
                    .iter()
                    .find(|(before, _)| *before == key)
                    .map(|(_, was)| *was);
                match was {
                    Some(was) if moved(minus(was, top)) => {
                        let entry = self.rows.entry(key).or_insert_with(RowMotion::rest);
                        let drawn = entry.offset.get(now);
                        entry.offset.snap(plus(drawn, minus(was, top)));
                        entry.offset.set(zero(), shift, now);
                    }
                    None if change.arrivals_fade => {
                        // A row coming back while it fades out comes back from how it is drawn.
                        let mut from = 0.0;
                        if let Some(leaving) = self.leaving.as_mut()
                            && let Some(at) = leaving.iter().position(|row| row.key == key)
                        {
                            from = leaving.remove(at).fade.get(now);
                        }
                        let fade = if grows(&key) { shift } else { fade };
                        let entry = self.rows.entry(key).or_insert_with(RowMotion::rest);
                        entry.offset.snap(zero());
                        entry.fade.snap(from);
                        entry.fade.set(1.0, fade, now);
                    }
                    _ => {}
                }
            }
            if let Some(until) = self.settles_at() {
                crate::motion::want_frames_until(until);
            }
        }
        self.settle(now);
    }

    /// Forget the rows that have arrived and the ones that have faded out.
    pub fn settle(&mut self, now: Instant) {
        self.rows.retain(|_, row| row.is_moving(now));
        if let Some(leaving) = self.leaving.as_mut() {
            leaving.retain(|row| row.fade.is_moving(now));
        }
    }

    /// The rows fading out where they stood at `now`: each one's key, its place before the change and
    /// its opacity.
    pub fn leaving(&self, now: Instant) -> impl Iterator<Item = (&K, P, f32)> {
        self.leaving
            .iter()
            .flatten()
            .filter(move |row| row.fade.is_moving(now))
            .map(move |row| {
                let opacity = crate::motion::unit_opacity(row.fade.get(now));
                (&row.key, row.top, opacity)
            })
    }

    /// Forget every row's motion: they all stand where they are laid out.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.pending = None;
        if let Some(leaving) = self.leaving.as_mut() {
            leaving.clear();
        }
    }

    /// The motion of the row keyed `key`, while it has one.
    #[must_use]
    pub fn get(&self, key: &K) -> Option<&RowMotion<P>> {
        self.rows.get(key)
    }

    /// Where the row keyed `key` is drawn at `now`: how far from its
    /// laid-out place, and its opacity. `(0, 1)` for a row at rest.
    #[must_use]
    pub fn pose(&self, key: &K, now: Instant) -> (P, f32) {
        self.rows
            .get(key)
            .map_or((zero(), 1.0), |row| (row.offset(now), row.opacity(now)))
    }

    /// The rows on their way at `now`: each one's key, how far from its laid-out place it is drawn,
    /// and its opacity.
    pub fn moving(&self, now: Instant) -> impl Iterator<Item = (&K, P, f32)> {
        self.rows
            .iter()
            .filter(move |(_, row)| row.is_moving(now))
            .map(move |(key, row)| (key, row.offset(now), row.opacity(now)))
    }

    /// Whether any row is still moving across at `now`, rather than only fading.
    #[must_use]
    pub fn glides(&self, now: Instant) -> bool {
        self.rows.values().any(|row| row.offset.is_moving(now))
    }

    /// When the last row on its way rests; `None` when none is.
    #[must_use]
    pub fn settles_at(&self) -> Option<Instant> {
        let leaving = self.leaving.iter().flatten();
        (self.rows.values().filter_map(RowMotion::settles_at))
            .chain(leaving.filter_map(|row| row.fade.settles_at()))
            .max()
    }

    /// Whether no row is on its way.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.leaving.iter().flatten().next().is_none()
    }

    /// Whether any row is still moving at `now` (its owner asks for frames).
    #[must_use]
    pub fn is_moving(&self, now: Instant) -> bool {
        self.rows.values().any(|row| row.is_moving(now))
            || self
                .leaving
                .iter()
                .flatten()
                .any(|row| row.fade.is_moving(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Duration;

    fn motion(reduced: bool) -> EffectiveMotion {
        EffectiveMotion::new(crate::tokens::Motion::default(), reduced)
    }

    #[test]
    fn rows_move_arrivals_fade_in_and_leavers_fade_out_unless_motion_is_reduced() {
        let now = crate::time::now();
        let mut rows = RowMotions::<i32>::default().fading_out_leavers();
        rows.capture([(1, 0.0), (2, 20.0)], true, Some(MotionSource::Pointer));
        rows.start([(1, 40.0), (3, 20.0)], motion(false), now);
        let middle = now + Duration::from_millis(40);
        let (offset, opacity) = rows.pose(&1, middle);
        assert!(offset < 0.0 && offset > -40.0, "{offset}");
        assert_eq!(opacity, 1.0);
        let arriving = rows.pose(&3, middle).1;
        assert!(arriving > 0.0 && arriving < 1.0, "{arriving}");
        let leaving = rows.leaving(middle).collect::<Vec<_>>();
        assert_eq!(leaving.len(), 1);
        assert_eq!((*leaving[0].0, leaving[0].1), (2, 20.0));
        assert!(leaving[0].2 > 0.0 && leaving[0].2 < 1.0);
        let done = now + Duration::from_millis(500);
        assert_eq!(rows.pose(&1, done), (0.0, 1.0));
        assert_eq!(rows.leaving(done).count(), 0);
        rows.settle(done);
        assert!(rows.is_empty(), "settled rows are gone");

        let mut reduced = RowMotions::<i32>::default().fading_out_leavers();
        let source = RowMotions::<i32>::caused_by_hand(now, true);
        reduced.capture([(1, 0.0)], true, source);
        reduced.start([(2, 0.0)], motion(true), now);
        assert_eq!(reduced.pose(&2, now), (0.0, 1.0));
        assert_eq!(reduced.leaving(now).count(), 0);
        assert!(!reduced.is_moving(now));
    }
}
