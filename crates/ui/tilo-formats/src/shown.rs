//! What a day or a time of day reads as in a sentence, where no view can stand beside it.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::{Offset, TimeZone};

use crate::{RegionFormats, Words};

/// How the stored `value` of a day or a time of day (`kind` is `date` or `time`) reads in a
/// sentence where no view can stand beside it: a day as the day fact (`Today`, `Friday`,
/// `Jun 29`), a time of day as a list shows when something came. Anything else, and text that is
/// not a day or an instant, stays as it is stored.
///
/// `today` and `now` are the person's own, and `zone` is how far their clock is ahead of UTC: an
/// instant reads in that zone.
#[must_use]
pub fn shown(
    kind: &str,
    value: &str,
    formats: RegionFormats,
    today: Date,
    now: DateTime,
    zone: i64,
    words: &dyn Words,
) -> String {
    match kind {
        "date" => day_of(value).map_or_else(
            || value.to_owned(),
            |day| crate::day_fact(formats, day, None, today, words).0,
        ),
        "time" => moment_of(value, zone).map_or_else(
            || wall_fact(formats, value, today, words).unwrap_or_else(|| value.to_owned()),
            |at| crate::list_date(formats, at, now, words),
        ),
        "duration" => {
            duration_of(value).map_or_else(|| value.to_owned(), |span| crate::duration(span, words))
        }
        "span" => span_fact(formats, value, today, zone, words).unwrap_or_else(|| value.to_owned()),
        _ => value.to_owned(),
    }
}

/// One end of a span as stored: a whole day, or a moment (an instant, or a wall time a calendar
/// keeps) as the day and time of day the person reads.
enum End {
    Day(Date),
    At(DateTime),
}

fn end_of(text: &str, zone: i64) -> Option<End> {
    if text.len() == 10 {
        return day_of(text).map(End::Day);
    }
    moment_of(text, zone).or_else(|| wall_of(text)).map(End::At)
}

/// A saved local time has no offset. Reading it as an instant would
/// shift the clock a second time for someone outside UTC.
fn wall_of(text: &str) -> Option<DateTime> {
    tilo_failure::ignored!(
        "a value that is no wall time reads as the text it is",
        DateTime::strptime("%Y-%m-%dT%H:%M:%S", text).ok()
    )
}

/// A day as a fact of what happened or will: `Yesterday`, `Today`, `Tomorrow`, the weekday within
/// a week either way, the month and day this year, the full date in another. Never `Overdue`: a
/// change told in history names the day it moved from, which was no task left undone.
fn day_named(day: Date, today: Date, words: &dyn Words) -> String {
    let days = crate::days_between(today, day);
    crate::near_day(days, words).unwrap_or_else(|| match days {
        -6..=6 => crate::weekday_name(day.weekday(), words),
        _ if day.year() == today.year() => crate::month_day(day, words),
        _ => crate::month_day_year(day, words),
    })
}

/// Two times of one day, as a span reads them: `2:00–3:00 PM`, the clock's suffix said once when
/// both share it, `14:00–15:00` in a 24-hour clock.
fn time_range(formats: RegionFormats, from: Time, to: Time, words: &dyn Words) -> String {
    let (start, end) = (
        crate::time(formats, from, words),
        crate::time(formats, to, words),
    );
    clock_range(&start, &end, words)
}

/// Compact range of two readings from the same clock, including a timeline's
/// end-of-day boundary (24:00), which a civil time cannot represent.
#[must_use]
pub fn clock_range(start: &str, end: &str, words: &dyn Words) -> String {
    // What follows the clock's last digit (` PM`): an ASCII digit is one byte, so the split after
    // it falls between characters.
    let suffix = end
        .rsplit_once(|c: char| c.is_ascii_digit())
        .map_or("", |(_, after)| after);
    let start = match start.strip_suffix(suffix) {
        Some(bare) if !suffix.trim().is_empty() => bare.trim_end(),
        _ => start,
    };
    words.word(
        "format-time-range",
        &[("start", start.into()), ("end", end.into())],
    )
}

/// A span of time stored as `start/end` (one end alone for a moment): whole days as days
/// (`2026-07-01/2026-07-01` reads `Tomorrow, all day`), and moments as the day and the hours
/// they cover (`Today 2:00–3:00 PM`, `Today 9:00 PM to Tomorrow 1:00 AM`).
fn span_fact(
    formats: RegionFormats,
    value: &str,
    today: Date,
    zone: i64,
    words: &dyn Words,
) -> Option<String> {
    let (first, last) = value.split_once('/').unwrap_or((value, value));
    Some(match (end_of(first, zone)?, end_of(last, zone)?) {
        (End::Day(first), End::Day(last)) => {
            let days = if first == last {
                day_named(first, today, words)
            } else {
                words.word(
                    "format-range",
                    &[
                        ("start", day_named(first, today, words).into()),
                        ("end", day_named(last, today, words).into()),
                    ],
                )
            };
            words.word("format-all-day", &[("days", days.into())])
        }
        (End::At(from), End::At(to)) if from == to => named_moment(formats, from, today, words),
        (End::At(from), End::At(to)) if from.date() == to.date() => words.word(
            "day-at-time",
            &[
                ("day", day_named(from.date(), today, words).into()),
                (
                    "time",
                    time_range(formats, from.time(), to.time(), words).into(),
                ),
            ],
        ),
        (End::At(from), End::At(to)) => words.word(
            "format-range",
            &[
                ("start", named_moment(formats, from, today, words).into()),
                ("end", named_moment(formats, to, today, words).into()),
            ],
        ),
        (End::Day(day), End::At(at_end)) => words.word(
            "format-range",
            &[
                ("start", day_named(day, today, words).into()),
                ("end", named_moment(formats, at_end, today, words).into()),
            ],
        ),
        (End::At(from), End::Day(day)) => words.word(
            "format-range",
            &[
                ("start", named_moment(formats, from, today, words).into()),
                ("end", day_named(day, today, words).into()),
            ],
        ),
    })
}

/// A local timestamp names when something happened. Only a due date
/// can be overdue. Preserve the calendar convention of omitting midnight.
#[must_use]
pub fn wall_fact(
    formats: RegionFormats,
    value: &str,
    today: Date,
    words: &dyn Words,
) -> Option<String> {
    let wall = wall_of(value)?;
    Some(if wall.time() == Time::MIN {
        day_named(wall.date(), today, words)
    } else {
        named_moment(formats, wall, today, words)
    })
}

fn named_moment(formats: RegionFormats, at: DateTime, today: Date, words: &dyn Words) -> String {
    words.word(
        "day-at-time",
        &[
            ("day", day_named(at.date(), today, words).into()),
            ("time", crate::time(formats, at.time(), words).into()),
        ],
    )
}

/// How the stored `value` of a day or a time of day (`kind` is `date` or `time`) reads in a
/// sentence: a day as [`crate::sentence_date`] writes it (`Jun 29`, `Jun 29, 2025`), a moment as
/// [`crate::sentence_moment`] writes it (`Jun 29, 6:00 PM`), never its stored ISO text. Anything
/// else, and text that is not a day or an instant, stays as it is stored.
///
/// `today` and `zone` (seconds ahead of UTC) are the person's own, and so is `words`.
#[must_use]
pub fn sentence(
    kind: &str,
    value: &str,
    formats: RegionFormats,
    today: Date,
    zone: i64,
    words: &dyn Words,
) -> String {
    match kind {
        "date" => day_of(value).map_or_else(
            || value.to_owned(),
            |day| crate::sentence_date(day, today, words),
        ),
        "time" => moment_of(value, zone)
            .or_else(|| wall_of(value))
            .map_or_else(
                || value.to_owned(),
                |at| crate::sentence_moment(formats, at, today, words),
            ),
        "span" => span_fact(formats, value, today, zone, words).unwrap_or_else(|| value.to_owned()),
        _ => value.to_owned(),
    }
}

/// The day the stored text `text` is: its date part. Text that is not a day is `None`, and the
/// caller shows it as the text it is.
#[must_use]
pub fn day_of(text: &str) -> Option<Date> {
    tilo_failure::ignored!(
        "a value that is not a day is shown as the text it is",
        Date::strptime("%Y-%m-%d", text).ok()
    )
}

/// The instant `YYYY-MM-DDTHH:MM:SSZ` in the zone `zone` (seconds ahead of UTC).
fn moment_of(text: &str, zone: i64) -> Option<DateTime> {
    let zone = TimeZone::fixed(Offset::from_seconds(i32::try_from(zone).ok()?).ok()?);
    tilo_failure::ignored!(
        "a value that is not an instant is shown as the text it is",
        text.parse::<Timestamp>()
            .ok()
            .map(|at| at.to_zoned(zone).datetime())
    )
}

/// The length of time the stored text `text` is, when it is one: a whole number of seconds.
#[must_use]
pub fn duration_of(text: &str) -> Option<std::time::Duration> {
    tilo_failure::ignored!(
        "a value that is no number of seconds is shown as the text it is",
        text.trim()
            .parse::<u64>()
            .ok()
            .map(std::time::Duration::from_secs)
    )
}
