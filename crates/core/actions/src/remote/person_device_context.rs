//! Per-person device context contract (`so.tilo.assistant` / `assistant.context`).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

remote_target!(tilo_app_id::apps::ASSISTANT, "assistant.context");

mod analysis;
mod evidence;
pub use analysis::{
    ANALYSIS_FULL_VERSION, ANALYSIS_MAX_CALLS, ANALYSIS_OFFER, ANALYZE_ONCE, AnalysisApproval,
    AnalysisDayLimit, AnalysisHold, AnalysisNotesScope, AnalysisOfferRequest, AnalysisStatus,
    AnalyzeOnceRequest,
};
pub use evidence::{MAX_PROFILE_NOTES, shareable_profile_field};

pub const STATUS: &str = "status";
pub const READ: &str = "read";
pub const SEARCH: &str = "search";
pub const SYNC: &str = "sync";
pub const CLEAR: &str = "clear";
pub const DISTILL: &str = "distill";
pub const OPEN_LOOPS: &str = "open-loops";
pub const RESOLVE_LOOP: &str = "resolve-loop";

pub const MAX_OPEN_LOOPS: usize = 48;
pub const MAX_RESOLVED_LOOPS: usize = 120;
pub const MAX_DEVICES: usize = 8;
pub const MAX_DEVICE_ID_BYTES: usize = 80;
pub const MAX_DEVICE_NAME_BYTES: usize = 120;
pub const MAX_PLATFORM_BYTES: usize = 40;
pub const MAX_OS_VERSION_BYTES: usize = 80;
pub const MAX_HASH_BYTES: usize = 128;
pub const MAX_SUMMARY_BYTES: usize = 15 * 1024;
pub const MAX_SECTION_JSON_BYTES: usize = 512 * 1024;
pub const MAX_SEARCH_HITS: usize = 60;
pub const MAX_QUERY_BYTES: usize = 200;
pub const PARTIAL_UPLOAD_HASH: &str = "uploading";
/// One batch per section at most, including AI chat candidates alongside files.
pub const MAX_TRANSFER_BATCHES: u32 = 11;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ContextSource {
    #[default]
    Profile,
    Contacts,
    Calendar,
    Reminders,
    Messages,
    Notes,
    Mail,
    Browsing,
    Apps,
    Files,
}

impl ContextSource {
    pub const ALL: [Self; 10] = [
        Self::Profile,
        Self::Contacts,
        Self::Calendar,
        Self::Reminders,
        Self::Messages,
        Self::Notes,
        Self::Mail,
        Self::Browsing,
        Self::Apps,
        Self::Files,
    ];
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Contacts => "contacts",
            Self::Calendar => "calendar",
            Self::Reminders => "reminders",
            Self::Messages => "messages",
            Self::Notes => "notes",
            Self::Mail => "mail",
            Self::Browsing => "browsing",
            Self::Apps => "apps",
            Self::Files => "files",
        }
    }
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim();
        Self::ALL
            .into_iter()
            .find(|s| t.eq_ignore_ascii_case(s.as_str()))
    }
}
impl fmt::Display for ContextSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[must_use]
pub fn is_valid_device_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_DEVICE_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

#[must_use]
pub fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    crate::text::clip_bytes(text, max_bytes).to_owned()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenLoopState {
    #[default]
    Open,
    WaitingOnOther,
    NeedsVerification,
    Resolved,
    Dismissed,
    Snoozed,
}

impl OpenLoopState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::WaitingOnOther => "waiting-on-other",
            Self::NeedsVerification => "needs-verification",
            Self::Resolved => "resolved",
            Self::Dismissed => "dismissed",
            Self::Snoozed => "snoozed",
        }
    }
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "open" => Some(Self::Open),
            "waiting-on-other" | "waiting_on_other" | "waiting" => Some(Self::WaitingOnOther),
            "needs-verification" | "needs_verification" | "verify" => Some(Self::NeedsVerification),
            "resolved" | "done" | "completed" | "paid" => Some(Self::Resolved),
            "dismissed" | "dismiss" | "ignored" | "cancelled" | "canceled" => Some(Self::Dismissed),
            "snoozed" | "snooze" | "deferred" => Some(Self::Snoozed),
            _ => None,
        }
    }
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Open | Self::WaitingOnOther | Self::NeedsVerification
        )
    }
    #[must_use]
    pub const fn is_closed(self) -> bool {
        matches!(self, Self::Resolved | Self::Dismissed)
    }
}

/// Provenance attested by the paired sender, not the identity of the
/// author. Missing on historical uploads and aggregated Notes collectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteOrigin {
    AppleNotes,
}

wire_structs! {
    camel_def DevAuthBinding { kind: String, label: String, @vec places: Vec<String>, @str vault_ref: String }
    camel_def ProfileData {
        full_name: String, nickname: String, organization: String, job_title: String, emails: Vec<String>,
        birthday: String, locale: String, languages: Vec<String>, timezone: String, appearance: String,
        computer_name: String, os_version: String, git_name: String, git_email: String,
        @vec dev_auth: Vec<DevAuthBinding>, @vec wallet_signals: Vec<String>,
        @str longitudinal_report: String, @str company_signals: String,
    }
    camel_def AiChatCandidateItem {
        content_hash: String, source: String, project: String, date_iso: String, preview: String, full_text: String,
    }
    camel_def ContactItem {
        name: String, nickname: String, organization: String, job_title: String, emails: Vec<String>,
        phones: Vec<String>, relationships: Vec<String>, groups: Vec<String>, birthday: String, is_me: bool,
    }
    camel_def CalendarEventItem {
        title: String, calendar: String, start_iso: String, end_iso: String, all_day: bool,
        recurring: bool, location: String, attendees: Vec<String>, notes_excerpt: String,
    }
    camel_def CalendarData {
        calendars: Vec<String>, inferred_workdays: Option<u8>, inferred_start_minute: Option<u16>,
        inferred_end_minute: Option<u16>, recurring_routines: Vec<String>,
        frequent_collaborators: Vec<String>, events: Vec<CalendarEventItem>,
    }
    camel_def ReminderItem { title: String, list: String, due_iso: String, priority: u8, completed: bool, notes_excerpt: String }
    camel_def MessageThreadItem { contact_name: String, handle: String, service: String, is_group: bool, message_count_30d: u32, last_message_iso: String, recent_snippets: Vec<String> }
    camel_def NoteItem {
        title: String, folder: String, modified_iso: String, excerpt: String,
        @opt origin: Option<NoteOrigin>,
    }
    camel_def MailThreadItem {
        sender: String, sender_address: String, subject: String, mailbox: String, date_iso: String,
        count_30d: u32, @str snippet: String, @str direction: String, @str body: String,
    }
    camel_def DomainVisitItem { domain: String, visit_count: u32, browser: String }
    camel_def WebPageItem { title: String, domain: String, path: String, visited_iso: String, browser: String }
    camel_def BookmarkItem { title: String, domain: String, folder: String, browser: String }
    camel_def BrowsingData { top_domains: Vec<DomainVisitItem>, recent_pages: Vec<WebPageItem>, bookmarks: Vec<BookmarkItem> }
    camel_def AppUsageItem { name: String, bundle_id: String, category: String, minutes_30d: u32, installed: bool }
    camel_def AppsData { apps: Vec<AppUsageItem>, active_hours_histogram: Vec<u32>, categories: Vec<String> }
    camel_def FileProjectItem {
        name: String, kind: String, folder: String, modified_iso: String, detail: String,
        @str branch: String, @str remote_url: String, @vec stack: Vec<String>,
        @nz32 dirty_files: u32, @nz32 unpushed_commits: u32, @nz32 clean_file_count: u32,
        @nz64 clean_bytes: u64, @str readme_excerpt: String, @vec recent_commits: Vec<String>, @str local_path: String,
    }
    camel_def DeviceContextSections {
        profile: Option<ProfileData>, contacts: Option<Vec<ContactItem>>, calendar: Option<CalendarData>,
        reminders: Option<Vec<ReminderItem>>, messages: Option<Vec<MessageThreadItem>>, notes: Option<Vec<NoteItem>>,
        mail: Option<Vec<MailThreadItem>>, browsing: Option<BrowsingData>, apps: Option<AppsData>, files: Option<Vec<FileProjectItem>>,
        @opt ai_chats: Option<Vec<AiChatCandidateItem>>,
    }
    /// The zero-based position of a group of whole sections in one device upload.
    /// A retry reuses this identity, a replacement starts at zero with a new id.
    camel_strict DeviceContextTransfer { id: String, index: u32, count: u32 }
    /// A delta carries the device's last accepted `DeviceSummary.contentHash` as
    /// `baseHash` on every batch. Full scans and older clients omit it.
    /// A deliberate full scan echoes the owner's initial status `scanRevision`
    /// unchanged on every batch. It is outside the sections and their content hash.
    camel SyncDeviceContext {
        device_id: String, device_name: String, @def platform: String, @def os_version: String,
        @def content_hash: String, @def enabled_sources: Vec<ContextSource>, @def clear_disabled: bool, @def sections: DeviceContextSections,
        @opt transfer: Option<DeviceContextTransfer>, @opt base_hash: Option<String>, @opt scan_revision: Option<String>,
    }
    camel_def ClearDeviceContext { device_id: Option<String>, source: Option<ContextSource> }
    camel_def ReadDeviceContext { device_id: Option<String>, section: Option<String> }
    camel SearchDeviceContext { query: String, @def source: Option<ContextSource>, @def limit: Option<u32> }
    camel_strict DistillDeviceContext { @opt hold_intro: Option<bool>, @opt retry_id: Option<String> }
    camel DeviceSummary {
        device_id: String, device_name: String, platform: String, os_version: String, updated_at_ms: i64,
        content_hash: String, distilled_hash: String, distilled_at_ms: i64, distilled_facts_count: u32,
        distillation_pending: bool, enabled_sources: Vec<ContextSource>, present_sources: Vec<ContextSource>,
        item_counts: BTreeMap<String, u32>, life_summary: String,
    }
    /// After withdrawal only signed owner status carries a scan revision. It is
    /// an observation for a subsequent explicit scan, never a request to start one.
    camel DeviceContextStatus {
        devices: Vec<DeviceSummary>, has_context: bool, life_summary: String, distillation_pending: bool,
        @opt distillation_stage: Option<String>, @opt distillation_detail: Option<String>, @def briefing_ready: bool, @def intro_held: bool, @opt retry_id: Option<String>,
        @opt scan_revision: Option<String>,
    }
    camel DeviceContextView { summary: DeviceSummary, sections: DeviceContextSections }
    camel DeviceContextRead { devices: Vec<DeviceContextView> }
    camel SearchHit {
        device_name: String, source: ContextSource, title: String, detail: String, date_iso: String,
        @str reference: String, @nz32 rank: u32, @flag partial: bool, @str attribution: String,
    }
    camel DeviceContextSearchResult { query: String, hits: Vec<SearchHit>, total_matches: u32 }
    /// The task that accepted this commitment's last delivered observation.
    camel OpenLoopTask {
        workspace: String, task_id: String, evidence_hash: String,
    }
    camel_def OpenLoopItem {
        id: String, fingerprint: String, area: String, @str sub_area: String, title: String, state: OpenLoopState,
        @str source: String, @str opened_evidence: String, @str watch_for: String, @str suggested_action: String,
        @str evidence_date_iso: String, opened_at_ms: i64, updated_at_ms: i64, last_verified_at_ms: i64,
        @opt resolved_at_ms: Option<i64>, @str resolved_evidence: String, @str resolved_by: String,
        @opt snoozed_until_ms: Option<i64>, @opt review_at_ms: Option<i64>,
        @opt linked_proposal_id: Option<String>, @opt linked_task: Option<OpenLoopTask>,
        // Host-only fingerprints of the last observation and the passages in it.
        @opt material_digest: Option<String>, @vec passage_digests: Vec<String>,
        @vec source_refs: Vec<String>, @str provenance: String, @str whose_move: String, @str deadline_kind: String,
    }
    camel_def StrategicPlanItem {
        id: String, fingerprint: String, scope: String, @str entity: String, horizon: String,
        title: String, status: String, @str target_date_iso: String, @str evidence: String,
        @str reality_check: String, first_seen_at_ms: i64, updated_at_ms: i64,
        @vec source_refs: Vec<String>, @str provenance: String, @str deadline_kind: String,
    }
    camel_def OperationalBlockerItem {
        id: String, fingerprint: String, kind: String, scope: String, @str area: String,
        title: String, @str impact: String, @str owner_or_dependency: String,
        @str time_horizon: String, @str confidence: String, @str evidence: String,
        @str blind_spots: String, @str preventive_action: String,
        first_seen_at_ms: i64, updated_at_ms: i64,
        @vec source_refs: Vec<String>, @str provenance: String, @str whose_move: String, @str deadline_kind: String,
    }
    camel_def OwnershipDebateItem {
        topic: String, @str stage3_or_ceo_position: String, @str chairman_challenge: String,
        @str recommended_owner: String, @str owner_type: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def ChairmanInsightItem {
        @str theme: String, headline: String, @str subtext: String, @str evidence: String,
        @str blind_spots: String, @str executive_move: String, @str confidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def ExecutiveDecisionItem {
        @str scope: String, @str area: String, title: String, @str reversibility: String,
        @vec options: Vec<String>, @str recommended_call: String, @str cost_of_delay: String,
        @str deadline_iso: String, @str evidence: String, @str blind_spots: String,
        @vec source_refs: Vec<String>, @str provenance: String, @str deadline_kind: String, @str whose_move: String,
    }
    camel_def StakeholderHealthItem {
        name: String, @str role_or_org: String, @str scope: String, @str trajectory: String,
        @str last_touch_iso: String, @str subtext: String, @str evidence: String, @str next_move: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def MeetingBriefItem {
        title: String, @str start_iso: String, @vec attendees: Vec<String>, @str context: String,
        @str open_promises_or_tensions: String, @str desired_outcome: String, @vec sharp_questions: Vec<String>,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def DelegationItem {
        owner: String, deliverable: String, @str area: String, @str status: String,
        @str since_iso: String, @str downstream_impact: String, @str follow_up_draft: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String, @str whose_move: String,
    }
    camel_def SourceConflictRecord {
        topic: String, @str entity_id: String, claim_a: String, source_ref_a: String, @str date_a: String,
        claim_b: String, source_ref_b: String, @str date_b: String, @str note: String,
    }
    camel_def ThreadDirectionRecord {
        thread_key: String, channel: String, counterparty: String, @str entity_id: String,
        subject: String, whose_move: String, @str last_inbound_iso: String, @str last_outbound_iso: String,
        @str last_inbound_ref: String, @str last_outbound_ref: String, closed: bool,
        @str closed_by_ref: String, @str closure_reason: String,
    }
    camel_def DistilledRelationItem {
        subject: String, @str subject_kind: String, predicate: String,
        @str object_entity: String, @str object_kind: String, @str object_literal: String,
        @str explanation: String, @str valid_from: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def ExecutiveDossierRecord {
        @str say_vs_do_audit: String,
        @vec ownership_debate: Vec<OwnershipDebateItem>,
        @vec chairman_brief: Vec<ChairmanInsightItem>,
        @vec decisions: Vec<ExecutiveDecisionItem>,
        @vec stakeholders: Vec<StakeholderHealthItem>,
        @vec meeting_briefs: Vec<MeetingBriefItem>,
        @vec delegations: Vec<DelegationItem>,
        @vec source_conflicts: Vec<SourceConflictRecord>,
        @vec thread_directions: Vec<ThreadDirectionRecord>,
        @vec relations: Vec<DistilledRelationItem>,
        updated_at_ms: i64,
    }
    camel_def CompanyProfileRecord {
        name: String, @str stage: String, @str mission_and_product: String, @str business_model: String,
        @str operating_cadence: String, @vec core_systems_and_tools: Vec<String>, @vec other_entities: Vec<String>,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def CompanyGoalRecord {
        @str level: String, @str department: String, title: String, @str target_metric_or_deliverable: String,
        @str target_date_iso: String, @str human_owner: String, @str status: String,
        @str assigned_agent_name: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def OrgMemberRecord {
        name: String, @str role: String, @str department: String, @str relationship: String,
        @vec proven_responsibilities: Vec<String>, @vec owned_systems_or_repos: Vec<String>,
        @vec primary_channels: Vec<String>, @vec collaborates_with: Vec<String>,
        @str load_or_bottleneck_signal: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def OperatingWorkflowRecord {
        name: String, @str department: String, @str how_it_works_now: String,
        @vec tools_and_channels: Vec<String>, @vec human_owners: Vec<String>,
        @str manual_drag_or_bottleneck: String, @str agent_automation_fit: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def ProposedTiloAgentRecord {
        name: String, @str role_title: String, @str department: String, @str mission: String,
        @vec assigned_goals: Vec<String>, @vec core_responsibilities: Vec<String>,
        @vec connected_tools_and_mcps: Vec<String>, @str autonomy_level: String, @str cadence: String,
        @str reports_to_human: String, @vec collaborates_with_agents: Vec<String>,
        @vec first_week_playbook: Vec<String>, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def OrgGapRecord {
        @str kind: String, title: String, @str impact: String, @str recommended_fix: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def CompanyBlueprintRecord {
        @def company_profile: CompanyProfileRecord,
        @vec company_goals: Vec<CompanyGoalRecord>,
        @vec org_members: Vec<OrgMemberRecord>,
        @vec operating_workflows: Vec<OperatingWorkflowRecord>,
        @vec proposed_agents: Vec<ProposedTiloAgentRecord>,
        @vec org_gaps: Vec<OrgGapRecord>,
        @vec relations: Vec<DistilledRelationItem>,
        @vec setup_questions: Vec<String>,
        updated_at_ms: i64,
    }
    camel_def SortedEntityItem {
        name: String, @str sphere: String, @vec domains: Vec<String>, @vec repos: Vec<String>,
        @str summary: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def SortedPersonItem {
        name: String, @str sphere: String, @str entity: String, @str verified_role: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def SortedProjectItem {
        name: String, @str entity: String, @str sphere: String, @str stage: String, @vec stack: Vec<String>,
        @str summary: String, @str migration: String, @str reason: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def SortedGoalSeedItem {
        @str sphere: String, @str entity: String, title: String, @str source: String, @str evidence: String,
        @vec source_refs: Vec<String>, @str provenance: String,
    }
    camel_def Stage2SortSummaryRecord {
        @vec entities: Vec<SortedEntityItem>,
        @vec sorted_people: Vec<SortedPersonItem>,
        @vec sorted_projects: Vec<SortedProjectItem>,
        @vec sorted_goals: Vec<SortedGoalSeedItem>,
        @vec noise_or_resolved: Vec<String>,
        updated_at_ms: i64,
    }
    camel_def OpenLoopsQuery { include_closed: bool }
    camel OpenLoopsResult {
        active: Vec<OpenLoopItem>, @vec closed: Vec<OpenLoopItem>,
        @vec plans: Vec<StrategicPlanItem>, @vec blockers: Vec<OperationalBlockerItem>,
        @opt executive_dossier: Option<ExecutiveDossierRecord>,
        @opt company_blueprint: Option<CompanyBlueprintRecord>,
        @opt sorted_universe: Option<Stage2SortSummaryRecord>,
    }
    camel ResolveLoopRequest {
        #[serde(alias = "id", alias = "title")] loop_ref: String,
        @def status: Option<String>, @def evidence: Option<String>, @def snooze_hours: Option<u32>,
    }
    camel ResolveLoopResult { item: OpenLoopItem, @opt linked_proposal_id: Option<String> }
}

fn push_line(
    lines: &mut Vec<String>,
    label: &str,
    sep: &str,
    items: impl IntoIterator<Item = String>,
) {
    let vals: Vec<String> = items.into_iter().filter(|s| !s.is_empty()).collect();
    if !vals.is_empty() {
        lines.push(format!("{label}: {}.", vals.join(sep)));
    }
}
fn first_non_empty<'a>(a: &'a str, b: &'a str) -> &'a str {
    let a = a.trim();
    if a.is_empty() { b.trim() } else { a }
}

mod search;
use search::SearchSink;
pub use search::{ActivityQuery, ContextSearch};

impl DeviceContextSections {
    /// Projects and local AI conversations share the Files consent and transfer
    /// boundary. A device can supply either independently.
    fn file_items(&self) -> usize {
        self.files
            .as_ref()
            .map_or(0, Vec::len)
            .saturating_add(self.ai_chats.as_ref().map_or(0, Vec::len))
    }

    #[must_use]
    pub fn present_sources(&self) -> Vec<ContextSource> {
        [
            (ContextSource::Profile, self.profile.is_some()),
            (
                ContextSource::Contacts,
                self.contacts.as_ref().is_some_and(|v| !v.is_empty()),
            ),
            (
                ContextSource::Calendar,
                self.calendar.as_ref().is_some_and(|c| {
                    !c.calendars.is_empty()
                        || !c.events.is_empty()
                        || !c.recurring_routines.is_empty()
                        || c.inferred_workdays.is_some()
                }),
            ),
            (
                ContextSource::Reminders,
                self.reminders.as_ref().is_some_and(|v| !v.is_empty()),
            ),
            (
                ContextSource::Messages,
                self.messages.as_ref().is_some_and(|v| !v.is_empty()),
            ),
            (
                ContextSource::Notes,
                self.notes.as_ref().is_some_and(|v| !v.is_empty()),
            ),
            (
                ContextSource::Mail,
                self.mail.as_ref().is_some_and(|v| !v.is_empty()),
            ),
            (
                ContextSource::Browsing,
                self.browsing.as_ref().is_some_and(|b| {
                    !b.top_domains.is_empty()
                        || !b.recent_pages.is_empty()
                        || !b.bookmarks.is_empty()
                }),
            ),
            (
                ContextSource::Apps,
                self.apps.as_ref().is_some_and(|a| !a.apps.is_empty()),
            ),
            (ContextSource::Files, self.file_items() > 0),
        ]
        .into_iter()
        .filter_map(|(src, ok)| ok.then_some(src))
        .collect()
    }

    #[must_use]
    pub fn item_counts(&self) -> BTreeMap<String, u32> {
        [
            (ContextSource::Profile, usize::from(self.profile.is_some())),
            (
                ContextSource::Contacts,
                self.contacts.as_ref().map_or(0, Vec::len),
            ),
            (
                ContextSource::Calendar,
                self.calendar
                    .as_ref()
                    .map_or(0, |c| c.events.len().max(c.calendars.len())),
            ),
            (
                ContextSource::Reminders,
                self.reminders.as_ref().map_or(0, Vec::len),
            ),
            (
                ContextSource::Messages,
                self.messages.as_ref().map_or(0, Vec::len),
            ),
            (
                ContextSource::Notes,
                self.notes.as_ref().map_or(0, Vec::len),
            ),
            (ContextSource::Mail, self.mail.as_ref().map_or(0, Vec::len)),
            (
                ContextSource::Browsing,
                self.browsing
                    .as_ref()
                    .map_or(0, |b| b.top_domains.len().saturating_add(b.bookmarks.len())),
            ),
            (
                ContextSource::Apps,
                self.apps.as_ref().map_or(0, |a| a.apps.len()),
            ),
            (ContextSource::Files, self.file_items()),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(src, n)| {
            (
                src.as_str().to_owned(),
                u32::try_from(n).unwrap_or(u32::MAX),
            )
        })
        .collect()
    }

    #[must_use]
    pub fn filtered(&self, source: Option<ContextSource>) -> Self {
        match source {
            None => self.clone(),
            Some(ContextSource::Profile) => Self {
                profile: self.profile.clone(),
                ..Self::default()
            },
            Some(ContextSource::Contacts) => Self {
                contacts: self.contacts.clone(),
                ..Self::default()
            },
            Some(ContextSource::Calendar) => Self {
                calendar: self.calendar.clone(),
                ..Self::default()
            },
            Some(ContextSource::Reminders) => Self {
                reminders: self.reminders.clone(),
                ..Self::default()
            },
            Some(ContextSource::Messages) => Self {
                messages: self.messages.clone(),
                ..Self::default()
            },
            Some(ContextSource::Notes) => Self {
                notes: self.notes.clone(),
                ..Self::default()
            },
            Some(ContextSource::Mail) => Self {
                mail: self.mail.clone(),
                ..Self::default()
            },
            Some(ContextSource::Browsing) => Self {
                browsing: self.browsing.clone(),
                ..Self::default()
            },
            Some(ContextSource::Apps) => Self {
                apps: self.apps.clone(),
                ..Self::default()
            },
            Some(ContextSource::Files) => Self {
                files: self.files.clone(),
                ..Self::default()
            },
        }
    }

    #[must_use]
    pub fn fallback_summary(&self) -> String {
        let mut lines = Vec::new();
        if let Some(p) = &self.profile {
            let mut id = Vec::new();
            let name = first_non_empty(&p.full_name, &p.git_name);
            if !name.is_empty() {
                id.push(name.to_owned());
            }
            match (p.job_title.trim(), p.organization.trim()) {
                (j, o) if !j.is_empty() && !o.is_empty() => id.push(format!("{j} at {o}")),
                ("", o) if !o.is_empty() => id.push(o.to_owned()),
                (j, "") if !j.is_empty() => id.push(j.to_owned()),
                _ => {}
            }
            if !p.timezone.trim().is_empty() {
                id.push(format!("timezone {}", p.timezone.trim()));
            }
            if !p.languages.is_empty() {
                id.push(format!(
                    "languages: {}",
                    p.languages
                        .iter()
                        .take(3)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            push_line(&mut lines, "Identity & locale", "; ", id);
        }
        if let Some(a) = &self.apps {
            push_line(
                &mut lines,
                "Recorded app use (last 30 days)",
                ", ",
                a.usage()
                    .take(10)
                    .map(|x| format!("{} ({} min)", x.name, x.minutes_30d)),
            );
        }
        if let Some(f) = &self.files {
            push_line(
                &mut lines,
                "Active local projects & folders",
                ", ",
                f.iter()
                    .filter(|x| x.kind == "git-repo" || x.kind == "folder")
                    .take(8)
                    .map(|x| x.name.clone()),
            );
        }
        if let Some(c) = &self.calendar {
            let parts = [
                ("calendars", &c.calendars),
                ("recurring", &c.recurring_routines),
                ("frequent meeting collaborators", &c.frequent_collaborators),
            ]
            .into_iter()
            .filter(|(_, xs)| !xs.is_empty())
            .map(|(lbl, xs)| {
                format!(
                    "{lbl}: {}",
                    xs.iter()
                        .take(6)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            });
            push_line(&mut lines, "Calendar signals", "; ", parts);
        }
        if let Some(r) = &self.reminders {
            push_line(
                &mut lines,
                "Open reminders",
                "; ",
                r.iter()
                    .filter(|x| !x.completed)
                    .map(|x| x.title.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .take(6),
            );
        }
        self.summarize_comms(&mut lines);
        truncate_utf8(&lines.join("\n"), MAX_SUMMARY_BYTES)
    }

    fn summarize_comms(&self, lines: &mut Vec<String>) {
        if let Some(m) = &self.messages {
            push_line(
                lines,
                "Frequent recent Messages contacts",
                ", ",
                m.iter()
                    .take(8)
                    .map(|x| first_non_empty(&x.contact_name, &x.handle).to_owned()),
            );
        }
        if let Some(c) = &self.contacts {
            push_line(
                lines,
                "Key contacts",
                ", ",
                c.iter()
                    .filter(|x| {
                        !x.is_me
                            && !x.name.trim().is_empty()
                            && (!x.relationships.is_empty() || !x.organization.is_empty())
                    })
                    .take(8)
                    .map(|x| {
                        let tag = if x.relationships.is_empty() {
                            x.organization.trim().to_owned()
                        } else {
                            x.relationships.join("/")
                        };
                        format!("{} ({tag})", x.name.trim())
                    }),
            );
        }
        // Titles in the mixed Notes bucket can themselves be quotations or
        // OCR. Summarize the inventory without repeating them as personal facts.
        if let Some(notes) = &self.notes
            && !notes.is_empty()
        {
            lines.push(format!(
                "Notes and imports (authors unknown): {} documents",
                notes.len()
            ));
        }
        if let Some(m) = &self.mail {
            push_line(
                lines,
                "Recent Apple Mail correspondents",
                ", ",
                m.iter()
                    .take(6)
                    .map(|x| first_non_empty(&x.sender, &x.sender_address).to_owned()),
            );
        }
        if let Some(b) = &self.browsing {
            push_line(
                lines,
                "Frequent web domains",
                ", ",
                b.top_domains.iter().take(10).map(|x| x.domain.clone()),
            );
        }
    }

    #[must_use]
    pub fn search(
        &self,
        device_name: &str,
        query: &str,
        source_filter: Option<ContextSource>,
        limit: usize,
    ) -> (Vec<SearchHit>, u32) {
        let mut search = ContextSearch::keywords(query, source_filter, limit);
        search.include(device_name, "", self);
        search.finish()
    }

    fn search_personal(&self, sink: &mut SearchSink<'_>) {
        if sink.allows(ContextSource::Profile)
            && let Some(p) = &self.profile
        {
            let hay = format!(
                "{} {} {} {} {} {} {} {}",
                p.full_name,
                p.nickname,
                p.organization,
                p.job_title,
                p.emails.join(" "),
                p.timezone,
                p.computer_name,
                p.wallet_signals.join(" ")
            );
            let detail = format!("{} · {} · {}", p.job_title, p.organization, p.timezone);
            sink.check(
                ContextSource::Profile,
                &hay,
                if p.full_name.is_empty() {
                    &p.computer_name
                } else {
                    &p.full_name
                },
                &detail,
                "",
            );
            for sig in &p.wallet_signals {
                sink.check(ContextSource::Profile, sig, "Apple Pay & Wallet", sig, "");
            }
        }
        if sink.allows(ContextSource::Contacts)
            && let Some(xs) = &self.contacts
        {
            for x in xs {
                let hay = format!(
                    "{} {} {} {} {} {} {} {}",
                    x.name,
                    x.nickname,
                    x.organization,
                    x.job_title,
                    x.emails.join(" "),
                    x.phones.join(" "),
                    x.relationships.join(" "),
                    x.groups.join(" ")
                );
                let detail = [
                    x.job_title.as_str(),
                    x.organization.as_str(),
                    &x.relationships.join(", "),
                    &x.emails.join(", "),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                sink.check(ContextSource::Contacts, &hay, &x.name, &detail, &x.birthday);
            }
        }
    }

    fn search_schedule(&self, sink: &mut SearchSink<'_>) {
        if sink.allows(ContextSource::Calendar)
            && let Some(cal) = &self.calendar
        {
            for ev in &cal.events {
                let hay = format!(
                    "{} {} {} {} {}",
                    ev.title,
                    ev.calendar,
                    ev.location,
                    ev.attendees.join(" "),
                    ev.notes_excerpt
                );
                let with = if ev.attendees.is_empty() || sink.activity() {
                    String::new()
                } else {
                    format!(" · with {}", ev.attendees.join(", "))
                };
                let notes = if ev.notes_excerpt.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", ev.notes_excerpt)
                };
                let detail = if sink.activity() {
                    ev.notes_excerpt.clone()
                } else {
                    format!("{}{with}{notes}", ev.calendar)
                };
                sink.check(
                    ContextSource::Calendar,
                    &hay,
                    &ev.title,
                    &detail,
                    &ev.start_iso,
                );
            }
        }
        if sink.allows(ContextSource::Reminders)
            && let Some(xs) = &self.reminders
        {
            for x in xs {
                let done = if x.completed { " (completed)" } else { "" };
                let notes = if x.notes_excerpt.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", x.notes_excerpt)
                };
                let detail = if sink.activity() {
                    format!("{}{done}", x.notes_excerpt)
                } else {
                    format!("{}{done}{notes}", x.list)
                };
                sink.check(
                    ContextSource::Reminders,
                    &format!("{} {} {}", x.title, x.list, x.notes_excerpt),
                    &x.title,
                    &detail,
                    &x.due_iso,
                );
            }
        }
        if sink.allows(ContextSource::Messages)
            && let Some(xs) = &self.messages
        {
            for x in xs {
                if sink.activity() {
                    // A thread's last activity does not date each excerpt.
                    // Keep the speaker and the displayed date in the snippet.
                    for snippet in x.recent_snippets.iter().rev() {
                        sink.attributed(
                            ContextSource::Messages,
                            "",
                            &x.contact_name,
                            snippet,
                            "",
                            &x.service,
                        );
                    }
                    continue;
                }
                let detail = x.recent_snippets.join(" | ");
                sink.check(
                    ContextSource::Messages,
                    &format!(
                        "{} {} {}",
                        x.contact_name,
                        x.handle,
                        x.recent_snippets.join(" ")
                    ),
                    if x.contact_name.is_empty() {
                        &x.handle
                    } else {
                        &x.contact_name
                    },
                    &detail,
                    &x.last_message_iso,
                );
            }
        }
    }

    fn search_activity(&self, sink: &mut SearchSink<'_>) {
        if sink.allows(ContextSource::Notes)
            && let Some(xs) = &self.notes
        {
            for x in xs {
                let detail = if x.folder.is_empty() || sink.activity() {
                    x.excerpt.clone()
                } else {
                    format!("{} · {}", x.folder, x.excerpt)
                };
                sink.attributed(
                    ContextSource::Notes,
                    &format!("{} {} {}", x.title, x.folder, x.excerpt),
                    &x.title,
                    &detail,
                    &x.modified_iso,
                    NoteOrigin::attribution(x.origin),
                );
            }
        }
        if sink.allows(ContextSource::Mail)
            && let Some(xs) = &self.mail
        {
            for x in xs {
                let preview = first_non_empty(&x.body, &x.snippet);
                let detail = if sink.activity() {
                    preview.to_owned()
                } else {
                    format!(
                        "From {} ({}) in {} · {preview}",
                        x.sender, x.sender_address, x.mailbox
                    )
                };
                sink.attributed(
                    ContextSource::Mail,
                    &format!(
                        "{} {} {} {} {} {}",
                        x.sender, x.sender_address, x.subject, x.mailbox, x.snippet, x.body
                    ),
                    &x.subject,
                    &detail,
                    &x.date_iso,
                    &format!("{} {}", x.direction, x.sender),
                );
            }
        }
        if sink.allows(ContextSource::Browsing)
            && let Some(b) = &self.browsing
        {
            for p in &b.recent_pages {
                let detail = if sink.activity() {
                    p.domain.clone()
                } else {
                    format!("{}{}", p.domain, p.path)
                };
                sink.check(
                    ContextSource::Browsing,
                    &format!("{} {} {}", p.title, p.domain, p.path),
                    &p.title,
                    &detail,
                    &p.visited_iso,
                );
            }
            if !sink.activity() {
                for bm in &b.bookmarks {
                    let detail = format!("Bookmark ({}) · {}", bm.folder, bm.domain);
                    sink.check(
                        ContextSource::Browsing,
                        &format!("{} {} {}", bm.title, bm.domain, bm.folder),
                        &bm.title,
                        &detail,
                        "",
                    );
                }
                for d in &b.top_domains {
                    let detail = format!("{} visits ({})", d.visit_count, d.browser);
                    sink.check(ContextSource::Browsing, &d.domain, &d.domain, &detail, "");
                }
            }
        }
        self.search_apps_files(sink);
    }

    fn search_apps_files(&self, sink: &mut SearchSink<'_>) {
        if sink.allows(ContextSource::Apps)
            && let Some(a) = &self.apps
        {
            for x in &a.apps {
                let detail = if x.minutes_30d > 0 {
                    format!("{} · {} min in last 30d", x.category, x.minutes_30d)
                } else {
                    x.category.clone()
                };
                sink.check(
                    ContextSource::Apps,
                    &format!("{} {} {}", x.name, x.bundle_id, x.category),
                    &x.name,
                    &detail,
                    "",
                );
            }
        }
        if sink.allows(ContextSource::Files)
            && let Some(xs) = &self.files
        {
            for x in xs {
                let detail = if sink.activity() {
                    format!("{} {} {}", x.branch, x.detail, x.readme_excerpt)
                } else if x.readme_excerpt.is_empty() {
                    format!("{} in {} {}", x.kind, x.folder, x.detail)
                        .trim()
                        .to_owned()
                } else {
                    format!("{} in {} · {}", x.kind, x.folder, x.readme_excerpt)
                };
                sink.check(
                    ContextSource::Files,
                    &format!(
                        "{} {} {} {} {} {} {}",
                        x.name,
                        x.kind,
                        x.folder,
                        x.detail,
                        x.branch,
                        x.remote_url,
                        x.readme_excerpt
                    ),
                    &x.name,
                    &detail,
                    &x.modified_iso,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_sync_accepts_older_payloads_and_preserves_transfer_positions() {
        let mut request = serde_json::json!({"deviceId":"mac", "deviceName":"Mac"});
        let old: SyncDeviceContext = serde_json::from_value(request.clone()).unwrap();
        assert!(old.transfer.is_none() && old.base_hash.is_none() && old.scan_revision.is_none());
        let legacy = serde_json::to_value(old).unwrap();
        assert!(legacy.get("transfer").is_none() && legacy.get("baseHash").is_none());
        assert!(legacy.get("scanRevision").is_none());

        request["baseHash"] = serde_json::json!("accepted-server-hash");
        request["transfer"] = serde_json::json!({"id":"abc","index":0,"count":3});
        let first: SyncDeviceContext = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(first.base_hash.as_deref(), Some("accepted-server-hash"));
        let encoded = serde_json::to_value(first).unwrap();
        assert_eq!(encoded["baseHash"], request["baseHash"]);
        assert_eq!(encoded["transfer"], request["transfer"]);
        request["transfer"] = serde_json::json!({"id":"abc","count":3});
        assert!(serde_json::from_value::<SyncDeviceContext>(request).is_err());
    }

    #[test]
    fn mixed_note_slots_survive_filtering_without_promoting_a_later_row() {
        let row = NoteItem {
            title: "Print orders".into(),
            excerpt: "The risograph job requires copper paper.".into(),
            modified_iso: "2025-03-04T15:00:00Z".into(),
            ..Default::default()
        };
        let observed = "2025-03-04T15:00:01Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond();
        assert!(row.profile_excerpt(observed));
        assert!(!row.profile_excerpt(observed.saturating_sub(2_000)));
        for text in [
            "My password is unsafe.",
            "Morgan said: “Call me.”",
            "[src:note-002]",
        ] {
            assert!(
                !NoteItem {
                    excerpt: text.into(),
                    ..row.clone()
                }
                .profile_excerpt(observed)
            );
        }
        let mut rows = vec![NoteItem::default(); 249];
        rows.extend([row.clone(), row]);
        let sections = DeviceContextSections {
            notes: Some(rows),
            ..Default::default()
        };
        let mut slots = sections.note_slots();
        let (index, note) = slots.next().unwrap();
        assert_eq!(index, 249);
        assert!(NoteOrigin::attribution(note.origin).contains("origin and author unknown"));
        assert!(slots.next().is_none());
    }

    #[test]
    fn only_measured_apps_contribute_to_the_summary() {
        let mut sections = DeviceContextSections {
            apps: Some(AppsData {
                apps: vec![
                    AppUsageItem {
                        name: "Inbox".into(),
                        installed: true,
                        ..Default::default()
                    };
                    12
                ],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(sections.fallback_summary().is_empty());
        assert!(sections.only_app_inventory());
        sections.profile = Some(ProfileData::default());
        assert!(sections.only_app_inventory());
        sections.apps.as_mut().unwrap().apps.push(AppUsageItem {
            name: "Storyboard".into(),
            minutes_30d: 17,
            ..Default::default()
        });
        let summary = sections.fallback_summary();
        assert!(!sections.only_app_inventory());
        assert!(summary.contains("Storyboard") && summary.contains("17"));
        assert!(!summary.contains("Inbox") && !summary.contains("Primary"));
        assert_eq!(sections.search("Studio", "Inbox", None, 1).1, 12);
    }

    #[test]
    fn sources_summary_and_search_cover_sections() {
        for s in ContextSource::ALL {
            assert_eq!(
                (
                    ContextSource::parse(s.as_str()),
                    serde_json::from_str::<ContextSource>(&serde_json::to_string(&s).unwrap())
                        .unwrap()
                ),
                (Some(s), s)
            );
        }
        assert_eq!(ContextSource::parse("unknown"), None);
        let sections = DeviceContextSections {
            profile: Some(ProfileData {
                full_name: "Ada Lovelace".into(),
                job_title: "Principal Engineer".into(),
                organization: "Analytical Engine Lab".into(),
                timezone: "Europe/London".into(),
                languages: vec!["en-GB".into()],
                ..ProfileData::default()
            }),
            notes: Some(vec![NoteItem {
                origin: None,
                title: "Q4 Architecture Roadmap".into(),
                folder: "Work".into(),
                modified_iso: "2026-11-20T10:00:00Z".into(),
                excerpt: "Focus on CRDT sync performance and macOS onboarding.".into(),
            }]),
            apps: Some(AppsData {
                apps: vec![AppUsageItem {
                    name: "Xcode".into(),
                    bundle_id: "com.apple.dt.Xcode".into(),
                    category: "Engineering".into(),
                    minutes_30d: 420,
                    installed: true,
                }],
                ..AppsData::default()
            }),
            ..DeviceContextSections::default()
        };
        let summary = sections.fallback_summary();
        assert!(
            summary.contains("Ada Lovelace")
                && summary.contains("Principal Engineer at Analytical Engine Lab")
                && summary.contains("Xcode")
                && !summary.contains("Q4 Architecture Roadmap")
        );
        assert!(summary.contains("authors unknown"));
        let (hits, total) = sections.search("Ada's MacBook", "CRDT onboarding", None, 10);
        assert_eq!(
            (total, hits[0].source, hits[0].title.as_str()),
            (1, ContextSource::Notes, "Q4 Architecture Roadmap")
        );
    }
}
