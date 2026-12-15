//! Check a proposed review time against the quoted message. A phrase whose
//! local meaning we cannot establish leaves the existing work actionable.

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

/// Match the sent sentence before trusting either model quotation. In
/// particular, the model cannot end its quote just before a time or zone.
/// Other sentences can have their own, unrelated dates.
pub(super) fn quotes_sentence(sent: &str, quote: &str) -> bool {
    let sentence = quote.trim_end_matches(['.', '!']).trim_end();
    let Some((lead, rest)) = sent.split_once(sentence) else {
        return false;
    };
    let start = lead.trim_end();
    if sentence.is_empty()
        || sentence.contains('?')
        || rest.contains(sentence)
        || !(start.is_empty() || start.ends_with(['.', '!', '?']) || start.ends_with("Me:"))
    {
        return false;
    }
    rest.is_empty()
        || rest
            .strip_prefix(['.', '!'])
            .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
}

/// Only use a relative clock phrase when its date and all its qualifiers
/// were included. An unfamiliar suffix may be a time zone. Never assume
/// that the sender meant the person's local zone in that case.
fn complete_local_phrase(promise: &str, phrase: &str) -> bool {
    let text = promise.trim_end_matches(['.', '!']).trim_end();
    let phrase = phrase.trim_end_matches(['.', '!']).trim_end();
    let Some(prefix) = text.strip_suffix(phrase) else {
        return false;
    };
    if phrase.is_empty() || prefix.is_empty() || prefix.ends_with(char::is_alphanumeric) {
        return false;
    }
    !has_other_time(prefix)
}

fn has_other_time(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        // A quantity is not a clock, and an arbitrary acronym is not a
        // zone. Check recognizable date and time forms before trimming
        // punctuation from named qualifiers such as “tomorrow:”.
        let word = word.trim_matches(['(', ')', ',', ';', '.', '!', '?']);
        let lower = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        let numbered = word.chars().any(char::is_numeric);
        (numbered
            && (word.contains([':', '/', '-'])
                || word.starts_with('+')
                || lower.ends_with("am")
                || lower.ends_with("pm")))
            || word.contains('/') && jiff::tz::TimeZone::get(word).is_ok()
            || matches!(
                lower.as_str(),
                "today"
                    | "tomorrow"
                    | "tonight"
                    | "morning"
                    | "afternoon"
                    | "evening"
                    | "midnight"
                    | "noon"
                    | "monday"
                    | "tuesday"
                    | "wednesday"
                    | "thursday"
                    | "friday"
                    | "saturday"
                    | "sunday"
                    | "next"
                    | "week"
                    | "month"
                    | "heute"
                    | "morgen"
                    | "vormittag"
                    | "nachmittag"
                    | "abend"
                    | "montag"
                    | "dienstag"
                    | "mittwoch"
                    | "donnerstag"
                    | "freitag"
                    | "samstag"
                    | "sonntag"
                    | "utc"
                    | "gmt"
                    | "cet"
                    | "cest"
                    | "eet"
                    | "eest"
                    | "est"
                    | "edt"
                    | "pst"
                    | "pdt"
                    | "mst"
                    | "mdt"
                    | "cst"
                    | "cdt"
                    | "ist"
                    | "bst"
                    | "aest"
                    | "aedt"
                    | "jst"
                    | "time"
                    | "zone"
            )
    })
}

/// An absolute instant needs no locale. For a relative expression, compare
/// civil days and wall times in the person's configured zone. Adding 24 hours
/// would be wrong across an offset change.
pub(super) fn supported(
    sent_ms: i64,
    promise: &str,
    phrase: Option<&str>,
    due: Timestamp,
    zone: Option<&TimeZone>,
) -> bool {
    if sent_ms >= due.as_millisecond() {
        return false;
    }
    let when = phrase.unwrap_or_default().trim();
    if !when.is_empty()
        && !promise.match_indices(when).any(|(i, _)| {
            let (before, rest) = promise.split_at(i);
            !before.ends_with(char::is_alphanumeric)
                && rest
                    .strip_prefix(when)
                    .is_some_and(|after| !after.starts_with(char::is_alphanumeric))
        })
    {
        return false;
    }
    let mut absolute = promise.split_whitespace().filter_map(|word| {
        let Ok(at) = word
            .trim_matches(['(', ')', '.', ',', ';'])
            .parse::<Timestamp>()
        else {
            // An ordinary word cannot establish an absolute instant.
            return None;
        };
        Some((word.trim_matches(['(', ')', '.', ',', ';']), at))
    });
    if let Some((stamp, at)) = absolute.next() {
        let Some((before, after)) = promise.split_once(stamp) else {
            return false;
        };
        return at == due
            && absolute.next().is_none()
            && (when.is_empty() || when.contains(stamp))
            && !has_other_time(before)
            && !has_other_time(after);
    }
    let (Some(zone), Ok(sent)) = (zone, Timestamp::from_millisecond(sent_ms)) else {
        return false;
    };
    if !complete_local_phrase(promise, when) {
        return false;
    }
    let local = due.to_zoned(zone.clone());
    if zone
        .to_ambiguous_timestamp(local.datetime())
        .unambiguous()
        .is_err()
    {
        return false;
    }
    let day = sent.to_zoned(zone.clone()).date();
    let lower = when
        .trim_matches(['.', ',', ';', '!'])
        .to_lowercase()
        .replace(['—', '–'], " ");
    let words: Vec<_> = lower
        .split_whitespace()
        .map(|token| token.trim_matches([':', ',', '-']))
        .filter(|word| !word.is_empty())
        .filter(|word| !matches!(*word, "by" | "at" | "on" | "um" | "bis" | "this"))
        .collect();
    let Some((first, rest)) = words.split_first() else {
        return false;
    };
    let (date, clock) = match *first {
        "today" | "heute" => (day, rest),
        "tomorrow" | "morgen" => {
            let Ok(next) = day.tomorrow() else {
                return false;
            };
            (next, rest)
        }
        text => {
            if let Ok(date) = text.parse::<jiff::civil::Date>()
                && date.to_string() == text
            {
                (date, rest)
            } else if text
                .eq_ignore_ascii_case(super::super::turn_context::weekday_name(local.weekday()))
            {
                // An unqualified weekday never licenses an arbitrary later week.
                if !day
                    .checked_add(jiff::Span::new().days(7))
                    .is_ok_and(|end| local.date() < end)
                {
                    return false;
                }
                (local.date(), rest)
            } else {
                (day, words.as_slice())
            }
        }
    };
    date == local.date() && matches_clock(clock, &local)
}

fn matches_clock(words: &[&str], at: &Zoned) -> bool {
    let hour = at.hour();
    match words {
        [] => true,
        ["morning" | "vormittag"] => (6..12).contains(&hour),
        ["afternoon" | "nachmittag"] => (12..18).contains(&hour),
        ["evening" | "abend" | "tonight"] => (18..24).contains(&hour),
        ["noon" | "mittag"] => hour == 12 && at.minute() == 0,
        ["midnight" | "mitternacht"] => hour == 0 && at.minute() == 0,
        [clock] | [clock, "uhr" | "am" | "pm"] => {
            if at.second() != 0 || at.subsec_nanosecond() != 0 {
                return false;
            }
            let suffix = match words {
                [_, marker] => *marker,
                _ if clock.ends_with("pm") => "pm",
                _ if clock.ends_with("am") => "am",
                _ => "",
            };
            let time = if words.len() == 1 && !suffix.is_empty() {
                clock.strip_suffix(suffix).unwrap_or(clock)
            } else {
                clock
            };
            let (h, m) = match time.split_once(':') {
                Some((h, m)) if m.len() == 2 => (h, m),
                None if !suffix.is_empty() => (time, "00"),
                _ => return false,
            };
            if h.len() > 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
                return false;
            }
            let (Ok(h), Ok(m)) = (h.parse::<i8>(), m.parse::<i8>()) else {
                return false;
            };
            let expected = match suffix {
                "am" | "pm" if (1..=12).contains(&h) => {
                    (h % 12).saturating_add(if suffix == "pm" { 12 } else { 0 })
                }
                "am" | "pm" => return false,
                _ => h,
            };
            (hour, at.minute()) == (expected, m)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_dates_follow_the_authenticated_local_day_and_do_not_slide() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let sent = "2027-03-14T04:45:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        let valid = |phrase: &str, due: &str| {
            let message = format!("I'll check back {phrase}.");
            supported(
                sent,
                &message,
                Some(phrase),
                due.parse().unwrap(),
                Some(&zone),
            )
        };
        // 23:45 on Saturday precedes the Sunday spring-forward transition.
        assert!(valid("tomorrow afternoon", "2027-03-14T18:00:00Z"));
        assert!(valid("tomorrow at 2 pm", "2027-03-14T18:00:00Z"));
        assert!(!valid("tomorrow afternoon", "2027-07-14T18:00:00Z"));
        assert!(!valid("tomorrow afternoon", "2027-03-14T08:00:00Z"));
        assert!(!valid("tomorrow at 14:00", "2027-03-14T15:00:00Z"));
        assert!(!valid("tomorrow afternoon", "2027-03-15T18:00:00Z"));
        assert!(!valid("after the replacement", "2027-03-14T18:00:00Z"));
        assert!(!valid("2027-03-14", "2027-04-14T18:00:00Z"));
        assert!(!supported(
            sent,
            "I'll check back tomorrow.",
            Some("tomorrow"),
            "2027-03-14T18:00:00Z".parse().unwrap(),
            None
        ));
    }

    #[test]
    fn no_shifted_day_or_ambiguous_local_hour_can_confirm_a_reminder() {
        let sent = "2027-11-06T20:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        let zone = TimeZone::get("America/New_York").unwrap();
        for at in ["2027-11-07T05:30:00Z", "2027-11-07T06:30:00Z"] {
            assert!(!supported(
                sent,
                "Call tomorrow at 01:30",
                Some("tomorrow at 01:30"),
                at.parse().unwrap(),
                Some(&zone)
            ));
        }
        let explicit = "2027-11-07T01:30:00-05:00";
        let promise = format!("I will call by {explicit}.");
        assert!(supported(
            sent,
            &promise,
            Some(explicit),
            "2027-11-07T06:30:00Z".parse().unwrap(),
            None
        ));
        assert!(!supported(
            sent,
            &promise,
            Some(explicit),
            "2027-11-07T05:30:00Z".parse().unwrap(),
            None
        ));
        assert!(!supported(
            sent,
            "I will call by 2027-11-06T19:00:00Z.",
            None,
            "2027-11-06T19:00:00Z".parse().unwrap(),
            None
        ));
    }
}
