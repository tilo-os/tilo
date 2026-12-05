//! Per-person scraped device context (`so.tilo.assistant` / `assistant.context`).
//! Metadata and summaries persist privately under `person_settings_root(person)/device-context/`;
//! full raw [`DeviceContextSections`] and [`OpenLoopsBook`] are sealed at rest via
//! `accounts::sealed_blob` and never logged.

pub mod open_loops;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

pub use open_loops::{
    DistilledBlocker, DistilledOpenLoop, DistilledPlan, DistilledResolution, OpenLoopsBook,
    ReconciledOpenLoops, format_open_loops_for_distillation,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::remote::person_device_context::{
    self, ClearDeviceContext, ContextSource, DeviceContextRead, DeviceContextSearchResult,
    DeviceContextSections, DeviceContextStatus, DeviceContextView, DeviceSummary,
    DistillDeviceContext, MAX_DEVICE_NAME_BYTES, MAX_DEVICES, MAX_HASH_BYTES, MAX_OS_VERSION_BYTES,
    MAX_PLATFORM_BYTES, MAX_QUERY_BYTES, MAX_SEARCH_HITS, MAX_SECTION_JSON_BYTES,
    MAX_SUMMARY_BYTES, OpenLoopsQuery, ReadDeviceContext, ResolveLoopRequest, ResolveLoopResult,
    SearchDeviceContext, SyncDeviceContext, is_valid_device_id, truncate_utf8,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_lock::MutexRecover as _;
use zeroize::Zeroizing;

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_doc_store::PersonJsonCache;
use crate::person_settings::{answer, argument};

pub const KIND: &str = person_device_context::RESOURCE;
const MAX_DEVICE_SECTIONS_BYTES: usize = 16 * 1024 * 1024;
const MAX_META_STORE_BYTES: u64 = 512 * 1024;
const ONBOARDING_HOLD_TTL_MS: i64 = 30 * 60 * 1000;
const ERR_META_TOO_LARGE: &str = "device context metadata exceeds storage limit";
/// The context the sealed device-context store's key is derived in: no other key of a device's
/// is derived in it.
const DEVICE_CONTEXT_KEY_CONTEXT: &str = "tilo device context store key v1";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceContextStore {
    #[serde(default)]
    devices: BTreeMap<String, DeviceSummary>,
}

impl DeviceContextStore {
    fn status(&self) -> DeviceContextStatus {
        let mut devices: Vec<DeviceSummary> = self.devices.values().cloned().collect();
        devices.sort_by(|l, r| {
            r.updated_at_ms
                .cmp(&l.updated_at_ms)
                .then_with(|| l.device_id.cmp(&r.device_id))
        });
        DeviceContextStatus {
            has_context: devices.iter().any(|d| !d.present_sources.is_empty()),
            distillation_pending: devices.iter().any(|d| d.distillation_pending),
            life_summary: combined_summary(&devices),
            devices,
            distillation_stage: None,
            distillation_detail: None,
            briefing_ready: false,
            intro_held: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct PersonDeviceRuntime {
    intro_held_until_ms: Option<i64>,
    stage: Option<String>,
    detail: Option<String>,
    briefing_ready: bool,
    last_live_reconcile_ms: i64,
}

impl PersonDeviceRuntime {
    fn check_hold(&mut self, now: i64) -> bool {
        if self.intro_held_until_ms.is_some_and(|u| now < u) {
            true
        } else {
            self.intro_held_until_ms = None;
            false
        }
    }
}

#[derive(Default)]
pub(crate) struct DeviceContextRuntime {
    people: Mutex<HashMap<[u8; 32], PersonDeviceRuntime>>,
}

impl DeviceContextRuntime {
    fn now_ms() -> i64 {
        i64::try_from(tilo_clock::unix_now_ms()).unwrap_or(i64::MAX)
    }

    fn with<R>(&self, person: &[u8; 32], f: impl FnOnce(&mut PersonDeviceRuntime, i64) -> R) -> R {
        f(
            self.people.lock_recover().entry(*person).or_default(),
            Self::now_ms(),
        )
    }

    fn claim_live_reconcile_slot(&self, person: &[u8; 32], min_interval_ms: i64) -> Option<i64> {
        self.with(person, |e, now| {
            if e.last_live_reconcile_ms > 0
                && now.saturating_sub(e.last_live_reconcile_ms) < min_interval_ms
            {
                return None;
            }
            e.last_live_reconcile_ms = now;
            Some(now)
        })
    }

    fn overlay(&self, person: &[u8; 32], status: &mut DeviceContextStatus) {
        let now = Self::now_ms();
        if let Some(e) = self.people.lock_recover().get_mut(person) {
            status.intro_held = e.check_hold(now);
            status.distillation_stage.clone_from(&e.stage);
            status.distillation_detail.clone_from(&e.detail);
            status.briefing_ready = e.briefing_ready;
        }
        if !status.distillation_pending
            && status.distillation_stage.is_none()
            && !status.life_summary.trim().is_empty()
        {
            status.briefing_ready = true;
        }
    }
}

pub(crate) type DeviceContextCache = PersonJsonCache<DeviceContextStore>;

#[derive(Clone, Debug)]
pub struct PendingDeviceDistillation {
    pub device_id: String,
    pub device_name: String,
    pub content_hash: String,
    pub record_hash: String,
    pub is_live_reconcile: bool,
    pub sections: DeviceContextSections,
}

type PersonLockMap = Mutex<HashMap<[u8; 32], Arc<tokio::sync::Mutex<()>>>>;

fn person_sections_lock(person: &[u8; 32]) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: OnceLock<PersonLockMap> = OnceLock::new();
    let mut map = LOCKS.get_or_init(Mutex::default).lock_recover();
    Arc::clone(
        map.entry(*person)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

fn bounded_all_sections_overview(sections: &DeviceContextSections) -> DeviceContextSections {
    const ALL_OVERVIEW_MAX_BYTES: usize = 600 * 1024;
    if serde_json::to_vec(sections).is_ok_and(|bytes| bytes.len() <= ALL_OVERVIEW_MAX_BYTES) {
        return sections.clone();
    }
    let mut t = sections.clone();
    if let Some(v) = &mut t.contacts {
        v.truncate(60);
    }
    if let Some(v) = &mut t.calendar {
        v.events.truncate(60);
    }
    if let Some(v) = &mut t.reminders {
        v.truncate(60);
    }
    if let Some(v) = &mut t.messages {
        v.truncate(40);
        for th in v.iter_mut() {
            th.recent_snippets.truncate(10);
        }
    }
    if let Some(v) = &mut t.notes {
        v.truncate(50);
    }
    if let Some(v) = &mut t.mail {
        v.truncate(60);
    }
    if let Some(v) = &mut t.browsing {
        v.top_domains.truncate(45);
        v.recent_pages.truncate(50);
        v.bookmarks.truncate(40);
    }
    if let Some(v) = &mut t.apps {
        v.apps.truncate(60);
    }
    if let Some(v) = &mut t.files {
        v.truncate(50);
    }
    if let Some(v) = &mut t.ai_chats {
        v.truncate(16);
    }
    t
}

fn parse_iso_utc_epoch_ms(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 19 {
        return None;
    }
    let (year, month, day): (i32, u32, u32) = (
        s.get(0..4)?.parse().ok()?,
        s.get(5..7)?.parse().ok()?,
        s.get(8..10)?.parse().ok()?,
    );
    let (hour, minute, second): (i64, i64, i64) = (
        s.get(11..13)?.parse().ok()?,
        s.get(14..16)?.parse().ok()?,
        s.get(17..19)?.parse().ok()?,
    );
    if !(1970..=2200).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let mut secs = open_loops::days_from_civil(year, month, day)
        .saturating_mul(86_400)
        .saturating_add(hour.saturating_mul(3_600))
        .saturating_add(minute.saturating_mul(60))
        .saturating_add(second);
    if let Some(rest) = s.get(19..) {
        let tz = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
        if let Some(sign @ ('+' | '-')) = tz.chars().next()
            && tz.len() >= 6
            && let (Ok(oh), Ok(om)) = (
                tz.get(1..3).unwrap_or("").parse::<i64>(),
                tz.get(4..6).unwrap_or("").parse::<i64>(),
            )
        {
            let offset = oh
                .saturating_mul(3_600)
                .saturating_add(om.saturating_mul(60));
            secs = if sign == '+' {
                secs.saturating_sub(offset)
            } else {
                secs.saturating_add(offset)
            };
        }
    }
    Some(secs.saturating_mul(1_000))
}

fn combined_summary(devices: &[DeviceSummary]) -> String {
    let parts: Vec<String> = devices
        .iter()
        .filter_map(|dev| {
            let trimmed = dev.life_summary.trim();
            (!trimmed.is_empty()).then(|| {
                if devices.len() > 1 {
                    format!("[{}]\n{trimmed}", dev.device_name)
                } else {
                    trimmed.to_owned()
                }
            })
        })
        .collect();
    truncate_utf8(&parts.join("\n\n"), MAX_SUMMARY_BYTES)
}

fn caller_may_device_context(who: &PersonCaller, action: &str) -> bool {
    let agent_ok = matches!(
        action,
        person_device_context::STATUS
            | person_device_context::READ
            | person_device_context::SEARCH
            | person_device_context::OPEN_LOOPS
            | person_device_context::RESOLVE_LOOP
    );
    match who {
        PersonCaller::Person { .. } => {
            agent_ok
                || matches!(
                    action,
                    person_device_context::SYNC
                        | person_device_context::CLEAR
                        | person_device_context::DISTILL
                )
        }
        PersonCaller::Agent { own: true, .. } => agent_ok,
        PersonCaller::Agent { own: false, .. } => false,
    }
}

fn check_section_size<T: Serialize>(value: Option<&T>) -> Result<(), String> {
    if let Some(value) = value
        && serde_json::to_vec(value).map_err(|e| e.to_string())?.len() > MAX_SECTION_JSON_BYTES
    {
        return Err("A device context section exceeded the maximum allowed size.".to_owned());
    }
    Ok(())
}

macro_rules! for_section_fields {
    ($cb:ident) => {
        $cb!(
            profile, contacts, calendar, reminders, messages, notes, mail, browsing, apps, files,
            ai_chats
        );
    };
}

fn validate_incoming_sections(s: &DeviceContextSections) -> Result<(), String> {
    macro_rules! check {
        ($($f:ident),+) => { $(check_section_size(s.$f.as_ref())?;)+ };
    }
    for_section_fields!(check);
    Ok(())
}

fn clear_section_field(s: &mut DeviceContextSections, source: ContextSource) {
    match source {
        ContextSource::Profile => s.profile = None,
        ContextSource::Contacts => s.contacts = None,
        ContextSource::Calendar => s.calendar = None,
        ContextSource::Reminders => s.reminders = None,
        ContextSource::Messages => s.messages = None,
        ContextSource::Notes => s.notes = None,
        ContextSource::Mail => s.mail = None,
        ContextSource::Browsing => s.browsing = None,
        ContextSource::Apps => s.apps = None,
        ContextSource::Files => {
            s.files = None;
            s.ai_chats = None;
        }
    }
}

fn merge_sections(
    existing: &mut DeviceContextSections,
    incoming: &DeviceContextSections,
    enabled: &[ContextSource],
    clear_disabled: bool,
) {
    if clear_disabled {
        for src in ContextSource::ALL {
            if !enabled.contains(&src) {
                clear_section_field(existing, src);
            }
        }
    }
    macro_rules! copy_some {
        ($($f:ident),+) => { $(if let Some(v) = &incoming.$f { existing.$f = Some(v.clone()); })+ };
    }
    for_section_fields!(copy_some);
}

fn extend_unique<T>(dst: &mut Option<Vec<T>>, src: Option<Vec<T>>, same: impl Fn(&T, &T) -> bool) {
    if let Some(items) = src {
        let target = dst.get_or_insert_with(Vec::new);
        for item in items {
            if !target.iter().any(|e| same(e, &item)) {
                target.push(item);
            }
        }
    }
}

impl PersonServices {
    fn device_context_blob_dir(&self, person: &[u8; 32]) -> PathBuf {
        self.person_settings_root(person).join("device-context")
    }

    fn device_context_meta_path(&self, person: &[u8; 32]) -> PathBuf {
        self.device_context_blob_dir(person).join("meta.json")
    }

    /// The key the sealed blobs under [`Self::device_context_blob_dir`] are sealed under: derived
    /// from the key of the device serving this person, which the person's root certified, and
    /// bound to the person so one host never seals two people's stores under one key. It is kept
    /// with the device's identity and never written beside the ciphertext, and a device without
    /// that key reads the directory as empty.
    fn device_context_key(&self, person: &[u8; 32]) -> accounts::sealed_blob::VaultKey {
        let device = Zeroizing::new(self.host_key().to_bytes());
        let mut hasher = blake3::Hasher::new_derive_key(DEVICE_CONTEXT_KEY_CONTEXT);
        hasher.update(device.as_slice());
        hasher.update(person);
        accounts::sealed_blob::key_from_bytes(hasher.finalize().as_bytes())
    }

    fn load_device_context_store(&self, person: &[u8; 32]) -> DeviceContextStore {
        self.inner.device_context.read_or_load(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            "device-context",
        )
    }

    fn read_sealed_sections(&self, person: &[u8; 32], device_id: &str) -> DeviceContextSections {
        let dir = self.device_context_blob_dir(person);
        let key = self.device_context_key(person);
        match accounts::sealed_blob::read(&dir, &key, device_id, MAX_DEVICE_SECTIONS_BYTES) {
            Ok(Some(bytes)) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                tracing::warn!("sealed device context payload failed to decode");
                DeviceContextSections::default()
            }),
            Ok(None) => DeviceContextSections::default(),
            Err(_) => {
                tracing::warn!("sealed device context payload could not be opened");
                DeviceContextSections::default()
            }
        }
    }

    fn write_sealed_sections(
        &self,
        person: &[u8; 32],
        device_id: &str,
        sections: &DeviceContextSections,
    ) -> Result<String, String> {
        let dir = self.device_context_blob_dir(person);
        if sections.present_sources().is_empty() {
            accounts::sealed_blob::remove(&dir, device_id)?;
            return Ok(String::new());
        }
        let bytes = serde_json::to_vec(sections).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let key = self.device_context_key(person);
        accounts::sealed_blob::write(&dir, &key, device_id, &bytes, MAX_DEVICE_SECTIONS_BYTES)?;
        Ok(hash)
    }

    #[must_use]
    pub fn device_context_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.device_context.changes()
    }

    pub fn set_device_onboarding_hold(&self, person: &[u8; 32], held: bool) {
        self.inner.device_context_runtime.with(person, |e, now| {
            e.intro_held_until_ms = held.then(|| now.saturating_add(ONBOARDING_HOLD_TTL_MS));
        });
        self.inner.device_context.notify();
    }

    #[must_use]
    pub fn is_device_onboarding_held(&self, person: &[u8; 32]) -> bool {
        let now = DeviceContextRuntime::now_ms();
        self.inner
            .device_context_runtime
            .people
            .lock_recover()
            .get_mut(person)
            .is_some_and(|e| e.check_hold(now))
    }

    pub fn set_device_distillation_progress(
        &self,
        person: &[u8; 32],
        stage: Option<&str>,
        detail: Option<&str>,
        briefing_ready: bool,
    ) {
        self.inner.device_context_runtime.with(person, |e, _| {
            (e.stage, e.detail, e.briefing_ready) = (
                stage.map(str::to_owned),
                detail.map(str::to_owned),
                briefing_ready,
            );
        });
        self.inner.device_context.notify();
    }

    pub fn mark_device_briefing_ready(&self, person: &[u8; 32]) {
        self.inner.device_context_runtime.with(person, |e, _| {
            (e.intro_held_until_ms, e.stage, e.detail, e.briefing_ready) = (
                None,
                Some("ready".to_owned()),
                Some("Your assistant is ready".to_owned()),
                true,
            );
        });
        self.inner.device_context.notify();
    }

    #[must_use]
    pub fn person_device_context_status(
        &self,
        person: &[u8; 32],
        _workspace: Option<&str>,
    ) -> DeviceContextStatus {
        let mut status = self.load_device_context_store(person).status();
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        status
    }

    #[must_use]
    pub fn person_device_context_for_turn(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<(String, Vec<ContextSource>)> {
        let status = self.person_device_context_status(person, workspace);
        if !status.has_context {
            return None;
        }
        let (mut sources, mut newest_updated_ms) = (Vec::new(), 0_i64);
        for dev in &status.devices {
            newest_updated_ms = newest_updated_ms.max(dev.updated_at_ms);
            for src in &dev.present_sources {
                if !sources.contains(src) {
                    sources.push(*src);
                }
            }
        }
        let (now_ms, book, mut parts) = (
            DeviceContextRuntime::now_ms(),
            self.read_device_open_loops(person),
            Vec::new(),
        );
        if newest_updated_ms > 0 {
            let mins = now_ms.saturating_sub(newest_updated_ms).max(0) / 60_000;
            let age = if mins < 2 {
                "just now".to_owned()
            } else if mins < 90 {
                format!("{mins} min ago")
            } else if mins < 48 * 60 {
                format!("{} hours ago", mins / 60)
            } else {
                format!("{} days ago", mins / (24 * 60))
            };
            parts.push(format!(
                "Snapshot freshness: last device sync was {age} (check live Mail/Calendar/MCPs before assuming an older snapshot loop is still unpaid or unanswered)."
            ));
        }
        for block in [
            self.format_imminent_meetings_for_turn(person, &status.devices, now_ms),
            open_loops::clean_summary_for_turn(&status.life_summary, &book),
            open_loops::format_open_loops_for_turn(&book, now_ms),
        ] {
            if !block.is_empty() {
                parts.push(block);
            }
        }
        let combined = parts.join("\n\n");
        (!(combined.is_empty() && sources.is_empty())).then_some((combined, sources))
    }

    #[must_use]
    pub fn read_device_open_loops(&self, person: &[u8; 32]) -> OpenLoopsBook {
        let key = self.device_context_key(person);
        match accounts::sealed_blob::read(
            &self.device_context_blob_dir(person),
            &key,
            open_loops::OPEN_LOOPS_BLOB_KEY,
            open_loops::MAX_OPEN_LOOPS_BYTES,
        ) {
            Ok(Some(bytes)) => match serde_json::from_slice(&bytes) {
                Ok(book) => book,
                Err(error) => {
                    tracing::warn!(%error, "could not decode device open-loops blob; starting fresh");
                    OpenLoopsBook::default()
                }
            },
            Ok(None) => OpenLoopsBook::default(),
            Err(error) => {
                tracing::warn!(%error, "could not read device open-loops blob; starting fresh");
                OpenLoopsBook::default()
            }
        }
    }

    fn write_device_open_loops(
        &self,
        person: &[u8; 32],
        book: &OpenLoopsBook,
    ) -> Result<(), String> {
        let bytes = serde_json::to_vec(book).map_err(|e| e.to_string())?;
        let key = self.device_context_key(person);
        accounts::sealed_blob::write(
            &self.device_context_blob_dir(person),
            &key,
            open_loops::OPEN_LOOPS_BLOB_KEY,
            &bytes,
            open_loops::MAX_OPEN_LOOPS_BYTES,
        )
    }

    async fn mutate_open_loops<R>(
        &self,
        person: &[u8; 32],
        notify: bool,
        f: impl FnOnce(&mut OpenLoopsBook, i64) -> Result<(R, bool), String>,
    ) -> Result<R, String> {
        let lock = person_sections_lock(person);
        let guard = lock.lock().await;
        let mut book = self.read_device_open_loops(person);
        let (res, save) = f(&mut book, DeviceContextRuntime::now_ms())?;
        if save {
            self.write_device_open_loops(person, &book)?;
            if notify {
                self.inner.device_context.notify();
            }
        }
        drop(guard);
        Ok(res)
    }

    pub async fn reconcile_device_open_loops(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        incoming: &[DistilledOpenLoop],
        explicit_resolved: &[DistilledResolution],
    ) -> Result<ReconciledOpenLoops, String> {
        let reconciled = self
            .mutate_open_loops(person, true, |b, now| {
                Ok((
                    b.reconcile_distillation(incoming, explicit_resolved, now),
                    true,
                ))
            })
            .await?;
        if let Err(error) = self.project_distillation_into_knowledge(
            person,
            workspace,
            &crate::person_knowledge::DistillationProjection {
                open_loops: &reconciled.active,
                ..crate::person_knowledge::DistillationProjection::default()
            },
        ) {
            tracing::warn!(%error, "could not project open loops into assistant.knowledge");
        }
        Ok(reconciled)
    }

    pub async fn reconcile_device_operational_intel(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        plans: &[DistilledPlan],
        blockers: &[DistilledBlocker],
        pulse_headline: &str,
    ) -> Result<(), String> {
        let (saved_plans, saved_blockers) = self
            .mutate_open_loops(person, true, |b, now| {
                b.reconcile_operational_intel(plans, blockers, pulse_headline, now);
                Ok(((b.plans.clone(), b.blockers.clone()), true))
            })
            .await?;
        if let Err(error) = self.project_distillation_into_knowledge(
            person,
            workspace,
            &crate::person_knowledge::DistillationProjection {
                plans: &saved_plans,
                blockers: &saved_blockers,
                ..crate::person_knowledge::DistillationProjection::default()
            },
        ) {
            tracing::warn!(%error, "could not project operational intel into assistant.knowledge");
        }
        Ok(())
    }

    pub async fn reconcile_device_executive_intel(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        sorted_universe: Option<
            tilo_actions::remote::person_device_context::Stage2SortSummaryRecord,
        >,
        company_blueprint: Option<
            tilo_actions::remote::person_device_context::CompanyBlueprintRecord,
        >,
        executive_dossier: Option<
            tilo_actions::remote::person_device_context::ExecutiveDossierRecord,
        >,
    ) -> Result<(), String> {
        let (s2, co, ex) = self
            .mutate_open_loops(person, true, |b, _| {
                b.reconcile_executive_intelligence(
                    sorted_universe,
                    company_blueprint,
                    executive_dossier,
                );
                Ok((
                    (
                        b.sorted_universe.clone(),
                        b.company_blueprint.clone(),
                        b.executive_dossier.clone(),
                    ),
                    true,
                ))
            })
            .await?;
        if let Err(error) = self.project_distillation_into_knowledge(
            person,
            workspace,
            &crate::person_knowledge::DistillationProjection {
                sorted_universe: s2.as_ref(),
                company_blueprint: co.as_ref(),
                executive_dossier: ex.as_ref(),
                ..crate::person_knowledge::DistillationProjection::default()
            },
        ) {
            tracing::warn!(%error, "could not project executive intel into assistant.knowledge");
        }
        Ok(())
    }

    pub async fn merge_ai_chat_decision_scores(
        &self,
        person: &[u8; 32],
        scores: &BTreeMap<String, u8>,
    ) -> Result<(), String> {
        if scores.is_empty() {
            return Ok(());
        }
        self.mutate_open_loops(person, false, |b, _| {
            b.merge_ai_chat_decision_scores(scores);
            Ok(((), true))
        })
        .await
    }

    pub async fn bind_device_open_loop_proposal(
        &self,
        person: &[u8; 32],
        loop_id: &str,
        proposal_id: &str,
    ) -> Result<bool, String> {
        self.mutate_open_loops(person, false, |b, _| {
            let c = b.bind_proposal(loop_id, proposal_id);
            Ok((c, c))
        })
        .await
    }

    pub async fn resolve_device_open_loop(
        &self,
        person: &[u8; 32],
        req: &ResolveLoopRequest,
        actor: &str,
    ) -> Result<ResolveLoopResult, String> {
        self.mutate_open_loops(person, true, |b, now| {
            Ok((b.resolve(req, actor, now)?, true))
        })
        .await
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn person_pending_device_distillation(
        &self,
        person: &[u8; 32],
        _workspace: Option<&str>,
    ) -> Option<PendingDeviceDistillation> {
        let state = self.load_device_context_store(person);
        let chosen = state
            .devices
            .values()
            .filter(|d| d.distillation_pending)
            .max_by_key(|d| d.updated_at_ms)?;
        let sections = self.merged_sections_for_distillation(person, &state, &chosen.device_id);
        (!sections.present_sources().is_empty()).then(|| PendingDeviceDistillation {
            device_id: chosen.device_id.clone(),
            device_name: chosen.device_name.clone(),
            content_hash: chosen.content_hash.clone(),
            record_hash: chosen.content_hash.clone(),
            is_live_reconcile: false,
            sections,
        })
    }

    pub async fn person_live_reconciliation_due(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        min_interval_ms: i64,
    ) -> Option<PendingDeviceDistillation> {
        let state = self.load_device_context_store(person);
        let chosen = state.devices.values().max_by_key(|d| d.updated_at_ms)?;
        let live = self
            .person_live_connections_summary(person, workspace)
            .await;
        if chosen.distillation_pending
            || (live.mail_accounts.is_empty()
                && live.calendar_accounts.is_empty()
                && live.mcp_ready.is_empty())
        {
            return None;
        }
        let now_ms = DeviceContextRuntime::now_ms();
        let has_active = !self
            .read_device_open_loops(person)
            .view(false, now_ms)
            .active
            .is_empty();
        let gap = if has_active {
            min_interval_ms
        } else {
            min_interval_ms.saturating_mul(4)
        };
        if chosen.distilled_at_ms > 0 && now_ms.saturating_sub(chosen.distilled_at_ms) < gap {
            return None;
        }
        let claimed_ms = self
            .inner
            .device_context_runtime
            .claim_live_reconcile_slot(person, gap)?;
        let sections = self.merged_sections_for_distillation(person, &state, &chosen.device_id);
        if sections.present_sources().is_empty() {
            return None;
        }
        let bucket = claimed_ms
            .checked_div(min_interval_ms.max(60_000))
            .unwrap_or(0);
        let record_hash = if chosen.distilled_hash.is_empty() {
            chosen.content_hash.clone()
        } else {
            chosen.distilled_hash.clone()
        };
        Some(PendingDeviceDistillation {
            device_id: chosen.device_id.clone(),
            device_name: chosen.device_name.clone(),
            content_hash: format!("live-reconcile-{bucket}"),
            record_hash,
            is_live_reconcile: true,
            sections,
        })
    }

    fn merged_sections_for_distillation(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        primary_id: &str,
    ) -> DeviceContextSections {
        let (mut base, primary_ts) = (
            self.read_sealed_sections(person, primary_id),
            state.devices.get(primary_id).map_or(0, |d| d.updated_at_ms),
        );
        let mut others: Vec<&DeviceSummary> = state
            .devices
            .values()
            .filter(|d| d.device_id != primary_id)
            .collect();
        others.sort_by_key(|d| std::cmp::Reverse(d.updated_at_ms));
        for other_meta in others.into_iter().take(3) {
            let o = self.read_sealed_sections(person, &other_meta.device_id);
            if let Some(op) = o.profile {
                match &mut base.profile {
                    Some(bp) => {
                        if other_meta.updated_at_ms > primary_ts && !op.timezone.trim().is_empty() {
                            bp.timezone = op.timezone;
                        }
                        for sig in op.wallet_signals {
                            if !bp.wallet_signals.contains(&sig) {
                                bp.wallet_signals.push(sig);
                            }
                        }
                    }
                    None => base.profile = Some(op),
                }
            }
            extend_unique(&mut base.notes, o.notes, |a, b| {
                a.title == b.title && a.folder == b.folder
            });
            extend_unique(&mut base.reminders, o.reminders, |a, b| {
                a.title.eq_ignore_ascii_case(&b.title)
            });
            if let Some(ocal) = o.calendar {
                match &mut base.calendar {
                    Some(bcal) => {
                        for ev in ocal.events {
                            if !bcal
                                .events
                                .iter()
                                .any(|e| e.title == ev.title && e.start_iso == ev.start_iso)
                            {
                                bcal.events.push(ev);
                            }
                        }
                    }
                    None => base.calendar = Some(ocal),
                }
            }
            (
                base.contacts,
                base.messages,
                base.mail,
                base.browsing,
                base.apps,
                base.files,
                base.ai_chats,
            ) = (
                base.contacts.or(o.contacts),
                base.messages.or(o.messages),
                base.mail.or(o.mail),
                base.browsing.or(o.browsing),
                base.apps.or(o.apps),
                base.files.or(o.files),
                base.ai_chats.or(o.ai_chats),
            );
        }
        base
    }

    fn format_imminent_meetings_for_turn(
        &self,
        person: &[u8; 32],
        devices: &[DeviceSummary],
        now_ms: i64,
    ) -> String {
        let (win_start, win_end) = (
            now_ms.saturating_sub(15 * 60_000),
            now_ms.saturating_add(120 * 60_000),
        );
        let mut hits: Vec<(i64, String)> = Vec::new();
        for dev in devices.iter().take(3) {
            let Some(cal) = self.read_sealed_sections(person, &dev.device_id).calendar else {
                continue;
            };
            for ev in cal.events {
                if ev.all_day || ev.title.trim().is_empty() {
                    continue;
                }
                let Some(start_ms) = parse_iso_utc_epoch_ms(&ev.start_iso)
                    .filter(|&ts| ts >= win_start && ts <= win_end)
                else {
                    continue;
                };
                let mins = start_ms.saturating_sub(now_ms) / 60_000;
                let timing = if mins <= 0 {
                    format!("started {} min ago", mins.unsigned_abs())
                } else {
                    format!("in {mins} min")
                };
                let mut line = format!("- [{}] {} ({timing})", ev.start_iso, ev.title.trim());
                if !ev.attendees.is_empty() {
                    let people: Vec<&str> =
                        ev.attendees.iter().take(6).map(String::as_str).collect();
                    let _ = write!(line, " with {}", people.join(", "));
                }
                if !ev.location.trim().is_empty() {
                    let _ = write!(line, " @ {}", ev.location.trim());
                }
                if !hits.iter().any(|(_, existing)| existing == &line) {
                    hits.push((start_ms, line));
                }
            }
        }
        if hits.is_empty() {
            return String::new();
        }
        hits.sort_by_key(|(ts, _)| *ts);
        let mut out = String::from(
            "## Upcoming Meeting Soon (Pre-Meeting Prep Cue — proactively surface relevant Mail, Messages, notes, meeting notes, or open tasks for these attendees if helpful)",
        );
        for (_, line) in hits.into_iter().take(3) {
            let _ = write!(out, "\n{line}");
        }
        out
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn record_device_context_distillation(
        &self,
        person: &[u8; 32],
        _workspace: Option<&str>,
        device_id: &str,
        distilled_hash: &str,
        life_summary: &str,
        facts_count: u32,
    ) -> Result<DeviceContextStatus, String> {
        let now_ms = DeviceContextRuntime::now_ms();
        let path = self.device_context_meta_path(person);
        let ((), store, _) = self.inner.device_context.mutate(
            person,
            &path,
            MAX_META_STORE_BYTES,
            ("device-context", ERR_META_TOO_LARGE),
            |store| {
                let Some(dev) = store.devices.get_mut(device_id) else {
                    return Ok(((), false));
                };
                dev.distilled_hash = truncate_utf8(distilled_hash.trim(), MAX_HASH_BYTES);
                dev.distilled_at_ms = now_ms;
                dev.distilled_facts_count = facts_count;
                let trimmed = life_summary.trim();
                if !trimmed.is_empty() {
                    dev.life_summary = truncate_utf8(trimmed, MAX_SUMMARY_BYTES);
                }
                dev.distillation_pending = dev.content_hash != dev.distilled_hash
                    && dev.content_hash != person_device_context::PARTIAL_UPLOAD_HASH
                    && !dev.present_sources.is_empty();
                Ok(((), true))
            },
        )?;
        let mut status = store.status();
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        Ok(status)
    }

    fn read_sections_view(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        req: &ReadDeviceContext,
    ) -> Result<DeviceContextRead, String> {
        let mode = req
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("summary");
        let filter_source = match mode.to_ascii_lowercase().as_str() {
            "summary" => None,
            "all" => Some(None),
            other => Some(Some(ContextSource::parse(other).ok_or_else(|| {
                "Unknown section. Use summary, all, profile, contacts, calendar, reminders, messages, notes, mail, browsing, apps, or files.".to_owned()
            })?)),
        };
        let mut views: Vec<DeviceContextView> = state
            .devices
            .iter()
            .filter(|(id, _)| {
                req.device_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|w| !w.is_empty())
                    .is_none_or(|w| w == id.as_str())
            })
            .map(|(id, summary)| {
                let sections = match filter_source {
                    None => DeviceContextSections::default(),
                    Some(None) => {
                        bounded_all_sections_overview(&self.read_sealed_sections(person, id))
                    }
                    Some(Some(src)) => self.read_sealed_sections(person, id).filtered(Some(src)),
                };
                DeviceContextView {
                    summary: summary.clone(),
                    sections,
                }
            })
            .collect();
        views.sort_by(|l, r| {
            r.summary
                .updated_at_ms
                .cmp(&l.summary.updated_at_ms)
                .then_with(|| l.summary.device_id.cmp(&r.summary.device_id))
        });
        Ok(DeviceContextRead { devices: views })
    }

    fn search_state(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        req: &SearchDeviceContext,
    ) -> Result<DeviceContextSearchResult, String> {
        let query = req.query.trim();
        if query.is_empty() {
            return Err("Give at least one keyword to search for.".to_owned());
        }
        if query.len() > MAX_QUERY_BYTES {
            return Err("Search query is too long.".to_owned());
        }
        let limit = usize::try_from(req.limit.unwrap_or(12))
            .unwrap_or(12)
            .clamp(1, MAX_SEARCH_HITS);
        let (mut hits, mut total_matches) = (Vec::new(), 0_u32);
        for (id, summary) in &state.devices {
            let (found, total) = self.read_sealed_sections(person, id).search(
                &summary.device_name,
                query,
                req.source,
                limit.saturating_sub(hits.len()).max(1),
            );
            total_matches = total_matches.saturating_add(total);
            if hits.len() < limit {
                hits.extend(found.into_iter().take(limit.saturating_sub(hits.len())));
            }
        }
        Ok(DeviceContextSearchResult {
            query: query.to_owned(),
            hits,
            total_matches,
        })
    }

    #[allow(
        clippy::too_many_lines,
        reason = "atomic sealed-section merge, metadata update, and progress notification"
    )]
    pub async fn sync_device_context(
        &self,
        (person, workspace): (&[u8; 32], Option<&str>),
        args: SyncDeviceContext,
    ) -> Result<DeviceContextStatus, String> {
        if !is_valid_device_id(&args.device_id) {
            return Err("That is not a valid device identifier.".to_owned());
        }
        validate_incoming_sections(&args.sections)?;
        let lock = person_sections_lock(person);
        let guard = lock.lock().await;
        let mut merged = self.read_sealed_sections(person, &args.device_id);
        merge_sections(
            &mut merged,
            &args.sections,
            &args.enabled_sources,
            args.clear_disabled,
        );
        let computed_hash = self.write_sealed_sections(person, &args.device_id, &merged)?;
        let content_hash = if args.content_hash.trim().is_empty() {
            computed_hash
        } else {
            truncate_utf8(args.content_hash.trim(), MAX_HASH_BYTES)
        };
        let is_partial = content_hash == person_device_context::PARTIAL_UPLOAD_HASH;
        let counts = merged.item_counts();
        let present = merged.present_sources();
        let fallback_summary = truncate_utf8(&merged.fallback_summary(), MAX_SUMMARY_BYTES);
        let maybe_zone = args
            .sections
            .profile
            .as_ref()
            .map(|p| p.timezone.trim().to_owned())
            .filter(|z| !z.is_empty());
        let now_ms = DeviceContextRuntime::now_ms();
        let path = self.device_context_meta_path(person);
        let ((), store, changed) = self.inner.device_context.mutate(
            person,
            &path,
            MAX_META_STORE_BYTES,
            ("device-context", ERR_META_TOO_LARGE),
            |store| {
                let device_id = args.device_id.clone();
                if !store.devices.contains_key(&device_id)
                    && store.devices.len() >= MAX_DEVICES
                    && let Some(oldest) = store
                        .devices
                        .iter()
                        .min_by_key(|(_, d)| d.updated_at_ms)
                        .map(|(k, _)| k.clone())
                {
                    store.devices.remove(&oldest);
                }
                let prev = store.devices.get(&device_id).cloned();
                let distilled_hash = prev
                    .as_ref()
                    .map(|d| d.distilled_hash.clone())
                    .unwrap_or_default();
                let distilled_at_ms = prev.as_ref().map_or(0, |d| d.distilled_at_ms);
                let distilled_facts_count = prev.as_ref().map_or(0, |d| d.distilled_facts_count);
                let prev_summary = prev
                    .as_ref()
                    .map(|d| d.life_summary.clone())
                    .unwrap_or_default();
                let life_summary = if prev_summary.trim().is_empty() || distilled_at_ms == 0 {
                    fallback_summary
                } else {
                    prev_summary
                };
                let distillation_pending =
                    !present.is_empty() && !is_partial && content_hash != distilled_hash;
                let summary = DeviceSummary {
                    device_id: device_id.clone(),
                    device_name: truncate_utf8(args.device_name.trim(), MAX_DEVICE_NAME_BYTES),
                    platform: truncate_utf8(args.platform.trim(), MAX_PLATFORM_BYTES),
                    os_version: truncate_utf8(args.os_version.trim(), MAX_OS_VERSION_BYTES),
                    updated_at_ms: now_ms,
                    content_hash,
                    distilled_hash,
                    distilled_at_ms,
                    distilled_facts_count,
                    distillation_pending,
                    enabled_sources: args.enabled_sources,
                    present_sources: present,
                    item_counts: counts,
                    life_summary,
                };
                store.devices.insert(device_id, summary);
                Ok(((), true))
            },
        )?;
        drop(guard);

        if changed && !is_partial {
            if !merged.present_sources().is_empty()
                && let Err(error) =
                    self.seed_knowledge_from_device_context(person, workspace, &merged)
            {
                tracing::warn!(%error, "device context sync could not seed assistant.knowledge");
            }
            self.set_device_distillation_progress(
                person,
                Some("queued"),
                Some("Preparing Mac & backup analysis…"),
                false,
            );
        }
        if let Some(zone) = maybe_zone
            && let Err(error) = self
                .set_device_zone_if_unset(person, workspace, &zone)
                .await
        {
            tracing::warn!(%error, "device context sync could not record device time zone");
        }
        let mut status = store.status();
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        Ok(status)
    }

    pub async fn clear_device_context(
        &self,
        (person, _workspace): (&[u8; 32], Option<&str>),
        args: ClearDeviceContext,
    ) -> Result<DeviceContextStatus, String> {
        type ClearedSectionMeta = (Vec<ContextSource>, BTreeMap<String, u32>, String);
        if let Some(dev_id) = args.device_id.as_deref()
            && !is_valid_device_id(dev_id)
        {
            return Err("That is not a valid device identifier.".to_owned());
        }
        let lock = person_sections_lock(person);
        let guard = lock.lock().await;
        let current = self.load_device_context_store(person);
        let dir = self.device_context_blob_dir(person);
        let mut updated_sections: BTreeMap<String, ClearedSectionMeta> = BTreeMap::new();
        if let Some(src) = args.source {
            let ids: Vec<String> = match args.device_id.as_deref() {
                Some(id) => vec![id.to_owned()],
                None => current.devices.keys().cloned().collect(),
            };
            for dev_id in ids {
                let mut s = self.read_sealed_sections(person, &dev_id);
                clear_section_field(&mut s, src);
                let hash = self.write_sealed_sections(person, &dev_id, &s)?;
                updated_sections.insert(dev_id, (s.present_sources(), s.item_counts(), hash));
            }
        } else if let Some(dev_id) = args.device_id.as_deref() {
            accounts::sealed_blob::remove(&dir, dev_id)?;
        } else {
            accounts::sealed_blob::remove_all(&dir)?;
            self.inner
                .device_context_runtime
                .people
                .lock_recover()
                .remove(person);
        }
        let path = self.device_context_meta_path(person);
        let ((), store, _) = self.inner.device_context.mutate(
            person,
            &path,
            MAX_META_STORE_BYTES,
            ("device-context", ERR_META_TOO_LARGE),
            |store| {
                if let Some(src) = args.source {
                    for (dev_id, (present, counts, hash)) in updated_sections {
                        if let Some(dev) = store.devices.get_mut(&dev_id) {
                            dev.enabled_sources.retain(|s| *s != src);
                            dev.present_sources = present;
                            dev.item_counts = counts;
                            dev.content_hash = hash;
                            if dev.present_sources.is_empty() {
                                dev.life_summary.clear();
                                dev.distillation_pending = false;
                            }
                        }
                    }
                    store.devices.retain(|_, d| !d.present_sources.is_empty());
                } else if let Some(dev_id) = args.device_id.as_deref() {
                    store.devices.remove(dev_id);
                } else {
                    store.devices.clear();
                }
                Ok(((), true))
            },
        )?;
        drop(guard);
        let mut status = store.status();
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        Ok(status)
    }

    async fn invoke_device_context_action(
        &self,
        asking: &PersonCaller,
        workspace: Option<&str>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let (person, by, act) = (
            asking.person(),
            asking.writer_name(),
            request.target.address.action.as_str(),
        );
        match act {
            person_device_context::STATUS => answer(&Ok::<_, String>(
                self.person_device_context_status(person, workspace),
            )),
            person_device_context::READ => {
                let args: ReadDeviceContext =
                    argument_or_default(request, "optional device id and section")?;
                answer(&self.read_sections_view(
                    person,
                    &self.load_device_context_store(person),
                    &args,
                ))
            }
            person_device_context::SEARCH => {
                let args: SearchDeviceContext = argument(request, "a search query")?;
                answer(&self.search_state(person, &self.load_device_context_store(person), &args))
            }
            person_device_context::SYNC => answer(
                &self
                    .sync_device_context(
                        (person, workspace),
                        argument(request, "scraped device context payload")?,
                    )
                    .await,
            ),
            person_device_context::CLEAR => answer(
                &self
                    .clear_device_context(
                        (person, workspace),
                        argument_or_default(request, "optional device id and source to clear")?,
                    )
                    .await,
            ),
            person_device_context::DISTILL => {
                let args: DistillDeviceContext =
                    argument_or_default(request, "optional onboarding hold flag")?;
                if let Some(held) = args.hold_intro {
                    self.set_device_onboarding_hold(person, held);
                } else {
                    self.inner.device_context.notify();
                }
                answer(&Ok::<_, String>(
                    self.person_device_context_status(person, workspace),
                ))
            }
            person_device_context::OPEN_LOOPS => {
                let args: OpenLoopsQuery =
                    argument_or_default(request, "optional includeClosed filter")?;
                answer(&Ok::<_, String>(
                    self.read_device_open_loops(person)
                        .view(args.include_closed, DeviceContextRuntime::now_ms()),
                ))
            }
            person_device_context::RESOLVE_LOOP => answer(
                &self
                    .resolve_device_open_loop(
                        person,
                        &argument(
                            request,
                            "loopRef (id or title), status, and optional evidence",
                        )?,
                        by.unwrap_or("person"),
                    )
                    .await,
            ),
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    pub(crate) async fn device_context_invoke(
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
                (
                    person_device_context::PROVIDER,
                    person_device_context::RESOURCE,
                ),
                |r, a| caller_may_device_context(&r.caller, a),
            )
            .await?;
        self.invoke_device_context_action(
            &resolved.caller,
            Some(resolved.caller.workspace()),
            request,
        )
        .await
    }

    pub(crate) async fn device_context_catalogue_rows(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        let Ok(resolved) = self.resolve_person_caller(workspace_id, caller, auth).await else {
            return Vec::new();
        };
        if resolved.caller.agent_own() != Some(true) {
            return Vec::new();
        }
        let ws = resolved.caller.workspace();
        if !self
            .person_device_context_status(resolved.caller.person(), Some(ws))
            .has_context
        {
            return Vec::new();
        }
        Self::filter_hosted_rows(
            auth,
            ws,
            crate::actions::device_context::agent_rows(true),
            |_| true,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_iso_utc_normalizes_offsets() {
        assert_eq!(
            parse_iso_utc_epoch_ms("2026-11-29T12:00:00Z"),
            parse_iso_utc_epoch_ms("2026-11-29T14:00:00+02:00")
        );
        assert!(parse_iso_utc_epoch_ms("not-a-date").is_none());
    }

    fn a_synced_device(device_id: &str) -> SyncDeviceContext {
        SyncDeviceContext {
            device_id: device_id.to_owned(),
            device_name: "Mac".to_owned(),
            platform: String::new(),
            os_version: String::new(),
            content_hash: String::new(),
            enabled_sources: vec![ContextSource::Notes],
            clear_disabled: false,
            sections: DeviceContextSections {
                notes: Some(vec![person_device_context::NoteItem {
                    title: "The plan".to_owned(),
                    folder: "Work".to_owned(),
                    modified_iso: "2026-11-29T12:00:00Z".to_owned(),
                    excerpt: "the merger documents".to_owned(),
                }]),
                ..DeviceContextSections::default()
            },
        }
    }

    /// A person's device context is sealed under the key of the device serving it, which the
    /// person's root certified: no key file is written beside the ciphertext, and no other
    /// device's key opens the blobs.
    #[tokio::test]
    async fn a_device_context_store_opens_only_with_the_persons_key_and_writes_none_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = owner.user_public_key;

        services
            .sync_device_context((&person, None), a_synced_device("mac-1"))
            .await
            .expect("the context is kept");

        let blobs = services
            .person_settings_root(&person)
            .join("device-context");
        assert!(blobs.join("mac-1.enc").is_file());
        assert!(
            !blobs.join("vault.key").exists(),
            "no store key is written beside the ciphertext"
        );
        assert_eq!(
            services
                .read_sealed_sections(&person, "mac-1")
                .notes
                .map(|notes| notes.len()),
            Some(1)
        );

        // The same person's other device, serving a directory of its own, holds no key that
        // opens the copied blob: it reads as empty, not as the person's context.
        let other_dir = tempfile::tempdir().unwrap();
        let (other_key, other_owner) = crate::fixtures::hosting_device();
        let other_host =
            crate::fixtures::test_host(other_dir.path(), &other_key, &other_owner).await;
        let other = PersonServices::of(other_host.workspaces());
        let elsewhere = other.person_settings_root(&person).join("device-context");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::copy(blobs.join("mac-1.enc"), elsewhere.join("mac-1.enc")).unwrap();
        assert!(other.read_sealed_sections(&person, "mac-1").notes.is_none());
    }
}
