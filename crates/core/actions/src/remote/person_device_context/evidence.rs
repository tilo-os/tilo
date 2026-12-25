//! Which synced rows can support a profile, independently of who reads it.

use super::{
    AppUsageItem, AppsData, ContextSource, DeviceContextSections, NoteItem, NoteOrigin, ProfileData,
};

impl AppsData {
    /// Installation is inventory. A removed app may still have measured use.
    pub fn usage(&self) -> impl Iterator<Item = &AppUsageItem> {
        self.apps
            .iter()
            .filter(|app| app.minutes_30d > 0 && !app.name.trim().is_empty())
    }
}

/// The Mac orders the combined collectors newest first before signing.
/// Keep that order, including holes, throughout the prompt and audit.
pub const MAX_PROFILE_NOTES: usize = 250;

impl DeviceContextSections {
    /// Zero-based positions in the original upload. A withheld row still
    /// occupies its slot but cannot supply a valid citation.
    pub fn note_slots(&self) -> impl Iterator<Item = (usize, &NoteItem)> {
        self.notes
            .iter()
            .flatten()
            .take(MAX_PROFILE_NOTES)
            .enumerate()
            .filter(|(_, row)| !row.excerpt.trim().is_empty())
    }

    /// An installed-app list alone cannot support an activity briefing.
    /// Keep a genuine activity histogram and sparse independent evidence.
    #[must_use]
    pub fn only_app_inventory(&self) -> bool {
        self.apps.as_ref().is_some_and(|apps| {
            !apps.apps.is_empty()
                && apps.usage().next().is_none()
                && !(apps.active_hours_histogram.len() == 24
                    && apps.active_hours_histogram.iter().any(|m| *m > 0))
        }) && self
            .profile
            .as_ref()
            .is_none_or(|p| *p == ProfileData::default())
            && self
                .present_sources()
                .iter()
                .all(|s| matches!(s, ContextSource::Apps | ContextSource::Profile))
    }
}

impl NoteOrigin {
    #[must_use]
    pub fn attribution(origin: Option<Self>) -> &'static str {
        match origin {
            Some(Self::AppleNotes) => "Apple Notes excerpt (author unknown)",
            None => "Mixed Notes excerpt (origin and author unknown)",
        }
    }
}

impl NoteItem {
    /// Full reviews can read a document without knowing its author or the
    /// precise instant it was captured. Keep its original date and qualifiers.
    #[must_use]
    pub fn documentary_excerpt(&self, observed_ms: i64) -> bool {
        let admissible = match self.modified_iso.parse::<jiff::Timestamp>() {
            Ok(at) => (1..=observed_ms).contains(&at.as_millisecond()),
            Err(_) => {
                // Compare civil days only. Never assign a time or offset to
                // a date, or mistake an incomplete local time for a date.
                self.modified_iso.len() == 10
                    && self.modified_iso.as_str() >= "1970-01-01"
                    && self
                        .modified_iso
                        .parse::<jiff::civil::Date>()
                        .is_ok_and(|day| {
                            day.to_string() == self.modified_iso
                                && jiff::Timestamp::from_millisecond(observed_ms).is_ok_and(|at| {
                                    day <= at.to_zoned(jiff::tz::TimeZone::UTC).date()
                                })
                        })
            }
        };
        admissible
            && self.excerpt.len() <= 8192
            && self.excerpt.chars().count() <= 1_500
            && !self.excerpt.contains(['"', '“', '”', '«', '»'])
            && safe_document(&self.title)
            && safe_document(&self.excerpt)
    }

    /// A quotation or a civil date can inform the analysis, but cannot
    /// substantiate an individual fact, a change to it or a loose graph link.
    #[must_use]
    pub fn profile_excerpt(&self, observed_ms: i64) -> bool {
        self.documentary_excerpt(observed_ms)
            && self.modified_iso.parse::<jiff::Timestamp>().is_ok()
            && can_support_claim(&self.title)
            && can_support_claim(&self.excerpt)
    }
}

fn can_support_claim(text: &str) -> bool {
    let lower = text.to_lowercase();
    !text.contains('/')
        && !["quoted", "wrote:", "said:", "schrieb:"]
            .iter()
            .any(|tag| lower.contains(tag))
}

#[must_use]
pub fn shareable_profile_field(text: &str) -> bool {
    can_support_claim(text) && safe_document(text)
}

// Permit only a standalone calendar date in place of a slash-delimited
// token. A URL, path, extra component or invalid date still withholds the row.
fn receipt_date(token: &str) -> bool {
    let mut parts = token.trim_end_matches(['.', ',', ';']).split('/');
    let (Some(a), Some(b), Some(year), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if year.len() != 4
        || a.len() > 2
        || b.len() > 2
        || ![a, b, year]
            .iter()
            .all(|s| s.bytes().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let (Ok(a), Ok(b), Ok(year)) = (a.parse(), b.parse(), year.parse()) else {
        return false;
    };
    jiff::civil::Date::new(year, a, b).is_ok() || jiff::civil::Date::new(year, b, a).is_ok()
}

// An enabled source does not make every field suitable for a private
// profile. Never remove a qualifier or truncate a conflicting statement.
fn safe_document(text: &str) -> bool {
    if text.trim().is_empty()
        || text.contains(['@', '\\', '<', '>', '\u{200b}', '\u{feff}'])
        || text.split_whitespace().any(|token| token.contains('/') && !receipt_date(token))
        || text.chars().any(|c| (c.is_control() && !matches!(c,'\n'|'\t'))
            || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    let lower = text.to_lowercase();
    ![
        "src:",
        "passcode",
        "password",
        "passphrase",
        "passwort",
        "secret",
        "token",
        "credential",
        "recovery",
        "backup code",
        "verification code",
        "private key",
        "api_key",
        "api-key",
        "api key",
        "pin:",
        "pin code",
        "otp",
        "one-time",
        "bearer ",
        "authorization:",
        "ghp_",
        "sk-",
        "code:",
        "forwarded",
        "forwarding",
        "from:",
        "weitergeleitet",
        "copied from",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_text_keeps_its_date_and_attribution_without_proving_a_timed_claim() {
        let at = "2026-12-24T11:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        let mut row = NoteItem {
            title: "Print review".into(),
            excerpt: "The press is in the yard.".into(),
            modified_iso: "2026-12-24".into(),
            ..Default::default()
        };
        assert!(row.documentary_excerpt(at));
        assert!(!row.profile_excerpt(at));
        for date in [
            "",
            "2026-02-29",
            "2026-12-25",
            "2026-12-23T12:00",
            "2026-12-24T11:00:01Z",
        ] {
            row.modified_iso = date.into();
            assert!(!row.documentary_excerpt(at), "{date}");
        }
        row.modified_iso = "2026-12-24T11:00:00Z".into();
        assert!(row.profile_excerpt(at));
        for text in [
            "Quoted from Lin: I prefer early meetings.",
            "Lin said: I own the press.",
        ] {
            row.excerpt = text.into();
            assert!(row.documentary_excerpt(at));
            assert!(!row.profile_excerpt(at));
        }
        row.excerpt = "Paid 12/24/2026".into();
        assert!(row.documentary_excerpt(at));
        assert!(!row.profile_excerpt(at));
        for tail in [
            " /Users/test/receipt",
            " ../private",
            "/file",
            " /12/24/2026",
            " https://example.test",
            " 12/34/2026",
            " [src:note-002]",
            " password: abc",
            " lin@example.test",
            " Forwarded from: Lin",
        ] {
            row.excerpt = format!("Paid 12/24/2026{tail}");
            assert!(!row.documentary_excerpt(at), "{tail}");
        }
    }
}
