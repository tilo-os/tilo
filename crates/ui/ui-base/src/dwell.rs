//! Transient card dwell timer: counts how long a card has been visible and unheld.

use crate::time::{Duration, Instant};

/// How long a transient card has been up for someone to read, which is
/// what its lifetime counts against. The clock runs only while the card is
/// on screen and nobody holds it (the pointer on it, keyboard focus in it):
/// a card that never fit on screen, or one being read, never runs out under
/// the reader. The shell's notification banners keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dwell {
    spent: Duration,
    since: Option<Instant>,
    first_shown: Option<Instant>,
}

impl Dwell {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            spent: Duration::ZERO,
            since: None,
            first_shown: None,
        }
    }

    #[must_use]
    pub fn spent(&self, now: Instant) -> Duration {
        self.since.map_or(self.spent, |since| {
            self.spent
                .saturating_add(now.saturating_duration_since(since))
        })
    }

    #[must_use]
    pub fn left(&self, lifetime: Duration, now: Instant) -> Duration {
        lifetime.saturating_sub(self.spent(now))
    }

    #[must_use]
    pub fn is_over(&self, lifetime: Duration, now: Instant) -> bool {
        self.left(lifetime, now).is_zero()
    }

    pub fn present(&mut self, now: Instant, on_screen: bool, held: bool) {
        if on_screen {
            self.first_shown.get_or_insert(now);
        }
        match (on_screen && !held, self.since) {
            (true, None) => self.since = Some(now),
            (false, Some(_)) => {
                self.spent = self.spent(now);
                self.since = None;
            }
            _ => {}
        }
    }

    pub fn spend(&mut self, elapsed: Duration) {
        self.spent = self.spent.saturating_add(elapsed);
    }

    /// Leave at least `floor` of a `lifetime` at `now`: a card the person
    /// just let go of gets a moment before it starts to leave, instead of
    /// fading the instant the pointer moves off it.
    pub fn grant(&mut self, lifetime: Duration, now: Instant, floor: Duration) {
        let cap = lifetime.saturating_sub(floor);
        if self.spent(now) > cap {
            self.spent = cap;
            if self.since.is_some() {
                self.since = Some(now);
            }
        }
    }

    #[must_use]
    pub fn ends_at(&self, lifetime: Duration) -> Option<Instant> {
        let since = self.since?;
        since.checked_add(lifetime.saturating_sub(self.spent))
    }

    #[must_use]
    pub fn first_shown(&self) -> Option<Instant> {
        self.first_shown
    }

    #[must_use]
    pub fn is_running(&self) -> bool {
        self.since.is_some()
    }
}
