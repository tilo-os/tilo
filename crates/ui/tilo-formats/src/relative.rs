//! How long ago a moment is, in words: `just now`, `3 min ago`, `3 hr ago`, `yesterday`,
//! `4 days ago`, `2 weeks ago`, `3 months ago`, `1 year ago`. The toolkit draws them (`ui.Time`)
//! and a window's frames say them (`std.ago`), and the buckets and their messages are here once.

use crate::Words;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
const WEEK: i64 = 7 * DAY;
const MONTH: i64 = 30 * DAY;
const YEAR: i64 = 365 * DAY;

/// A count of seconds ago as a catalogue says it: the message's key and the count it takes, none
/// where the message says no count (`just now`, `yesterday`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ago {
    /// The message a catalogue holds for it (`relative-ago-minutes`).
    pub key: &'static str,
    /// The count the message says (`3`), where it says one.
    pub count: Option<i64>,
}

/// The message `secs_ago` reads as. Zero and negative deltas (a clock running ahead) read
/// `just now`.
#[must_use]
pub fn ago_bucket(secs_ago: i64) -> Ago {
    let bucket = |key: &'static str, count: Option<i64>| Ago { key, count };
    if secs_ago < 45 {
        bucket("relative-ago-just-now", None)
    } else if secs_ago < 90 {
        bucket("relative-ago-minutes", Some(1))
    } else if secs_ago < HOUR {
        bucket("relative-ago-minutes", Some(secs_ago / MINUTE))
    } else if secs_ago < 90 * MINUTE {
        bucket("relative-ago-hours", Some(1))
    } else if secs_ago < DAY {
        bucket("relative-ago-hours", Some(secs_ago / HOUR))
    } else if secs_ago < 2 * DAY {
        bucket("relative-ago-yesterday", None)
    } else if secs_ago < WEEK {
        bucket("relative-ago-days", Some(secs_ago / DAY))
    } else if secs_ago < 2 * WEEK {
        bucket("relative-ago-weeks", Some(1))
    } else if secs_ago < MONTH {
        bucket("relative-ago-weeks", Some(secs_ago / WEEK))
    } else if secs_ago < 2 * MONTH {
        bucket("relative-ago-months", Some(1))
    } else if secs_ago < YEAR {
        bucket("relative-ago-months", Some(secs_ago / MONTH))
    } else if secs_ago < 2 * YEAR {
        bucket("relative-ago-years", Some(1))
    } else {
        bucket("relative-ago-years", Some(secs_ago / YEAR))
    }
}

/// `secs_ago` in `words`: a catalogue's own phrasing of it.
#[must_use]
pub fn ago(secs_ago: i64, words: &dyn Words) -> String {
    let bucket = ago_bucket(secs_ago);
    match bucket.count {
        Some(count) => words.word(bucket.key, &[("count", crate::Word::from(count))]),
        None => words.word(bucket.key, &[]),
    }
}

/// `secs_ago` in the catalogues' source language, for a host whose catalogue holds no message for
/// it: `just now`, `3 min ago`, `2 days ago`.
#[must_use]
pub fn ago_source(secs_ago: i64) -> String {
    let bucket = ago_bucket(secs_ago);
    let count = bucket.count.unwrap_or_default();
    match bucket.key {
        "relative-ago-just-now" => "just now".to_owned(),
        "relative-ago-minutes" => format!("{count} min ago"),
        "relative-ago-hours" => format!("{count} hr ago"),
        "relative-ago-yesterday" => "yesterday".to_owned(),
        "relative-ago-days" if count == 1 => "1 day ago".to_owned(),
        "relative-ago-days" => format!("{count} days ago"),
        "relative-ago-weeks" if count == 1 => "1 week ago".to_owned(),
        "relative-ago-weeks" => format!("{count} weeks ago"),
        "relative-ago-months" if count == 1 => "1 month ago".to_owned(),
        "relative-ago-months" => format!("{count} months ago"),
        "relative-ago-years" if count == 1 => "1 year ago".to_owned(),
        _ => format!("{count} years ago"),
    }
}
