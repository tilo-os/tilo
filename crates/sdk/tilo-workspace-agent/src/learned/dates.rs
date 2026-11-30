//! Strict ISO calendar date (`YYYY-MM-DD`) and date-window validation for learned facts.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IsoDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl IsoDate {
    pub fn from_ymd(year: i32, month: u8, day: u8) -> Result<Self, String> {
        if !(1..=9999).contains(&year) {
            return Err("a fact date year must be between 0001 and 9999".to_owned());
        }
        if !(1..=12).contains(&month) {
            return Err("a fact date month must be between 01 and 12".to_owned());
        }
        if day == 0 || day > days_in_month(year, month) {
            return Err(format!(
                "a fact date day {day:02} is out of range for {year:04}-{month:02}"
            ));
        }
        Ok(Self { year, month, day })
    }

    pub fn parse(input: &str) -> Result<Self, String> {
        let bytes: [u8; 10] = input
            .trim()
            .as_bytes()
            .try_into()
            .map_err(|_| "a fact date must use YYYY-MM-DD format".to_owned())?;
        let [y0, y1, y2, y3, b'-', m0, m1, b'-', d0, d1] = bytes else {
            return Err("a fact date must use YYYY-MM-DD format".to_owned());
        };
        let year = i32::from(parse_2_digits(y0, y1)?)
            .saturating_mul(100)
            .saturating_add(i32::from(parse_2_digits(y2, y3)?));
        Self::from_ymd(year, parse_2_digits(m0, m1)?, parse_2_digits(d0, d1)?)
    }
}

impl fmt::Display for IsoDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DateWindow {
    pub starts_on: Option<IsoDate>,
    pub ends_on: Option<IsoDate>,
}

impl DateWindow {
    pub fn new(starts_on: Option<IsoDate>, ends_on: Option<IsoDate>) -> Result<Self, String> {
        if let (Some(s), Some(e)) = (starts_on, ends_on)
            && s > e
        {
            return Err(format!(
                "a fact's start date ({s}) must be on or before its end date ({e})"
            ));
        }
        Ok(Self { starts_on, ends_on })
    }

    pub fn parse(starts_on: Option<&str>, ends_on: Option<&str>) -> Result<Self, String> {
        Self::new(
            starts_on.map(IsoDate::parse).transpose()?,
            ends_on.map(IsoDate::parse).transpose()?,
        )
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.starts_on.is_none() && self.ends_on.is_none()
    }
}

const fn is_leap_year(y: i32) -> bool {
    (y.rem_euclid(4) == 0 && y.rem_euclid(100) != 0) || y.rem_euclid(400) == 0
}

const fn days_in_month(y: i32, m: u8) -> u8 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(y) => 29,
        2 => 28,
        _ => 0,
    }
}

fn parse_2_digits(a: u8, b: u8) -> Result<u8, String> {
    if a.is_ascii_digit() && b.is_ascii_digit() {
        Ok(a.saturating_sub(b'0')
            .saturating_mul(10)
            .saturating_add(b.saturating_sub(b'0')))
    } else {
        Err("a fact date must use YYYY-MM-DD digits".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dates_and_validates_windows() {
        let d = |s| IsoDate::parse(s).unwrap();
        assert_eq!(
            (
                d("2026-12-17"),
                d(" 2028-02-29 ").to_string(),
                d("2000-02-29").to_string()
            ),
            (
                IsoDate {
                    year: 2026,
                    month: 12,
                    day: 17
                },
                "2028-02-29".into(),
                "2000-02-29".into()
            )
        );
        for bad in [
            "",
            "2026-12",
            "2026-2-17",
            "2026/12/17",
            "2027-02-29",
            "1900-02-29",
            "2027-13-01",
            "2027-00-10",
            "2027-04-31",
            "0000-01-01",
            "not-a-date",
        ] {
            assert!(IsoDate::parse(bad).is_err(), "{bad:?}");
        }
        assert!(
            DateWindow::parse(None, None).unwrap().is_empty()
                && DateWindow::parse(Some("2027-02-17"), Some("2027-02-17"))
                    .unwrap()
                    .starts_on
                    == Some(d("2027-02-17"))
        );
        let b = DateWindow::parse(Some("2027-02-17"), Some("2027-05-17")).unwrap();
        assert!(
            b.starts_on < b.ends_on
                && DateWindow::parse(Some("2027-02-17"), None)
                    .unwrap()
                    .ends_on
                    .is_none()
                && DateWindow::parse(None, Some("2027-05-17"))
                    .unwrap()
                    .starts_on
                    .is_none()
        );
        for (x, y) in [
            (Some("2027-05-17"), Some("2027-02-17")),
            (Some("2027-02-29"), None),
            (None, Some("2027-04-31")),
        ] {
            assert!(DateWindow::parse(x, y).is_err());
        }
    }
}
