//! Check a proposed review time against the quoted message. A phrase whose
//! local meaning we cannot establish leaves the existing work actionable.

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

/// Only a definite delivery verb and a directly attached "by" qualify.
/// A name, an earlier "by", or an instruction to check at a particular
/// time must never advance the review.
pub(super) fn delivery(promise: &str, phrase: Option<&str>) -> bool {
    let text = promise.to_lowercase().replace('’', "'");
    let when = phrase.unwrap_or_default().trim().to_lowercase();
    let Some((action, tail)) = text.split_once(" by ") else {
        return false;
    };
    let Some(verb) = action
        .strip_prefix("i will ")
        .or_else(|| action.strip_prefix("i'll "))
    else {
        return false;
    };
    matches!(
        verb.split_whitespace().next(),
        Some("send" | "deliver" | "reply" | "update" | "share" | "report")
    ) && !verb
        .split_whitespace()
        .any(|w| matches!(w, "at" | "check" | "after" | "when" | "and"))
        && if when.is_empty() {
            tail.split_whitespace().next().is_some_and(|word| {
                word.trim_end_matches(['.', ','])
                    .parse::<Timestamp>()
                    .is_ok()
            })
        } else {
            tail.starts_with(when.strip_prefix("by ").unwrap_or(&when))
        }
}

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

/// The time must stand on its own in the quoted sentence. A trailing
/// clause can make a commitment unconditional. It cannot add a second
/// clock, an omitted zone, or a condition on whether to act.
fn complete_local_phrase(promise: &str, phrase: &str) -> bool {
    let text = promise.trim_end_matches(['.', '!']).trim_end();
    let phrase = phrase.trim_end_matches(['.', '!']).trim_end();
    let Some((before, after)) = text.split_once(phrase) else {
        return false;
    };
    !phrase.is_empty()
        && !before.trim().is_empty()
        && !before.ends_with(char::is_alphanumeric)
        && !after.starts_with(char::is_alphanumeric)
        && !has_other_time(before)
        && definite(before)
        && unconditional_tail(after)
}

fn definite(prefix: &str) -> bool {
    if contingent(prefix) {
        return false;
    }
    // A negation in an earlier concession ("even if it isn't ready, ...")
    // does not negate the actual promise.
    let clause = prefix.rsplit([',', ';']).next().unwrap_or_default();
    !clause
        .to_lowercase()
        .replace('’', "'")
        .split(|c: char| !c.is_alphabetic() && c != '\'')
        .any(|word| {
            word.ends_with("n't")
                || matches!(
                    word,
                    "not"
                        | "never"
                        | "cannot"
                        | "might"
                        | "maybe"
                        | "perhaps"
                        | "unless"
                        | "nicht"
                        | "vielleicht"
                )
        })
}

pub(super) fn contingent(text: &str) -> bool {
    let mut last = "";
    for word in text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
    {
        if (word.eq_ignore_ascii_case("if") && !last.eq_ignore_ascii_case("even"))
            || (word.eq_ignore_ascii_case("wenn") && !last.eq_ignore_ascii_case("auch"))
            || matches!(
                word.to_ascii_lowercase().as_str(),
                "unless" | "provided" | "assuming" | "falls" | "sofern"
            )
        {
            return true;
        }
        last = word;
    }
    false
}

fn unconditional_tail(after: &str) -> bool {
    let tail = after.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | '—' | '–'));
    if tail.is_empty() {
        return true;
    }
    if has_other_time(tail) || contingent(tail) {
        return false;
    }
    let tail = tail.to_lowercase();
    matches!(tail.as_str(), "either way" | "regardless" | "in any case")
        || ["even if ", "even though ", "regardless of ", "auch wenn "]
            .iter()
            .any(|lead| tail.starts_with(lead))
        || (tail.starts_with("whether ") && tail.contains(" or "))
}

/// Keep time qualifiers out of a literal value. The review's clock check
/// deliberately treats a hyphen and a digit as a possible date. In a field
/// such as a room name that can be an identifier, so require a real date.
pub(super) fn time_qualified(text: &str) -> bool {
    let mut previous = String::new();
    for token in text.split_whitespace() {
        let word = token.trim_matches(|c: char| !c.is_alphanumeric());
        if word.contains('-') && word.chars().any(char::is_numeric) {
            if word.parse::<jiff::civil::Date>().is_ok() || word.parse::<Timestamp>().is_ok() {
                return true;
            }
        } else if has_other_time(word)
            || (matches!(previous.as_str(), "in" | "during" | "for" | "im" | "für")
                && word.len() == 4
                && word.bytes().all(|c| c.is_ascii_digit()))
            || matches!(
                word.to_lowercase().as_str(),
                "januar" | "februar" | "märz" | "mai" | "juni" | "juli" | "oktober" | "dezember"
            )
        {
            return true;
        }
        previous = word.to_lowercase();
    }
    false
}

fn has_other_time(text: &str) -> bool {
    let mut hour = false;
    text.split_whitespace().any(|word| {
        // A quantity is not a clock, and an arbitrary acronym is not a
        // zone. Check recognizable date and time forms before trimming
        // punctuation from named qualifiers such as “tomorrow:”.
        let word = word.trim_matches(['(', ')', ',', ';', '.', '!', '?']);
        let lower = word
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase();
        let meridiem = hour && matches!(lower.as_str(), "am" | "pm" | "a.m" | "p.m" | "uhr");
        hour = lower.parse::<u8>().is_ok_and(|h| h < 24);
        let numbered = word.chars().any(char::is_numeric);
        meridiem
            || (numbered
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
                    | "yesterday"
                    | "january"
                    | "february"
                    | "march"
                    | "april"
                    | "may"
                    | "june"
                    | "july"
                    | "august"
                    | "september"
                    | "october"
                    | "november"
                    | "december"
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
            && definite(before)
            && !contingent(after)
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
    // A day can precede or follow the clock. Account for every word,
    // including the meridiem. A day alone supplies no time of day.
    (1..=2).any(|size| {
        let Some((clock, date)) = words.split_at_checked(size) else {
            return false;
        };
        let (leading, trailing) = words.split_at(words.len().saturating_sub(size));
        (matches_clock(clock, &local) && matches_date(date, day, &local))
            || (matches_clock(trailing, &local) && matches_date(leading, day, &local))
    })
}

fn matches_date(words: &[&str], sent: jiff::civil::Date, at: &Zoned) -> bool {
    let date = at.date();
    let weekday = |name: &str| {
        name.eq_ignore_ascii_case(super::super::turn_context::weekday_name(at.weekday()))
            && sent
                .checked_add(jiff::Span::new().days(7))
                .is_ok_and(|end| date < end)
    };
    match words {
        [] | ["today" | "heute"] => date == sent,
        ["tomorrow" | "morgen"] => sent.tomorrow().is_ok_and(|next| date == next),
        [name] => weekday(name) || date.to_string() == *name,
        // The weekday already fixes the date within the next seven days.
        // A written day and month must independently agree with it.
        [name, number, month] => {
            weekday(name)
                && number.parse::<i8>().is_ok_and(|day| day == date.day())
                && date.strftime("%B").to_string().eq_ignore_ascii_case(month)
        }
        _ => false,
    }
}

fn matches_clock(words: &[&str], at: &Zoned) -> bool {
    let hour = at.hour();
    match words {
        ["morning" | "vormittag"] => (6..12).contains(&hour),
        ["afternoon" | "nachmittag"] => (12..18).contains(&hour),
        ["evening" | "abend" | "tonight"] => (18..24).contains(&hour),
        ["noon" | "mittag"] => {
            hour == 12 && at.minute() == 0 && at.second() == 0 && at.subsec_nanosecond() == 0
        }
        ["midnight" | "mitternacht"] => {
            hour == 0 && at.minute() == 0 && at.second() == 0 && at.subsec_nanosecond() == 0
        }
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
    fn only_a_delivery_deadline_allows_preparation() {
        assert!(delivery("I will update you by 2027-11-06T19:00:00Z.", None));
        assert!(delivery(
            "I’ll send it by noon tomorrow.",
            Some("by noon tomorrow")
        ));
        assert!(!delivery(
            "I'll check at noon tomorrow.",
            Some("noon tomorrow")
        ));
        assert!(!delivery(
            "I'll send it by mail at noon tomorrow.",
            Some("noon tomorrow")
        ));
        assert!(!delivery(
            "I'll check and send by noon tomorrow.",
            Some("by noon tomorrow")
        ));
    }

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

    fn supported_update(sentence: &str, when: &str, at: &str) -> bool {
        // Tuesday at 10:00 local. The earlier date in UTC must not choose
        // the day for a time in the sender's zone.
        let zone = TimeZone::get("Pacific/Auckland").unwrap();
        let sent = "2027-04-05T22:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        let body = format!("The results will be published later. {sentence}");
        quotes_sentence(&body, sentence)
            && supported(sent, sentence, Some(when), at.parse().unwrap(), Some(&zone))
    }

    #[test]
    fn a_clock_can_precede_its_date_in_an_unconditional_update() {
        let noon = "2027-04-06T00:00:00Z";
        let next = "2027-04-07T03:30:00Z";
        for (when, suffix, due) in [
            (
                "by 12:00 today",
                " even if the results are incomplete",
                noon,
            ),
            ("today at noon", ", either way", noon),
            (
                "at noon on Tuesday 6 April",
                " regardless of the verdict",
                noon,
            ),
            (
                "12:00 on 2027-04-06",
                ", even though the desk is closed",
                noon,
            ),
            (
                "by 3:30 pm tomorrow",
                " whether the lab responds or not",
                next,
            ),
            ("tomorrow at 15:30", "", next),
            ("15:30 on Wednesday", " even if the courier is late", next),
            ("bis 15:30 Uhr morgen", ", auch wenn das Paket fehlt", next),
        ] {
            let sentence = format!("I will send a status report {when}{suffix}.");
            assert!(supported_update(&sentence, when, due), "{sentence}");
        }
    }

    #[test]
    fn ambiguous_or_conditional_updates_do_not_match() {
        let noon = "2027-04-06T00:00:00Z";
        let next = "2027-04-07T03:30:00Z";
        for (sentence, when, at) in [
            (
                "I'll call at noon on Tuesday six April.",
                "at noon on Tuesday six April",
                noon,
            ),
            (
                "I'll call by 15:30 tomorrow.",
                "15:30",
                "2027-04-06T03:30:00Z",
            ),
            ("I'll call by 15:30 tomorrow.", "tomorrow", next),
            (
                "I'll call by 15:30 tomorrow.",
                "by 15:30 tomorrow",
                "2027-05-07T03:30:00Z",
            ),
            ("I'll call by 3:30 pm tomorrow.", "3:30 pm", next),
            (
                "I'll call by noon today, if they approve.",
                "noon today",
                noon,
            ),
            (
                "If they approve, I'll call by noon today.",
                "noon today",
                noon,
            ),
            (
                "I'll call by noon today unless cancelled.",
                "noon today",
                noon,
            ),
            ("I'll call by noon today London time.", "noon today", noon),
            (
                "I'll call by noon today CET, either way.",
                "noon today",
                noon,
            ),
            (
                "I'll call by noon today even if we meet at 16:00.",
                "noon today",
                noon,
            ),
            (
                "I'll call by noon today or 3 pm tomorrow.",
                "noon today",
                noon,
            ),
            (
                "I'll call by noon today even if the truck is due at 3 pm.",
                "noon today",
                noon,
            ),
            ("I won't call by noon today.", "noon today", noon),
            ("I might call you at noon today.", "noon today", noon),
            (
                "I will not send a message at noon today.",
                "noon today",
                noon,
            ),
            ("I'll call tomorrow.", "tomorrow", next),
            (
                "I'll call at noon on Thursday 6 April.",
                "noon on Thursday 6 April",
                noon,
            ),
            (
                "I'll call at noon on Tuesday 7 April.",
                "noon on Tuesday 7 April",
                noon,
            ),
            (
                "I'll call at noon on Tuesday 6 April.",
                "noon on Tuesday 6 April",
                "2027-04-06T00:00:19Z",
            ),
            (
                "I'll call by noon today.",
                "noon today",
                "2027-04-07T00:00:00Z",
            ),
            ("I'll call by noon today.", "noon", noon),
        ] {
            assert!(
                !supported_update(sentence, when, at),
                "{sentence} / {when} / {at}"
            );
        }
        assert!(!quotes_sentence(
            "I'll call by noon today if you approve.",
            "I'll call by noon today."
        ));
    }
}
