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

impl DeviceContextSections {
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
            None => "Imported text (origin and author unknown)",
        }
    }
}

impl NoteItem {
    /// A signed collector identifies a document, never its author. A title
    /// or folder cannot establish the origin of a historical or imported row.
    #[must_use]
    pub fn profile_excerpt(&self, observed_ms: i64) -> bool {
        self.origin == Some(NoteOrigin::AppleNotes)
            && self
                .modified_iso
                .parse::<jiff::Timestamp>()
                .is_ok_and(|at| (1..=observed_ms).contains(&at.as_millisecond()))
            && self.excerpt.len() <= 8192
            && self.excerpt.chars().count() <= 1_500
            && !self.excerpt.contains(['"', '“', '”', '«', '»'])
            && shareable_profile_field(&self.title)
            && shareable_profile_field(&self.excerpt)
    }
}

// An enabled source does not make every field suitable for a private
// profile. Omit a whole excerpt on attribution or disclosure concerns.
// Never edit out a qualifier or truncate a conflicting statement.
#[must_use]
pub fn shareable_profile_field(text: &str) -> bool {
    if text.trim().is_empty()
        || text.contains(['@', '/', '\\', '<', '>', '\u{200b}', '\u{feff}'])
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
        "quoted",
        "wrote:",
        "said:",
        "from:",
        "schrieb:",
        "weitergeleitet",
        "copied from",
    ]
    .iter()
    .any(|tag| lower.contains(tag))
}
