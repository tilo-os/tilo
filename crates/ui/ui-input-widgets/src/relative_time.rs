//! A moment as people read how long ago it was: `just now`, `2 min ago`, `3 hr ago`,
//! `Yesterday`, `Sun`, `Jun 30`, or ahead, `in 3 min`.

use std::cell::Cell;

use jiff::civil::DateTime;

use tilo_process_services::time::{Duration, Instant};
use tilo_ui_base::tokens::TextRole;
use tilo_ui_base::{component::Component, component::Described, component::Moment};
use tilo_ui_base::{widget::AppModel, widget::Decorator, widget::ModelPath, widget::Widget};
use tilo_ui_controls::widget::Text;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// The local wall clock at `secs` since 1970.
fn local(secs: i64) -> Option<DateTime> {
    jiff::Timestamp::from_second(secs)
        .ok()
        .map(|at| tilo_ui_base::clock::at(at).datetime())
}

fn next_midnight(secs: i64) -> Option<i64> {
    let day = local(secs)?.date().tomorrow().ok()?;
    tilo_ui_base::clock::instant_of(day.to_datetime(jiff::civil::Time::midnight()))
        .map(jiff::Timestamp::as_second)
}

/// The first local midnight of the year after the one `secs` is in.
fn next_new_year(secs: i64) -> Option<i64> {
    let year = local(secs)?.year().checked_add(1)?;
    let midnight = jiff::civil::Date::new(year, 1, 1)
        .ok()?
        .to_datetime(jiff::civil::Time::midnight());
    tilo_ui_base::clock::instant_of(midnight).map(jiff::Timestamp::as_second)
}

/// `at` (seconds since 1970) as the clock the person reads shows it: the time of day in their
/// zone (`5:16 AM`), as a conversation's transcript says when a message was sent.
#[must_use]
pub fn clock_text(at: i64) -> String {
    let Some(local) = local(at) else {
        return String::new();
    };
    tilo_ui_base::clock::hour_minute(
        u32::from(local.hour().unsigned_abs()),
        u32::from(local.minute().unsigned_abs()),
    )
}

/// `at` (seconds since 1970) as people read it at `now`.
#[must_use]
pub fn relative_text(at: i64, now: i64) -> String {
    let ago = now.saturating_sub(at);
    if ago < 0 {
        return tilo_ui_base::format::relative_ahead(ago.saturating_neg());
    }
    let (Some(then), Some(today)) = (local(at), local(now)) else {
        return tilo_ui_base::format::relative(ago);
    };
    if ago < HOUR || then.date() == today.date() {
        tilo_ui_base::format::relative(ago)
    } else {
        tilo_ui_base::format::Formats::current().list_date(then, today)
    }
}

/// The next instant after `now` at which [`relative_text`] of `at` may read differently: where
/// the count it shows can move, or the local day turns.
fn candidate(at: i64, now: i64) -> Option<i64> {
    let ago = now.saturating_sub(at);
    if ago < 0 {
        let ahead = ago.saturating_neg();
        let step = if ahead < HOUR {
            MINUTE
        } else if ahead < DAY {
            HOUR
        } else {
            DAY
        };
        let steps = ahead.saturating_sub(1) / step;
        return at.checked_sub(steps.checked_mul(step)?);
    }
    let (then, today) = (local(at)?, local(now)?);
    let midnight = next_midnight(now);
    if ago >= HOUR && then.date() != today.date() {
        let days = i64::from(
            today
                .date()
                .since(then.date())
                .map_or(0, |span| span.get_days()),
        );
        return if days < 7 {
            midnight
        } else if then.year() == today.year() {
            next_new_year(now)
        } else {
            None
        };
    }
    let step = if ago < HOUR { MINUTE } else { HOUR };
    let next = at.checked_add((ago / step).checked_add(1)?.checked_mul(step)?)?;
    let thresholds = [45, 90].map(|s| at.saturating_add(s));
    std::iter::once(next)
        .chain(thresholds)
        .chain(midnight)
        .filter(|t| *t > now)
        .min()
}

/// The first instant after `now` at which [`relative_text`] of `at` reads differently from how
/// it reads at `now`, or `None` when it never will.
#[must_use]
pub fn next_change(at: i64, now: i64) -> Option<i64> {
    let shown = relative_text(at, now);
    let mut t = now;
    // Each candidate is at most a step of a minute, an hour or a day on; within one count the
    // text moves within sixty steps.
    for _ in 0..128 {
        t = candidate(at, t)?;
        if relative_text(at, t) != shown {
            return Some(t);
        }
    }
    None
}

/// A moment as how long ago or how far ahead it was (`2 min ago`, `Yesterday`, `in 3 min`) in
/// the person's language and time zone, changing only when its text does.
#[derive(Clone, Component, Debug, Default, PartialEq)]
#[component(name = "Time", role = "Label")]
pub struct TimeProps {
    /// The moment.
    #[component(required, positional)]
    pub at: Moment,
    /// What the text is, which sets its size and weight: `body` unless said.
    pub role: TextRole,
    /// Beside the content it is about, in secondary ink: when a change was made.
    pub secondary: bool,
    /// The moment has happened, as a received message or a logged entry: one the reader's clock
    /// has not reached reads `just now`, never ahead.
    pub past: bool,
    /// Show the time of day in the person's zone (`5:16 AM`), as a transcript shows when a
    /// message was sent; the day it falls on is the transcript's divider, never this line.
    pub clock: bool,
    /// Words the moment ends, read with it as one paragraph that wraps as a sentence does: who
    /// did what, then when (`You moved it · just now`), never the time alone on a line of its own.
    pub lead: String,
}

/// [`TimeProps`]' widget: a [`Text`] that reads its moment against the wall clock.
pub struct RelativeTime {
    text: Text,
    at: i64,
    role: TextRole,
    secondary: bool,
    past: bool,
    clock: bool,
    /// The words the moment ends ([`TimeProps::lead`]).
    lead: String,
    /// When what it says next reads differently, in seconds since 1970.
    changes_at: Cell<Option<i64>>,
}

impl RelativeTime {
    /// `at` (seconds since 1970) as it reads now.
    #[must_use]
    pub fn new(at: i64) -> Self {
        let mut time = Self {
            text: Text::new(""),
            at,
            role: TextRole::Body,
            secondary: false,
            past: false,
            clock: false,
            lead: String::new(),
            changes_at: Cell::new(None),
        };
        time.read_clock(tilo_process_services::time::unix_now_i64());
        time
    }

    #[must_use]
    pub fn label(&self) -> String {
        self.text.resolved_label()
    }

    /// Read the moment against the wall clock `now`: what it says and when that next changes.
    /// Whether what it says changed.
    fn read_clock(&mut self, now: i64) -> bool {
        let before = self.text.resolved_label();
        let at = self.moment(now);
        // A transcript says when a message was sent, by the clock the person reads: the time of
        // day, which never changes, so nothing wakes for it.
        let (shown, changes) = if self.clock {
            (clock_text(at), None)
        } else {
            (relative_text(at, now), next_change(at, now))
        };
        self.changes_at.set(changes);
        let shown = format!("{}{shown}", self.lead);
        let changed = before != shown;
        self.text.show_content(shown);
        changed
    }

    /// The moment it shows at `now`: a moment that has happened stands at `now` while the
    /// reader's clock has not reached it, so a sender's clock ahead of theirs reads as mail
    /// that has just arrived rather than mail from the future.
    fn moment(&self, now: i64) -> i64 {
        if self.past { self.at.min(now) } else { self.at }
    }

    /// Read the clock again when what it says is due to change; otherwise nothing.
    fn follow_clock(&mut self) -> bool {
        let now = tilo_process_services::time::unix_now_i64();
        match self.changes_at.get() {
            Some(due) if due <= now => self.read_clock(now),
            _ => false,
        }
    }
}

impl Decorator for RelativeTime {
    type Inner = Text;

    fn inner(&self) -> &Text {
        &self.text
    }

    fn inner_mut(&mut self) -> &mut Text {
        &mut self.text
    }

    fn name(&self) -> &'static str {
        "RelativeTime"
    }

    fn update(&mut self, state: &AppModel, path: &ModelPath) -> bool {
        let followed = self.follow_clock();
        let inner = Widget::update(&mut self.text, state, path);
        followed || inner
    }

    fn serve_deadline(&mut self, _now: Instant) -> bool {
        self.follow_clock()
    }

    fn next_wake_deadline(&self) -> Option<Instant> {
        let due = self.changes_at.get()?;
        let wait_ms = due
            .saturating_mul(1000)
            .saturating_sub(tilo_process_services::time::unix_now_ms_i64())
            .max(0);
        tilo_process_services::time::now()
            .checked_add(Duration::from_millis(u64::try_from(wait_ms).ok()?))
    }
}

impl Described for RelativeTime {
    type Props = TimeProps;

    fn from_props(key: &str, props: TimeProps) -> Self {
        let TimeProps {
            at,
            role,
            secondary,
            past,
            clock,
            lead,
        } = props;
        let mut text = Text::new("").with_role(role).with_id(key);
        if secondary {
            text = text.dimmed();
        }
        let mut time = Self {
            text,
            at: at.0,
            role,
            secondary,
            past,
            clock,
            lead,
            changes_at: Cell::new(None),
        };
        time.read_clock(tilo_process_services::time::unix_now_i64());
        time
    }

    /// Another moment reads in place; another role, ink or kind of moment builds it again.
    fn set_props(&mut self, props: TimeProps) -> bool {
        if props.role != self.role
            || props.secondary != self.secondary
            || props.past != self.past
            || props.clock != self.clock
        {
            return false;
        }
        if props.at.0 != self.at || props.lead != self.lead {
            self.at = props.at.0;
            self.lead = props.lead;
            self.read_clock(tilo_process_services::time::unix_now_i64());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_process_services::time::testing::with_wall;
    use tilo_process_services::time::{SystemTime, UNIX_EPOCH};

    /// The local wall clock at `hour:minute:second` on `day` of June 2026, as seconds since 1970.
    fn local_secs(day: i8, (hour, minute, second): (i8, i8, i8)) -> i64 {
        tilo_ui_base::clock::instant_of(jiff::civil::date(2026, 6, day).at(hour, minute, second, 0))
            .expect("the time exists where the test runs")
            .as_second()
    }

    fn wall(secs: i64) -> SystemTime {
        UNIX_EPOCH
            .checked_add(Duration::from_secs(
                u64::try_from(secs).expect("after 1970"),
            ))
            .expect("the clock reaches it")
    }

    fn widget_at(at: i64) -> RelativeTime {
        RelativeTime::from_props(
            "t",
            TimeProps {
                at: Moment(at),
                ..TimeProps::default()
            },
        )
    }

    fn widget_past(at: i64) -> RelativeTime {
        RelativeTime::from_props(
            "t",
            TimeProps {
                at: Moment(at),
                past: true,
                ..TimeProps::default()
            },
        )
    }

    /// Seconds from the wall clock until the widget's deadline, as the window would sleep,
    /// rounded: the monotonic clock moves on a little between reading the deadline and now.
    fn wait(time: &RelativeTime) -> Option<i64> {
        let deadline = Widget::next_wake_deadline(time)?;
        let wait = deadline.saturating_duration_since(tilo_process_services::time::now());
        i64::try_from(wait.as_millis().saturating_add(500) / 1000).ok()
    }

    tilo_test_env::scenario! {
        fn a_relative_time_reads_and_wakes_at_the_right_moment;

        phase minutes_ago_change_at_the_next_minute_and_not_before;
        {
            let at = local_secs(30, (10, 0, 0));
            let mut time = with_wall(wall(at + 150), || widget_at(at));
            assert_eq!(time.label(), "2 min ago");
            // 2 min 30 s ago: it reads `3 min ago` 30 s on, and wakes for nothing sooner.
            let waits = with_wall(wall(at + 150), || wait(&time));
            assert_eq!(waits, Some(30));
            assert_eq!(next_change(at, at + 150), Some(at + 180));
            let early = with_wall(wall(at + 179), || time.follow_clock());
            assert!(!early, "nothing changes before the minute turns");
            assert_eq!(time.label(), "2 min ago");
            let due = with_wall(wall(at + 180), || time.follow_clock());
            assert!(due);
            assert_eq!(time.label(), "3 min ago");
            assert_eq!(with_wall(wall(at + 180), || wait(&time)), Some(60));
        }

        phase a_clock_time_is_the_time_of_day_and_never_moves;
        {
            // A message's line says when it was sent, by the clock: "5:16 PM", whatever the day, and
            // it never changes while the window is open, so nothing wakes for it.
            let at = local_secs(26, (17, 16, 0));
            let mut time = with_wall(wall(at + 3 * 3600), || {
                RelativeTime::from_props(
                    "t",
                    TimeProps {
                        at: Moment(at),
                        clock: true,
                        ..TimeProps::default()
                    },
                )
            });
            assert_eq!(time.label(), clock_text(at));
            assert_eq!(time.label(), "5:16 PM");
            assert_eq!(
                Widget::next_wake_deadline(&time),
                None,
                "a clock time never changes, so nothing wakes for it"
            );
            assert!(!with_wall(wall(at + 9 * 3600), || time.follow_clock()));
            assert_eq!(time.label(), "5:16 PM");
        }

        phase just_now_lasts_until_its_threshold;
        {
            let at = local_secs(30, (10, 0, 0));
            assert_eq!(relative_text(at, at + 10), "just now");
            assert_eq!(next_change(at, at + 10), Some(at + 45));
            assert_eq!(relative_text(at, at + 45), "1 min ago");
            // `1 min ago` reads the same from 45 s to two minutes.
            assert_eq!(next_change(at, at + 45), Some(at + 120));
        }

        phase yesterday_is_the_previous_local_day_and_turns_at_midnight;
        {
            // 21:00 yesterday, read at 09:00: twelve hours, but the previous calendar day.
            let at = local_secs(29, (21, 0, 0));
            let now = local_secs(30, (9, 0, 0));
            assert_eq!(relative_text(at, now), "Yesterday");
            // It stays until the next local midnight, then reads as a weekday.
            let midnight = local_secs(30, (23, 59, 59)) + 1;
            assert_eq!(next_change(at, now), Some(midnight));
            assert_ne!(relative_text(at, midnight), "Yesterday");
            let evening = local_secs(29, (23, 30, 0));
            assert_eq!(relative_text(at, evening), "2 hr ago");
            assert_eq!(
                next_change(at, evening),
                Some(local_secs(29, (23, 59, 59)) + 1)
            );
        }

        phase a_moment_ahead_counts_down_and_then_is_past;
        {
            let at = local_secs(30, (10, 0, 0));
            assert_eq!(relative_text(at, at - 180), "in 3 min");
            assert_eq!(next_change(at, at - 180), Some(at - 120));
            assert_eq!(relative_text(at, at), "just now");
        }

        phase a_moment_that_has_happened_never_reads_ahead_of_the_reader;
        {
            let at = local_secs(30, (10, 0, 0));
            let mut time = with_wall(wall(at), || widget_past(at + 300));
            assert_eq!(time.label(), "just now");
            // It still wakes when `just now` ends, and keeps saying it until the reader's clock
            // reaches the moment, which then reads as the time it happened.
            assert_eq!(with_wall(wall(at), || wait(&time)), Some(45));
            let reached = with_wall(wall(at + 400), || {
                time.follow_clock();
                time.label()
            });
            assert_eq!(reached, "1 min ago");
        }

        phase a_date_long_past_never_wakes_the_window_within_its_year;
        {
            let at = local_secs(1, (10, 0, 0));
            let now = local_secs(30, (10, 0, 0));
            assert_eq!(next_change(at, now), next_new_year(now));
        }
    }
}
