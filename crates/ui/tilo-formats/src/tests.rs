//! What a clock and a day read as, in the person's formats and their language.

use jiff::civil::{Date, DateTime};

use crate::{DateStyle, RegionFormats, TimeStyle, Word, Words};

/// The words of the toolkit's `en-US` catalogue, as the test says them. The catalogues
/// themselves are the toolkit's: this holds the few phrases the tests read, with the same words.
struct English;

impl Words for English {
    fn word(&self, key: &str, args: &[(&str, Word)]) -> String {
        match key {
            "format-clock-hours" => "12".to_owned(),
            "format-time-am" => "AM".to_owned(),
            "format-time-pm" => "PM".to_owned(),
            "day-today" => "Today".to_owned(),
            "day-yesterday" => "Yesterday".to_owned(),
            "day-tomorrow" => "Tomorrow".to_owned(),
            "format-weekday-name" => weekday(
                args,
                &[
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday",
                    "Sunday",
                ],
            ),
            "format-weekday-short" => {
                weekday(args, &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"])
            }
            "format-month-short" => month(
                args,
                &[
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ],
            ),
            "format-month-day" => format!("{} {}", said(args, "month"), said(args, "day")),
            "format-month-day-year" | "format-date-language" => format!(
                "{} {}, {}",
                said(args, "month"),
                said(args, "day"),
                said(args, "year")
            ),
            "format-month-day-time" => format!(
                "{} {}, {}",
                said(args, "month"),
                said(args, "day"),
                said(args, "time")
            ),
            "format-date-time-language" => {
                format!("{}, {}", said(args, "date"), said(args, "time"))
            }
            "format-duration-seconds" => format!("{} sec", said(args, "count")),
            "format-duration-minutes" => format!("{} min", said(args, "count")),
            "format-date-long" => format!(
                "{} {} {}",
                said(args, "day"),
                said(args, "month"),
                said(args, "year")
            ),
            "day-overdue" => "Overdue".to_owned(),
            "day-past" => format!("{} since {}", said(args, "overdue"), said(args, "when")),
            "day-at-time" => format!("{} {}", said(args, "day"), said(args, "time")),
            "format-range" => format!("{} to {}", said(args, "start"), said(args, "end")),
            "format-time-range" => format!("{}–{}", said(args, "start"), said(args, "end")),
            "format-all-day" => format!("{}, all day", said(args, "days")),
            other => other.to_owned(),
        }
    }
}

/// The word `name` of `args` as it was said.
fn said(args: &[(&str, Word)], name: &str) -> String {
    match args
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
    {
        Some(Word::Text(text)) => text.clone(),
        Some(Word::Number(number)) => format!("{number}"),
        None => String::new(),
    }
}

/// The weekday `args` names, from its number from Monday.
fn weekday(args: &[(&str, Word)], names: &[&str; 7]) -> String {
    numbered(args, names)
}

/// The month `args` names.
fn month(args: &[(&str, Word)], names: &[&str; 12]) -> String {
    numbered(args, names)
}

/// The name `args`' number counts to in `names`: its first entry for 1.
fn numbered(args: &[(&str, Word)], names: &[&str]) -> String {
    let Some(Word::Number(number)) = args.first().map(|(_, value)| value) else {
        return String::new();
    };
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a test's own weekday and month numbers are small and positive"
    )]
    let index = (*number as usize).saturating_sub(1);
    names.get(index).copied().unwrap_or_default().to_owned()
}

fn formats(time: TimeStyle, date: DateStyle) -> RegionFormats {
    RegionFormats {
        date,
        time,
        ..RegionFormats::default()
    }
}

#[test]
fn a_clock_reads_in_the_style_the_person_chose() {
    let words = English;
    let twelve = formats(TimeStyle::H12, DateStyle::Language);
    let twenty_four = formats(TimeStyle::H24, DateStyle::Language);
    assert_eq!(crate::time(twelve, at(10, 41), &words), "10:41 AM");
    assert_eq!(crate::time(twenty_four, at(10, 41), &words), "10:41");
    assert_eq!(crate::time(twelve, at(15, 9), &words), "3:09 PM");
    assert_eq!(
        crate::time(twelve, at(0, 7), &words),
        "12:07 AM",
        "midnight is twelve, not nothing"
    );
    assert_eq!(
        TimeStyle::Language.format_hm(10, 41, &words),
        "10:41 AM",
        "an unchosen clock follows the language"
    );
}

#[test]
fn a_clock_with_seconds_tells_apart_times_a_minute_would_read_alike() {
    let words = English;
    let twelve = formats(TimeStyle::H12, DateStyle::Language);
    let twenty_four = formats(TimeStyle::H24, DateStyle::Language);
    assert_eq!(
        crate::time_with_seconds(twenty_four, at(10, 41), &words),
        "10:41:00"
    );
    assert_eq!(
        crate::time_with_seconds(twelve, at(15, 9), &words),
        "3:09:00 PM"
    );
    assert_eq!(
        twelve.time.format_hms(0, 7, 42, &words),
        "12:07:42 AM",
        "midnight is twelve, not nothing"
    );
    assert_eq!(twenty_four.time.format_hms(23, 59, 9, &words), "23:59:09");
    assert_eq!(
        twenty_four.time.format_hms_millis(23, 59, 9, 402, &words),
        "23:59:09.402",
        "two moments within one second read apart"
    );
    assert_eq!(
        twelve.time.format_hms_millis(0, 7, 42, 7, &words),
        "12:07:42.007 AM"
    );
}

#[test]
fn a_day_in_a_sentence_reads_as_the_person_reads_it() {
    let words = English;
    let today = date(2026, 6, 30);
    let formats = formats(TimeStyle::H12, DateStyle::Language);
    assert_eq!(
        crate::shown("date", "2026-06-30", formats, today, at(10, 41), 0, &words),
        "Today"
    );
    assert_eq!(
        crate::shown("date", "2026-06-29", formats, today, at(10, 41), 0, &words),
        "Overdue since Jun 29",
        "a day gone by says which day was, and that it is late"
    );
    assert_eq!(
        crate::shown(
            "time",
            "2026-06-30T10:41:00Z",
            formats,
            today,
            at(12, 0),
            0,
            &words
        ),
        "10:41 AM",
        "a time a sentence names reads in the person's clock"
    );
    assert_eq!(
        crate::shown("duration", "125", formats, today, at(12, 0), 0, &words),
        "2 min 5 sec",
        "a length of time reads in the person's words"
    );
    assert_eq!(
        crate::shown("date", "not a date", formats, today, at(12, 0), 0, &words),
        "not a date",
        "what is not a day stays as it is stored"
    );
}

#[test]
fn local_file_times_keep_their_clock_and_never_announce_a_deadline() {
    let today = date(2026, 6, 30);
    let formats = formats(TimeStyle::H12, DateStyle::Language);
    let row = |value| crate::shown("time", value, formats, today, at(12, 0), 7200, &English);
    assert_eq!(row("2026-06-29T09:00:00"), "Yesterday 9:00 AM");
    assert_eq!(row("2026-06-29T00:00:00"), "Yesterday");
    assert_eq!(row("2025-06-29T18:30:00"), "Jun 29, 2025 6:30 PM");
    assert_eq!(row("2026-06-30T09:00:00Z"), "11:00 AM");
    assert_eq!(
        crate::sentence(
            "time",
            "2026-06-29T09:00:00",
            formats,
            today,
            7200,
            &English
        ),
        "Jun 29, 9:00 AM"
    );
}

/// A span reads as the day and the hours it covers, a clock's suffix once, and whole days as
/// days: what a change of when an event is reads either side of its arrow.
#[test]
fn a_span_reads_as_its_days_and_hours() {
    let words = English;
    let today = date(2026, 6, 30);
    let twenty_four = formats(TimeStyle::H24, DateStyle::Language);
    let formats = formats(TimeStyle::H12, DateStyle::Language);
    let span = |value: &str| crate::shown("span", value, formats, today, at(10, 41), 0, &words);
    assert_eq!(
        span("2026-06-30T14:00:00/2026-06-30T15:00:00"),
        "Today 2:00–3:00 PM"
    );
    assert_eq!(
        span("2026-06-30T11:00:00/2026-06-30T13:00:00"),
        "Today 11:00 AM–1:00 PM"
    );
    assert_eq!(span("2026-07-01/2026-07-01"), "Tomorrow, all day");
    assert_eq!(
        span("2026-07-01/2026-07-03"),
        "Tomorrow to Friday, all day",
        "days of a span read as days, never overdue"
    );
    assert_eq!(
        span("2026-06-29T09:00:00/2026-06-29T09:30:00"),
        "Yesterday 9:00–9:30 AM"
    );
    assert_eq!(
        span("2026-06-30T21:00:00/2026-07-01T01:00:00"),
        "Today 9:00 PM to Tomorrow 1:00 AM"
    );
    assert_eq!(span("2026-07-01T09:00:00"), "Tomorrow 9:00 AM");
    assert_eq!(
        crate::shown(
            "span",
            "2026-06-30T14:00:00/2026-06-30T15:00:00",
            twenty_four,
            today,
            at(10, 41),
            0,
            &words
        ),
        "Today 14:00–15:00",
        "a 24-hour clock has no suffix to say once"
    );
}

/// The instant the test's time of day is: UTC, as a host without the person's zone reads it.
fn at(hour: i8, minute: i8) -> DateTime {
    DateTime::new(2026, 6, 30, hour, minute, 0, 0).expect("a time of day")
}

/// The day `year`-`month`-`day`.
fn date(year: i16, month: i8, day: i8) -> Date {
    Date::new(year, month, day).expect("a day")
}

#[test]
fn a_day_in_an_interpolated_sentence_names_its_day_and_a_moment_its_day_and_clock() {
    let words = English;
    let today = date(2026, 6, 30);
    let formats = formats(TimeStyle::H12, DateStyle::Language);
    assert_eq!(
        crate::sentence("date", "2026-06-29", formats, today, 0, &words),
        "Jun 29",
        "this year's day is its month and day"
    );
    assert_eq!(
        crate::sentence("date", "2025-06-29", formats, today, 0, &words),
        "Jun 29, 2025",
        "another year's day names the year"
    );
    assert_eq!(
        crate::sentence("time", "2026-06-29T18:00:00Z", formats, today, 0, &words),
        "Jun 29, 6:00 PM",
        "a moment in this year is its day and the time of day"
    );
    assert_eq!(
        crate::sentence("time", "2025-06-29T18:00:00Z", formats, today, 0, &words),
        "Jun 29, 2025, 6:00 PM",
        "another year's moment names the year"
    );
    assert_eq!(
        crate::sentence(
            "time",
            "2026-06-29T18:00:00Z",
            formats,
            today,
            2 * 3600,
            &words
        ),
        "Jun 29, 8:00 PM",
        "a moment reads in the person's own zone"
    );
    assert_eq!(
        crate::sentence("date", "2026-06-29", formats, date(2027, 1, 1), 0, &words),
        "Jun 29, 2026",
        "another year to the person's today names the year too"
    );
    assert_eq!(
        crate::sentence("duration", "125", formats, today, 0, &words),
        "125",
        "only a day and a moment read as dates"
    );
}
