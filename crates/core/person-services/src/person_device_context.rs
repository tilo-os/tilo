//! Per-person scraped device context (`so.tilo.assistant` / `assistant.context`).
//! Metadata and summaries persist privately under `person_settings_root(person)/device-context/`;
//! full raw [`DeviceContextSections`] and [`OpenLoopsBook`] are sealed at rest via
//! `accounts::sealed_blob` and never logged.

pub mod analysis;
mod initial;
pub mod open_loops;
mod recall;
pub(crate) use recall::ProfileDecisions;
mod scans;
mod scheduled;
mod selection;
pub use scheduled::{ReviewDispatch, ScheduledQuestion};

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
    self, ClearDeviceContext, ContextSearch, ContextSource, DeviceContextRead,
    DeviceContextSearchResult, DeviceContextSections, DeviceContextStatus, DeviceContextView,
    DeviceSummary, DistillDeviceContext, MAX_DEVICE_NAME_BYTES, MAX_DEVICES, MAX_OS_VERSION_BYTES,
    MAX_PLATFORM_BYTES, MAX_QUERY_BYTES, MAX_SEARCH_HITS, MAX_SECTION_JSON_BYTES,
    MAX_SUMMARY_BYTES, OpenLoopItem, OpenLoopsQuery, ReadDeviceContext, ResolveLoopRequest,
    ResolveLoopResult, SearchDeviceContext, SearchHit, SyncDeviceContext, is_valid_device_id,
    truncate_utf8,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_lock::MutexRecover as _;
use tilo_workspace_service::workspaces::providers::WorkspaceCall;
use zeroize::Zeroizing;

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_doc_store::{PersonJsonCache, read_json_strict, write_json_bounded};
use crate::person_settings::{answer, argument};

pub const KIND: &str = person_device_context::RESOURCE;
const MAX_DEVICE_SECTIONS_BYTES: usize = 16 * 1024 * 1024;
const MAX_META_STORE_BYTES: u64 = 512 * 1024;
const ONBOARDING_HOLD_TTL_MS: i64 = 30 * 60 * 1000;
const ERR_META_TOO_LARGE: &str = "device context metadata exceeds storage limit";
const ERR_STALE_ANALYSIS: &str = "The device context changed before analysis finished.";
const ERR_META_UNAVAILABLE: &str = "The saved device context metadata is unavailable.";
/// The context the sealed device-context store's key is derived in: no other key of a device's
/// is derived in it.
const DEVICE_CONTEXT_KEY_CONTEXT: &str = "tilo device context store key v1";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeviceContextStore {
    devices: BTreeMap<String, DeviceSummary>,
    /// An analysis may combine several devices. Any committed change invalidates its inputs.
    #[serde(flatten)]
    publication: analysis::Publication,
    /// Per-source retirement watermarks commit with the device metadata, so an
    /// interrupted rewrite of the sealed ledger cannot revive withdrawn evidence.
    #[serde(default)]
    withdrawn_at: BTreeMap<ContextSource, u64>,
    /// Staged or repeated clears must invalidate observations without
    /// retiring unrelated knowledge or renewing a paid review.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scan_withdrawals: BTreeMap<ContextSource, u64>,
    /// Prepare the next sealed version in the inactive slot, then atomically switch it
    /// with the metadata. A missing entry is a legacy blob without a server digest.
    #[serde(default)]
    slots: BTreeMap<String, scans::Slot>,
    #[serde(default)]
    receipts: BTreeMap<String, uploads::Receipt>,
    /// Opaque dispatch identities for this source generation. Successful
    /// review times and completion evidence are independent of these.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    review_attempts: BTreeMap<String, i64>,
    /// At most one per device in this generation. No provider response or source text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    upload_attempts: BTreeMap<String, initial::Attempt>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum AnalysisRecord {
    // Earlier one-request reviews share this slot. A claim or start can
    // already have spent money. A ready summary proves no learned facts.
    // Keep the original encoding on every metadata round trip.
    Claimed(String),
    Started(String),
    Ready {
        binding: String,
        signer: String,
        digest: String,
    },
    CurrentClaimed(String),
    CurrentStarted(String),
    CurrentReady {
        binding: String,
        signer: String,
        digest: String,
    },
    FullReview {
        offer: String,
        handed_off: u8,
    },
    Learned {
        workspace: String,
        binding: String,
        signer: [u8; 32],
        facts: Vec<String>,
    },
    Published {
        workspace: String,
        binding: String,
        signer: [u8; 32],
        facts: Vec<String>,
        summary: String,
        assistant: String,
        revision: String,
    },
    // The generation may advance independently of this device. Retiring
    // the briefing does not grant access to the underlying version.
    Isolated {
        device: String,
        hash: String,
    },
    Retired,
}

fn finish_review(dev: &mut DeviceSummary, life_summary: &str, facts_count: u32, now_ms: i64) {
    dev.distilled_hash.clone_from(&dev.content_hash);
    dev.distilled_at_ms = now_ms;
    dev.distilled_facts_count = facts_count;
    let trimmed = life_summary.trim();
    if !trimmed.is_empty() {
        dev.life_summary = truncate_utf8(trimmed, MAX_SUMMARY_BYTES);
    }
    dev.distillation_pending = false;
}

impl DeviceContextStore {
    fn validate(&mut self) -> Result<(), String> {
        if self.devices.len() > MAX_DEVICES
            || self.devices.iter().any(|(id, device)| {
                !is_valid_device_id(id)
                    || device.device_id != *id
                    || (self.slots.contains_key(id)
                        && blake3::Hash::from_hex(&device.content_hash).is_err())
            })
            || self
                .slots
                .keys()
                .chain(self.receipts.keys())
                .any(|id| !self.devices.contains_key(id))
            || self
                .withdrawn_at
                .values()
                .any(|&at| at > self.publication.generation)
        {
            return Err(ERR_META_UNAVAILABLE.to_owned());
        }
        // Older hosts wrote intermediate uploads into the live slot. Those
        // bytes have no completed revision and are not a valid delta base.
        self.devices
            .retain(|_, device| device.content_hash != person_device_context::PARTIAL_UPLOAD_HASH);
        // Older hosts could apply a workspace-wide hold to a phone or a
        // delta. Normalize before dispatch or any consent transition can
        // copy that flag to a retry. Sent attempts keep their actual depth.
        for attempt in self.upload_attempts.values_mut() {
            if attempt.state == initial::State::Fresh && attempt.profile_sender.is_none() {
                attempt.profile = false;
            }
        }
        Ok(())
    }

    fn alternate(&self, device_id: &str) -> bool {
        self.slots
            .get(device_id)
            .is_some_and(scans::Slot::alternate)
    }

    fn input_version(&self, dev: &DeviceSummary) -> String {
        let key = format!(
            "{}:{}:{}",
            self.publication.generation, dev.device_id, dev.content_hash
        );
        blake3::hash(key.as_bytes()).to_hex().to_string()
    }

    fn has_version(&self, device_id: &str, version: &str) -> bool {
        self.devices.get(device_id).is_some_and(|dev| {
            !dev.present_sources.is_empty() && self.input_version(dev) == version
        })
    }

    fn forget(&mut self, device_id: &str) {
        self.devices.remove(device_id);
        self.slots.remove(device_id);
        self.receipts.remove(device_id);
    }

    fn retire_graph_seeds(&mut self, old: &DeviceSummary) {
        if self
            .devices
            .get(&old.device_id)
            .is_some_and(|new| new.content_hash == old.content_hash)
        {
            return;
        }
        let sources = if old.present_sources.is_empty() {
            &ContextSource::ALL[..]
        } else {
            &old.present_sources
        };
        self.publication
            .isolated_seeds
            .extend(sources.iter().copied());
    }

    fn retire_review(&self, next: &mut Self, changed: bool) {
        // Replacing even an identical upload's receipt breaks the approved binding.
        if !self.single_review()
            || !(changed || self.receipts != next.receipts || self.slots != next.slots)
        {
            return;
        }
        // A one-use review requires exactly one device. Remember it even
        // after completion, when there is no pending attempt to carry.
        let mut retired = AnalysisRecord::Retired;
        if let Some((id, prior)) = self.devices.first_key_value()
            && let Some(device) = next.devices.get_mut(id)
            && device.content_hash == prior.content_hash
        {
            device.life_summary.clear();
            device.distilled_hash.clear();
            device.distilled_at_ms = 0;
            device.distilled_facts_count = 0;
            retired = AnalysisRecord::Isolated {
                device: id.clone(),
                hash: prior.content_hash.clone(),
            };
        }
        next.publication.analysis_once = Some(retired);
    }

    fn single_review(&self) -> bool {
        !matches!(
            self.publication.analysis_once,
            None | Some(AnalysisRecord::Retired | AnalysisRecord::Isolated { .. })
        )
    }

    fn reviewed_version(&self, d: &DeviceSummary) -> bool {
        matches!(&self.publication.analysis_once,
            Some(AnalysisRecord::Isolated {device, hash}) if device == &d.device_id && hash == &d.content_hash)
    }

    // Owner status needs the hold. A conversation may use only the same
    // devices as scoped reads, including when other devices remain available.
    fn status(
        &self,
        services: &PersonServices,
        person: &[u8; 32],
        decisions: Option<&ProfileDecisions>,
        for_turn: bool,
    ) -> DeviceContextStatus {
        self.summarize(
            self.devices
                .values()
                .filter(|device| !for_turn || !self.isolated(device))
                .map(|device| services.visible_summary(person, self, device, decisions))
                .collect(),
        )
    }

    fn summarize(&self, mut devices: Vec<DeviceSummary>) -> DeviceContextStatus {
        for device in &mut devices {
            self.expose_base(device);
        }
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
            retry_id: None,
            scan_revision: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct PersonDeviceRuntime {
    intro_held_until_ms: Option<i64>,
    // Only while collecting. Once the first batch is accepted, the sealed
    // transfer, then its committed Fresh attempt, own the selection.
    profile_requests: BTreeMap<selection::Requester, i64>,
    /// A displayed retry ID and its binding only. A restart needs a fresh
    /// status read. No outstanding choice authorizes a worker.
    ordinary_retry: Option<(String, String)>,
    stage: Option<String>,
    detail: Option<String>,
    briefing_ready: bool,
    last_live_reconcile_ms: i64,
    /// Each eligible workspace can contribute a wake. A later scan of a
    /// different workspace cannot erase or postpone it.
    next_reviews: BTreeMap<String, i64>,
    /// Reconsider contention on the next ordinary tick, never immediately.
    retry_on_tick: bool,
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

/// Distinguish an unchanged permission from the primary's current activation.
/// Only the latter may rotate on its own during an ordinary review.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewEligibility {
    pub grant: String,
    pub state: String,
}

/// The initiative service owns the signed grant and the current primary
/// assistant policy. A host without it cannot authorize a migrated retry.
pub trait ReviewConsent: Send + Sync {
    /// Identity of the active primary's state operation, independent of any
    /// later choice of daily limit. This is not permission to use a model.
    fn profile_activation<'a>(
        &'a self,
        _workspace: &'a str,
        _person: &'a [u8; 32],
    ) -> analysis::AnalysisFuture<'a, String> {
        Box::pin(async { Err(person_device_context::AnalysisHold::Unavailable) })
    }

    /// A read-only selection, independent of any standing suggestions permission.
    fn analysis_scope<'a>(
        &'a self,
        _workspace: &'a str,
        _person: &'a [u8; 32],
        _check: analysis::AnalysisCheck<'a>,
    ) -> analysis::AnalysisFuture<'a, analysis::AnalysisScope> {
        Box::pin(async { Err(person_device_context::AnalysisHold::Unavailable) })
    }

    fn execute_analysis<'a>(
        &'a self,
        _input: &'a analysis::AnalysisInput,
    ) -> analysis::AnalysisFuture<'a, ()> {
        Box::pin(async { Err(person_device_context::AnalysisHold::Unavailable) })
    }

    fn current<'a>(
        &'a self,
        workspace: &'a str,
        person: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<ReviewEligibility>> + Send + 'a>>;
}

#[derive(Default)]
pub(crate) struct DeviceContextRuntime {
    #[cfg(feature = "test-support")]
    interleave: Mutex<Option<tokio::sync::oneshot::Sender<bool>>>,
    people: Mutex<HashMap<[u8; 32], PersonDeviceRuntime>>,
    review_consent: Mutex<Option<std::sync::Weak<dyn ReviewConsent>>>,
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

    fn claim_live_reconcile_slot(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        min_interval_ms: i64,
        due: Option<&scheduled::Wake>,
    ) -> Option<i64> {
        self.with(person, |e, now| {
            // A verified promise that matured after the previous selection
            // could not have been covered by it. Keep the cooldown for the
            // same wake, questions and ordinary checks.
            let newly_due =
                due.is_some_and(|wake| !wake.hourly && wake.at > e.last_live_reconcile_ms);
            if e.last_live_reconcile_ms > 0
                && now.saturating_sub(e.last_live_reconcile_ms) < min_interval_ms
                && !newly_due
            {
                if due.is_some() {
                    let retry = e.last_live_reconcile_ms.saturating_add(min_interval_ms);
                    e.next_reviews
                        .entry(workspace.unwrap_or_default().to_owned())
                        .and_modify(|at| *at = (*at).min(retry))
                        .or_insert(retry);
                }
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
        Self::finish_status(status);
    }

    // A summary may also be the provisional inventory of an upload.
    // Require a matching review for every contributing device, including
    // when rebuilding the status after a restart.
    fn has_briefing(status: &DeviceContextStatus) -> bool {
        status.has_context
            && !status.distillation_pending
            && !status.life_summary.trim().is_empty()
            && status.devices.iter().all(|d| {
                d.present_sources.is_empty()
                    || (!d.content_hash.is_empty() && d.distilled_hash == d.content_hash)
            })
    }

    fn finish_status(status: &mut DeviceContextStatus) {
        if !status.distillation_pending && status.distillation_stage.as_deref() == Some("queued") {
            status.distillation_stage = None;
            status.distillation_detail = None;
        }
        if status.distillation_stage.is_none() || status.briefing_ready {
            status.briefing_ready = Self::has_briefing(status);
        }
    }
}

pub(crate) type DeviceContextCache = PersonJsonCache<DeviceContextStore>;

#[derive(Clone, Debug)]
pub struct PendingDeviceDistillation {
    pub device_id: String,
    pub device_name: String,
    pub content_hash: String,
    /// Opaque generation of the complete input, including other contributing devices.
    pub record_hash: String,
    pub is_live_reconcile: bool,
    /// All classifiers and model stages of this one upload or scheduled pass.
    pub dispatch: Option<ReviewDispatch>,
    pub sections: DeviceContextSections,
}

/// Holds publication and source withdrawal while a local write is in progress.
/// Never hold this across a provider call or while waiting for a model.
#[must_use]
pub struct DeviceContextWrite {
    person: [u8; 32],
    _guard: tokio::sync::OwnedMutexGuard<()>,
}

impl DeviceContextWrite {
    async fn acquire(person: &[u8; 32]) -> Self {
        Self {
            person: *person,
            _guard: person_sections_lock(person).lock_owned().await,
        }
    }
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
                        | person_device_context::ANALYSIS_OFFER
                        | person_device_context::ANALYZE_ONCE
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
        $cb! {
            profile, contacts, calendar, reminders, messages, notes, mail, browsing, apps, files,
            ai_chats
        }
    };
}

mod uploads;

/// Legacy devices used their own id for the sealed file. Escape dotted ids and
/// the separately stored ledger's reserved name into a namespace longer than a
/// device id can be.
fn blob_name(device_id: &str) -> String {
    if device_id.contains('.') || device_id == open_loops::OPEN_LOOPS_BLOB_KEY {
        format!(
            "device-context-id-{}",
            blake3::hash(device_id.as_bytes()).to_hex()
        )
    } else {
        device_id.to_owned()
    }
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

/// The Mac stores cross-source analysis inside Profile. Its source membership
/// cannot be reconstructed from the free text, so keep only the profile fields
/// that can stand on their own until the next authorized scan.
fn retire_mixed_reports(sections: &mut DeviceContextSections) {
    if let Some(profile) = &mut sections.profile {
        profile.longitudinal_report.clear();
        profile.company_signals.clear();
    }
}

/// A delta can retain sealed bytes from an earlier selection. Scope each
/// device before combining them, without rewriting the signed snapshot.
fn restrict_to_enabled(sections: &mut DeviceContextSections, device: &DeviceSummary) {
    for source in ContextSource::ALL {
        if !device.enabled_sources.contains(&source) || !device.present_sources.contains(&source) {
            clear_section_field(sections, source);
        }
    }
    // These free-text aggregates have no row attribution. They can repeat
    // disabled records, imports and installed apps even on a partial upload.
    retire_mixed_reports(sections);
}

fn scope_summary(sections: &mut DeviceContextSections, device: &mut DeviceSummary) {
    restrict_to_enabled(sections, device);
    if device.distillation_pending {
        device.life_summary = truncate_utf8(&sections.fallback_summary(), MAX_SUMMARY_BYTES);
    }
}

fn withdrawn_sources(
    previous: &DeviceSummary,
    present: &[ContextSource],
    enabled: &[ContextSource],
) -> Vec<ContextSource> {
    ContextSource::ALL
        .into_iter()
        .filter(|s| {
            !present.contains(s)
                && (previous.present_sources.contains(s)
                    || (previous.enabled_sources.contains(s) && !enabled.contains(s)))
        })
        .collect()
}

fn merge_sections(
    existing: &mut DeviceContextSections,
    incoming: &DeviceContextSections,
    enabled: &[ContextSource],
    clear_disabled: bool,
) {
    macro_rules! copy_some {
        ($($f:ident),+) => { $(if let Some(v) = &incoming.$f { existing.$f = Some(v.clone()); })+ };
    }
    for_section_fields!(copy_some);
    if clear_disabled {
        for src in ContextSource::ALL {
            if !enabled.contains(&src) {
                clear_section_field(existing, src);
            }
        }
    }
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

    fn load_device_context_store(&self, person: &[u8; 32]) -> Result<DeviceContextStore, String> {
        let Some(mut store) = read_json_strict::<DeviceContextStore>(
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
        )?
        else {
            // A missing index alongside sealed snapshots is a recovery case.
            // Treating it as a first sync could overwrite the only good slot.
            for alternate in [false, true] {
                let entries = match std::fs::read_dir(self.sections_dir(person, alternate)) {
                    Ok(entries) => entries,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e.to_string()),
                };
                for entry in entries {
                    let path = entry.map_err(|e| e.to_string())?.path();
                    if path.extension().is_some_and(|ext| ext == "enc")
                        && path
                            .file_stem()
                            .is_none_or(|name| name != open_loops::OPEN_LOOPS_BLOB_KEY)
                    {
                        return Err(ERR_META_UNAVAILABLE.to_owned());
                    }
                }
            }
            return Ok(DeviceContextStore::default());
        };
        store.validate()?;
        Ok(store)
    }

    fn sections_dir(&self, person: &[u8; 32], alternate: bool) -> PathBuf {
        let dir = self.device_context_blob_dir(person);
        if alternate { dir.join("next") } else { dir }
    }

    fn committed_sections(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        device_id: &str,
    ) -> Result<DeviceContextSections, String> {
        let Some(device) = state.devices.get(device_id) else {
            return Ok(DeviceContextSections::default());
        };
        if device.present_sources.is_empty() {
            return Ok(DeviceContextSections::default());
        }
        let dir = self.sections_dir(person, state.alternate(device_id));
        let bytes = accounts::sealed_blob::read(
            &dir,
            &self.device_context_key(person),
            &blob_name(device_id),
            MAX_DEVICE_SECTIONS_BYTES,
        )?
        .ok_or("The device's last complete context is unavailable.")?;
        if state.slots.contains_key(device_id)
            && blake3::hash(&bytes).to_hex().as_str() != device.content_hash
        {
            return Err("The device context does not match its committed hash.".to_owned());
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| "The device context could not be decoded.".to_owned())
    }

    #[cfg(test)]
    fn read_sealed_sections(&self, person: &[u8; 32], device_id: &str) -> DeviceContextSections {
        self.load_device_context_store(person)
            .and_then(|state| self.committed_sections(person, &state, device_id))
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "sealed device context could not be read");
                DeviceContextSections::default()
            })
    }

    /// Write a complete device snapshot to the unused slot. The old metadata
    /// and sections still agree if the process stops before publication.
    fn prepare_sections(
        &self,
        person: &[u8; 32],
        next: &mut DeviceContextStore,
        device_id: &str,
        sections: &DeviceContextSections,
    ) -> Result<Option<DeviceSummary>, String> {
        let bytes = serde_json::to_vec(sections).map_err(|e| e.to_string())?;
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let previous = next.devices.get(device_id);
        if let Some(dev) = previous
            && next.slots.contains_key(device_id)
            && dev.content_hash == hash
        {
            return Ok(Some(dev.clone()));
        }
        let present = sections.present_sources();
        let alternate = previous.is_some() && !next.alternate(device_id);
        if present.is_empty() {
            next.forget(device_id);
            return Ok(None);
        }
        accounts::sealed_blob::write(
            &self.sections_dir(person, alternate),
            &self.device_context_key(person),
            &blob_name(device_id),
            &bytes,
            MAX_DEVICE_SECTIONS_BYTES,
        )?;
        next.slots
            .entry(device_id.to_owned())
            .or_insert(scans::Slot::Legacy(alternate))
            .switch(alternate);
        Ok(Some(DeviceSummary {
            device_id: device_id.to_owned(),
            device_name: String::new(),
            platform: String::new(),
            os_version: String::new(),
            content_hash: hash,
            updated_at_ms: DeviceContextRuntime::now_ms(),
            present_sources: present,
            enabled_sources: Vec::new(),
            item_counts: sections.item_counts(),
            distilled_hash: String::new(),
            distilled_at_ms: 0,
            distilled_facts_count: 0,
            distillation_pending: true,
            life_summary: String::new(),
        }))
    }

    #[must_use]
    pub fn device_context_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.device_context.changes()
    }

    /// A sync, provider change or owner retry can arrive while a prior call
    /// holds the device. Recheck unclaimed work after releasing it.
    pub fn wake_newer_device_context(&self, person: &[u8; 32], finished: Option<&ReviewDispatch>) {
        if self.load_device_context_store(person).is_ok_and(|state| {
            state.devices.values().any(|next| {
                next.distillation_pending
                    && state.attempt(next).is_some_and(|a| {
                        a.state.requested()
                            || (a.state == initial::State::Fresh
                                && finished.is_none_or(|prior| !prior.owns(a)))
                    })
            })
        }) {
            self.inner.device_context.notify();
        }
    }

    /// A future deadline can mature while the host scans another workspace.
    /// Keep that wake immediate. Busy retries never enter this calculation.
    #[must_use]
    pub fn next_device_review_delay(&self) -> Option<std::time::Duration> {
        let now = DeviceContextRuntime::now_ms();
        self.inner
            .device_context_runtime
            .people
            .lock_recover()
            .values()
            .flat_map(|runtime| runtime.next_reviews.values().copied())
            .min()
            .map(|at| std::time::Duration::from_millis(at.max(now).abs_diff(now)))
    }

    /// Idle ticks only touch memory. On a restart the ordinary first scan
    /// reconstructs this hint from outstanding, verified promises.
    pub fn take_due_device_reviews(&self) -> bool {
        let now = DeviceContextRuntime::now_ms();
        let mut due = false;
        for runtime in self
            .inner
            .device_context_runtime
            .people
            .lock_recover()
            .values_mut()
        {
            due |= std::mem::take(&mut runtime.retry_on_tick);
            runtime.next_reviews.retain(|_, when| {
                due |= *when <= now;
                *when > now
            });
        }
        due
    }

    /// A due check lost the race to an analysis already using the same
    /// person's context. Let the ordinary minute tick reconsider it once.
    pub fn retry_busy_device_review(&self, person: &[u8; 32]) {
        self.inner
            .device_context_runtime
            .with(person, |runtime, _| runtime.retry_on_tick = true);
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

    fn device_status(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Result<DeviceContextStatus, String> {
        Ok(self.context_status(
            person,
            &self.load_device_context_store(person)?,
            workspace,
            None,
        ))
    }

    #[must_use]
    pub fn person_device_context_status(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> DeviceContextStatus {
        self.device_status(person, workspace)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "device context unavailable for enrichment");
                DeviceContextStatus::default()
            })
    }

    #[must_use]
    pub fn person_device_context_for_turn(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<(String, Vec<ContextSource>)> {
        let state = self
            .load_device_context_store(person)
            .inspect_err(|error| {
                tracing::warn!(%error, "device context unavailable for enrichment");
            })
            .ok()?;
        // Approval to learn does not grant future reads of the raw upload.
        // Chat gets the resulting facts through its usual private resource.
        if state.single_review() {
            return None;
        }
        let decisions = self.profile_decisions(person, &state, workspace);
        let status = state.status(self, person, decisions.as_ref(), true);
        if !status.has_context {
            return None;
        }
        let (mut sources, mut newest_updated_ms) = (Vec::new(), 0_i64);
        for dev in &status.devices {
            newest_updated_ms = newest_updated_ms.max(dev.updated_at_ms);
            for src in &dev.present_sources {
                if dev.enabled_sources.contains(src) && !sources.contains(src) {
                    sources.push(*src);
                }
            }
        }
        let (now_ms, book, mut parts) = (
            DeviceContextRuntime::now_ms(),
            self.open_loops_for_context(person, decisions.as_ref()),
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
            self.format_imminent_meetings_for_turn(person, &state, &status.devices, now_ms),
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
        self.open_loops_for_context(person, None)
    }

    fn open_loops_for_context(
        &self,
        person: &[u8; 32],
        decisions: Option<&ProfileDecisions>,
    ) -> OpenLoopsBook {
        self.visible_open_loops(person, decisions)
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "open loops unavailable for context enrichment");
                OpenLoopsBook::default()
            })
    }

    fn visible_open_loops(
        &self,
        person: &[u8; 32],
        decisions: Option<&ProfileDecisions>,
    ) -> Result<OpenLoopsBook, String> {
        let mut book = self.load_device_open_loops(person)?;
        let unverified = ProfileDecisions::default();
        decisions.unwrap_or(&unverified).project_reports(&mut book);
        Ok(book)
    }

    /// An absent ledger is new. A damaged or unreadable one must survive untouched
    /// until it can be recovered, even when a background analysis finishes meanwhile.
    fn load_device_open_loops(&self, person: &[u8; 32]) -> Result<OpenLoopsBook, String> {
        let key = self.device_context_key(person);
        let sealed = accounts::sealed_blob::read(
            &self.device_context_blob_dir(person),
            &key,
            open_loops::OPEN_LOOPS_BLOB_KEY,
            open_loops::MAX_OPEN_LOOPS_BYTES,
        )?;
        let mut book = if let Some(bytes) = sealed {
            serde_json::from_slice::<OpenLoopsBook>(&bytes)
                .map_err(|_| "The saved commitments could not be decoded.".to_owned())?
        } else {
            OpenLoopsBook::default()
        };
        // Also applied to an empty ledger, so the first post-withdrawal edit
        // is born at the correct watermark.
        let state = self.load_device_context_store(person)?;
        if book.withdrawn_through > state.publication.generation {
            return Err(ERR_META_UNAVAILABLE.to_owned());
        }
        book.retire_sources(&state.withdrawn_at);
        Ok(book)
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

    /// Checking the revision before waiting for the lock would allow a queued
    /// clear to finish just before an obsolete analysis writes its findings.
    pub async fn device_distillation_write(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
    ) -> Result<DeviceContextWrite, String> {
        let write = DeviceContextWrite::acquire(person).await;
        if !self.is_current_device_distillation(person, pending) {
            return Err(ERR_STALE_ANALYSIS.to_owned());
        }
        Ok(write)
    }

    fn mutate_open_loops<R>(
        &self,
        write: &DeviceContextWrite,
        notify: bool,
        f: impl FnOnce(&mut OpenLoopsBook, i64) -> Result<(R, bool), String>,
    ) -> Result<R, String> {
        let person = &write.person;
        let mut book = self.load_device_open_loops(person)?;
        let (res, save) = f(&mut book, DeviceContextRuntime::now_ms())?;
        if save {
            self.write_device_open_loops(person, &book)?;
            if notify {
                self.inner.device_context.notify();
            }
        }
        Ok(res)
    }

    pub async fn reconcile_device_open_loops(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
        workspace: Option<&str>,
        incoming: &[DistilledOpenLoop],
        explicit_resolved: &[DistilledResolution],
    ) -> Result<ReconciledOpenLoops, String> {
        let write = self.device_distillation_write(person, pending).await?;
        let mut reconciled = self.mutate_open_loops(&write, true, |b, now| {
            Ok((
                b.reconcile_distillation(incoming, explicit_resolved, now),
                true,
            ))
        })?;
        // The ledger belongs to the person, but only the workspace where the
        // original task was accepted may continue it.
        for item in reconciled
            .active
            .iter_mut()
            .chain(&mut reconciled.newly_resolved)
        {
            open_loops::scope_link(item, workspace);
        }
        reconciled.follow_up.retain(|it| {
            it.linked_task
                .as_ref()
                .is_some_and(|task| Some(task.workspace.as_str()) == workspace)
        });
        // Preserve the backlog for its owner without repeatedly projecting stale
        // observations into the graph as if this pass had confirmed them.
        let confirmed: Vec<_> = reconciled
            .active
            .iter()
            .filter(|it| it.state != person_device_context::OpenLoopState::NeedsVerification)
            .cloned()
            .collect();
        if confirmed.is_empty() {
            return Ok(reconciled);
        }
        if let Err(error) = self.project_distillation_into_knowledge(
            person,
            workspace,
            &crate::person_knowledge::DistillationProjection {
                open_loops: &confirmed,
                ..crate::person_knowledge::DistillationProjection::default()
            },
        ) {
            tracing::warn!(%error, "could not project open loops into assistant.knowledge");
        }
        // A withdrawal must wait until projection has finished too.
        drop(write);
        Ok(reconciled)
    }

    pub async fn reconcile_device_operational_intel(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
        workspace: Option<&str>,
        plans: &[DistilledPlan],
        blockers: &[DistilledBlocker],
        pulse_headline: &str,
    ) -> Result<(), String> {
        let write = self.device_distillation_write(person, pending).await?;
        let (saved_plans, saved_blockers) = self.mutate_open_loops(&write, true, |b, now| {
            b.reconcile_operational_intel(plans, blockers, pulse_headline, now);
            Ok(((b.plans.clone(), b.blockers.clone()), true))
        })?;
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
        pending: &PendingDeviceDistillation,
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
        let write = self.device_distillation_write(person, pending).await?;
        let mut reports = self.mutate_open_loops(&write, true, |b, _| {
            b.reconcile_executive_intelligence(
                sorted_universe,
                company_blueprint,
                executive_dossier,
            );
            Ok((
                OpenLoopsBook {
                    sorted_universe: b.sorted_universe.clone(),
                    company_blueprint: b.company_blueprint.clone(),
                    executive_dossier: b.executive_dossier.clone(),
                    ..Default::default()
                },
                true,
            ))
        })?;
        // A durable graph row keeps only one citation. Store independent
        // evidence here and add current Profile facts at read time, where
        // the Learned decision and originating device can still be checked.
        ProfileDecisions::default().project_reports(&mut reports);
        if let Err(error) = self.project_distillation_into_knowledge(
            person,
            workspace,
            &crate::person_knowledge::DistillationProjection {
                sorted_universe: reports.sorted_universe.as_ref(),
                company_blueprint: reports.company_blueprint.as_ref(),
                executive_dossier: reports.executive_dossier.as_ref(),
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
        pending: &PendingDeviceDistillation,
        scores: &BTreeMap<String, u8>,
    ) -> Result<(), String> {
        if scores.is_empty() {
            return Ok(());
        }
        let write = self.device_distillation_write(person, pending).await?;
        self.mutate_open_loops(&write, false, |b, _| {
            b.merge_ai_chat_decision_scores(scores);
            Ok(((), true))
        })
    }

    pub async fn bind_device_open_loop_proposal(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
        loop_id: &str,
        proposal_id: &str,
    ) -> Result<bool, String> {
        let write = self.device_distillation_write(person, pending).await?;
        self.mutate_open_loops(&write, false, |b, _| {
            let c = b.bind_proposal(loop_id, proposal_id);
            Ok((c, c))
        })
    }

    /// Check the stored observation again before asking Tasks to work on it.
    /// An explicit resolution or snooze supersedes a previously matched loop.
    #[must_use]
    pub fn is_current_open_loop(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
        item: &OpenLoopItem,
    ) -> bool {
        self.is_current_device_distillation(person, pending)
            && self
                .load_device_open_loops(person)
                .is_ok_and(|book| book.current_open_loop(item))
    }

    /// Record an already committed Tasks receipt. A new upload can land during
    /// dispatch. It must not orphan the task if its exact observation still
    /// exists. A withdrawn source or a changed decision invalidates that match.
    pub async fn bind_device_open_loop_task(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
        workspace: &str,
        item: &OpenLoopItem,
        task_id: &str,
    ) -> Result<bool, String> {
        let write = DeviceContextWrite::acquire(person).await;
        self.mutate_open_loops(&write, false, |book, _| {
            if !self.is_current_device_distillation(person, pending)
                && !book.current_open_loop(item)
            {
                return Err(ERR_STALE_ANALYSIS.to_owned());
            }
            Ok(book.bind_task(workspace, item, task_id))
        })
    }

    /// Reopen just the generation that was approved for a pending revision.
    /// Its source indices have no meaning in a newer upload.
    pub async fn context_for_revision(
        &self,
        person: &[u8; 32],
        version: &str,
    ) -> Option<PendingDeviceDistillation> {
        let lock = person_sections_lock(person);
        let _guard = lock.lock().await;
        let state = self.load_device_context_store(person).ok()?;
        let chosen = state
            .devices
            .values()
            .find(|d| !state.isolated(d) && state.has_version(&d.device_id, version))?;
        let sections = self.merged_sections_for_distillation(person, &state, &chosen.device_id)?;
        Some(PendingDeviceDistillation {
            device_id: chosen.device_id.clone(),
            device_name: chosen.device_name.clone(),
            content_hash: version.to_owned(),
            record_hash: version.to_owned(),
            is_live_reconcile: false,
            dispatch: None,
            sections,
        })
    }

    pub async fn resolve_device_open_loop(
        &self,
        person: &[u8; 32],
        req: &ResolveLoopRequest,
        actor: &str,
    ) -> Result<ResolveLoopResult, String> {
        let write = DeviceContextWrite::acquire(person).await;
        self.mutate_open_loops(&write, true, |b, now| {
            Ok((b.resolve(req, actor, now)?, true))
        })
    }

    /// The model's inputs can have been replaced or withdrawn while it ran.
    #[must_use]
    pub fn is_current_device_distillation(
        &self,
        person: &[u8; 32],
        pending: &PendingDeviceDistillation,
    ) -> bool {
        self.load_device_context_store(person)
            .is_ok_and(|store| store.current(pending))
    }

    pub async fn person_pending_device_distillation(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<PendingDeviceDistillation> {
        let guard = DeviceContextWrite::acquire(person).await;
        let state = self.review_queue(&guard, workspace).await.ok()?;
        let chosen = state
            .devices
            .values()
            .filter(|d| state.dispatchable(d, workspace))
            .max_by_key(|d| {
                (
                    state.attempt(d).is_some_and(|a| a.state.requested()),
                    d.updated_at_ms,
                )
            })?;
        let revision = state.input_version(chosen);
        let attempt = state.attempt(chosen)?.clone();
        let attempt_id = attempt.id.clone();
        let profile = (!attempt.legacy).then_some(attempt.profile);
        let first_profile = if attempt.state == initial::State::Fresh && profile == Some(true) {
            self.profile_receipt(person, workspace, &state, chosen)
                .await
        } else {
            None
        };
        let dispatch = ReviewDispatch::new(
            person,
            workspace,
            &chosen.device_id,
            &revision,
            scheduled::Claim::Upload(attempt),
            profile,
            first_profile,
        );
        let sections = if dispatch.profile_review() == Some(true) {
            // The person's first scan describes this device's selection.
            // Previous reviews on another device cannot fill a missing source
            // or establish an editable property under this device's id.
            let mut sections = self.review_sections(person, &state, chosen)?;
            for note in sections.notes.iter_mut().flatten() {
                if !note.documentary_excerpt(chosen.updated_at_ms) {
                    // Preserve positions and identities for citation and
                    // ambiguity checks. Never send a withheld passage.
                    note.excerpt.clear();
                }
            }
            sections
        } else {
            self.merged_sections_for_distillation(person, &state, &chosen.device_id)?
        };
        drop(guard);
        (!sections.present_sources().is_empty()).then(|| PendingDeviceDistillation {
            device_id: chosen.device_id.clone(),
            device_name: chosen.device_name.clone(),
            // The TTL only paces local refusals. A new provider or a new
            // owner request gets a fresh cache entry without changing the source.
            content_hash: format!(
                "{revision}:{}:{}:{}",
                workspace.unwrap_or_default(),
                attempt_id,
                *self.person_settings_changes().borrow()
            ),
            record_hash: revision,
            is_live_reconcile: false,
            dispatch: Some(dispatch),
            sections,
        })
    }

    pub async fn person_live_reconciliation_due(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        min_interval_ms: i64,
    ) -> Option<PendingDeviceDistillation> {
        self.person_live_reconciliation_with_questions(person, workspace, min_interval_ms, &[])
            .await
    }

    /// A late factual question can use the same review as a live connection.
    /// A changed source by itself cannot request a review or shorten its interval.
    pub async fn person_live_reconciliation_with_questions(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        min_interval_ms: i64,
        questions: &[ScheduledQuestion],
    ) -> Option<PendingDeviceDistillation> {
        if self
            .load_device_context_store(person)
            .ok()?
            .devices
            .is_empty()
        {
            return None;
        }
        if self.load_device_context_store(person).ok()?.single_review() {
            return None;
        }
        let live = self
            .person_live_connections_summary(person, workspace)
            .await;
        let lock = person_sections_lock(person);
        let _guard = lock.lock().await;
        let state = self.load_device_context_store(person).ok()?;
        let chosen = Self::live_review_device(&state, workspace)?;
        let now_ms = DeviceContextRuntime::now_ms();
        let book = self.read_device_open_loops(person);
        let mut active = book.view(false, now_ms).active;
        for item in &mut active {
            if let Some(at) = book.preparation.get(&item.id)
                && item.review_at_ms.is_some_and(|due| *at < due)
            {
                item.review_at_ms = Some(*at);
            }
        }
        let pending = state.next_reviews(&active, chosen, workspace, min_interval_ms, questions);
        let due = pending.first().filter(|wake| wake.at <= now_ms);
        let runtime = &self.inner.device_context_runtime;
        // Keep a separate wake even for a second obligation due at the same
        // instant. A failed first review must not acknowledge the second one.
        runtime.with(person, |entry, _| {
            let scope = workspace.unwrap_or_default();
            let next = pending.get(usize::from(due.is_some()));
            if let Some(wake) = next.filter(|wake| wake.at > now_ms) {
                entry.next_reviews.insert(scope.to_owned(), wake.at);
            } else {
                entry.next_reviews.remove(scope);
                // Work already due together is covered by the same review.
                // If it fails, give the other item a turn without spinning.
                entry.retry_on_tick |= next.is_some();
            }
        });
        // A failed upload cannot stand in for an independent due obligation,
        // or become an ordinary live poll just because the host restarted.
        if due.is_none()
            && (state.devices.values().any(|d| d.distillation_pending)
                || (live.mail_accounts.is_empty()
                    && live.calendar_accounts.is_empty()
                    && live.mcp_ready.is_empty()))
        {
            return None;
        }
        let gap = if due.is_some_and(|wake| !wake.hourly) {
            60_000
        } else if !active.is_empty() {
            min_interval_ms
        } else {
            min_interval_ms.saturating_mul(4)
        };
        // A bad response is not a successful scan. It still occupies the
        // ordinary live polling interval across a restart.
        if due.is_none() {
            let last = state
                .review_attempts
                .values()
                .copied()
                .max()
                .unwrap_or_default()
                .max(chosen.distilled_at_ms);
            if last > 0 && now_ms.saturating_sub(last) < gap {
                return None;
            }
        }
        let claimed_ms = runtime.claim_live_reconcile_slot(person, workspace, gap, due)?;
        let sections = self.live_review_sections(person, &state, chosen)?;
        let bucket = claimed_ms
            .checked_div(min_interval_ms.max(60_000))
            .unwrap_or(0);
        let record_hash = state.input_version(chosen);
        Some(PendingDeviceDistillation {
            device_id: chosen.device_id.clone(),
            device_name: chosen.device_name.clone(),
            content_hash: due.map_or_else(
                || format!("live-reconcile-{bucket}-{record_hash}"),
                |wake| format!("scheduled-{}", wake.key),
            ),
            dispatch: due.map(|wake| {
                ReviewDispatch::new(
                    person,
                    workspace,
                    &chosen.device_id,
                    &record_hash,
                    scheduled::Claim::Scheduled(wake.key.clone()),
                    None,
                    None,
                )
            }),
            record_hash,
            is_live_reconcile: true,
            sections,
        })
    }

    fn live_review_device<'a>(
        state: &'a DeviceContextStore,
        workspace: Option<&str>,
    ) -> Option<&'a DeviceSummary> {
        if state.single_review() {
            return None;
        }
        state
            .devices
            .values()
            .filter(|d| {
                !state.isolated(d)
                    && (!d.distillation_pending
                        || state.attempt(d).is_some_and(|a| {
                            a.reviewed.is_some()
                                && a.workspace.as_deref() == workspace
                                && workspace.is_some()
                                && !a.legacy
                                && a.state != initial::State::Paused
                        }))
            })
            .max_by_key(|d| (!d.distillation_pending, d.updated_at_ms))
    }

    fn live_review_sections(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        chosen: &DeviceSummary,
    ) -> Option<DeviceContextSections> {
        let sections = if chosen.distillation_pending {
            // Do not combine a failed upload with an independent obligation.
            // Only the exact earlier completed input may be reviewed again.
            let (hash, sources) = state.attempt(chosen)?.reviewed.as_ref()?;
            let mut original = self
                .committed_sections(person, state, &chosen.device_id)
                .ok()?;
            for source in ContextSource::ALL {
                if !sources.contains(&source) {
                    clear_section_field(&mut original, source);
                }
            }
            if blake3::hash(&serde_json::to_vec(&original).ok()?)
                .to_hex()
                .as_str()
                != hash
            {
                return None;
            }
            restrict_to_enabled(&mut original, chosen);
            original
        } else {
            self.merged_sections_for_distillation(person, state, &chosen.device_id)?
        };
        if sections.present_sources().is_empty() {
            return None;
        }
        Some(sections)
    }

    fn review_sections(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        device: &DeviceSummary,
    ) -> Option<DeviceContextSections> {
        let mut sections = self
            .committed_sections(person, state, &device.device_id)
            .ok()?;
        restrict_to_enabled(&mut sections, device);
        Some(sections)
    }

    fn merged_sections_for_distillation(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        primary_id: &str,
    ) -> Option<DeviceContextSections> {
        let primary = state.devices.get(primary_id)?;
        let primary_ts = primary.updated_at_ms;
        let mut base = self.review_sections(person, state, primary)?;
        if state.isolated(primary) || base.only_app_inventory() {
            // A receipt authorizes only its upload. A device with nothing
            // but inventory cannot claim another device's earlier learning.
            return Some(base);
        }
        let mut others: Vec<&DeviceSummary> = state
            .devices
            .values()
            .filter(|d| d.device_id != primary_id && !d.distillation_pending && !state.isolated(d))
            .collect();
        others.sort_by_key(|d| std::cmp::Reverse(d.updated_at_ms));
        for other_meta in others.into_iter().take(3) {
            let o = self.review_sections(person, state, other_meta)?;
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
        Some(base)
    }

    fn format_imminent_meetings_for_turn(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        devices: &[DeviceSummary],
        now_ms: i64,
    ) -> String {
        let (win_start, win_end) = (
            now_ms.saturating_sub(15 * 60_000),
            now_ms.saturating_add(120 * 60_000),
        );
        let mut hits: Vec<(i64, String)> = Vec::new();
        for dev in devices.iter().take(3) {
            // Use the exact slot and digest admitted above. A new upload can
            // replace the same device id between selection and the calendar read.
            let sections = match self.committed_sections(person, state, &dev.device_id) {
                Ok(sections) => sections,
                Err(error) => {
                    tracing::warn!(%error, "sealed device context could not be read");
                    continue;
                }
            };
            if !dev.enabled_sources.contains(&ContextSource::Calendar)
                || !dev.present_sources.contains(&ContextSource::Calendar)
            {
                continue;
            }
            let Some(cal) = sections.calendar else {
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

    pub async fn record_device_context_distillation(
        &self,
        person: &[u8; 32],
        _workspace: Option<&str>,
        device_id: &str,
        record_hash: &str,
        life_summary: &str,
        facts_count: u32,
    ) -> Result<DeviceContextStatus, String> {
        self.record_device_context_review(
            person,
            (device_id, record_hash),
            None,
            life_summary,
            facts_count,
            DeviceContextRuntime::now_ms(),
        )
        .await
    }

    /// A check covers the deadlines considered at its decision time. A
    /// deadline crossed while publishing must still wake the assistant.
    pub async fn record_device_context_review(
        &self,
        person: &[u8; 32],
        (device_id, record_hash): (&str, &str),
        dispatch: Option<&ReviewDispatch>,
        life_summary: &str,
        facts_count: u32,
        reviewed_at_ms: i64,
    ) -> Result<DeviceContextStatus, String> {
        let lock = person_sections_lock(person);
        let guard = lock.lock().await;
        let now_ms = reviewed_at_ms.min(DeviceContextRuntime::now_ms());
        let path = self.device_context_meta_path(person);
        let ((), store, _) = self.inner.device_context.mutate_strict(
            person,
            &path,
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |store| {
                store.validate()?;
                if !store.has_version(device_id, record_hash) {
                    return Err(ERR_STALE_ANALYSIS.to_owned());
                }
                let dev = store
                    .devices
                    .get_mut(device_id)
                    .ok_or("The device was removed.")?;
                if dispatch.is_some_and(ReviewDispatch::scheduled) {
                    // A scheduled pass has its own receipt. Never acknowledge
                    // an unrelated upload, even on a successful review.
                    if dev.distillation_pending {
                        return Ok(((), false));
                    }
                } else if (dev.distillation_pending || dispatch.is_some())
                    && !store.upload_attempts.get(record_hash).is_some_and(|a| {
                        (a.state == initial::State::Fresh && dispatch.is_none())
                            || (a.state.sent() && dispatch.is_some_and(|d| d.owns(a)))
                    })
                {
                    return Err(ERR_STALE_ANALYSIS.to_owned());
                }
                finish_review(dev, life_summary, facts_count, now_ms);
                Ok(((), true))
            },
        )?;
        let workspace = store
            .upload_attempts
            .get(record_hash)
            .and_then(|a| a.workspace.as_deref());
        let decisions = self.profile_decisions(person, &store, workspace);
        let mut status = store.status(self, person, decisions.as_ref(), false);
        // Publish progress with the validated revision, before a new upload
        // can replace it. Leave the hold for Continue. An optional Chat
        // receipt has no authority over either.
        if dispatch.is_some() {
            if DeviceContextRuntime::has_briefing(&status) {
                self.set_device_distillation_progress(
                    person,
                    Some("ready"),
                    Some("Your assistant is ready"),
                    true,
                );
            } else {
                self.set_device_distillation_progress(person, None, None, false);
            }
        }
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        drop(guard);
        Ok(status)
    }

    fn read_sections_view(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        workspace: Option<&str>,
        req: &ReadDeviceContext,
    ) -> Result<DeviceContextRead, String> {
        let decisions = self.profile_decisions(person, state, workspace);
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
            .filter(|(_, device)| !state.isolated(device))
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
                        bounded_all_sections_overview(&self.committed_sections(person, state, id)?)
                    }
                    Some(Some(src)) => self
                        .committed_sections(person, state, id)?
                        .filtered(Some(src)),
                };
                let mut summary = self.visible_summary(person, state, summary, decisions.as_ref());
                state.expose_base(&mut summary);
                Ok(DeviceContextView { summary, sections })
            })
            .collect::<Result<_, String>>()?;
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
        let mut search = ContextSearch::keywords(query, req.source, limit);
        self.search_committed(person, state, &mut search, || true)?;
        let (hits, total_matches) = search.finish();
        Ok(DeviceContextSearchResult {
            query: query.to_owned(),
            hits,
            total_matches,
        })
    }

    fn search_committed(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        search: &mut ContextSearch,
        reading: impl Fn() -> bool,
    ) -> Result<(), String> {
        for (id, device) in &state.devices {
            if state.isolated(device) {
                continue;
            }
            if !reading() {
                break;
            }
            let revision = state.input_version(device);
            if !search.uses_revision(&revision) {
                continue;
            }
            // Only a completed, digest-checked snapshot can support a later
            // assessment. An unavailable device contributes no evidence.
            let sections = if search.is_activity() {
                if !state.slots.contains_key(id) {
                    continue;
                }
                let Ok(mut sections) = self.committed_sections(person, state, id) else {
                    continue;
                };
                restrict_to_enabled(&mut sections, device);
                sections
            } else {
                self.committed_sections(person, state, id)?
            };
            search.include(&device.device_name, &revision, &sections);
        }
        Ok(())
    }

    /// The activity part of `assistant.context#search`, for an authenticated
    /// owner reviewing work in their private workspace. It never searches a
    /// summary, starts a scan or keeps the search or its answer. Reopening a
    /// passage uses the same source checks and the exact current sealed bytes.
    pub async fn device_activity(
        &self,
        person: [u8; 32],
        workspace: &str,
        mut search: ContextSearch,
    ) -> Vec<SearchHit> {
        if !search.is_activity() || !self.owns_for_person(&person, workspace) {
            return Vec::new();
        }
        let lock = person_sections_lock(&person).lock_owned().await;
        let services = self.clone();
        // Dropping the request cannot interrupt a sealed file read already
        // in progress. It does stop the worker opening another device.
        let request = Arc::new(());
        let reading = Arc::downgrade(&request);
        let hits = tokio::task::spawn_blocking(move || {
            let _guard = lock;
            let state = services.load_device_context_store(&person).ok()?;
            services
                .search_committed(&person, &state, &mut search, || reading.strong_count() > 0)
                .ok()?;
            Some(search.finish().0)
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        drop(request);
        hits
    }

    fn review_input_changed(current: &DeviceContextStore, next: &DeviceContextStore) -> bool {
        let evidence_changed = current.devices.len() != next.devices.len()
            || current.devices.iter().any(|(id, old)| {
                next.devices.get(id).is_none_or(|new| {
                    old.content_hash != new.content_hash
                        || old.present_sources != new.present_sources
                })
            });
        evidence_changed
            || current.devices.iter().any(|(id, old)| {
                next.devices.get(id).is_some_and(|new| {
                    ContextSource::ALL.into_iter().any(|s| {
                        old.enabled_sources.contains(&s) != new.enabled_sources.contains(&s)
                    })
                })
            })
    }

    fn write_context_metadata(
        &self,
        person: &[u8; 32],
        current: &DeviceContextStore,
        next: DeviceContextStore,
    ) -> Result<DeviceContextStore, String> {
        let ((), published, _) = self.inner.device_context.mutate_strict(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |store| {
                store.validate()?;
                if store != current {
                    return Err(
                        "Device context changed during upload. Retry the upload.".to_owned()
                    );
                }
                *store = next;
                Ok(((), true))
            },
        )?;
        Ok(published)
    }

    /// The private metadata file is the commit point for every prepared slot.
    /// Replaying an upload changes neither the generation nor the analysis queue.
    fn publish_context(
        &self,
        person: &[u8; 32],
        current: &DeviceContextStore,
        mut next: DeviceContextStore,
        workspace: Option<&str>,
        inherited: Option<&str>,
        retagged: Option<&str>,
        scan: Option<selection::FullScan<'_>>,
    ) -> Result<bool, String> {
        let finish_collection = || {
            if let Some(full) = scan.filter(|s| s.single) {
                self.consume_selection(person, workspace, full.selection);
            }
        };
        if *current == next {
            // A successful empty scan also ends collection.
            finish_collection();
            return Ok(false);
        }
        // Persist presentation changes without losing dispatch history.
        // A new source, a removal or a consent change still invalidates all
        // outstanding work, even when the same bytes remain on disk.
        let changed = Self::review_input_changed(current, &next);
        if changed {
            next.publication.generation = current
                .publication
                .generation
                .checked_add(1)
                .ok_or(ERR_META_UNAVAILABLE)?;
            next.review_attempts.clear();
            for (id, slot) in &mut next.slots {
                if current.devices.get(id) != next.devices.get(id) {
                    slot.publish(next.publication.generation);
                }
            }
            for (id, old) in &current.devices {
                let withdrawn = match next.devices.get(id) {
                    Some(new) => withdrawn_sources(old, &new.present_sources, &new.enabled_sources),
                    None => withdrawn_sources(old, &[], &[]),
                };
                // A single seed can merge a file alias into a profile row.
                // Retire that seed as a whole, even on an ordinary partial clear.
                if current.isolated(old) || !withdrawn.is_empty() {
                    next.retire_graph_seeds(old);
                }
                for source in withdrawn {
                    next.withdrawn_at
                        .insert(source, next.publication.generation);
                }
            }
            let narrower = current.devices.iter().any(|(id, old)| {
                next.devices.get(id).is_some_and(|new| {
                    old.present_sources.iter().any(|s| {
                        old.enabled_sources.contains(s) && !new.enabled_sources.contains(s)
                    })
                })
            });
            if narrower || current.withdrawn_at != next.withdrawn_at {
                // Each summary can mention evidence supplied by another device.
                for device in next.devices.values_mut().filter(|d| d.distilled_at_ms != 0) {
                    device.life_summary.clear();
                    device.distilled_at_ms = 0;
                    device.distilled_facts_count = 0;
                    device.distilled_hash.clear();
                    device.distillation_pending = true;
                }
            }
        }
        current.retire_review(&mut next, changed);
        next.carry_uploads(current, workspace, inherited, retagged, scan);
        let published = self.write_context_metadata(person, current, next)?;
        // Cleanup can still fail. The committed choice is already spent.
        finish_collection();
        if current.withdrawn_at != published.withdrawn_at {
            // Erase retired evidence eagerly. The metadata check on every read
            // protects the interval after publication and survives failed cleanup.
            if let Err(error) = self
                .load_device_open_loops(person)
                .and_then(|book| self.write_device_open_loops(person, &book))
            {
                tracing::warn!(%error, "could not compact withdrawn evidence in the sealed ledger");
            }
        }
        if changed
            && published.devices.values().any(|d| d.distillation_pending)
            && !published
                .devices
                .values()
                .any(|d| published.dispatchable(d, workspace))
        {
            self.set_device_distillation_progress(
                person,
                Some("failed"),
                Some("Analysis stopped."),
                false,
            );
        } else if changed && published.devices.values().any(|d| d.distillation_pending) {
            self.set_device_distillation_progress(
                person,
                Some("queued"),
                Some("Preparing Mac & backup analysis…"),
                false,
            );
        } else if changed && published.devices.is_empty() {
            self.set_device_distillation_progress(person, None, None, false);
        }
        for id in current.devices.keys() {
            let old_slot = current.alternate(id);
            if !published.devices.contains_key(id) || old_slot != published.alternate(id) {
                accounts::sealed_blob::remove(
                    &self.sections_dir(person, old_slot),
                    &blob_name(id),
                )?;
            }
        }
        Ok(changed)
    }

    // This observation is neither a grant nor a clock. Only a signed owner
    // can obtain it, and every part is checked under the publication lock.
    // Use the existing withdrawal watermarks, never the erased device or data.
    fn scan_revision(
        &self,
        state: &DeviceContextStore,
        verified: Option<&(&tilo_user_identity::DeviceCert, String)>,
    ) -> Option<String> {
        if !state.has_withdrawals() {
            return None;
        }
        let (owner, workspace) = verified?;
        let writer = scans::Writer::new(workspace, &owner.device_public_key);
        // Publishing on a different device doesn't supersede this scan.
        let published = state
            .slots
            .values()
            .filter_map(|s| s.publication(writer))
            .max();
        let key = Zeroizing::new(self.host_key().to_bytes());
        let mut hash = blake3::Hasher::new_derive_key("tilo device context scan revision v2");
        hash.update(key.as_slice());
        hash.update(&owner.user_public_key);
        hash.update(&owner.device_public_key);
        hash.update(
            &serde_json::to_vec(&(
                workspace,
                published,
                &state.withdrawn_at,
                &state.scan_withdrawals,
            ))
            .ok()?,
        );
        Some(hash.finalize().to_hex().to_string())
    }

    pub async fn sync_device_context(
        &self,
        target: (&[u8; 32], Option<&str>),
        args: SyncDeviceContext,
    ) -> Result<DeviceContextStatus, String> {
        self.sync_from_device(target, args, None).await
    }

    async fn sync_from_device(
        &self,
        (person, workspace): (&[u8; 32], Option<&str>),
        args: SyncDeviceContext,
        invocation: Option<(WorkspaceCall<'_>, &InvokeRequest)>,
    ) -> Result<DeviceContextStatus, String> {
        if !is_valid_device_id(&args.device_id) {
            return Err("That is not a valid device identifier.".to_owned());
        }
        validate_incoming_sections(&args.sections)?;
        let guard = DeviceContextWrite::acquire(person).await;
        let current = self.load_device_context_store(person)?;
        // Observe the active primary before the final live signer check.
        // This read grants no permission to dispatch a model.
        let primary = self.scan_primary(person, workspace, &current, &args).await;
        let verified = match invocation {
            Some((call, request)) => {
                let proof = self.signed_context_owner(call, request).await;
                // Older callers may have no execution lease. A retired
                // execution cannot stage or publish even an ordinary sync.
                if call
                    .caller
                    .execution_lease()
                    .is_some_and(|lease| !lease.is_live())
                {
                    return Err(call.caller.execution_ended_words());
                }
                match proof {
                    Ok(owner) => Some(owner),
                    Err(analysis::OwnerFailure::Unattributed) => None,
                    Err(analysis::OwnerFailure::Changed) => {
                        return Err(
                            "The device that sent this scan could not be verified.".to_owned()
                        );
                    }
                }
            }
            None => None,
        };
        let observed = if args.scan_revision.is_some() {
            Some(uploads::Observation {
                revision: self
                    .scan_revision(&current, verified.as_ref())
                    .ok_or(uploads::STALE_SCAN)?,
                primary,
            })
        } else {
            None
        };
        let signer = verified.map(|(owner, _)| owner.device_public_key);
        let Some(scan) =
            self.receive_context(person, workspace, &current, args, observed.as_ref(), signer)?
        else {
            return self.device_status(person, workspace);
        };
        self.commit_device_scan(&guard, workspace, current, scan)
            .await?;
        drop(guard);
        self.device_status(person, workspace)
    }

    async fn commit_device_scan(
        &self,
        guard: &DeviceContextWrite,
        workspace: Option<&str>,
        current: DeviceContextStore,
        scan: uploads::Completed,
    ) -> Result<(), String> {
        let args = scan.args;
        let person = &guard.person;
        let id = &args.device_id;
        // Both a delta and a scan unable to read an enabled source may omit
        // sections. Only an explicit empty value or a withdrawal clears one.
        let mut merged = self.committed_sections(person, &current, id)?;
        let retagged = uploads::merge_scan(&mut merged, &args)?.then_some(id.as_str());
        if let Some(previous) = current.devices.get(id)
            && !withdrawn_sources(previous, &merged.present_sources(), &args.enabled_sources)
                .is_empty()
        {
            retire_mixed_reports(&mut merged);
        }
        if current == DeviceContextStore::default() && !merged.present_sources().is_empty() {
            // Establish the empty baseline before sealing the first candidate.
            // A crash before its publication can now be retried without
            // mistaking the uncommitted candidate for a lost index.
            let meta = self.device_context_meta_path(person);
            if !meta.try_exists().map_err(|e| e.to_string())? {
                write_json_bounded(&meta, &current, MAX_META_STORE_BYTES, ERR_META_TOO_LARGE)?;
            }
        }
        let mut next = current.clone();
        if let Some(mut summary) = self.prepare_sections(person, &mut next, id, &merged)? {
            next.prepare_scan(&args, &summary.present_sources, scan.writer)?;
            if !next.devices.contains_key(id) && next.devices.len() >= MAX_DEVICES {
                let oldest = next
                    .devices
                    .values()
                    .filter(|d| !current.isolated(d))
                    .min_by_key(|d| d.updated_at_ms)
                    .ok_or("Clear a held device before adding another.")?;
                let evicted = oldest.device_id.clone();
                next.forget(&evicted);
                accounts::sealed_blob::remove(&self.uploads_dir(person), &blob_name(&evicted))?;
            }
            summary.device_name = truncate_utf8(args.device_name.trim(), MAX_DEVICE_NAME_BYTES);
            summary.platform = truncate_utf8(args.platform.trim(), MAX_PLATFORM_BYTES);
            summary.os_version = truncate_utf8(args.os_version.trim(), MAX_OS_VERSION_BYTES);
            summary.enabled_sources = args.enabled_sources;
            next.devices.insert(id.clone(), summary);
            if let Some(receipt) = scan.receipt {
                next.receipts.insert(id.clone(), receipt);
            } else {
                next.receipts.remove(id);
            }
        }
        let mut inherited = None;
        if next.devices.get(id).is_some_and(|d| {
            d.distillation_pending
                && current
                    .devices
                    .get(id)
                    .is_none_or(|old| old.content_hash != d.content_hash)
        }) {
            for held in current.devices.values().filter(|d| current.isolated(d)) {
                let before = self.committed_sections(person, &current, &held.device_id)?;
                if before == merged || uploads::retains_section(&before, &merged) {
                    inherited = Some(id.as_str());
                    break;
                }
            }
        }
        // A metadata-only replay of a held input must not seed knowledge or
        // preferences, even when no new analysis would have been queued.
        let held = retagged.is_some()
            || inherited.is_some()
            || current.devices.get(id).is_some_and(|d| {
                current.isolated(d)
                    && next
                        .devices
                        .get(id)
                        .is_some_and(|new| new.content_hash == d.content_hash)
            });
        // The sealed snapshot and hold comparison above include all original
        // bytes. Only the scoped projection may feed a summary or graph seed.
        if let Some(device) = next.devices.get_mut(id) {
            scope_summary(&mut merged, device);
        }
        let changed = self.publish_context(
            person,
            &current,
            next,
            workspace,
            inherited,
            retagged,
            scan.selection
                .map(|s| s.for_scan(id, args.transfer.is_none())),
        )? && !held;
        accounts::sealed_blob::remove(&self.uploads_dir(person), &blob_name(id))?;
        if changed
            && !merged.present_sources().is_empty()
            && let Err(error) = self.seed_knowledge_from_device_context(person, workspace, &merged)
        {
            tracing::warn!(%error, "device context sync could not seed assistant.knowledge");
        }
        if changed
            && let Some(zone) = merged
                .profile
                .as_ref()
                .map(|p| p.timezone.trim())
                .filter(|z| !z.is_empty())
            && let Err(error) = self.set_device_zone_if_unset(person, workspace, zone).await
        {
            tracing::warn!(%error, "device context sync could not record device time zone");
        }
        Ok(())
    }

    pub async fn clear_device_context(
        &self,
        (person, workspace): (&[u8; 32], Option<&str>),
        args: ClearDeviceContext,
    ) -> Result<DeviceContextStatus, String> {
        if let Some(dev_id) = args.device_id.as_deref()
            && !is_valid_device_id(dev_id)
        {
            return Err("That is not a valid device identifier.".to_owned());
        }
        let lock = person_sections_lock(person);
        let guard = lock.lock().await;
        let current = self.load_device_context_store(person)?;
        let mut next = current.clone();
        let mut cancelled = std::collections::BTreeSet::new();
        let uploads = self.withdrawn_uploads(person, &args, &mut cancelled)?;
        for (id, dev) in &current.devices {
            if args
                .device_id
                .as_ref()
                .is_some_and(|selected| selected != id)
            {
                continue;
            }
            if let Some(src) = args.source {
                let mut sections = self.committed_sections(person, &current, id)?;
                if dev.present_sources.contains(&src) || dev.enabled_sources.contains(&src) {
                    retire_mixed_reports(&mut sections);
                } else if uploads::supplied(&sections, src) {
                    cancelled.insert(src);
                } else {
                    continue;
                }
                next.receipts.remove(id);
                clear_section_field(&mut sections, src);
                if let Some(mut updated) =
                    self.prepare_sections(person, &mut next, id, &sections)?
                {
                    updated.device_name.clone_from(&dev.device_name);
                    updated.platform.clone_from(&dev.platform);
                    updated.os_version.clone_from(&dev.os_version);
                    updated.enabled_sources.clone_from(&dev.enabled_sources);
                    updated.enabled_sources.retain(|s| *s != src);
                    scope_summary(&mut sections, &mut updated);
                    next.devices.insert(id.clone(), updated);
                }
            } else {
                next.forget(id);
            }
        }
        // A second clear cancels a scan begun while the source was
        // absent. Only committed changes advance the paid input version.
        for source in ContextSource::ALL {
            if args.source.is_none_or(|s| s == source)
                && (current.protected(source) || cancelled.contains(&source))
            {
                let at = next.scan_withdrawals.entry(source).or_default();
                *at = at.checked_add(1).ok_or(ERR_META_UNAVAILABLE)?;
            }
        }
        self.publish_context(person, &current, next, workspace, None, None, None)?;
        for name in uploads {
            accounts::sealed_blob::remove(&self.uploads_dir(person), &name)?;
        }
        if args.source.is_none() {
            for slot in [false, true] {
                if let Some(id) = &args.device_id {
                    accounts::sealed_blob::remove(
                        &self.sections_dir(person, slot),
                        &blob_name(id),
                    )?;
                } else {
                    accounts::sealed_blob::remove_all(&self.sections_dir(person, slot))?;
                }
            }
            if args.device_id.is_none() {
                self.inner
                    .device_context_runtime
                    .people
                    .lock_recover()
                    .remove(person);
            }
        }
        drop(guard);
        self.device_status(person, workspace)
    }

    async fn request_device_review(
        &self,
        person: &[u8; 32],
        call: Option<WorkspaceCall<'_>>,
        retry_owner: Option<&str>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let args: DistillDeviceContext = argument_or_default(
            request,
            "an onboarding hold flag or a failed analysis retry ID",
        )?;
        if request
            .argument
            .as_object()
            .is_some_and(|obj| obj.contains_key("retryId"))
        {
            let Some((id, scope)) = args.retry_id.zip(retry_owner) else {
                return Err(ActionCallError::NotPermitted);
            };
            if args.hold_intro.is_some() {
                return Err(ActionCallError::InvalidRequest {
                    reason: "Retry an analysis separately from onboarding.".into(),
                });
            }
            return answer(&self.retry_upload(person, scope, &id).await);
        }
        let guard = DeviceContextWrite::acquire(person).await;
        let state = self
            .load_device_context_store(person)
            .map_err(|reason| ActionCallError::Refused { reason })?;
        if state.single_review() {
            let mut status = self.verified_briefing(&guard, &state, retry_owner).await?;
            if let Some(held) = args.hold_intro {
                self.set_device_onboarding_hold(person, held);
                status.intro_held = held;
            }
            drop(guard);
            return answer(&Ok::<_, String>(status));
        }
        if let Some(held) = args.hold_intro {
            if let Some(call) = call
                && let Ok((owner, workspace)) = self.signed_context_owner(call, request).await
            {
                self.select_profile(person, &state, workspace, owner.device_public_key, held)
                    .map_err(|reason| ActionCallError::Refused { reason })?;
            }
            self.set_device_onboarding_hold(person, held);
        } else {
            self.inner.device_context.notify();
        }
        let status = self.context_status(person, &state, retry_owner, None);
        drop(guard);
        answer(&Ok::<_, String>(status))
    }

    async fn review_status(
        &self,
        asking: &PersonCaller,
        retry_owner: Option<&str>,
        invocation: Option<(WorkspaceCall<'_>, &InvokeRequest)>,
    ) -> Result<Value, ActionCallError> {
        let person = asking.person();
        let guard = DeviceContextWrite::acquire(person).await;
        let state = self
            .review_queue(&guard, retry_owner)
            .await
            .map_err(|reason| ActionCallError::Refused { reason })?;
        let mut status = if matches!(
            state.publication.analysis_once,
            Some(AnalysisRecord::Published { .. })
        ) {
            self.verified_briefing(&guard, &state, retry_owner).await?
        } else if !asking.is_person() && state.devices.values().any(|d| state.isolated(d)) {
            // A mixed store cannot attribute person-wide progress to a visible device.
            let decisions = self.profile_decisions(person, &state, Some(asking.workspace()));
            let mut status = state.status(self, person, decisions.as_ref(), true);
            DeviceContextRuntime::finish_status(&mut status);
            return answer(&Ok::<_, String>(status));
        } else if let Some(workspace) = retry_owner {
            self.owner_review_status(&guard, &state, workspace).await.0
        } else {
            self.context_status(person, &state, Some(asking.workspace()), None)
        };
        if state.has_withdrawals()
            && retry_owner.is_some()
            && let Some((call, request)) = invocation
        {
            let verified = self.signed_context_owner(call, request).await.ok();
            status.scan_revision = self.scan_revision(&state, verified.as_ref());
        }
        drop(guard);
        answer(&Ok::<_, String>(status))
    }

    async fn invoke_device_context_action(
        &self,
        asking: &PersonCaller,
        call: Option<WorkspaceCall<'_>>,
        retry_owner: Option<&str>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let workspace = Some(asking.workspace());
        let invocation = call.map(|call| (call, request));
        let (person, by, act) = (
            asking.person(),
            asking.writer_name(),
            request.target.address.action.as_str(),
        );
        match act {
            person_device_context::STATUS => {
                self.review_status(asking, retry_owner, invocation).await
            }
            person_device_context::READ => {
                let args: ReadDeviceContext =
                    argument_or_default(request, "optional device id and section")?;
                let lock = person_sections_lock(person);
                let _guard = lock.lock().await;
                answer(
                    &self.load_device_context_store(person).and_then(|state| {
                        self.read_sections_view(person, &state, workspace, &args)
                    }),
                )
            }
            person_device_context::SEARCH => {
                let args: SearchDeviceContext = argument(request, "a search query")?;
                let lock = person_sections_lock(person);
                let _guard = lock.lock().await;
                answer(
                    &self
                        .load_device_context_store(person)
                        .and_then(|state| self.search_state(person, &state, &args)),
                )
            }
            person_device_context::SYNC => {
                if request
                    .argument
                    .as_object()
                    .and_then(|a| a.get("scanRevision"))
                    .is_some_and(Value::is_null)
                {
                    return Err(ActionCallError::invalid_request(
                        uploads::STALE_SCAN.to_owned(),
                    ));
                }
                // Keep the staged and merged scan buffers out of the
                // shared action future used by status and other small calls.
                let upload = self.sync_from_device(
                    (person, workspace),
                    argument(request, "scraped device context payload")?,
                    invocation,
                );
                answer(&Box::pin(upload).await)
            }
            person_device_context::CLEAR => answer(
                &self
                    .clear_device_context(
                        (person, workspace),
                        argument_or_default(request, "optional device id and source to clear")?,
                    )
                    .await,
            ),
            person_device_context::DISTILL => {
                self.request_device_review(person, call, retry_owner, request)
                    .await
            }
            person_device_context::OPEN_LOOPS => {
                let args: OpenLoopsQuery =
                    argument_or_default(request, "optional includeClosed filter")?;
                let state = self
                    .load_device_context_store(person)
                    .map_err(|reason| ActionCallError::Refused { reason })?;
                let decisions = self.profile_decisions(person, &state, workspace);
                answer(
                    &self
                        .visible_open_loops(person, decisions.as_ref())
                        .map(|mut book| {
                            for item in &mut book.items {
                                open_loops::scope_link(item, workspace);
                                item.material_digest = None;
                                item.passage_digests.clear();
                            }
                            book.view(args.include_closed, DeviceContextRuntime::now_ms())
                        }),
                )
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
                    .await
                    .map(|mut result| {
                        open_loops::scope_link(&mut result.item, workspace);
                        result.item.material_digest = None;
                        result.item.passage_digests.clear();
                        result
                    }),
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
        let workspace = resolved.caller.workspace();
        let call = match auth {
            CallerAuth::Device(certificate) => Some(WorkspaceCall {
                workspace: workspace_id,
                caller,
                certificate,
            }),
            CallerAuth::HostedTurn(_) => None,
        };
        if matches!(
            request.target.address.action.as_str(),
            person_device_context::ANALYSIS_OFFER | person_device_context::ANALYZE_ONCE
        ) {
            return self
                .signed_analysis_once(call.ok_or(ActionCallError::UnknownAction)?, request)
                .await;
        }
        let retry_owner = if matches!(
            request.target.address.action.as_str(),
            person_device_context::STATUS | person_device_context::DISTILL
        ) && let Some(person) = call.and_then(Self::direct_person_device)
            && self.owns_private_workspace(&person, workspace).await
        {
            Some(workspace)
        } else {
            None
        };
        self.invoke_device_context_action(&resolved.caller, call, retry_owner, request)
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
            .load_device_context_store(resolved.caller.person())
            .inspect_err(|error| {
                tracing::warn!(%error, "device context unavailable for discovery");
            })
            .is_ok_and(|state| {
                state
                    .devices
                    .values()
                    .any(|d| !state.isolated(d) && !d.present_sources.is_empty())
            })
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

    pub(super) fn a_synced_device(device_id: &str) -> SyncDeviceContext {
        SyncDeviceContext {
            device_id: device_id.to_owned(),
            device_name: "Mac".to_owned(),
            platform: String::new(),
            os_version: String::new(),
            content_hash: String::new(),
            enabled_sources: vec![ContextSource::Notes],
            clear_disabled: false,
            transfer: None,
            base_hash: None,
            scan_revision: None,
            sections: DeviceContextSections {
                notes: Some(vec![person_device_context::NoteItem {
                    origin: None,
                    title: "The plan".to_owned(),
                    folder: "Work".to_owned(),
                    modified_iso: "2026-11-29T12:00:00Z".to_owned(),
                    excerpt: "the merger documents".to_owned(),
                }]),
                ..DeviceContextSections::default()
            },
        }
    }

    #[tokio::test]
    async fn onboarding_does_not_borrow_a_previous_devices_sources() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let mut old = a_synced_device("old");
        old.sections.notes.as_mut().unwrap()[0].origin =
            Some(person_device_context::NoteOrigin::AppleNotes);
        services
            .sync_device_context((person, None), old)
            .await
            .unwrap();
        let prior = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        services
            .record_device_context_distillation(
                person,
                None,
                "old",
                &prior.record_hash,
                "Earlier review",
                1,
            )
            .await
            .unwrap();
        services.set_device_onboarding_hold(person, true);
        let mut scan = a_synced_device("new");
        scan.sections = DeviceContextSections {
            profile: Some(person_device_context::ProfileData {
                timezone: "Europe/Berlin".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        scan.enabled_sources = vec![ContextSource::Profile];
        services
            .sync_device_context((person, None), scan)
            .await
            .unwrap();
        let pending = services
            .pending_fixture_profile(person, None)
            .await
            .unwrap();
        assert_eq!(pending.device_id, "new");
        assert_eq!(pending.sections.present_sources(), [ContextSource::Profile]);
    }

    #[tokio::test]
    async fn retained_sections_outside_the_current_selection_are_not_review_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let mut upload = a_synced_device("studio");
        upload.sections.notes.as_mut().unwrap()[0].origin =
            Some(person_device_context::NoteOrigin::AppleNotes);
        services
            .sync_device_context((person, None), upload.clone())
            .await
            .unwrap();
        let before = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        upload.enabled_sources = vec![ContextSource::Profile];
        upload.sections = DeviceContextSections {
            profile: Some(person_device_context::ProfileData {
                full_name: "River Doe".into(),
                company_signals: "The plan".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let status = services
            .sync_device_context((person, None), upload)
            .await
            .unwrap();
        assert!(!services.is_current_device_distillation(person, &before));
        let next = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        assert_eq!(next.sections.present_sources(), [ContextSource::Profile]);
        assert!(next.sections.profile.unwrap().company_signals.is_empty());
        assert!(!status.life_summary.contains("The plan"));
        assert!(status.life_summary.contains("River Doe"));
        let (_, sources) = services
            .person_device_context_for_turn(person, None)
            .unwrap();
        assert_eq!(sources, [ContextSource::Profile]);
        assert!(
            services
                .read_sealed_sections(person, "studio")
                .notes
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_rename_keeps_the_paid_attempt_but_a_consent_change_revokes_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let mut upload = a_synced_device("terminal");
        services
            .sync_device_context((person, None), upload.clone())
            .await
            .unwrap();
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        services
            .record_device_context_distillation(
                person,
                None,
                &pending.device_id,
                &pending.record_hash,
                "Ready",
                0,
            )
            .await
            .unwrap();
        let jobs = [ScheduledQuestion {
            key: "report".into(),
            source: pending.record_hash.clone(),
            since_ms: 0,
        }];
        let check = || services.person_live_reconciliation_with_questions(person, None, 0, &jobs);
        let review = check().await.unwrap().dispatch.unwrap();
        let deadline = tilo_clock::now()
            .checked_add(std::time::Duration::from_secs(30))
            .unwrap();
        assert!(review.start(&services, None, deadline).await.unwrap());
        let before = services.load_device_context_store(person).unwrap();
        assert_eq!(before.review_attempts.len(), 1);

        "Desk computer".clone_into(&mut upload.device_name);
        let renamed = services
            .sync_device_context((person, None), upload.clone())
            .await
            .unwrap();
        assert_eq!(renamed.devices[0].device_name, "Desk computer");
        assert!(!renamed.distillation_pending);
        assert!(services.is_current_device_distillation(person, &pending));
        assert!(check().await.is_none());
        let saved = services.load_device_context_store(person).unwrap();
        assert_eq!(saved.review_attempts, before.review_attempts);
        assert_eq!(saved.publication.generation, before.publication.generation);
        assert!(review.start(&services, None, deadline).await.unwrap());

        upload.enabled_sources.push(ContextSource::Calendar);
        services
            .sync_device_context((person, None), upload)
            .await
            .unwrap();
        assert!(!services.is_current_device_distillation(person, &pending));
        assert!(!review.start(&services, None, deadline).await.unwrap());
        assert!(check().await.is_none());
    }

    #[tokio::test]
    async fn a_later_workspace_cannot_erase_a_linked_tasks_earlier_wake() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let ws = host.workspaces();
        let first = ws.create_workspace("Home", None).await.unwrap().workspace;
        let other = ws
            .create_workspace("Reports", None)
            .await
            .unwrap()
            .workspace;
        let services = PersonServices::of(ws);
        let person = &owner.user_public_key;
        assert!(services.owns_for_person(person, &first));
        assert!(services.owns_for_person(person, &other));
        services
            .sync_device_context((person, Some(&first)), a_synced_device("laptop"))
            .await
            .unwrap();
        let input = services
            .person_pending_device_distillation(person, Some(&first))
            .await
            .unwrap();
        let now = tilo_clock::unix_now_ms_i64();
        let early = now.saturating_add(600_000);
        let mut work = DistilledOpenLoop {
            title: "Send the field report".into(),
            state: person_device_context::OpenLoopState::Open,
            source_refs: vec!["src:note-001".into()],
            opened_evidence: "Prepare the field report".into(),
            provenance: "source-verified".into(),
            ..Default::default()
        };
        let first_pass = services
            .reconcile_device_open_loops(
                person,
                &input,
                Some(&first),
                std::slice::from_ref(&work),
                &[],
            )
            .await
            .unwrap();
        assert!(
            services
                .bind_device_open_loop_task(
                    person,
                    &input,
                    &first,
                    &first_pass.active[0],
                    "field-report",
                )
                .await
                .unwrap()
        );
        work.prior_loop_id = Some(first_pass.active[0].id.clone());
        work.review_at_ms = Some(early);
        work.state = person_device_context::OpenLoopState::WaitingOnOther;
        services
            .reconcile_device_open_loops(person, &input, Some(&first), &[work], &[])
            .await
            .unwrap();
        services
            .record_device_context_distillation(
                person,
                Some(&first),
                &input.device_id,
                &input.record_hash,
                "Waiting",
                0,
            )
            .await
            .unwrap();
        let check = |scope| services.person_live_reconciliation_due(person, Some(scope), 3_600_000);
        let tick = |at: i64| {
            tilo_clock::with_wall_ms(at.try_into().unwrap(), || {
                services.take_due_device_reviews()
            })
        };
        assert!(check(&first).await.is_none());
        assert!(check(&other).await.is_none());
        check_crossing_and_busy_retry(&services, person, early, tick);
        assert!(check(&other).await.is_none());
        assert!(!tick(early));
        assert!(check(&first).await.is_none());
        assert!(tick(early));
    }

    fn check_crossing_and_busy_retry(
        services: &PersonServices,
        person: &[u8; 32],
        early: i64,
        tick: impl Fn(i64) -> bool,
    ) {
        // The first workspace registered a future deadline. The scan can
        // finish on another workspace after that deadline has passed.
        let delay_at = |ms: i64| {
            tilo_clock::with_wall_ms(ms.try_into().unwrap(), || {
                services.next_device_review_delay()
            })
        };
        let before = early.saturating_sub(1);
        let after = early.saturating_add(1);
        assert_eq!(delay_at(before), Some(std::time::Duration::from_millis(1)));
        assert_eq!(delay_at(after), Some(std::time::Duration::ZERO));
        assert!(!tick(before));
        assert!(tick(early));
        assert!(!tick(early));
        assert_eq!(delay_at(after), None);
        services.retry_busy_device_review(person);
        assert_eq!(delay_at(after), None);
        assert!(tick(after));
        assert!(!tick(after));
    }

    #[tokio::test]
    async fn a_promised_update_wakes_once_without_a_client_or_live_connection() {
        use std::future::{Future, poll_fn};

        async fn at<T>(ms: u64, work: impl Future<Output = T>) -> T {
            let mut work = std::pin::pin!(work);
            poll_fn(|cx| tilo_clock::with_wall_ms(ms, || work.as_mut().poll(cx))).await
        }

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        services
            .sync_device_context((person, None), a_synced_device("laptop"))
            .await
            .unwrap();
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        let now = tilo_clock::unix_now_ms();
        let first_check = now.saturating_add(3_600_000);
        let due = first_check.saturating_add(180_000);
        let request = DistilledOpenLoop {
            title: "Report on the documents".into(),
            state: person_device_context::OpenLoopState::WaitingOnOther,
            source_refs: vec!["src:note-001".into()],
            opened_evidence: "I promised an update even if the documents have not arrived.".into(),
            provenance: "source-verified".into(),
            review_at_ms: Some(i64::try_from(due).unwrap()),
            ..Default::default()
        };
        services
            .reconcile_device_open_loops(person, &pending, None, &[request], &[])
            .await
            .unwrap();
        let record = || {
            services.record_device_context_distillation(
                person,
                None,
                &pending.device_id,
                &pending.record_hash,
                "Waiting",
                0,
            )
        };
        at(now, record()).await.unwrap();
        let check = || services.person_live_reconciliation_due(person, None, 3_600_000);
        let questions = [ScheduledQuestion {
            key: "current question".into(),
            source: pending.record_hash.clone(),
            since_ms: i64::try_from(now).unwrap(),
        }];
        let with_question = || {
            services.person_live_reconciliation_with_questions(person, None, 3_600_000, &questions)
        };
        // A factual question follows the normal interval, even with no
        // connected accounts. A repeated check must keep the earlier promise.
        assert!(at(first_check - 1, with_question()).await.is_none());
        assert!(at(first_check, check()).await.is_none());
        assert!(at(first_check, with_question()).await.is_some());
        assert!(at(due - 1, check()).await.is_none());
        assert!(at(due - 1, with_question()).await.is_none());
        assert!(!tilo_clock::with_wall_ms(due - 1, || services.take_due_device_reviews()));
        assert!(tilo_clock::with_wall_ms(due, || services.take_due_device_reviews()));
        assert!(!tilo_clock::with_wall_ms(due, || services.take_due_device_reviews()));
        // A check evaluated just before the deadline can finish publishing
        // after it. The earlier decision did not review the due promise.
        at(
            due,
            services.record_device_context_review(
                person,
                (&pending.device_id, &pending.record_hash),
                None,
                "Waiting",
                0,
                i64::try_from(due.saturating_sub(1)).unwrap(),
            ),
        )
        .await
        .unwrap();
        let follow_up = at(due, check()).await.expect("the promised update is due");
        assert!(follow_up.is_live_reconcile);
        assert_eq!(follow_up.record_hash, pending.record_hash);
        assert_ne!(follow_up.content_hash, pending.content_hash);
        assert_eq!(follow_up.sections, pending.sections);
        assert!(at(due, check()).await.is_none());
        services.retry_busy_device_review(person);
        assert_eq!(
            tilo_clock::with_wall_ms(due, || services.next_device_review_delay()),
            Some(std::time::Duration::from_secs(60))
        );
        assert!(tilo_clock::with_wall_ms(due, || services.take_due_device_reviews()));
        assert!(!tilo_clock::with_wall_ms(due, || services.take_due_device_reviews()));
        at(due, record()).await.unwrap();
        // Dropping transient hints simulates the next server's first scan.
        services
            .inner
            .device_context_runtime
            .people
            .lock_recover()
            .clear();
        assert!(at(due + 3_600_000, check()).await.is_none());
        assert!(!tilo_clock::with_wall_ms(due + 3_600_000, || services.take_due_device_reviews()));

        check_withdrawal_before_dispatch(&services, person, follow_up).await;
    }

    async fn check_withdrawal_before_dispatch(
        services: &PersonServices,
        person: &[u8; 32],
        follow_up: PendingDeviceDistillation,
    ) {
        let dispatch = follow_up.dispatch.unwrap();
        services
            .clear_device_context(
                (person, None),
                ClearDeviceContext {
                    device_id: Some(follow_up.device_id),
                    source: Some(ContextSource::Notes),
                },
            )
            .await
            .unwrap();
        let deadline = tilo_clock::now()
            .checked_add(std::time::Duration::from_secs(30))
            .unwrap();
        assert!(!dispatch.start(services, None, deadline).await.unwrap());
        assert!(
            services
                .load_device_context_store(person)
                .unwrap()
                .review_attempts
                .is_empty()
        );
    }

    fn transfer(id: &str) -> (SyncDeviceContext, SyncDeviceContext) {
        let first = SyncDeviceContext {
            device_id: "mac-1".to_owned(),
            device_name: "Mac".to_owned(),
            enabled_sources: vec![ContextSource::Reminders, ContextSource::Notes],
            clear_disabled: true,
            content_hash: person_device_context::PARTIAL_UPLOAD_HASH.to_owned(),
            transfer: Some(person_device_context::DeviceContextTransfer {
                id: id.to_owned(),
                index: 0,
                count: 2,
            }),
            sections: DeviceContextSections {
                reminders: Some(vec![person_device_context::ReminderItem {
                    title: "Check the invoices".to_owned(),
                    ..Default::default()
                }]),
                ..DeviceContextSections::default()
            },
            ..SyncDeviceContext::default()
        };
        let last = SyncDeviceContext {
            enabled_sources: first.enabled_sources.clone(),
            content_hash: "client-supplied".to_owned(),
            transfer: Some(person_device_context::DeviceContextTransfer {
                id: id.to_owned(),
                index: 1,
                count: 2,
            }),
            ..a_synced_device("mac-1")
        };
        (first, last)
    }

    #[tokio::test]
    async fn competing_deltas_use_the_server_base_and_only_the_winner_can_replay() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, Some("work"));
        let mut original = a_synced_device("mac");
        original.content_hash = "local-scan-fingerprint".into();
        let initial = services
            .sync_device_context(target, original.clone())
            .await
            .unwrap();
        let base = &initial.devices[0].content_hash;
        assert_ne!(base, &original.content_hash);
        let delta = |label: &str| {
            let mut update = original.clone();
            update.sections.notes.as_mut().unwrap()[0].title = label.to_owned();
            update.base_hash = Some(base.clone());
            update
        };
        let mut wrong = delta("Obsolete");
        wrong.base_hash = Some(original.content_hash.clone());
        assert_eq!(
            services
                .sync_device_context(target, wrong)
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        let (left, right) = (delta("Left"), delta("Right"));
        let (first, second) = tokio::join!(
            services.sync_device_context(target, left.clone()),
            services.sync_device_context(target, right.clone()),
        );
        let (winner, accepted, conflict) = match (first, second) {
            (Ok(status), Err(reason)) => (left, status, reason),
            (Err(reason), Ok(status)) => (right, status, reason),
            _ => panic!("exactly one delta should win"),
        };
        assert_eq!(conflict, uploads::STALE_BASE);
        assert_ne!(&accepted.devices[0].content_hash, base);
        let watch = services.device_context_changes();
        assert_eq!(
            services
                .sync_device_context(target, winner.clone())
                .await
                .unwrap(),
            accepted
        );
        assert_eq!(
            services.read_sealed_sections(person, "mac"),
            winner.sections
        );
        assert_eq!(
            services
                .sync_device_context((person, Some("other")), winner.clone())
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        assert!(!watch.has_changed().unwrap());
        services
            .clear_device_context(target, ClearDeviceContext::default())
            .await
            .unwrap();
        assert_eq!(
            services
                .sync_device_context(target, winner)
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        assert!(!services.device_status(person, None).unwrap().has_context);
    }

    #[tokio::test]
    async fn all_delta_batches_require_the_same_base_until_commit_and_exact_replay() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, Some("work"));
        let (mut first, mut last) = transfer("delta");
        let mut original = a_synced_device("mac-1");
        original.enabled_sources.clone_from(&first.enabled_sources);
        let initial = services
            .sync_device_context(target, original)
            .await
            .unwrap();
        let base = initial.devices[0].content_hash.clone();
        first.base_hash = Some(base.clone());
        last.base_hash = Some(base.clone());
        assert!(
            services
                .sync_device_context(target, first.clone())
                .await
                .is_err()
        );
        first.clear_disabled = false;
        assert_eq!(
            services
                .sync_device_context(target, first.clone())
                .await
                .unwrap(),
            initial
        );
        let mut missing = last.clone();
        missing.base_hash = None;
        assert!(services.sync_device_context(target, missing).await.is_err());
        let mut stale = last.clone();
        stale.base_hash = Some("stale".into());
        assert_eq!(
            services
                .sync_device_context(target, stale)
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        assert_eq!(services.device_status(person, None).unwrap(), initial);
        let committed = services
            .sync_device_context(target, last.clone())
            .await
            .unwrap();
        assert_ne!(committed.devices[0].content_hash, base);
        let watch = services.device_context_changes();
        for part in [first.clone(), last.clone()] {
            assert_eq!(
                services.sync_device_context(target, part).await.unwrap(),
                committed
            );
        }
        let mut changed = last;
        changed.sections.notes = Some(Vec::new());
        assert!(services.sync_device_context(target, changed).await.is_err());
        assert!(!watch.has_changed().unwrap());

        // Removing the new section restores the original bytes. Its withdrawn
        // consent still prevents a replay, even if the offered source list is edited.
        let cleared = services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    device_id: Some("mac-1".into()),
                    source: Some(ContextSource::Reminders),
                },
            )
            .await
            .unwrap();
        assert_eq!(cleared.devices[0].content_hash, base);
        assert_eq!(
            services
                .sync_device_context(target, first.clone())
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        first.enabled_sources = vec![ContextSource::Notes];
        assert_eq!(
            services
                .sync_device_context(target, first)
                .await
                .unwrap_err(),
            uploads::STALE_BASE
        );
        assert_eq!(services.device_status(person, None).unwrap(), cleared);
    }

    #[tokio::test]
    async fn withdrawing_one_source_keeps_unrelated_scans_and_conditional_changes_available() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, Some("home"));
        let (start, end) = transfer("purchase");
        services
            .sync_device_context(target, start.clone())
            .await
            .unwrap();
        services
            .sync_device_context(target, end.clone())
            .await
            .unwrap();

        // A narrower ordinary scan withdraws Reminders too. An old sender
        // can still update Notes or send a conditional delta on that base.
        let mut notes = a_synced_device("mac-1");
        notes.clear_disabled = true;
        services
            .sync_device_context(target, notes.clone())
            .await
            .unwrap();
        assert_eq!(
            services
                .sync_device_context(target, start.clone())
                .await
                .unwrap_err(),
            uploads::STALE_SCAN
        );
        let mut hidden = start;
        hidden.enabled_sources = notes.enabled_sources.clone();
        assert_eq!(
            services
                .sync_device_context(target, hidden)
                .await
                .unwrap_err(),
            uploads::STALE_SCAN
        );
        assert!(services.sync_device_context(target, end).await.is_err());
        notes.sections.notes.as_mut().unwrap()[0].title = "Second edition".into();
        let accepted = services
            .sync_device_context(target, notes.clone())
            .await
            .unwrap();
        notes.clear_disabled = false;
        notes.base_hash = Some(accepted.devices[0].content_hash.clone());
        notes.sections.notes.as_mut().unwrap()[0].title = "Third edition".into();
        let updated = services
            .sync_device_context(target, notes.clone())
            .await
            .unwrap();
        assert_eq!(
            services.sync_device_context(target, notes).await.unwrap(),
            updated
        );
        assert_ne!(
            updated.devices[0].content_hash,
            accepted.devices[0].content_hash
        );
        assert_eq!(updated.devices[0].present_sources, [ContextSource::Notes]);

        services
            .clear_device_context(target, ClearDeviceContext::default())
            .await
            .unwrap();
        let empty = services.load_device_context_store(person).unwrap();
        assert!(empty.devices.is_empty() && empty.receipts.is_empty() && empty.slots.is_empty());
        assert!(empty.review_attempts.is_empty() && empty.upload_attempts.is_empty());
        let meta = std::fs::read_to_string(services.device_context_meta_path(person)).unwrap();
        for removed in [
            "mac-1",
            "purchase",
            "Third edition",
            &updated.devices[0].content_hash,
        ] {
            assert!(!meta.contains(removed));
        }
    }

    #[tokio::test]
    async fn context_batches_commit_together_across_restart_and_retry() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let person = owner.user_public_key;
        let target = (&person, None);
        let (first, last) = transfer("one");
        let before = {
            let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
            let services = PersonServices::of(host.workspaces());
            let mut old = a_synced_device("mac-1");
            old.content_hash.clone_from(&last.content_hash);
            services.sync_device_context(target, old).await.unwrap();
            let pending = services
                .person_pending_device_distillation(&person, None)
                .await
                .unwrap();
            let before = services
                .record_device_context_distillation(
                    &person,
                    None,
                    &pending.device_id,
                    &pending.record_hash,
                    "The original briefing",
                    1,
                )
                .await
                .unwrap();
            let watch = services.device_context_changes();
            assert_eq!(
                services
                    .sync_device_context(target, first.clone())
                    .await
                    .unwrap(),
                before
            );
            assert!(!watch.has_changed().unwrap());
            assert!(
                services
                    .person_pending_device_distillation(&person, None)
                    .await
                    .is_none()
            );
            assert!(
                services
                    .read_sealed_sections(&person, "mac-1")
                    .reminders
                    .is_none()
            );
            let staged = std::fs::read(services.uploads_dir(&person).join("mac-1.enc")).unwrap();
            assert!(!staged.windows(8).any(|bytes| bytes == b"invoices"));
            drop(services);
            host.shutdown().await;
            before
        };
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        assert_eq!(
            services
                .sync_device_context(target, first.clone())
                .await
                .unwrap(),
            before
        );
        let mut conflict = first;
        conflict.sections.reminders = Some(Vec::new());
        assert!(
            services
                .sync_device_context(target, conflict)
                .await
                .is_err()
        );
        let after = services
            .sync_device_context(target, last.clone())
            .await
            .unwrap();
        assert_ne!(
            before.devices[0].content_hash,
            after.devices[0].content_hash
        );
        assert!(after.distillation_pending);
        assert!(!after.life_summary.contains("original briefing"));
        let pending = services
            .person_pending_device_distillation(&person, None)
            .await
            .unwrap();
        assert!(pending.sections.notes.is_some());
        assert!(pending.sections.reminders.is_some());
        let watch = services.device_context_changes();
        assert_eq!(
            services.sync_device_context(target, last).await.unwrap(),
            after
        );
        assert!(!watch.has_changed().unwrap());
    }

    #[tokio::test]
    async fn context_batches_are_scoped_and_clearing_rejects_late_arrivals() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = owner.user_public_key;
        let target = (&person, Some("a"));
        let (first, last) = transfer("one");
        assert!(
            services
                .sync_device_context(target, last.clone())
                .await
                .is_err()
        );
        services.sync_device_context(target, first).await.unwrap();
        assert!(
            services
                .sync_device_context((&person, Some("b")), last.clone())
                .await
                .is_err()
        );
        assert!(
            services
                .sync_device_context((&[9; 32], Some("a")), last.clone())
                .await
                .is_err()
        );
        let mut other = last.clone();
        other.device_id = "mac-2".into();
        assert!(services.sync_device_context(target, other).await.is_err());
        let (replacement, end) = transfer("two");
        services
            .sync_device_context(target, replacement)
            .await
            .unwrap();
        assert!(services.sync_device_context(target, last).await.is_err());
        let cleared = services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    source: Some(ContextSource::Reminders),
                    device_id: Some("mac-1".into()),
                },
            )
            .await
            .unwrap();
        assert!(!cleared.has_context);
        assert!(services.sync_device_context(target, end).await.is_err());
        assert!(
            !services
                .person_device_context_status(&person, None)
                .has_context
        );
    }

    #[tokio::test]
    async fn source_withdrawal_retires_merged_summaries_and_stale_analysis() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = owner.user_public_key;
        let target = (&person, None);
        let (mut first, mut last) = transfer("legacy");
        first.transfer = None;
        last.transfer = None;
        assert!(
            !services
                .sync_device_context(target, first)
                .await
                .unwrap()
                .has_context
        );
        services.sync_device_context(target, last).await.unwrap();
        let pending = services
            .person_pending_device_distillation(&person, None)
            .await
            .unwrap();
        assert!(pending.sections.reminders.is_some());
        let done = services
            .record_device_context_distillation(
                &person,
                None,
                &pending.device_id,
                &pending.record_hash,
                "Old reminder summary",
                2,
            )
            .await
            .unwrap();
        assert!(!done.distillation_pending);
        assert!(done.distillation_stage.is_none());
        let again = services
            .sync_device_context(
                target,
                SyncDeviceContext {
                    enabled_sources: done.devices[0].enabled_sources.clone(),
                    ..a_synced_device("mac-1")
                },
            )
            .await
            .unwrap();
        assert_eq!(again, done);
        let phone = a_synced_device("phone.2");
        services.sync_device_context(target, phone).await.unwrap();
        let analyzing = services
            .person_pending_device_distillation(&person, None)
            .await
            .unwrap();
        assert!(analyzing.sections.reminders.is_some());
        assert!(services.is_current_device_distillation(&person, &analyzing));
        let cleared = services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    source: Some(ContextSource::Reminders),
                    device_id: Some("mac-1".into()),
                },
            )
            .await
            .unwrap();
        assert!(!cleared.life_summary.contains("Old reminder summary"));
        assert!(!services.is_current_device_distillation(&person, &analyzing));
        assert!(
            services
                .record_device_context_distillation(
                    &person,
                    None,
                    &analyzing.device_id,
                    &analyzing.record_hash,
                    "Old reminder summary",
                    1,
                )
                .await
                .is_err()
        );
        let next = services
            .person_pending_device_distillation(&person, None)
            .await
            .unwrap();
        assert!(next.sections.reminders.is_none());
        assert!(next.sections.notes.is_some());
    }

    #[tokio::test]
    async fn a_chat_only_scan_uses_files_consent_and_withdrawal() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, None);
        let upload = SyncDeviceContext {
            device_id: "mac".into(),
            device_name: "Mac".into(),
            enabled_sources: vec![ContextSource::Files],
            clear_disabled: true,
            sections: DeviceContextSections {
                ai_chats: Some(vec![person_device_context::AiChatCandidateItem {
                    content_hash: "chat".into(),
                    preview: "Time for a review".into(),
                    ..Default::default()
                }]),
                ..Default::default()
            },
            ..Default::default()
        };
        let status = services.sync_device_context(target, upload).await.unwrap();
        assert_eq!(status.devices[0].present_sources, [ContextSource::Files]);
        assert_eq!(status.devices[0].item_counts["files"], 1);
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        assert_eq!(
            pending.sections.ai_chats.as_ref().unwrap()[0].content_hash,
            "chat"
        );
        services
            .merge_ai_chat_decision_scores(person, &pending, &BTreeMap::from([("chat".into(), 95)]))
            .await
            .unwrap();

        let cleared = services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    source: Some(ContextSource::Files),
                    device_id: Some("mac".into()),
                },
            )
            .await
            .unwrap();
        assert!(!cleared.has_context);
        assert!(
            services
                .read_device_open_loops(person)
                .ai_chat_decision_scores
                .is_empty()
        );
        assert!(
            services
                .person_pending_device_distillation(person, None)
                .await
                .is_none()
        );
        assert!(
            services
                .merge_ai_chat_decision_scores(
                    person,
                    &pending,
                    &BTreeMap::from([("chat".into(), 96)])
                )
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn withdrawal_discards_mixed_profile_reports_on_both_clear_and_rescan() {
        let mut scan = a_synced_device("mac");
        scan.enabled_sources.push(ContextSource::Profile);
        scan.sections.profile = Some(person_device_context::ProfileData {
            full_name: "Ada".to_owned(),
            longitudinal_report: "A pattern from notes".into(),
            company_signals: "A team inferred from notes".into(),
            ..Default::default()
        });
        for explicit in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (key, owner) = crate::fixtures::hosting_device();
            let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
            let services = PersonServices::of(host.workspaces());
            let person = &owner.user_public_key;
            let target = (person, None);

            services
                .sync_device_context(target, scan.clone())
                .await
                .unwrap();
            assert!(
                !services
                    .read_sealed_sections(person, "mac")
                    .profile
                    .unwrap()
                    .company_signals
                    .is_empty()
            );
            if explicit {
                services
                    .clear_device_context(
                        target,
                        ClearDeviceContext {
                            device_id: Some("mac".into()),
                            source: Some(ContextSource::Notes),
                        },
                    )
                    .await
                    .unwrap();
            } else {
                let mut update = scan.clone();
                update.enabled_sources = vec![ContextSource::Profile];
                update.clear_disabled = true;
                update.sections.notes = None;
                services.sync_device_context(target, update).await.unwrap();
            }
            let stored = services.read_sealed_sections(person, "mac");
            let profile = stored.profile.unwrap();
            assert_eq!(profile.full_name, "Ada");
            assert!(stored.notes.is_none());
            assert!(profile.longitudinal_report.is_empty());
            assert!(profile.company_signals.is_empty());
        }
    }

    #[tokio::test]
    async fn withdrawn_evidence_stays_retired_if_ledger_cleanup_is_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, None);
        let (first, last) = transfer("both");
        services.sync_device_context(target, first).await.unwrap();
        services.sync_device_context(target, last).await.unwrap();
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        let observed = |title: &str, source: &str| DistilledOpenLoop {
            title: title.into(),
            source_refs: vec![source.into()],
            ..Default::default()
        };
        let inputs = [
            observed("Send expense report", "src:rem-001"),
            observed("Confirm meeting time", "src:note-001"),
        ];
        services
            .reconcile_device_open_loops(person, &pending, None, &inputs, &[])
            .await
            .unwrap();
        services
            .resolve_device_open_loop(
                person,
                &ResolveLoopRequest {
                    loop_ref: "Reserve tickets".into(),
                    ..Default::default()
                },
                "person",
            )
            .await
            .unwrap();
        services
            .reconcile_device_executive_intel(
                person,
                &pending,
                None,
                None,
                None,
                Some(person_device_context::ExecutiveDossierRecord::default()),
            )
            .await
            .unwrap();
        let old = services.load_device_open_loops(person).unwrap();
        assert_eq!(old.items.len(), 3);
        assert!(old.executive_dossier.is_some());
        services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    source: Some(ContextSource::Reminders),
                    device_id: None,
                },
            )
            .await
            .unwrap();

        // Simulate a stop after the metadata commit, before rewriting the
        // separately sealed ledger. Ordinary reads and new writes must agree.
        services.write_device_open_loops(person, &old).unwrap();
        let kept = services.read_device_open_loops(person);
        assert!(kept.executive_dossier.is_none());
        assert_eq!(kept.items.len(), 2);
        assert!(
            kept.items
                .iter()
                .any(|item| item.title == "Confirm meeting time")
        );
        assert!(
            kept.items
                .iter()
                .any(|item| item.title == "Reserve tickets" && item.state.is_closed())
        );
        let current = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        services
            .reconcile_device_open_loops(person, &current, None, &inputs[1..], &[])
            .await
            .unwrap();
        assert_eq!(services.read_device_open_loops(person).items.len(), 2);
    }

    #[tokio::test]
    async fn a_queued_clear_prevents_an_obsolete_analysis_from_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, None);
        services
            .sync_device_context(target, a_synced_device("mac"))
            .await
            .unwrap();
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        let incoming = [DistilledOpenLoop {
            title: "Obsolete observation".into(),
            source_refs: vec!["src:note-001".into()],
            ..Default::default()
        }];
        // Poll both requests while the preceding write holds the lock. The
        // analysis sees valid inputs when it queues behind the clear.
        let write = DeviceContextWrite::acquire(person).await;
        let (clear, analysis, ()) = tokio::join!(biased;
            services.clear_device_context(target, ClearDeviceContext::default()),
            services.reconcile_device_open_loops(person, &pending, None, &incoming, &[]),
            async { drop(write); }
        );
        assert!(!clear.unwrap().has_context);
        assert_eq!(analysis.unwrap_err(), ERR_STALE_ANALYSIS);
        assert!(
            services
                .reconcile_device_operational_intel(person, &pending, None, &[], &[], "obsolete")
                .await
                .is_err()
        );
        assert!(
            services
                .reconcile_device_executive_intel(
                    person,
                    &pending,
                    None,
                    None,
                    None,
                    Some(person_device_context::ExecutiveDossierRecord::default())
                )
                .await
                .is_err()
        );
        assert!(
            services
                .bind_device_open_loop_proposal(person, &pending, "loop", "proposal")
                .await
                .is_err()
        );
        let book = services.read_device_open_loops(person);
        assert!(
            book.items.is_empty() && book.pulses.is_empty() && book.executive_dossier.is_none()
        );
        assert!(
            services
                .recall_knowledge_for_turn(person, None, "Obsolete observation", 1024, 1)
                .await
                .is_none_or(|report| !report.contains("Obsolete observation"))
        );
    }

    #[tokio::test]
    async fn a_delegated_agent_cannot_finish_its_persons_context_transfer() {
        use crate::fixtures::{asking, caller, hosted, settled};
        use tilo_actions::remote::{ActionProvider as _, ReceiptStatus};

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let (workspace, id, actions) = hosted(host.workspaces()).await;
        let provider = actions.device_page(id, &owner);
        let person = caller(&owner).in_workspace(&workspace);
        let agent = Caller::authenticated(owner.user_public_key, owner.device_public_key)
            .in_workspace(&workspace)
            .delegated_to("helper");
        let sync = |batch: &SyncDeviceContext| {
            let mut request = asking("", serde_json::to_value(batch).unwrap());
            request.target = person_device_context::target(person_device_context::SYNC);
            request
        };
        let (first, last) = transfer("authorized");
        let status = |receipt: ReceiptStatus| match receipt {
            ReceiptStatus::Completed { output } => {
                serde_json::from_value::<DeviceContextStatus>(output.value.unwrap()).unwrap()
            }
            other => panic!("expected a completed device context sync, got {other:?}"),
        };
        let start = settled(provider.invoke(&person, sync(&first)))
            .await
            .unwrap();
        assert!(!status(start.status).has_context);
        assert!(matches!(
            settled(provider.invoke(&agent, sync(&last))).await,
            Err(ActionCallError::UnknownAction)
        ));
        let finish = settled(provider.invoke(&person, sync(&last)))
            .await
            .unwrap();
        assert_eq!(status(finish.status).devices[0].present_sources.len(), 2);
    }

    #[tokio::test]
    async fn a_scan_retains_an_unavailable_enabled_source_and_clears_explicit_withdrawals() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = owner.user_public_key;
        let target = (&person, None);
        let (first, last) = transfer("initial");
        services.sync_device_context(target, first).await.unwrap();
        services
            .sync_device_context(target, last.clone())
            .await
            .unwrap();
        let mut update = last;
        update.transfer = None;
        update.clear_disabled = true;
        let unchanged = services
            .sync_device_context(target, update.clone())
            .await
            .unwrap();
        assert!(
            unchanged.devices[0]
                .present_sources
                .contains(&ContextSource::Reminders)
        );
        update
            .enabled_sources
            .retain(|s| *s != ContextSource::Reminders);
        let reduced = services
            .sync_device_context(target, update.clone())
            .await
            .unwrap();
        assert_eq!(reduced.devices[0].present_sources, [ContextSource::Notes]);
        update.sections.notes = Some(Vec::new());
        let empty = services.sync_device_context(target, update).await.unwrap();
        assert!(!empty.has_context && !empty.distillation_pending);
        assert!(empty.life_summary.is_empty() && empty.distillation_stage.is_none());
    }

    #[tokio::test]
    async fn corrupt_metadata_never_authorizes_reads_or_writes_even_after_a_cache_hit() {
        use crate::fixtures::{asking, caller, hosted, settled};
        use tilo_actions::remote::ActionProvider as _;

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let (workspace, id, actions) = hosted(host.workspaces()).await;
        let provider = actions.device_page(id, &owner);
        let person = &owner.user_public_key;
        let who = caller(&owner).in_workspace(&workspace);
        let target = (person, Some(workspace.as_str()));
        let before = services
            .sync_device_context(target, a_synced_device("mac-1"))
            .await
            .unwrap();
        let pending = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        let (first, last) = transfer("new");
        services.sync_device_context(target, first).await.unwrap();
        let meta = services.device_context_meta_path(person);
        let saved = std::fs::read(&meta).unwrap();
        let raw = services.device_context_blob_dir(person).join("mac-1.enc");
        let sealed = std::fs::read(&raw).unwrap();
        let watch = services.device_context_changes();
        std::fs::write(&meta, br#"{"devices":"private invalid metadata"}"#).unwrap();
        for (action, args) in [
            (person_device_context::STATUS, serde_json::json!({})),
            (
                person_device_context::READ,
                serde_json::json!({"section":"all"}),
            ),
            (
                person_device_context::SEARCH,
                serde_json::json!({"query":"plan"}),
            ),
            (person_device_context::OPEN_LOOPS, serde_json::json!({})),
            (
                person_device_context::DISTILL,
                serde_json::json!({"holdIntro":true}),
            ),
            (
                person_device_context::SYNC,
                serde_json::to_value(&last).unwrap(),
            ),
            (person_device_context::CLEAR, serde_json::json!({})),
        ] {
            let mut request = asking("", args);
            request.target = person_device_context::target(action);
            assert!(
                matches!(
                    settled(provider.invoke(&who, request)).await,
                    Err(ActionCallError::Refused { reason }) if !reason.contains("private invalid metadata")
                ),
                "{action} must refuse damaged metadata without quoting it"
            );
        }
        assert!(!services.is_device_onboarding_held(person));
        assert!(!services.is_current_device_distillation(person, &pending));
        assert!(
            services
                .person_device_context_for_turn(person, None)
                .is_none()
        );
        assert!(
            services
                .person_pending_device_distillation(person, None)
                .await
                .is_none()
        );
        assert!(
            services
                .record_device_context_distillation(
                    person,
                    None,
                    &pending.device_id,
                    &pending.record_hash,
                    "obsolete summary",
                    1
                )
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read(&meta).unwrap(),
            br#"{"devices":"private invalid metadata"}"#
        );
        assert_eq!(std::fs::read(&raw).unwrap(), sealed);
        assert!(!watch.has_changed().unwrap());

        std::fs::write(&meta, saved).unwrap();
        assert_eq!(services.device_status(person, None).unwrap(), before);
        let recovered = services.sync_device_context(target, last).await.unwrap();
        assert_eq!(recovered.devices[0].present_sources.len(), 2);
    }

    #[tokio::test]
    async fn unindexed_snapshots_survive_restart_and_an_unreadable_or_missing_index() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let person = &owner.user_public_key;
        let target = (person, None);
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        services
            .sync_device_context(target, a_synced_device("mac"))
            .await
            .unwrap();
        let meta = services.device_context_meta_path(person);
        let saved = std::fs::read(&meta).unwrap();
        let raw = services.device_context_blob_dir(person).join("mac.enc");
        let sealed = std::fs::read(&raw).unwrap();
        drop(services);
        host.shutdown().await;
        std::fs::write(&meta, b"{").unwrap();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        for damaged in [b"{".as_slice(), b"{}", b"[]"] {
            std::fs::write(&meta, damaged).unwrap();
            assert!(
                services
                    .sync_device_context(target, a_synced_device("mac"))
                    .await
                    .is_err()
            );
            assert_eq!(std::fs::read(&meta).unwrap(), damaged);
        }
        std::fs::remove_file(&meta).unwrap();
        assert!(
            services
                .sync_device_context(target, a_synced_device("mac"))
                .await
                .is_err()
        );
        assert!(!meta.exists());
        assert_eq!(std::fs::read(&raw).unwrap(), sealed);
        std::fs::write(&meta, saved).unwrap();
        assert!(services.device_status(person, None).unwrap().has_context);
    }

    #[tokio::test]
    async fn a_failed_snapshot_commit_keeps_the_previous_revision_readable() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = owner.user_public_key;
        let target = (&person, None);
        let before = services
            .sync_device_context(target, a_synced_device("mac-1"))
            .await
            .unwrap();
        let (first, last) = transfer("interrupted");
        services.sync_device_context(target, first).await.unwrap();
        // Reject an unreadable metadata path before even preparing the inactive slot.
        let meta = services.device_context_meta_path(&person);
        let prior = meta.with_extension("previous");
        std::fs::rename(&meta, &prior).unwrap();
        std::fs::create_dir(&meta).unwrap();
        assert!(
            services
                .sync_device_context(target, last.clone())
                .await
                .is_err()
        );
        std::fs::remove_dir(&meta).unwrap();
        std::fs::rename(&prior, &meta).unwrap();
        // Also force failure after sealing but before the publication point.
        let mut oversized = a_synced_device("mac-1");
        oversized.enabled_sources = vec![ContextSource::Notes; 80_000];
        oversized.sections.notes.as_mut().unwrap()[0].title = "Unpublished".into();
        assert_eq!(
            services
                .sync_device_context(target, oversized)
                .await
                .unwrap_err(),
            ERR_META_TOO_LARGE
        );
        assert!(
            services
                .sections_dir(&person, true)
                .join("mac-1.enc")
                .is_file()
        );
        assert_eq!(services.person_device_context_status(&person, None), before);
        assert!(
            services
                .read_sealed_sections(&person, "mac-1")
                .reminders
                .is_none()
        );
        let recovered = services.sync_device_context(target, last).await.unwrap();
        assert_eq!(recovered.devices[0].present_sources.len(), 2);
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
        std::fs::copy(blobs.join("meta.json"), elsewhere.join("meta.json")).unwrap();
        assert!(
            other
                .committed_sections(
                    &person,
                    &services.load_device_context_store(&person).unwrap(),
                    "mac-1"
                )
                .is_err()
        );
        assert!(other.read_sealed_sections(&person, "mac-1").notes.is_none());
    }
}
