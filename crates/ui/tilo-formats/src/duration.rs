//! Lengths of time, as literals write them: `7d`, `-30d`, `5m` (search.md, "Types, references and paths"). A
//! duration is a value of its own: a moment or a day moves by it, two moments or two days apart are one, and
//! a filter resolves it against the time it is asked at.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::doc_markdown,
    clippy::single_match_else,
    clippy::missing_panics_doc,
    clippy::missing_errors_doc,
    clippy::cast_precision_loss,
    clippy::format_push_string,
    reason = "calendar arithmetic over days and seconds a person types: the years, days and words \
              read are bounded by what was typed, and a text that reads as none is `None`"
)]

// The units are the lexer's: which suffix makes a number a duration is what it reads, and the seconds each is
// worth is what turns the literal into a value.
pub use tilolang_lex::duration::UNITS;

/// The seconds `amount` of `unit` make; `None` for a unit that is none of [`UNITS`] or an amount too large.
#[must_use]
pub fn seconds(amount: i64, unit: &str) -> Option<i64> {
    let (_, each) = UNITS.iter().find(|(u, _)| *u == unit)?;
    amount.checked_mul(*each)
}

/// The seconds `secs` reads as, in the largest unit that divides it: `90s`, `30m`, `2h`, `3d`, `1w`; `0s` for
/// none.
#[must_use]
pub fn text(secs: i64) -> String {
    if secs == 0 {
        return "0s".to_owned();
    }
    let sign = if secs < 0 { "-" } else { "" };
    let secs = secs.unsigned_abs();
    let (amount, unit) = UNITS
        .iter()
        .rev()
        .find(|(_, each)| secs.is_multiple_of(u64::try_from(*each).unwrap_or(1)))
        .map_or((secs, "s"), |(unit, each)| {
            (secs / u64::try_from(*each).unwrap_or(1), *unit)
        });
    format!("{sign}{amount}{unit}")
}

/// The seconds `text` reads as, one part or several: `90m`, `2h 30m`, `1d 2h`; `None` when a part is not an
/// amount of a unit. A leading `-` or `+` signs them all.
#[must_use]
pub fn secs(text: &str) -> Option<i64> {
    let text = text.trim();
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let mut total: i64 = 0;
    let mut parts = 0usize;
    for part in rest.split_whitespace() {
        let (amount, unit) = parse(part)?;
        total = total.checked_add(seconds(amount, unit)?)?;
        parts += 1;
    }
    if parts == 0 {
        return None;
    }
    total.checked_mul(sign)
}

#[must_use]
pub fn parse(text: &str) -> Option<(i64, &'static str)> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    let (number, unit) = digits.split_at(end);
    let (unit, _) = UNITS.iter().find(|(u, _)| *u == unit)?;
    if number.is_empty() {
        return None;
    }
    let amount: i64 = number.parse().ok()?;
    Some((
        if text.starts_with('-') {
            -amount
        } else {
            amount
        },
        unit,
    ))
}
