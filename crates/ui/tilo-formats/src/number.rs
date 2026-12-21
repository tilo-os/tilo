//! Numbers as a person reads them: digit grouping, the decimal mark, and byte sizes in the units
//! disks and memory are sold by.
//!
//! Every count, size and amount is written here through [`RegionFormats::separators`], so a
//! German person reads `1.234,5` and `38,4 MB`, an English one `1,234.5` and `38.4 MB`, and a
//! person who chose a number style reads it whatever their language. The toolkit re-exports this
//! (`ui::format`), and a tilolang host formats a `std.size` through it, so a window's own sizes
//! and an app's say the same thing.

use crate::{RegionFormats, Word, Words};

/// The **count** style: a whole count with digit grouping (`12,345`).
#[must_use]
pub fn count(n: u64, formats: RegionFormats, language: &str) -> String {
    let (group, _) = formats.separators(language);
    group_digits(&n.to_string(), group)
}

/// A number with `digits` digits after the decimal mark, grouped and marked by the person's
/// number style (`1,234.5`, `1.234,5`). A negative value keeps its sign; `-0.0` and a value that
/// rounds to zero read without one.
#[must_use]
pub fn decimal(value: f64, digits: usize, formats: RegionFormats, language: &str) -> String {
    let (group, mark) = formats.separators(language);
    let text = format!("{:.digits$}", value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::with_capacity(text.len().saturating_add(4));
    if value.is_sign_negative() && text.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        out.push('-');
    }
    out.push_str(&group_digits(whole, group));
    if !fraction.is_empty() {
        out.push(mark);
        out.push_str(fraction);
    }
    out
}

/// The units a byte count is read in: the SI decimal units sizes are sold in, the IEC binary
/// units memory is kept in, or units capped at MiB or GiB to match an editable limit. The import
/// carries the choice as a number; [`Units::from_code`] reads it, so one formatter serves all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Units {
    Decimal,
    Binary,
    Mebibytes,
    Gibibytes,
}

impl Units {
    /// The units an import's flag names: `0` decimal, `1` binary, `2` mebibytes. A flag that
    /// names none of them is no units at all, and the import traps rather than reads a size in a
    /// unit nobody asked for.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Decimal),
            1 => Some(Self::Binary),
            2 => Some(Self::Mebibytes),
            _ => None,
        }
    }
}

/// Which way a displayed value rounds: a figure that gates something never states less than the
/// truth about whether it fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rounding {
    Nearest,
    Up,
    Down,
}

/// A size, a size of a whole or a rate as a person reads it: the one question a host answers, with
/// the units the caller chose at the call site.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Quantity {
    /// A byte count: `999 B`, `38.4 MB`, or the IEC `1.2 GiB`.
    Size { bytes: u64, units: Units },
    /// Two byte counts of one thing: what has been done of what is to do (`2.2 MB of 3.6 MB`).
    SizeOf { part: u64, whole: u64, units: Units },
    /// A transfer rate: `512 B/s`, `6.7 MB/s`.
    Rate { bytes_per_sec: f64, units: Units },
}

/// `quantity` as the person reads it, in their formats and language, joining a size of a whole in
/// their words.
#[must_use]
pub fn quantity(
    quantity: Quantity,
    formats: RegionFormats,
    language: &str,
    words: &dyn Words,
) -> String {
    match quantity {
        Quantity::Size { bytes, units } => sized(bytes, units, formats, language),
        Quantity::SizeOf { part, whole, units } => {
            sized_of(part, whole, units, formats, language, words)
        }
        Quantity::Rate {
            bytes_per_sec,
            units,
        } => rate(bytes_per_sec, units, formats, language),
    }
}

/// `quantity` in the catalogues' source language and formats, for a runtime that runs no host.
#[must_use]
pub fn quantity_source(quantity: Quantity) -> String {
    match quantity {
        Quantity::Size { bytes, units } => sized_source(bytes, units),
        Quantity::SizeOf { part, whole, units } => sized_of_source(part, whole, units),
        Quantity::Rate {
            bytes_per_sec,
            units,
        } => rate_source(bytes_per_sec, units),
    }
}

/// A byte count in the units chosen: one formatter for every size a person reads, rounded down
/// so what a person has never reads as more than it is (`999,999 B` reads `999.9 kB`, not `1 MB`).
#[must_use]
pub fn sized(bytes: u64, units: Units, formats: RegionFormats, language: &str) -> String {
    sized_rounded(bytes, units, formats, language, Rounding::Down)
}

/// A byte count rounded up, so a requirement never reads as less than it is.
#[must_use]
pub fn sized_up(bytes: u64, units: Units, formats: RegionFormats, language: &str) -> String {
    sized_rounded(bytes, units, formats, language, Rounding::Up)
}

/// A byte count rounded down, so free space never reads as more than it is: the same rounding
/// every size a person reads takes, named at the figures where overstating is the danger.
#[must_use]
pub fn sized_down(bytes: u64, units: Units, formats: RegionFormats, language: &str) -> String {
    sized_rounded(bytes, units, formats, language, Rounding::Down)
}

fn sized_rounded(
    bytes: u64,
    units: Units,
    formats: RegionFormats,
    language: &str,
    rounding: Rounding,
) -> String {
    const DECIMAL: [&str; 7] = ["B", "kB", "MB", "GB", "TB", "PB", "EB"];
    const BINARY: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    match units {
        Units::Decimal => scaled(bytes, 1000.0, &DECIMAL, formats, language, rounding),
        Units::Binary => scaled(bytes, 1024.0, &BINARY, formats, language, rounding),
        Units::Gibibytes => scaled(bytes, 1024.0, &BINARY[..4], formats, language, rounding),
        Units::Mebibytes => mebibytes_rounded(bytes, formats, language, rounding),
    }
}

/// The **mebibyte** style: a byte count in mebibytes, never rescaled upward (`1024 MiB`), so a
/// limit and the field that edits it read in one unit; below a mebibyte it reads in the step that
/// fits, so a small limit never reads as `0 MiB`.
fn mebibytes_rounded(
    bytes: u64,
    formats: RegionFormats,
    language: &str,
    rounding: Rounding,
) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1_048_576.0;
    if bytes < 1024 {
        return format!("{} B", count(bytes, formats, language));
    }
    if bytes < 1_048_576 {
        let value = as_float(bytes) / KIB;
        let shown = match rounding {
            Rounding::Nearest => rounded(value, fractional_digits(value), rounding),
            _ => rounded(value, 1, rounding),
        };
        if shown < KIB {
            return format!(
                "{} KiB",
                decimal(shown, fractional_digits(shown), formats, language)
            );
        }
    }
    let value = as_float(bytes) / MIB;
    let shown = match rounding {
        Rounding::Nearest => value,
        _ => rounded(value, 1, rounding),
    };
    format!(
        "{} MiB",
        decimal(shown, fractional_digits(shown), formats, language)
    )
}

/// How many fractional digits a scaled number shows: one, unless it reads as a whole number at
/// that precision (`1.5 MB`, but `2 MB`, never `2.0 MB`).
#[must_use]
fn fractional_digits(value: f64) -> usize {
    usize::from(!format!("{value:.1}").ends_with(".0"))
}

/// Divide `value` by `base` until below one step, or until the last unit: the scaled value and
/// the unit it is read in. Every scaled style (sizes, memory, rates) picks its unit here, so the
/// step between units is one rule.
fn tier(mut value: f64, base: f64, units: usize) -> (f64, usize) {
    let mut unit = 0;
    while value >= base && unit < units.saturating_sub(1) {
        value /= base;
        unit = unit.saturating_add(1);
    }
    (value, unit)
}

/// A scaled value at the precision it will be shown with: what rounding does to it before the
/// unit is chosen.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "display rounding of a scaled float: the value is finite and within a person's sizes"
)]
fn rounded(value: f64, digits: usize, rounding: Rounding) -> f64 {
    let factor = 10_f64.powi(i32::try_from(digits).unwrap_or(i32::MAX));
    let scaled = value * factor;
    let whole = match rounding {
        Rounding::Nearest => scaled.round(),
        Rounding::Up => scaled.ceil(),
        Rounding::Down => scaled.floor(),
    };
    whole / factor
}

/// The digits a value is settled at: whole bytes in the base unit, one digit in every larger
/// unit, so a value that would print as `1,000` steps up a unit instead.
fn settle_digits(value: f64, unit: usize, rounding: Rounding) -> usize {
    if unit == 0 {
        0
    } else if rounding == Rounding::Nearest {
        fractional_digits(value)
    } else {
        1
    }
}

/// Step up a unit while showing `value` at its digits would round it to `base` (`999,999 B`
/// reads `1 MB`, never `1,000 kB`).
#[allow(
    clippy::arithmetic_side_effects,
    reason = "display scaling of a finite float by its unit's base"
)]
fn settled(
    mut value: f64,
    mut unit: usize,
    base: f64,
    units: usize,
    digits: Option<usize>,
    rounding: Rounding,
) -> (f64, usize) {
    while unit + 1 < units {
        let digits = digits.unwrap_or_else(|| settle_digits(value, unit, rounding));
        if rounded(value, digits, rounding) >= base {
            value /= base;
            unit += 1;
        } else {
            break;
        }
    }
    (value, unit)
}

/// Divide by `base` until below one step; whole bytes print with no decimal, larger units with one.
fn scaled(
    n: u64,
    base: f64,
    units: &[&str],
    formats: RegionFormats,
    language: &str,
    rounding: Rounding,
) -> String {
    let at = tier(as_float(n), base, units.len());
    let (value, unit) = settled(at.0, at.1, base, units.len(), None, rounding);
    let name = units.get(unit).copied().unwrap_or_default();
    if unit == 0 {
        format!("{} {name}", count(n, formats, language))
    } else {
        let shown = match rounding {
            Rounding::Nearest => value,
            _ => rounded(value, settle_digits(value, unit, rounding), rounding),
        };
        format!(
            "{} {name}",
            decimal(shown, fractional_digits(shown), formats, language)
        )
    }
}

/// A byte count in the catalogues' source language and the units chosen, for machine-facing
/// text: `2.2 MB`, `1.2 GiB`.
#[must_use]
pub fn sized_source(bytes: u64, units: Units) -> String {
    let formats = RegionFormats::default();
    sized(bytes, units, formats, "en")
}

/// [`sized_up`] in the catalogues' source language.
#[must_use]
pub fn sized_source_up(bytes: u64, units: Units) -> String {
    sized_up(bytes, units, RegionFormats::default(), "en")
}

/// [`sized_down`] in the catalogues' source language.
#[must_use]
pub fn sized_source_down(bytes: u64, units: Units) -> String {
    sized_down(bytes, units, RegionFormats::default(), "en")
}

/// A transfer rate from bytes per second, in the units chosen (`512 B/s`, `6.7 MB/s`, or the
/// binary `6.4 MiB/s`). Mebibytes are never rescaled upward, as a size in them is not: a limit in
/// mebibytes reads a rate in mebibytes too (`4768.4 MiB/s`). Negative rates read as zero, and a
/// rate with no bound reads `∞`.
#[must_use]
pub fn rate(bytes_per_sec: f64, units: Units, formats: RegionFormats, language: &str) -> String {
    const DECIMAL: [&str; 7] = ["B/s", "kB/s", "MB/s", "GB/s", "TB/s", "PB/s", "EB/s"];
    const BINARY: [&str; 7] = ["B/s", "KiB/s", "MiB/s", "GiB/s", "TiB/s", "PiB/s", "EiB/s"];
    const MEBIBYTES: [&str; 3] = ["B/s", "KiB/s", "MiB/s"];
    let bounded = bytes_per_sec.max(0.0);
    if bounded.is_infinite() {
        return "\u{221e}".to_owned();
    }
    let (base, names): (f64, &[&str]) = match units {
        Units::Decimal => (1000.0, &DECIMAL),
        Units::Binary => (1024.0, &BINARY),
        Units::Mebibytes => (1024.0, &MEBIBYTES),
        Units::Gibibytes => (1024.0, &BINARY[..4]),
    };
    let at = tier(bounded, base, names.len());
    let (value, unit) = settled(at.0, at.1, base, names.len(), None, Rounding::Nearest);
    let digits = if unit == 0 {
        0
    } else {
        fractional_digits(value)
    };
    format!(
        "{} {}",
        decimal(value, digits, formats, language),
        names.get(unit).copied().unwrap_or_default()
    )
}

/// [`rate`] in the catalogues' source language and formats, for text a machine reads.
#[must_use]
pub fn rate_source(bytes_per_sec: f64, units: Units) -> String {
    rate(bytes_per_sec, units, RegionFormats::default(), "en")
}

/// A signed amount of memory with `digits` fractional digits, for chart axes whose ticks need a
/// fixed precision (`-1.50 GiB`).
#[must_use]
pub fn memory_value(value: f64, digits: usize, formats: RegionFormats, language: &str) -> String {
    const UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let at = tier(value.abs(), 1024.0, UNITS.len());
    let (scaled, unit) = settled(
        at.0,
        at.1,
        1024.0,
        UNITS.len(),
        Some(digits),
        Rounding::Nearest,
    );
    format!(
        "{} {}",
        decimal(scaled.copysign(value), digits, formats, language),
        UNITS.get(unit).copied().unwrap_or_default()
    )
}

/// A byte count as a float: display only, where precision beyond f64's mantissa is unobservable
/// at the scale a person reads.
#[allow(
    clippy::cast_precision_loss,
    reason = "a byte count out past 2^53 is not a number a person reads; the rounding is display"
)]
fn as_float(n: u64) -> f64 {
    n as f64
}

/// Two sizes of one thing as a person reads them: what has been done of what is to do
/// (`2.2 MB of 3.6 MB`, `1.2 GiB von 16 GiB`). The joining words are the catalogue's
/// (`size-of`), so every language says the relation its own way.
#[must_use]
pub fn sized_of(
    part: u64,
    whole: u64,
    units: Units,
    formats: RegionFormats,
    language: &str,
    words: &dyn Words,
) -> String {
    let part = sized(part, units, formats, language);
    let whole = sized(whole, units, formats, language);
    words.word(
        "size-of",
        &[("part", Word::Text(part)), ("whole", Word::Text(whole))],
    )
}

/// Two sizes of one thing in the catalogues' source language, for a host whose catalogue holds
/// no message for it: `2.2 MB of 3.6 MB`.
#[must_use]
pub fn sized_of_source(part: u64, whole: u64, units: Units) -> String {
    format!(
        "{} of {}",
        sized_source(part, units),
        sized_source(whole, units)
    )
}

/// Group `digits` in threes with `separator` (`12,345`, `1.234.567`).
#[must_use]
pub fn group_digits(digits: &str, separator: &str) -> String {
    let len = digits.len();
    let mut out =
        String::with_capacity(len.saturating_add((len / 3).saturating_mul(separator.len())));
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && len.saturating_sub(index).is_multiple_of(3) {
            out.push_str(separator);
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NumberStyle, RegionFormats};

    fn english() -> RegionFormats {
        RegionFormats::default()
    }

    #[test]
    fn a_size_reads_in_the_languages_numbers() {
        assert_eq!(sized(999, Units::Decimal, english(), "en-US"), "999 B");
        assert_eq!(sized(1000, Units::Decimal, english(), "en-US"), "1 kB");
        assert_eq!(
            sized(1_500_000, Units::Decimal, english(), "en-US"),
            "1.5 MB"
        );
        assert_eq!(
            sized(38_400_000, Units::Decimal, english(), "de-DE"),
            "38,4 MB"
        );
        assert_eq!(
            sized(83_900_000_000, Units::Decimal, english(), "de-DE"),
            "83,9 GB"
        );
        assert_eq!(
            sized(1_500_000_000_000_000, Units::Decimal, english(), "en-US"),
            "1.5 PB"
        );
        let comma = RegionFormats {
            number: Some(NumberStyle::DecimalComma),
            ..RegionFormats::default()
        };
        assert_eq!(sized(1_500_000, Units::Decimal, comma, "en-US"), "1,5 MB");
    }

    #[test]
    fn units_read_from_an_import_code() {
        assert_eq!(Units::from_code(0), Some(Units::Decimal));
        assert_eq!(Units::from_code(1), Some(Units::Binary));
        assert_eq!(Units::from_code(2), Some(Units::Mebibytes));
        assert_eq!(Units::from_code(3), None);
        assert_eq!(Units::from_code(-1), None);
    }

    #[test]
    fn a_decimal_size_reads_in_its_tiers() {
        let english = RegionFormats::default();
        for (bytes, want) in [
            (0, "0 B"),
            (1, "1 B"),
            (999, "999 B"),
            (1_000, "1 kB"),
            (1_023, "1 kB"),
            (1_024, "1 kB"),
            (1_500, "1.5 kB"),
            (999_999, "999.9 kB"),
            (1_000_000, "1 MB"),
            (1_048_576, "1 MB"),
            (1_500_000, "1.5 MB"),
            (1_073_741_824, "1 GB"),
            (5_000_000_000, "5 GB"),
            (u64::MAX, "18.4 EB"),
        ] {
            assert_eq!(
                sized(bytes, Units::Decimal, english, "en"),
                want,
                "bytes={bytes}"
            );
        }
    }

    #[test]
    fn a_binary_size_reads_in_its_tiers() {
        let english = RegionFormats::default();
        for (bytes, want) in [
            (0, "0 B"),
            (1, "1 B"),
            (999, "999 B"),
            (1_000, "1,000 B"),
            (1_500, "1.4 KiB"),
            (999_999, "976.5 KiB"),
            (1_000_000, "976.5 KiB"),
            (1_500_000, "1.4 MiB"),
            (5_000_000_000, "4.6 GiB"),
            (u64::MAX, "16 EiB"),
        ] {
            assert_eq!(
                sized(bytes, Units::Binary, english, "en"),
                want,
                "bytes={bytes}"
            );
        }
    }

    #[test]
    fn a_rate_reads_in_the_units_chosen() {
        let english = RegionFormats::default();
        assert_eq!(rate(0.0, Units::Decimal, english, "en"), "0 B/s");
        assert_eq!(rate(512.0, Units::Decimal, english, "en"), "512 B/s");
        assert_eq!(rate(6_710_886.0, Units::Decimal, english, "en"), "6.7 MB/s");
        assert_eq!(rate(999.7, Units::Decimal, english, "en"), "1 kB/s");
        assert_eq!(rate(1e16, Units::Decimal, english, "en"), "10 PB/s");
        assert_eq!(
            rate(f64::INFINITY, Units::Decimal, english, "en"),
            "\u{221e}"
        );
        assert_eq!(
            rate(f64::NEG_INFINITY, Units::Decimal, english, "en"),
            "0 B/s"
        );
        assert_eq!(rate(-1.0, Units::Decimal, english, "en"), "0 B/s");
        assert_eq!(rate(1024.0, Units::Binary, english, "en"), "1 KiB/s");
        assert_eq!(rate(6_710_886.0, Units::Binary, english, "en"), "6.4 MiB/s");
        // A mebibyte rate never rescales upward, as a size in mebibytes does not.
        assert_eq!(rate(512.0, Units::Mebibytes, english, "en"), "512 B/s");
        assert_eq!(
            rate(524_288.0, Units::Mebibytes, english, "en"),
            "512 KiB/s"
        );
        assert_eq!(
            rate(6_710_886.0, Units::Mebibytes, english, "en"),
            "6.4 MiB/s"
        );
        assert_eq!(
            rate(5_000_000_000.0, Units::Mebibytes, english, "en"),
            "4,768.4 MiB/s"
        );
    }

    #[test]
    fn a_chart_memory_value_keeps_its_sign_and_its_digits() {
        let english = RegionFormats::default();
        assert_eq!(
            memory_value(1.5 * 1_073_741_824.0, 2, english, "en"),
            "1.50 GiB"
        );
        assert_eq!(
            memory_value(-1.5 * 1_073_741_824.0, 1, english, "en"),
            "-1.5 GiB"
        );
        // Two digits settle at two digits: 1,023.97 B does not step up to 1.00 KiB.
        assert_eq!(memory_value(1023.97, 2, english, "en"), "1,023.97 B");
    }

    #[test]
    fn a_gating_figure_rounds_away_from_the_danger() {
        let english = RegionFormats::default();
        for (bytes, up, down) in [
            (1_000_040_000, "1.1 GB", "1 GB"),
            (5_000_000_000, "5 GB", "5 GB"),
            (4_960_000_000, "5 GB", "4.9 GB"),
            (999_940, "1 MB", "999.9 kB"),
        ] {
            assert_eq!(
                sized_up(bytes, Units::Decimal, english, "en"),
                up,
                "needs {bytes}"
            );
            assert_eq!(
                sized_down(bytes, Units::Decimal, english, "en"),
                down,
                "free {bytes}"
            );
        }
        assert_eq!(
            sized_down(4_960_000_000, Units::Binary, english, "en"),
            "4.6 GiB"
        );
        assert_eq!(
            sized_up(5_368_709_120, Units::Binary, english, "en"),
            "5 GiB"
        );
    }

    #[test]
    fn two_sizes_of_one_thing_read_in_the_languages_words() {
        struct Joining(&'static str);

        impl crate::Words for Joining {
            fn word(&self, key: &str, args: &[(&str, crate::Word)]) -> String {
                assert_eq!(key, "size-of");
                let said = |name: &str| match args.iter().find(|(key, _)| *key == name) {
                    Some((_, crate::Word::Text(text))) => text.clone(),
                    other => panic!("{name}: {other:?}"),
                };
                format!("{} {} {}", said("part"), self.0, said("whole"))
            }
        }

        assert_eq!(
            sized_of(
                2_202_009,
                3_565_158,
                Units::Decimal,
                english(),
                "en-US",
                &Joining("of")
            ),
            "2.2 MB of 3.5 MB"
        );
        assert_eq!(
            sized_of(
                2_202_009,
                3_565_158,
                Units::Decimal,
                english(),
                "de-DE",
                &Joining("von")
            ),
            "2,2 MB von 3,5 MB"
        );
        assert_eq!(
            sized_of(
                1_288_490_188,
                17_179_869_184,
                Units::Binary,
                english(),
                "en-US",
                &Joining("of")
            ),
            "1.1 GiB of 16 GiB"
        );
        assert_eq!(
            sized_of(
                1_288_490_188,
                17_179_869_184,
                Units::Binary,
                english(),
                "de-DE",
                &Joining("von")
            ),
            "1,1 GiB von 16 GiB"
        );
        assert_eq!(
            sized_of_source(38_400_000, 92_200_000, Units::Decimal),
            "38.4 MB of 92.2 MB"
        );
        assert_eq!(
            sized_of_source(1_288_490_188, 17_179_869_184, Units::Binary),
            "1.1 GiB of 16 GiB"
        );
    }

    #[test]
    fn memory_reads_in_its_own_units() {
        assert_eq!(sized(1023, Units::Binary, english(), "en-US"), "1,023 B");
        assert_eq!(sized(1024, Units::Binary, english(), "en-US"), "1 KiB");
        assert_eq!(
            sized(5 * 1024 * 1024, Units::Binary, english(), "en-US"),
            "5 MiB"
        );
        assert_eq!(
            sized(26_843_545_600, Units::Binary, english(), "de-DE"),
            "25 GiB"
        );
    }

    #[test]
    fn disk_limits_keep_gib_steps_and_round_in_the_safe_direction() {
        let bytes = (1025_u64 << 30) + (1 << 20);
        assert_eq!(
            sized(bytes, Units::Gibibytes, english(), "en-US"),
            "1,025 GiB"
        );
        assert_eq!(
            sized_up(bytes, Units::Gibibytes, english(), "de-DE"),
            "1.025,1 GiB"
        );
    }

    #[test]
    fn mebibytes_keep_their_unit_and_group_as_the_person_reads() {
        assert_eq!(
            sized(1_073_741_824, Units::Mebibytes, english(), "en-US"),
            "1,024 MiB"
        );
        assert_eq!(
            sized(1_073_741_824, Units::Mebibytes, english(), "de-DE"),
            "1.024 MiB"
        );
        assert_eq!(
            sized(524_288, Units::Mebibytes, english(), "en-US"),
            "512 KiB"
        );
        assert_eq!(
            sized(524_288, Units::Mebibytes, english(), "de-DE"),
            "512 KiB"
        );
        assert_eq!(
            sized(26_214_400, Units::Mebibytes, english(), "en-US"),
            "25 MiB"
        );
        assert_eq!(
            sized(40_000, Units::Mebibytes, english(), "en-US"),
            "39 KiB"
        );
        assert_eq!(
            sized(256 * 1024, Units::Mebibytes, english(), "en-US"),
            "256 KiB"
        );
        assert_eq!(sized(0, Units::Mebibytes, english(), "de-DE"), "0 B");
    }
}
