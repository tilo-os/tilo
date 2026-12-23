//! The device's time as it publishes it.

use serde::{Deserialize, Serialize};
use tilo_resource::NoEffect;

/// The time now, as the bar shows it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, tilo_resource::JsonSchema,
)]
pub struct Time {
    /// The minute, in the person's style (`4:28 PM`, `16:28`).
    pub clock: String,
    /// The widest minute in the person's style and language, as a bar showing [`Self::clock`]
    /// reserves room for: `12:58` in a 12-hour style reads wider than `4:28`, so a bar that keeps
    /// this width never moves as the clock ticks.
    pub clock_widest: String,
    /// Local minutes since midnight for analog faces, independent of the clock format.
    pub minute_of_day: Option<i64>,
    /// The year today falls in.
    pub year: i64,
    /// The month today falls in, 1 to 12.
    pub month: i64,
    /// The day of the month today is.
    pub day: i64,
    /// Today's weekday, 1 (Monday) to 7 (Sunday).
    pub weekday: i64,
    /// The first day of the person's week, 1 (Monday) to 7 (Sunday).
    pub week_start: i64,
    /// The month's name, in the person's language (`November`).
    pub month_name: String,
    /// How many days this month has.
    pub days_in_month: i64,
    /// The weekday the month's first day falls on, 1 to 7.
    pub first_weekday: i64,
    /// The person's week, short names, seven from the day their week starts on (`Mon`).
    pub weekdays: Vec<String>,
    /// The person's week, full names, seven from the day their week starts on (`Monday`).
    pub weekday_names: Vec<String>,
}

/// The time as a view of another language reads it (`device.time`).
#[must_use]
pub(crate) fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Time, NoEffect>("time", "Time")
}
