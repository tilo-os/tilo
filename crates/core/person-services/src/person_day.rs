//! A person's day (time zone, work hours, quiet/focus windows, and intro state),
//! persisted privately per person and profile under `so.tilo.assistant` / `assistant.day`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::remote::person_day::{
    self, AddWindow, ChangeWindow, Day, DayWindow, Intro, MAX_WINDOWS, Origin, PauseIntro,
    RemoveWindow, SetHours, SetZone, TimeZone, WindowKind, validate_hours, validate_id,
    validate_label, validate_minute, validate_weekdays, validate_zone_syntax,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_doc_store::{PersonJsonCache, short_id};
use crate::person_profiles::{DEFAULT_PROFILE_ID, is_valid_profile_id};
use crate::person_settings::{answer, argument};

pub const KIND: &str = person_day::RESOURCE;
const MAX_DAY_STORE_BYTES: u64 = 512 * 1024;
const ERR_TOO_LARGE: &str = "day settings exceed storage limit";

fn canonical_iana(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("floating") {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("utc") || trimmed.eq_ignore_ascii_case("etc/utc") {
        return Some("UTC".to_owned());
    }
    let tz = TimeZone::get(trimmed).ok()?;
    let iana = tz.iana_name()?;
    if iana.eq_ignore_ascii_case("etc/utc") || iana.eq_ignore_ascii_case("utc") {
        Some("UTC".to_owned())
    } else {
        Some(iana.to_owned())
    }
}

fn resolve_iana(raw: &str) -> Option<TimeZone> {
    let canonical = canonical_iana(raw)?;
    TimeZone::get(&canonical).ok()
}

pub fn validate_zone(zone: &str) -> Result<String, String> {
    let trimmed = validate_zone_syntax(zone)?;
    canonical_iana(&trimmed).ok_or_else(|| "That is not a valid IANA time zone".to_owned())
}

#[must_use]
pub fn resolve_zone(zone: &str, fallback: &TimeZone) -> TimeZone {
    resolve_iana(zone).unwrap_or_else(|| fallback.clone())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DayStore {
    #[serde(default)]
    profiles: BTreeMap<String, Day>,
}

impl DayStore {
    fn day_for(&self, profile_id: &str) -> Day {
        self.profiles.get(profile_id).cloned().unwrap_or_default()
    }

    fn day_mut(&mut self, profile_id: &str) -> &mut Day {
        self.profiles.entry(profile_id.to_owned()).or_default()
    }
}

pub(crate) type DayCache = PersonJsonCache<DayStore>;

fn caller_may_day(who: &PersonCaller, action: &str) -> bool {
    match who {
        PersonCaller::Person { .. } => true,
        PersonCaller::Agent { own, .. } => match action {
            person_day::READ | person_day::WATCH => true,
            person_day::RESET_INTRO => false,
            _ => *own,
        },
    }
}

fn apply_set_zone(day: &mut Day, zone: &str, origin: Origin) -> Result<bool, String> {
    let canonical = validate_zone(zone)?;
    if !origin.may_overwrite_zone(day.zone_by, !day.zone.is_empty()) {
        return Ok(false);
    }
    if day.zone == canonical && day.zone_by == origin {
        return Ok(false);
    }
    day.zone = canonical;
    day.zone_by = origin;
    Ok(true)
}

fn apply_set_hours(day: &mut Day, args: &SetHours) -> Result<bool, String> {
    validate_hours(args.workdays, args.starts, args.ends)?;
    day.workdays = args.workdays;
    day.starts = args.starts;
    day.ends = args.ends;
    Ok(true)
}

fn windows_mut(day: &mut Day, kind: WindowKind) -> &mut Vec<DayWindow> {
    match kind {
        WindowKind::Quiet => &mut day.quiet,
        WindowKind::Focus => &mut day.focus,
    }
}

fn apply_add_window(
    day: &mut Day,
    window: &AddWindow,
    by: &str,
    now_ms: i64,
) -> Result<bool, String> {
    let label = validate_label(&window.label)?;
    let start_minute = validate_minute(window.start_minute)?;
    let end_minute = validate_minute(window.end_minute)?;
    let weekdays = validate_weekdays(window.weekdays)?;
    let list = windows_mut(day, window.kind);
    if list.len() >= MAX_WINDOWS {
        return Err(format!("At most {MAX_WINDOWS} windows are allowed"));
    }
    list.push(DayWindow {
        id: short_id("w_", 12),
        label,
        start_minute,
        end_minute,
        weekdays,
        by: by.trim().to_owned(),
        at_ms: now_ms,
    });
    Ok(true)
}

fn apply_change_window(
    day: &mut Day,
    change: ChangeWindow,
    by: &str,
    now_ms: i64,
) -> Result<bool, String> {
    let id = validate_id(&change.id)?;
    let list = windows_mut(day, change.kind);
    let existing = list
        .iter_mut()
        .find(|w| w.id == id)
        .ok_or_else(|| "No window matches that id".to_owned())?;
    if let Some(label) = change.label {
        existing.label = validate_label(&label)?;
    }
    if let Some(start) = change.start_minute {
        existing.start_minute = validate_minute(start)?;
    }
    if let Some(end) = change.end_minute {
        existing.end_minute = validate_minute(end)?;
    }
    if let Some(weekdays) = change.weekdays {
        existing.weekdays = validate_weekdays(weekdays)?;
    }
    by.trim().clone_into(&mut existing.by);
    existing.at_ms = now_ms;
    Ok(true)
}

fn apply_remove_window(day: &mut Day, remove: &RemoveWindow) -> Result<bool, String> {
    let id = validate_id(&remove.id)?;
    let list = windows_mut(day, remove.kind);
    let before = list.len();
    list.retain(|w| w.id != id);
    if list.len() == before {
        return Err("No window matches that id".to_owned());
    }
    Ok(true)
}

fn apply_start_intro(day: &mut Day, now_ms: i64) -> Result<bool, String> {
    match day.intro {
        Intro::Done { .. } => Err("The intro is already finished".to_owned()),
        Intro::Going { .. } => Ok(false),
        Intro::NotStarted | Intro::Paused { .. } => {
            day.intro = Intro::Going { since_ms: now_ms };
            Ok(true)
        }
    }
}

fn apply_pause_intro(day: &mut Day, reoffered: bool, at_ms: i64) -> Result<bool, String> {
    match day.intro {
        Intro::Done { .. } => Err("The intro is already finished".to_owned()),
        Intro::Paused {
            at_ms: prev_at,
            reoffered: prev_reoffered,
        } => {
            if prev_reoffered == reoffered {
                Ok(false)
            } else {
                day.intro = Intro::Paused {
                    at_ms: prev_at,
                    reoffered: prev_reoffered || reoffered,
                };
                Ok(true)
            }
        }
        Intro::NotStarted | Intro::Going { .. } => {
            day.intro = Intro::Paused { at_ms, reoffered };
            Ok(true)
        }
    }
}

fn apply_finish_intro(day: &mut Day, now_ms: i64) -> bool {
    if matches!(day.intro, Intro::Done { .. }) {
        return false;
    }
    day.intro = Intro::Done { at_ms: now_ms };
    true
}

impl PersonServices {
    fn day_store_path(&self, person: &[u8; 32]) -> PathBuf {
        self.person_settings_root(person)
            .join("assistant")
            .join("day.json")
    }

    fn day_profile_id(&self, person: &[u8; 32], workspace: Option<&str>) -> String {
        workspace.filter(|ws| !ws.is_empty()).map_or_else(
            || DEFAULT_PROFILE_ID.to_owned(),
            |ws| self.profile_id_for_workspace(person, ws),
        )
    }

    fn load_day_for_profile(&self, person: &[u8; 32], profile_id: &str) -> (Day, Option<TimeZone>) {
        let store = self.inner.day.read_or_load(
            person,
            &self.day_store_path(person),
            MAX_DAY_STORE_BYTES,
            "day",
        );
        let day = store.day_for(profile_id);
        let zone = resolve_iana(&day.zone);
        (day, zone)
    }

    #[must_use]
    pub fn person_day(&self, person: &[u8; 32]) -> Day {
        self.person_day_in(person, None)
    }

    #[must_use]
    pub fn person_day_in(&self, person: &[u8; 32], workspace: Option<&str>) -> Day {
        let profile = self.day_profile_id(person, workspace);
        self.load_day_for_profile(person, &profile).0
    }

    #[must_use]
    pub fn person_day_and_zone(&self, person: &[u8; 32]) -> (Day, TimeZone) {
        self.person_day_and_zone_in(person, None)
    }

    #[must_use]
    pub fn person_day_and_zone_in(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> (Day, TimeZone) {
        let profile = self.day_profile_id(person, workspace);
        let (day, zone) = self.load_day_for_profile(person, &profile);
        (day, zone.unwrap_or_else(TimeZone::system))
    }

    #[must_use]
    pub fn person_zone(&self, person: &[u8; 32]) -> TimeZone {
        self.load_day_for_profile(person, DEFAULT_PROFILE_ID)
            .1
            .unwrap_or_else(TimeZone::system)
    }

    #[must_use]
    pub fn day_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.day.changes()
    }

    pub(crate) fn notify_day_changed(&self) {
        self.inner.day.notify();
    }

    pub(crate) fn day_listing_in(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Result<Value, ActionCallError> {
        answer(&Ok::<_, String>(self.person_day_in(person, workspace)))
    }

    fn mutate_day(
        &self,
        person: &[u8; 32],
        profile_id: &str,
        change: impl FnOnce(&mut Day) -> Result<bool, String>,
    ) -> Result<(Day, bool), String> {
        let path = self.day_store_path(person);
        let ((), store, changed) = self.inner.day.mutate(
            person,
            &path,
            MAX_DAY_STORE_BYTES,
            ("day", ERR_TOO_LARGE),
            |store| {
                let changed = change(store.day_mut(profile_id))?;
                Ok(((), changed))
            },
        )?;
        Ok((store.day_for(profile_id), changed))
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub(crate) async fn seed_profile_day(
        &self,
        person: &[u8; 32],
        profile_id: &str,
        _workspace: Option<&str>,
    ) -> Result<(), String> {
        if profile_id == DEFAULT_PROFILE_ID || !is_valid_profile_id(profile_id) {
            return Ok(());
        }
        let default_day = self.person_day(person);
        if default_day.zone.trim().is_empty() {
            return Ok(());
        }
        self.mutate_day(person, profile_id, |day| {
            apply_set_zone(day, &default_day.zone, default_day.zone_by)
        })
        .map(drop)
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub(crate) async fn remove_profile_day(
        &self,
        person: &[u8; 32],
        profile_id: &str,
        _workspace: Option<&str>,
    ) {
        if profile_id == DEFAULT_PROFILE_ID || !is_valid_profile_id(profile_id) {
            return;
        }
        let path = self.day_store_path(person);
        if let Err(error) = self.inner.day.mutate(
            person,
            &path,
            MAX_DAY_STORE_BYTES,
            ("day", ERR_TOO_LARGE),
            |store| Ok(((), store.profiles.remove(profile_id).is_some())),
        ) {
            tracing::warn!(%error, "day: failed to remove custom profile from assistant.day");
        }
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn set_device_zone_if_unset(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        zone: &str,
    ) -> Result<bool, String> {
        let profile_id = self.day_profile_id(person, workspace);
        self.mutate_day(person, &profile_id, |day| {
            apply_set_zone(day, zone, Origin::Device)
        })
        .map(|(_, c)| c)
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn set_inferred_work_hours_if_unset(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        workdays: u8,
        starts: u16,
        ends: u16,
    ) -> Result<bool, String> {
        let profile_id = self.day_profile_id(person, workspace);
        self.mutate_day(person, &profile_id, |day| {
            if day.workdays != 0 || day.starts.is_some() || day.ends.is_some() {
                return Ok(false);
            }
            apply_set_hours(
                day,
                &SetHours {
                    workdays,
                    starts: Some(starts),
                    ends: Some(ends),
                },
            )
        })
        .map(|(_, c)| c)
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn add_inferred_window_if_unset(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        window: AddWindow,
        by: &str,
    ) -> Result<bool, String> {
        if window.label.trim().is_empty() {
            return Ok(false);
        }
        let kind = window.kind;
        let profile_id = self.day_profile_id(person, workspace);
        let now_ms = tilo_clock::unix_now_ms_i64();
        self.mutate_day(person, &profile_id, |day| {
            let exists = match kind {
                WindowKind::Quiet => !day.quiet.is_empty(),
                WindowKind::Focus => !day.focus.is_empty(),
            };
            if exists {
                return Ok(false);
            }
            apply_add_window(day, &window, by, now_ms)
        })
        .map(|(_, c)| c)
    }

    pub async fn start_intro(&self, person: &[u8; 32], by: Option<&str>) -> Result<Day, String> {
        self.start_intro_in(person, None, by).await
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn start_intro_in(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        _by: Option<&str>,
    ) -> Result<Day, String> {
        let profile_id = self.day_profile_id(person, workspace);
        let now_ms = tilo_clock::unix_now_ms_i64();
        self.mutate_day(person, &profile_id, |day| apply_start_intro(day, now_ms))
            .map(|(d, _)| d)
    }

    pub async fn mark_intro_offered(&self, person: &[u8; 32], now_ms: i64) -> Result<bool, String> {
        self.mark_intro_offered_in(person, None, now_ms).await
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn mark_intro_offered_in(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        now_ms: i64,
    ) -> Result<bool, String> {
        self.pause_intro_if(person, workspace, false, now_ms, |i| {
            matches!(i, Intro::NotStarted)
        })
    }

    pub async fn mark_intro_reoffered(&self, person: &[u8; 32]) -> Result<bool, String> {
        self.mark_intro_reoffered_in(person, None).await
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn mark_intro_reoffered_in(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Result<bool, String> {
        self.pause_intro_if(
            person,
            workspace,
            true,
            tilo_clock::unix_now_ms_i64(),
            |i| {
                matches!(
                    i,
                    Intro::Paused {
                        reoffered: false,
                        ..
                    }
                )
            },
        )
    }

    fn pause_intro_if(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        reoffered: bool,
        at_ms: i64,
        allow: impl FnOnce(&Intro) -> bool,
    ) -> Result<bool, String> {
        let profile_id = self.day_profile_id(person, workspace);
        self.mutate_day(person, &profile_id, |day| {
            if !allow(&day.intro) {
                return Ok(false);
            }
            apply_pause_intro(day, reoffered, at_ms)
        })
        .map(|(_, c)| c)
    }

    fn invoke_day_action(
        &self,
        asking: &PersonCaller,
        workspace: Option<&str>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let (person, by) = (asking.person(), asking.writer_name().unwrap_or_default());
        if request.target.address.action == person_day::READ {
            return answer(&Ok::<_, String>(self.person_day_in(person, workspace)));
        }
        let profile_id = self.day_profile_id(person, workspace);
        let now_ms = tilo_clock::unix_now_ms_i64();
        let res = match request.target.address.action.as_str() {
            person_day::SET_ZONE => {
                let SetZone { zone, origin } = argument(request, "an IANA time zone")?;
                let origin = if asking.is_person() {
                    if matches!(origin, Some(Origin::Device)) {
                        Origin::Device
                    } else {
                        Origin::Person
                    }
                } else {
                    Origin::Agent
                };
                self.mutate_day(person, &profile_id, |d| apply_set_zone(d, &zone, origin))
            }
            person_day::SET_HOURS => {
                let hours: SetHours = argument(request, "workdays and work hours")?;
                self.mutate_day(person, &profile_id, |d| apply_set_hours(d, &hours))
            }
            person_day::ADD_WINDOW => {
                let window: AddWindow = argument(request, "a quiet or focus window")?;
                self.mutate_day(person, &profile_id, |d| {
                    apply_add_window(d, &window, by, now_ms)
                })
            }
            person_day::CHANGE_WINDOW => {
                let change: ChangeWindow = argument(request, "a window to change")?;
                self.mutate_day(person, &profile_id, |d| {
                    apply_change_window(d, change, by, now_ms)
                })
            }
            person_day::REMOVE_WINDOW => {
                let remove: RemoveWindow = argument(request, "a window to remove")?;
                self.mutate_day(person, &profile_id, |d| apply_remove_window(d, &remove))
            }
            person_day::START_INTRO => {
                self.mutate_day(person, &profile_id, |d| apply_start_intro(d, now_ms))
            }
            person_day::PAUSE_INTRO => {
                let PauseIntro { reoffered } =
                    argument_or_default(request, "whether the intro was reoffered")?;
                self.mutate_day(person, &profile_id, |d| {
                    apply_pause_intro(d, reoffered, now_ms)
                })
            }
            person_day::FINISH_INTRO => {
                self.mutate_day(person, &profile_id, |d| Ok(apply_finish_intro(d, now_ms)))
            }
            person_day::RESET_INTRO => self.mutate_day(person, &profile_id, |d| {
                if matches!(d.intro, Intro::NotStarted) {
                    Ok(false)
                } else {
                    d.intro = Intro::NotStarted;
                    Ok(true)
                }
            }),
            _ => return Err(ActionCallError::UnknownAction),
        };
        answer(&res.map(|(day, _)| day))
    }

    pub(crate) async fn day_invoke(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let resolved = self
            .authorize_person_target(
                workspace_id,
                caller,
                auth,
                request,
                (person_day::PROVIDER, person_day::RESOURCE),
                |r, a| {
                    !(r.is_hosted_turn && matches!(a, person_day::WATCH | person_day::RESET_INTRO))
                        && caller_may_day(&r.caller, a)
                },
            )
            .await?;
        self.invoke_day_action(&resolved.caller, Some(resolved.caller.workspace()), request)
    }

    pub(crate) async fn day_catalogue_rows(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        let Ok(resolved) = self.resolve_person_caller(workspace_id, caller, auth).await else {
            return Vec::new();
        };
        let Some(own) = resolved.caller.agent_own() else {
            return Vec::new();
        };
        Self::filter_hosted_rows(
            auth,
            resolved.caller.workspace(),
            crate::actions::day::agent_rows(own),
            |a| a != person_day::WATCH && a != person_day::RESET_INTRO,
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are assertions"
    )]

    use super::*;

    #[test]
    fn canonical_iana_validation_and_intro_transitions() {
        for (raw, exp) in [
            ("europe/berlin", Some("Europe/Berlin")),
            ("  utc ", Some("UTC")),
            ("Etc/UTC", Some("UTC")),
            ("floating", None),
            ("Mars/Olympus", None),
        ] {
            assert_eq!(validate_zone(raw).ok().as_deref(), exp, "zone={raw}");
        }
        let berlin = resolve_zone("Europe/Berlin", &TimeZone::UTC);
        assert_eq!(berlin.iana_name(), Some("Europe/Berlin"));

        let mut day = Day::default();
        assert!(apply_set_zone(&mut day, "america/new_york", Origin::Device).unwrap());
        assert_eq!(
            (day.zone.as_str(), day.zone_by),
            ("America/New_York", Origin::Device)
        );
        assert!(apply_set_zone(&mut day, "europe/berlin", Origin::Person).unwrap());
        assert!(!apply_set_zone(&mut day, "Asia/Tokyo", Origin::Device).unwrap());
        assert_eq!(day.zone, "Europe/Berlin");
        assert!(apply_set_zone(&mut day, "Asia/Tokyo", Origin::Agent).unwrap());
        assert_eq!(
            (day.zone.as_str(), day.zone_by),
            ("Asia/Tokyo", Origin::Agent)
        );

        assert!(apply_pause_intro(&mut day, false, 1_000).unwrap());
        assert_eq!(
            day.intro,
            Intro::Paused {
                at_ms: 1_000,
                reoffered: false
            }
        );
        assert!(apply_pause_intro(&mut day, true, 2_000).unwrap());
        assert_eq!(
            day.intro,
            Intro::Paused {
                at_ms: 1_000,
                reoffered: true
            }
        );
        assert!(apply_start_intro(&mut day, 3_000).unwrap());
        assert!(apply_finish_intro(&mut day, 4_000));
        assert!(apply_pause_intro(&mut day, false, 5_000).is_err());
    }
}
