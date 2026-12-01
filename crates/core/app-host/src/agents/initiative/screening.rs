//! Compact workspace change lines and low-threshold wake screening for the look-round.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_telling::{Importance, Reach};

pub const WAKE_QUESTION_ID: &str = "look_worth_waking";
pub const DEFAULT_MAX_LINES: usize = 24;
pub const DEFAULT_MAX_MATERIAL_CHARS: usize = 3_600;
pub const DEFAULT_NO_MAX: f32 = 0.25;
pub const DEFAULT_YES_MIN: f32 = 0.45;
pub const MAX_DROP_SUMMARY_LINES: usize = 5;
pub const DEFAULT_MAX_DROP_LOG_ENTRIES: usize = 128;

const MAX_FIELD_CHARS: usize = 48;
const MAX_ITEM_CHARS: usize = 80;
const MAX_VALUE_CHARS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeOrigin {
    OtherPerson,
    OwnerSelf,
    OwnAssistant,
    OtherAgent,
    Software,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeLine {
    pub who: String,
    pub verb: String,
    pub app: String,
    pub item: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub origin: ChangeOrigin,
    pub housekeeping: bool,
}

impl ChangeLine {
    #[must_use]
    pub fn new(
        who: impl Into<String>,
        verb: impl Into<String>,
        app: impl Into<String>,
        item: impl Into<String>,
        before: Option<String>,
        after: Option<String>,
    ) -> Self {
        Self {
            who: who.into(),
            verb: verb.into(),
            app: app.into(),
            item: item.into(),
            before,
            after,
            origin: ChangeOrigin::OtherPerson,
            housekeeping: false,
        }
    }

    #[must_use]
    pub const fn with_origin(mut self, origin: ChangeOrigin) -> Self {
        self.origin = origin;
        self
    }

    #[must_use]
    pub const fn with_housekeeping(mut self, housekeeping: bool) -> Self {
        self.housekeeping = housekeeping;
        self
    }

    #[must_use]
    pub const fn is_relevant_for_look(&self) -> bool {
        !self.housekeeping
            && !matches!(
                self.origin,
                ChangeOrigin::OwnerSelf | ChangeOrigin::OwnAssistant
            )
    }

    #[must_use]
    pub fn format_compact(&self) -> String {
        let who = compact_field(&self.who, MAX_FIELD_CHARS, "someone");
        let verb = compact_field(&self.verb, MAX_FIELD_CHARS, "changed");
        let app = compact_field(&self.app, MAX_FIELD_CHARS, "app");
        let item = compact_field(&self.item, MAX_ITEM_CHARS, "item");
        let clean = |v: &Option<String>| {
            v.as_deref()
                .map(|s| compact_optional(s, MAX_VALUE_CHARS))
                .filter(|s| !s.is_empty())
        };
        let mut line = format!("[{app}] {who} {verb} \"{item}\"");
        match (clean(&self.before), clean(&self.after)) {
            (Some(b), Some(a)) if b != a => {
                let _ = write!(line, " ({b} -> {a})");
            }
            (None, Some(a)) => {
                let _ = write!(line, " (-> {a})");
            }
            (Some(b), None) => {
                let _ = write!(line, " (was {b})");
            }
            _ => {}
        }
        line
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueTaskLine {
    pub title: String,
    pub overdue: bool,
}

impl DueTaskLine {
    #[must_use]
    pub fn format_compact(&self) -> String {
        let title = compact_field(&self.title, MAX_ITEM_CHARS, "untitled task");
        let status = if self.overdue { "overdue" } else { "due soon" };
        format!("[tasks] {status}: \"{title}\"")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BypassSignal {
    DueReminder { id: String, label: String },
    ScheduledEvent { id: String, name: String },
    WaitingQuestion { id: String, summary: String },
}

impl BypassSignal {
    #[must_use]
    pub fn allowed_during_quiet(&self, importance: &Importance) -> bool {
        match self {
            Self::ScheduledEvent { .. } => true,
            Self::DueReminder { .. } => importance.lets_through(Reach::Reminder),
            Self::WaitingQuestion { .. } => importance.lets_through(Reach::Question),
        }
    }
}

#[must_use]
pub fn partition_quiet_signals(
    signals: Vec<BypassSignal>,
    importance: &Importance,
) -> (Vec<BypassSignal>, Vec<BypassSignal>) {
    signals
        .into_iter()
        .partition(|s| s.allowed_during_quiet(importance))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookBatch {
    pub workspace: String,
    pub at_ms: i64,
    pub changes: Vec<ChangeLine>,
    pub incoming_mail_count: u64,
    pub mail_snippets: Vec<String>,
    pub due_tasks: Vec<DueTaskLine>,
    pub bypass_signals: Vec<BypassSignal>,
    pub active_context: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormattedChanges {
    pub lines: Vec<String>,
    pub included_changes: usize,
    pub omitted_changes: usize,
    pub material_text: String,
}

#[must_use]
pub fn format_look_material(
    batch: &LookBatch,
    max_lines: usize,
    max_chars: usize,
) -> FormattedChanges {
    let relevant: Vec<String> = batch
        .changes
        .iter()
        .filter(|c| c.is_relevant_for_look())
        .map(ChangeLine::format_compact)
        .collect();
    let (mut lines, mut text, mut included) = (Vec::new(), String::new(), 0usize);
    let body_budget = max_chars.saturating_sub(48);
    let push = |txt: &mut String, ls: &mut Vec<String>, line: String| {
        let extra = line
            .chars()
            .count()
            .saturating_add(usize::from(!txt.is_empty()));
        if txt.chars().count().saturating_add(extra) > body_budget {
            return false;
        }
        if !txt.is_empty() {
            txt.push('\n');
        }
        txt.push_str(&line);
        ls.push(line);
        true
    };
    for line in relevant.iter().take(max_lines) {
        if !push(&mut text, &mut lines, line.clone()) {
            break;
        }
        included = included.saturating_add(1);
    }
    let omitted = relevant.len().saturating_sub(included);
    if omitted > 0 {
        let note = format!("(+{omitted} more changes omitted)");
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&note);
        lines.push(note);
    }
    if batch.incoming_mail_count > 0 {
        let mail_line = if batch.mail_snippets.is_empty() {
            format!("[mail] {} new arrival(s)", batch.incoming_mail_count)
        } else {
            let preview = batch
                .mail_snippets
                .iter()
                .take(3)
                .map(|s| compact_field(s, MAX_ITEM_CHARS, "message"))
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "[mail] {} new arrival(s): {preview}",
                batch.incoming_mail_count
            )
        };
        let _ = push(&mut text, &mut lines, mail_line);
    }
    for task in batch.due_tasks.iter().take(5) {
        if !push(&mut text, &mut lines, task.format_compact()) {
            break;
        }
    }
    FormattedChanges {
        lines,
        included_changes: included,
        omitted_changes: omitted,
        material_text: text,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YesNoQuestion {
    pub id: String,
    pub question: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreeningRequest {
    pub material_text: String,
    pub state: BTreeMap<String, String>,
    pub question: YesNoQuestion,
    pub relevant_change_count: usize,
    pub summary_lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreCheck {
    Bypass(Vec<BypassSignal>),
    NothingNew,
    Screen(ScreeningRequest),
}

#[must_use]
pub fn prepare_screening(batch: &LookBatch) -> PreCheck {
    prepare_screening_with_limits(batch, DEFAULT_MAX_LINES, DEFAULT_MAX_MATERIAL_CHARS)
}

#[must_use]
pub fn prepare_screening_with_limits(
    batch: &LookBatch,
    max_lines: usize,
    max_chars: usize,
) -> PreCheck {
    if !batch.bypass_signals.is_empty() {
        return PreCheck::Bypass(batch.bypass_signals.clone());
    }
    let relevant_change_count = batch
        .changes
        .iter()
        .filter(|c| c.is_relevant_for_look())
        .count();
    if relevant_change_count == 0 && batch.incoming_mail_count == 0 && batch.due_tasks.is_empty() {
        return PreCheck::NothingNew;
    }
    let formatted = format_look_material(batch, max_lines, max_chars);
    let mut state = BTreeMap::new();
    if !batch.workspace.trim().is_empty() {
        state.insert(
            "workspace".into(),
            compact_field(&batch.workspace, 64, "workspace"),
        );
    }
    state.insert("change_count".into(), relevant_change_count.to_string());
    state.insert(
        "incoming_mail".into(),
        batch.incoming_mail_count.to_string(),
    );
    state.insert("due_tasks".into(), batch.due_tasks.len().to_string());
    if let Some(clean) = batch
        .active_context
        .as_deref()
        .map(|c| compact_optional(c, 240))
        .filter(|s| !s.is_empty())
    {
        state.insert("active_context".into(), clean);
    }
    PreCheck::Screen(ScreeningRequest {
        material_text: formatted.material_text,
        state,
        question: YesNoQuestion {
            id: WAKE_QUESTION_ID.to_owned(),
            question: "Could any of these workspace changes, arrivals, or due tasks need the assistant to act, prepare a draft, or tell the person? Answer yes when in doubt; answer no only when the activity is clearly routine noise.".to_owned(),
        },
        relevant_change_count,
        summary_lines: formatted.lines.into_iter().take(MAX_DROP_SUMMARY_LINES).collect(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnknownCause {
    MissingFacts,
    Abstained,
    OmittedByEndpoint,
    InvalidProbability,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScreeningOutcome {
    YesNo { probability: f32 },
    Unknown { cause: UnknownCause },
    Outage { detail: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WakePolicy {
    pub no_max: f32,
    pub yes_min: f32,
}

impl Default for WakePolicy {
    fn default() -> Self {
        Self {
            no_max: DEFAULT_NO_MAX,
            yes_min: DEFAULT_YES_MIN,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WakeReason {
    Bypass(Vec<BypassSignal>),
    ModelYes { probability: f32 },
    ModelUnsure { probability: f32 },
    FallbackUnknown { cause: UnknownCause },
    FallbackOutage { detail: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropEntry {
    pub at_ms: i64,
    pub workspace: String,
    pub probability: f32,
    pub threshold_no_max: f32,
    pub change_count: usize,
    pub incoming_mail: u64,
    pub due_tasks: usize,
    pub summary_lines: Vec<String>,
    pub reason: String,
    #[serde(default)]
    pub rule_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconsider_at_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WakeDecision {
    Wake { reason: WakeReason },
    Drop(DropEntry),
}

#[must_use]
pub fn evaluate_screened(
    batch: &LookBatch,
    request: &ScreeningRequest,
    policy: WakePolicy,
    outcome: Option<&ScreeningOutcome>,
) -> WakeDecision {
    if !batch.bypass_signals.is_empty() {
        return WakeDecision::Wake {
            reason: WakeReason::Bypass(batch.bypass_signals.clone()),
        };
    }
    match outcome {
        None => WakeDecision::Wake {
            reason: WakeReason::FallbackUnknown {
                cause: UnknownCause::OmittedByEndpoint,
            },
        },
        Some(ScreeningOutcome::Unknown { cause }) => WakeDecision::Wake {
            reason: WakeReason::FallbackUnknown { cause: *cause },
        },
        Some(ScreeningOutcome::Outage { detail }) => WakeDecision::Wake {
            reason: WakeReason::FallbackOutage {
                detail: detail.clone(),
            },
        },
        Some(ScreeningOutcome::YesNo { probability }) => {
            let p = *probability;
            if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                WakeDecision::Wake {
                    reason: WakeReason::FallbackUnknown {
                        cause: UnknownCause::InvalidProbability,
                    },
                }
            } else if p >= policy.yes_min {
                WakeDecision::Wake {
                    reason: WakeReason::ModelYes { probability: p },
                }
            } else if p <= policy.no_max {
                WakeDecision::Drop(DropEntry {
                    at_ms: batch.at_ms,
                    workspace: batch.workspace.clone(),
                    probability: p,
                    threshold_no_max: policy.no_max,
                    change_count: request.relevant_change_count,
                    incoming_mail: batch.incoming_mail_count,
                    due_tasks: batch.due_tasks.len(),
                    summary_lines: request.summary_lines.clone(),
                    reason: format!("below wake threshold ({p:.2} <= {:.2})", policy.no_max),
                    rule_revision: 0,
                    reconsider_at_ms: None,
                })
            } else {
                WakeDecision::Wake {
                    reason: WakeReason::ModelUnsure { probability: p },
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropLog {
    max_entries: usize,
    entries: VecDeque<DropEntry>,
}

impl Default for DropLog {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_MAX_DROP_LOG_ENTRIES)
    }
}

impl Serialize for DropLog {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.entries.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DropLog {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut entries = VecDeque::<DropEntry>::deserialize(deserializer)?;
        while entries.len() > DEFAULT_MAX_DROP_LOG_ENTRIES {
            entries.pop_front();
        }
        Ok(Self {
            max_entries: DEFAULT_MAX_DROP_LOG_ENTRIES,
            entries,
        })
    }
}

impl DropLog {
    #[must_use]
    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            entries: VecDeque::new(),
        }
    }

    pub fn push(&mut self, entry: DropEntry) {
        while self.entries.len() >= self.max_entries {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = &DropEntry> {
        self.entries.iter()
    }

    pub fn drain_since(&mut self, since_ms: i64) -> Vec<DropEntry> {
        let (drained, kept) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.at_ms >= since_ms);
        self.entries = kept;
        Vec::from(drained)
    }

    #[must_use]
    pub fn format_backstop_digest(&self, max_chars: usize) -> String {
        let mut out = String::new();
        for e in &self.entries {
            let line = format!(
                "- [{}] p={:.2}: {}",
                e.workspace,
                e.probability,
                e.summary_lines.first().map_or("no summary", String::as_str)
            );
            if out
                .chars()
                .count()
                .saturating_add(line.chars().count())
                .saturating_add(usize::from(!out.is_empty()))
                > max_chars
            {
                break;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&line);
        }
        out
    }

    #[cfg(test)]
    #[must_use]
    pub fn into_vec(self) -> Vec<DropEntry> {
        Vec::from(self.entries)
    }
}

fn compact_field(raw: &str, max_chars: usize, fallback: &str) -> String {
    let clean = compact_optional(raw, max_chars);
    if clean.is_empty() {
        fallback.to_owned()
    } else {
        clean
    }
}

fn compact_optional(raw: &str, max_chars: usize) -> String {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    tilo_actions::text::clip_chars_ellipsis(&normalized, max_chars)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(who: &str, verb: &str, item: &str) -> ChangeLine {
        ChangeLine::new(
            who,
            verb,
            "so.tilo.tasks",
            item,
            Some("open".into()),
            Some("blocked".into()),
        )
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated screening filter and budget unit test"
    )]
    fn screening_filters_budgets_bypasses_thresholds_fail_open_and_evicts_drop_log() {
        let ignored = LookBatch {
            workspace: "acme".into(),
            at_ms: 1_000,
            changes: vec![
                sample("Owner", "edit", "My draft").with_origin(ChangeOrigin::OwnerSelf),
                sample("Assistant", "comment", "Own note").with_origin(ChangeOrigin::OwnAssistant),
                sample("Alice", "mark-read", "Thread").with_housekeeping(true),
            ],
            ..LookBatch::default()
        };
        assert_eq!(prepare_screening(&ignored), PreCheck::NothingNew);

        let large = LookBatch {
            workspace: "acme".into(),
            at_ms: 2_000,
            changes: (0..80)
                .map(|i| {
                    sample(
                        "Teammate",
                        "update-cell",
                        &format!("Quarterly revenue forecast row #{i} with detailed commentary"),
                    )
                })
                .collect(),
            ..LookBatch::default()
        };
        let fmt = format_look_material(&large, DEFAULT_MAX_LINES, DEFAULT_MAX_MATERIAL_CHARS);
        assert!(
            fmt.material_text.chars().count() <= DEFAULT_MAX_MATERIAL_CHARS
                && fmt.included_changes <= DEFAULT_MAX_LINES
        );
        assert_eq!(fmt.included_changes.saturating_add(fmt.omitted_changes), 80);
        assert!(fmt.material_text.contains("more changes omitted"));

        let bypass = LookBatch {
            workspace: "personal".into(),
            at_ms: 3_000,
            bypass_signals: vec![
                BypassSignal::DueReminder {
                    id: "rem-1".into(),
                    label: "Call".into(),
                },
                BypassSignal::ScheduledEvent {
                    id: "evt-1".into(),
                    name: "Brief".into(),
                },
                BypassSignal::WaitingQuestion {
                    id: "q-1".into(),
                    summary: "Approve?".into(),
                },
            ],
            ..LookBatch::default()
        };
        assert!(matches!(prepare_screening(&bypass), PreCheck::Bypass(ref s) if s.len() == 3));
        let dummy = ScreeningRequest {
            material_text: String::new(),
            state: BTreeMap::new(),
            question: YesNoQuestion {
                id: WAKE_QUESTION_ID.into(),
                question: String::new(),
            },
            relevant_change_count: 0,
            summary_lines: Vec::new(),
        };
        for o in [
            ScreeningOutcome::YesNo { probability: 0.01 },
            ScreeningOutcome::Outage {
                detail: "down".into(),
            },
        ] {
            assert!(matches!(
                evaluate_screened(&bypass, &dummy, WakePolicy::default(), Some(&o)),
                WakeDecision::Wake { reason: WakeReason::Bypass(ref s) } if s.len() == 3
            ));
        }

        let batch = LookBatch {
            workspace: "acme".into(),
            at_ms: 6_000,
            changes: vec![sample("Sam", "comment", "Incident doc")],
            ..LookBatch::default()
        };
        let PreCheck::Screen(req) = prepare_screening(&batch) else {
            panic!()
        };
        let pol = WakePolicy::default();
        assert!(matches!(
            evaluate_screened(&batch, &req, pol, Some(&ScreeningOutcome::YesNo { probability: 0.12 })),
            WakeDecision::Drop(ref e) if e.workspace == "acme" && e.change_count == 1
        ));
        assert!(matches!(
            evaluate_screened(
                &batch,
                &req,
                pol,
                Some(&ScreeningOutcome::YesNo { probability: 0.35 })
            ),
            WakeDecision::Wake {
                reason: WakeReason::ModelUnsure { .. }
            }
        ));
        assert!(matches!(
            evaluate_screened(
                &batch,
                &req,
                pol,
                Some(&ScreeningOutcome::YesNo { probability: 0.50 })
            ),
            WakeDecision::Wake {
                reason: WakeReason::ModelYes { .. }
            }
        ));
        assert!(matches!(
            evaluate_screened(&batch, &req, pol, None),
            WakeDecision::Wake {
                reason: WakeReason::FallbackUnknown {
                    cause: UnknownCause::OmittedByEndpoint
                }
            }
        ));
        assert!(matches!(
            evaluate_screened(
                &batch,
                &req,
                pol,
                Some(&ScreeningOutcome::Unknown {
                    cause: UnknownCause::Abstained
                })
            ),
            WakeDecision::Wake {
                reason: WakeReason::FallbackUnknown {
                    cause: UnknownCause::Abstained
                }
            }
        ));
        assert!(matches!(
            evaluate_screened(
                &batch,
                &req,
                pol,
                Some(&ScreeningOutcome::Outage {
                    detail: "timeout".into()
                })
            ),
            WakeDecision::Wake {
                reason: WakeReason::FallbackOutage { .. }
            }
        ));
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.1, 1.2] {
            assert!(matches!(
                evaluate_screened(
                    &batch,
                    &req,
                    pol,
                    Some(&ScreeningOutcome::YesNo { probability: bad })
                ),
                WakeDecision::Wake {
                    reason: WakeReason::FallbackUnknown {
                        cause: UnknownCause::InvalidProbability
                    }
                }
            ));
        }

        let mut log = DropLog::with_capacity(2);
        for (i, at_ms) in [(1, 100), (2, 200), (3, 300)] {
            log.push(DropEntry {
                at_ms,
                workspace: format!("ws-{i}"),
                probability: 0.08,
                threshold_no_max: DEFAULT_NO_MAX,
                change_count: i,
                incoming_mail: 0,
                due_tasks: 0,
                summary_lines: vec![format!("Doc {i}")],
                reason: "low".into(),
                rule_revision: 0,
                reconsider_at_ms: None,
            });
        }
        assert_eq!(
            log.into_vec()
                .iter()
                .map(|e| e.workspace.as_str())
                .collect::<Vec<_>>(),
            ["ws-2", "ws-3"]
        );
    }
}
