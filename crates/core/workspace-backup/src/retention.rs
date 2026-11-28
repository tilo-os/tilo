//! Which runs a backup keeps.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// How many runs of each class a backup keeps, per workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    pub hourly: u32,
    pub daily: u32,
    pub weekly: u32,
    pub monthly: u32,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            hourly: 24,
            daily: 7,
            weekly: 4,
            monthly: 12,
        }
    }
}

/// The bucket of one retention class a time falls in.
type Period = fn(u64) -> i64;

/// The runs `policy` keeps of `stored` (each a run's name and the second it was made, and
/// whether a person kept it until removed): for each of the last `hourly` hours, `daily` days,
/// `weekly` weeks (Monday to Sunday) and `monthly` months that hold a run, the newest one in it
/// (UTC) of those not kept until removed; every run kept until removed besides; and always the newest run of all, so a policy of zeros
/// never empties a backup.
#[must_use]
pub fn retained(stored: &[(String, u64, bool)], policy: &Retention) -> BTreeSet<String> {
    let mut newest_first: Vec<&(String, u64, bool)> = stored.iter().collect();
    newest_first.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let mut keep: BTreeSet<String> = stored
        .iter()
        .filter(|(_, _, kept)| *kept)
        .map(|(name, _, _)| name.clone())
        .collect();
    if let Some((newest, _, _)) = newest_first.first() {
        keep.insert(newest.clone());
    }
    let periods: [(u32, Period); 4] = [
        (policy.hourly, |secs| bucket(secs / 3_600)),
        (policy.daily, |secs| bucket(secs / 86_400)),
        // 1970-01-01 was a Thursday: shifting by three days starts each week on a Monday.
        (policy.weekly, |secs| {
            bucket((secs / 86_400).saturating_add(3) / 7)
        }),
        (policy.monthly, |secs| month_of(secs / 86_400)),
    ];
    for (count, period) in periods {
        let mut seen = BTreeSet::new();
        // A run kept until removed is kept besides the policy, never in place of a period's.
        for (name, at, _) in newest_first.iter().filter(|(_, _, kept)| !kept) {
            if seen.len() >= count as usize {
                break;
            }
            if seen.insert(period(*at)) {
                keep.insert(name.clone());
            }
        }
    }
    keep
}

/// A count of periods as the bucket it names: past what an i64 holds, every count is the last
/// bucket.
fn bucket(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// The month (`year * 12 + month`) of a day counted from 1970-01-01, by the civil calendar.
fn month_of(days: u64) -> i64 {
    let z = bucket(days).saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let day_of_era = z.saturating_sub(era.saturating_mul(146_097));
    let year_of_era = day_of_era
        .saturating_sub(day_of_era / 1_460)
        .saturating_add(day_of_era / 36_524)
        .saturating_sub(day_of_era / 146_096)
        / 365;
    let day_of_year = day_of_era.saturating_sub(
        year_of_era
            .saturating_mul(365)
            .saturating_add(year_of_era / 4)
            .saturating_sub(year_of_era / 100),
    );
    let shifted_month = day_of_year.saturating_mul(5).saturating_add(2) / 153;
    let month = if shifted_month < 10 {
        shifted_month.saturating_add(3)
    } else {
        shifted_month.saturating_sub(9)
    };
    let year = year_of_era
        .saturating_add(era.saturating_mul(400))
        .saturating_add(i64::from(month <= 2));
    year.saturating_mul(12).saturating_add(month)
}
