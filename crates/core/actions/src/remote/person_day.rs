//! A person's day: time zone, work hours, quiet/focus windows, and intro state.

use std::fmt;

pub use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

remote_target!(tilo_app_id::apps::ASSISTANT, "assistant.day");

pub const READ: &str = "read";
pub const WATCH: &str = "watch";
pub const SET_ZONE: &str = "set-zone";
pub const SET_HOURS: &str = "set-hours";
pub const ADD_WINDOW: &str = "add-window";
pub const CHANGE_WINDOW: &str = "change-window";
pub const REMOVE_WINDOW: &str = "remove-window";
pub const START_INTRO: &str = "start-intro";
pub const PAUSE_INTRO: &str = "pause-intro";
pub const FINISH_INTRO: &str = "finish-intro";
pub const RESET_INTRO: &str = "reset-intro";

pub const TIME_FACT: &str = "time";
pub const MINUTES_PER_DAY: u16 = 24 * 60;
pub const WEEKDAYS_MASK: u8 = 0b0111_1111;
pub const DEFAULT_WORKDAYS: u8 = 0b001_1111;
pub const MAX_WINDOWS: usize = 32;
pub const MAX_LABEL_BYTES: usize = 80;
pub const MAX_ZONE_BYTES: usize = 80;
pub const MAX_ID_BYTES: usize = 80;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    #[default]
    Device,
    Person,
    Agent,
}

impl Origin {
    #[must_use]
    pub const fn may_overwrite_zone(self, existing: Self, has_zone: bool) -> bool {
        !has_zone || !matches!(self, Self::Device) || matches!(existing, Self::Device)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Intro {
    #[default]
    NotStarted,
    #[serde(rename_all = "camelCase")]
    Going { since_ms: i64 },
    #[serde(rename_all = "camelCase")]
    Paused { at_ms: i64, reoffered: bool },
    #[serde(rename_all = "camelCase")]
    Done { at_ms: i64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowKind {
    #[default]
    Quiet,
    Focus,
}

#[must_use]
pub const fn window_active_at(
    start_minute: u16,
    end_minute: u16,
    weekdays: u8,
    minute: u16,
    weekday_from_monday: u8,
) -> bool {
    let last = MINUTES_PER_DAY.saturating_sub(1);
    let (minute, start, end) = (
        if minute > last { last } else { minute },
        if start_minute > last {
            last
        } else {
            start_minute
        },
        if end_minute > last { last } else { end_minute },
    );
    let check_day = if start > end && minute < end {
        if weekday_from_monday == 0 {
            6
        } else if weekday_from_monday < 7 {
            weekday_from_monday.saturating_sub(1)
        } else {
            weekday_from_monday
        }
    } else {
        weekday_from_monday
    };
    if weekdays != 0 && (check_day >= 7 || (weekdays & (1_u8 << check_day)) == 0) {
        return false;
    }
    if start == end {
        true
    } else if start < end {
        minute >= start && minute < end
    } else {
        minute >= start || minute < end
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DayTime {
    Work,
    Focus,
    Quiet,
    #[default]
    Off,
}

impl DayTime {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Focus => "focus",
            Self::Quiet => "quiet",
            Self::Off => "off",
        }
    }
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim();
        [Self::Work, Self::Focus, Self::Quiet, Self::Off]
            .into_iter()
            .find(|v| t.eq_ignore_ascii_case(v.as_str()))
    }
}
impl fmt::Display for DayTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

wire_structs! {
    camel DayWindow { id: String, label: String, start_minute: u16, end_minute: u16, @def weekdays: u8, @str by: String, @def at_ms: i64 }
    camel_def Day { zone: String, zone_by: Origin, workdays: u8, @opt starts: Option<u16>, @opt ends: Option<u16>, quiet: Vec<DayWindow>, focus: Vec<DayWindow>, intro: Intro }
    camel_strict SetZone { zone: String, @opt origin: Option<Origin> }
    camel_strict SetHours { workdays: u8, @opt starts: Option<u16>, @opt ends: Option<u16> }
    camel_strict AddWindow { kind: WindowKind, label: String, start_minute: u16, end_minute: u16, @def weekdays: u8 }
    camel_strict ChangeWindow { kind: WindowKind, id: String, @opt label: Option<String>, @opt start_minute: Option<u16>, @opt end_minute: Option<u16>, @opt weekdays: Option<u8> }
    camel_strict RemoveWindow { kind: WindowKind, id: String }
    camel_strict PauseIntro { @def reoffered: bool }
}

impl DayWindow {
    #[must_use]
    pub const fn active_at(&self, minute: u16, weekday_from_monday: u8) -> bool {
        window_active_at(
            self.start_minute,
            self.end_minute,
            self.weekdays,
            minute,
            weekday_from_monday,
        )
    }
}

impl Day {
    #[must_use]
    pub fn has_schedule(&self) -> bool {
        (self.starts.is_some() && self.ends.is_some() && self.workdays != 0)
            || !self.quiet.is_empty()
            || !self.focus.is_empty()
    }

    #[must_use]
    pub fn time_at_in(&self, now_ms: i64, zone: &TimeZone) -> DayTime {
        let z = jiff::Timestamp::from_millisecond(now_ms)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned(zone.clone());
        let minute = u16::from(z.hour().unsigned_abs())
            .saturating_mul(60)
            .saturating_add(u16::from(z.minute().unsigned_abs()));
        self.time_at_local(minute, z.weekday().to_monday_zero_offset().unsigned_abs())
    }

    #[must_use]
    pub fn time_at_local(&self, minute: u16, weekday_from_monday: u8) -> DayTime {
        if self
            .quiet
            .iter()
            .any(|w| w.active_at(minute, weekday_from_monday))
        {
            return DayTime::Quiet;
        }
        if self
            .focus
            .iter()
            .any(|w| w.active_at(minute, weekday_from_monday))
        {
            return DayTime::Focus;
        }
        if let (Some(starts), Some(ends)) = (self.starts, self.ends)
            && self.workdays != 0
            && window_active_at(starts, ends, self.workdays, minute, weekday_from_monday)
        {
            return DayTime::Work;
        }
        DayTime::Off
    }
}

fn validate_bounded(raw: &str, max: usize, err: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > max || t.chars().any(char::is_control) {
        Err(err.to_owned())
    } else {
        Ok(t.to_owned())
    }
}

pub fn validate_zone_syntax(zone: &str) -> Result<String, String> {
    validate_bounded(
        zone,
        MAX_ZONE_BYTES,
        "A time zone must be a valid IANA name",
    )
}
pub fn validate_id(id: &str) -> Result<String, String> {
    validate_bounded(
        id,
        MAX_ID_BYTES,
        "A window id must be non-empty and bounded",
    )
}
pub fn validate_minute(minute: u16) -> Result<u16, String> {
    (minute < MINUTES_PER_DAY)
        .then_some(minute)
        .ok_or_else(|| "Time of day must be between 0 and 1439 minutes".to_owned())
}
pub fn validate_weekdays(weekdays: u8) -> Result<u8, String> {
    (weekdays & !WEEKDAYS_MASK == 0)
        .then_some(weekdays)
        .ok_or_else(|| "Weekdays use only bits 0 through 6 (Monday through Sunday)".to_owned())
}

pub fn validate_label(label: &str) -> Result<String, String> {
    let t = label.trim();
    if t.is_empty() {
        Err("A window needs a label".to_owned())
    } else if t.len() > MAX_LABEL_BYTES {
        Err("That window label is too long".to_owned())
    } else if t.chars().any(char::is_control) {
        Err("A window label cannot contain control characters".to_owned())
    } else {
        Ok(t.to_owned())
    }
}

pub fn validate_hours(workdays: u8, starts: Option<u16>, ends: Option<u16>) -> Result<(), String> {
    validate_weekdays(workdays)?;
    match (starts, ends) {
        (None, None) => Ok(()),
        (Some(s), Some(e)) => {
            if workdays == 0 {
                return Err("Work hours need at least one workday".to_owned());
            }
            validate_minute(s)?;
            validate_minute(e)?;
            if s == e {
                return Err("Work hours cannot start and end at the same minute".to_owned());
            }
            Ok(())
        }
        _ => Err("Work hours need both a start and an end, or neither".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc_ms(y: i16, mo: i8, d: i8, h: i8, m: i8) -> i64 {
        jiff::civil::date(y, mo, d)
            .at(h, m, 0, 0)
            .to_zoned(TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_millisecond()
    }
    fn win(s: u16, e: u16, w: u8) -> DayWindow {
        DayWindow {
            id: "w".into(),
            label: "w".into(),
            start_minute: s,
            end_minute: e,
            weekdays: w,
            ..DayWindow::default()
        }
    }

    #[test]
    fn windows_precedence_and_validation() {
        let (fri, sun, all_day) = (
            win(22 * 60, 7 * 60, 1 << 4),
            win(22 * 60, 7 * 60, 1 << 6),
            win(0, 0, 1 << 6),
        );
        assert!(
            !fri.active_at(180, 4)
                && fri.active_at(22 * 60, 4)
                && fri.active_at(180, 5)
                && !fri.active_at(420, 5)
        );
        assert!(
            !sun.active_at(180, 6)
                && sun.active_at(180, 0)
                && !sun.active_at(420, 0)
                && all_day.active_at(0, 6)
                && !all_day.active_at(720, 5)
        );
        let cet = TimeZone::fixed(jiff::tz::offset(1));
        let mut day = Day {
            zone: "Europe/Berlin".into(),
            zone_by: Origin::Person,
            workdays: DEFAULT_WORKDAYS,
            starts: Some(540),
            ends: Some(1020),
            quiet: vec![win(1260, 450, 0)],
            focus: vec![win(570, 690, DEFAULT_WORKDAYS)],
            intro: Intro::NotStarted,
        };
        for (h, m, want) in [
            (8, 30, DayTime::Focus),
            (11, 0, DayTime::Work),
            (17, 30, DayTime::Off),
            (20, 30, DayTime::Quiet),
        ] {
            assert_eq!(day.time_at_in(utc_ms(2026, 11, 16, h, m), &cet), want);
        }
        day.quiet.push(win(600, 660, 0));
        assert_eq!(
            day.time_at_in(utc_ms(2026, 11, 16, 9, 30), &cet),
            DayTime::Quiet
        );
        assert!(
            Origin::Device.may_overwrite_zone(Origin::Person, false)
                && !Origin::Device.may_overwrite_zone(Origin::Person, true)
                && Origin::Agent.may_overwrite_zone(Origin::Person, true)
        );
        assert!(
            DayTime::parse("  QUIET ") == Some(DayTime::Quiet)
                && validate_zone_syntax("Europe/Berlin").is_ok()
                && validate_zone_syntax("a\nb").is_err()
        );
        assert!(
            validate_hours(DEFAULT_WORKDAYS, Some(540), Some(1020)).is_ok()
                && validate_hours(0, Some(540), Some(1020)).is_err()
                && validate_hours(DEFAULT_WORKDAYS, Some(540), Some(540)).is_err()
        );
        assert!(
            !Day {
                zone: "UTC".into(),
                ..Day::default()
            }
            .has_schedule()
                && day.has_schedule()
        );
    }
}
