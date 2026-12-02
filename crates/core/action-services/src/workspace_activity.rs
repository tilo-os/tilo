//! Where the workspace's activity is served: the provider its calls name, the resource its
//! actions are of, and the application its calls are admitted under. Its feed/session records are
//! declared where the session answers them (`tilo_session_core::desktop::activity::vocabulary`),
//! which names the same provider and application (`tilo_app_id::apps::ACTIVITY`); additive
//! explain/ambient/attention/undo outcome types shared across crates live here too.

use serde::{Deserialize, Serialize};
use tilo_actions::api::ActionAddress;
use tilo_actions::remote::RemoteActionTarget;
use tilo_actions::remote::person_telling::Told;

/// The provider the session serves workspace activity under.
pub use tilo_actions::remote::WORKSPACE_ACTIVITY_PROVIDER as PROVIDER;
/// The application whose window shows it, and whose grants reach it.
pub use tilo_app_id::apps::ACTIVITY as APP_ID;
/// The resource workspace activity actions act on.
pub const RESOURCE: &str = "workspace.activity";
/// Decision provenance for recent notices and rules, given an [`ExplainQuery`]; answers [`Explain`].
pub const EXPLAIN: &str = "explain";
/// Shared workspace activity without personal facts; answers [`Ambient`].
pub const AMBIENT: &str = "ambient";

/// The target of action `action` of [`RESOURCE`].
#[must_use]
pub fn target(action: &str) -> RemoteActionTarget {
    RemoteActionTarget {
        provider: PROVIDER.to_owned(),
        address: ActionAddress::new(RESOURCE, action),
    }
}

/// Who an author is to the person reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Relation {
    /// The reader themselves.
    Reader,
    /// Another person.
    #[default]
    Person,
    /// Software acting for someone: an agent, a Shortcut, an app.
    Software,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClosureState {
    #[default]
    Clear,
    AttentionNeeded,
    UncertainDegradedSources,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceHealth {
    pub source: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok_ms: Option<u64>,
    #[serde(default)]
    pub stale: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttentionSummary {
    pub state: ClosureState,
    #[serde(default)]
    pub attention_count: usize,
    #[serde(default)]
    pub degraded_sources: Vec<String>,
    #[serde(default)]
    pub sources: Vec<SourceHealth>,
    #[serde(default)]
    pub waiting_questions: Vec<serde_json::Value>,
    #[serde(default)]
    pub waits: Vec<Told>,
    #[serde(default)]
    pub came_in: Vec<Told>,
    #[serde(default)]
    pub did_alone: Vec<Told>,
    #[serde(default)]
    pub tasks_needing_you: Vec<serde_json::Value>,
    #[serde(default)]
    pub tasks_ready_for_review: Vec<serde_json::Value>,
    #[serde(default)]
    pub tasks_stopped: Vec<serde_json::Value>,
    #[serde(default)]
    pub held_drops: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExplainQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_personal: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Explain {
    pub workspace: String,
    #[serde(default)]
    pub rule_revision: u64,
    #[serde(default)]
    pub in_quiet_window: bool,
    #[serde(default)]
    pub workspace_skills: Vec<String>,
    #[serde(default)]
    pub recent_notices: Vec<Told>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_drops: Option<Vec<serde_json::Value>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ambient {
    pub workspace: String,
    #[serde(default)]
    pub active_members: usize,
    #[serde(default)]
    pub tasks_working: usize,
    #[serde(default)]
    pub tasks_waiting: usize,
    #[serde(default)]
    pub tasks_ready_for_review: usize,
    #[serde(default)]
    pub tasks_needing_input: usize,
    #[serde(default)]
    pub tasks_stopped: usize,
    #[serde(default)]
    pub workspace_skills: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConcurrentEditGuard {
    SafeToUndo,
    PreserveConcurrentEdit,
}

#[must_use]
pub fn guard_concurrent_human_edit(overlapping_authors: &[Relation]) -> ConcurrentEditGuard {
    if overlapping_authors
        .iter()
        .any(|r| matches!(r, Relation::Reader | Relation::Person))
    {
        ConcurrentEditGuard::PreserveConcurrentEdit
    } else {
        ConcurrentEditGuard::SafeToUndo
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoEffectState {
    UndoneLocally,
    PreservedConcurrentEdit,
    AlreadyDelivered,
    Unconfirmed,
    NotReached,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoEffect {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invocation_id: Option<String>,
    pub state: UndoEffectState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl UndoEffect {
    fn of(label: impl Into<String>, state: UndoEffectState, detail: Option<String>) -> Self {
        Self {
            label: label.into(),
            app_id: None,
            resource: None,
            invocation_id: None,
            state,
            detail,
        }
    }

    #[must_use]
    pub fn undone_locally(label: impl Into<String>) -> Self {
        Self::of(label, UndoEffectState::UndoneLocally, None)
    }

    #[must_use]
    pub fn preserved_concurrent_edit(label: impl Into<String>, detail: Option<String>) -> Self {
        Self::of(label, UndoEffectState::PreservedConcurrentEdit, detail)
    }

    #[must_use]
    pub fn already_delivered(label: impl Into<String>, detail: Option<String>) -> Self {
        Self::of(label, UndoEffectState::AlreadyDelivered, detail)
    }

    #[must_use]
    pub fn unconfirmed(label: impl Into<String>, detail: Option<String>) -> Self {
        Self::of(label, UndoEffectState::Unconfirmed, detail)
    }

    #[must_use]
    pub fn not_reached(label: impl Into<String>, detail: Option<String>) -> Self {
        Self::of(label, UndoEffectState::NotReached, detail)
    }

    #[must_use]
    pub fn from_local_undo_attempt(
        label: impl Into<String>,
        overlapping_authors: &[Relation],
        detail: Option<String>,
    ) -> Self {
        match guard_concurrent_human_edit(overlapping_authors) {
            ConcurrentEditGuard::SafeToUndo => Self::undone_locally(label),
            ConcurrentEditGuard::PreserveConcurrentEdit => {
                Self::preserved_concurrent_edit(label, detail)
            }
        }
    }

    #[must_use]
    pub fn from_lost_receipt(
        label: impl Into<String>,
        contract: &tilo_actions::ActionContract,
    ) -> Self {
        let msg = if contract.is_uncertain_one_time_external() {
            "provider receipt lost; reconcile before retrying"
        } else if contract.requires_reconciliation_on_receipt_loss() {
            "receipt lost; reconcile state before retrying"
        } else {
            "receipt lost; status unconfirmed"
        };
        Self::unconfirmed(label, Some(msg.to_owned()))
    }

    #[must_use]
    pub fn with_resource(mut self, app_id: impl Into<String>, resource: impl Into<String>) -> Self {
        self.app_id = Some(app_id.into());
        self.resource = Some(resource.into());
        self
    }

    #[must_use]
    pub fn with_invocation_id(mut self, invocation_id: impl Into<String>) -> Self {
        self.invocation_id = Some(invocation_id.into());
        self
    }

    #[must_use]
    pub const fn is_undone(&self) -> bool {
        matches!(self.state, UndoEffectState::UndoneLocally)
    }

    #[must_use]
    pub const fn is_already_delivered(&self) -> bool {
        matches!(self.state, UndoEffectState::AlreadyDelivered)
    }

    #[must_use]
    pub const fn is_unconfirmed(&self) -> bool {
        matches!(self.state, UndoEffectState::Unconfirmed)
    }

    #[must_use]
    pub const fn preserved_concurrent_edit_flag(&self) -> bool {
        matches!(self.state, UndoEffectState::PreservedConcurrentEdit)
    }

    #[must_use]
    pub fn phrase(&self) -> String {
        let label = self.label.trim().trim_end_matches('.');
        let detail = self
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        match self.state {
            UndoEffectState::UndoneLocally => format!("{label} undone."),
            UndoEffectState::PreservedConcurrentEdit => detail.map_or_else(
                || format!("{label} kept (concurrent edit preserved)."),
                |r| format!("{label} kept ({r})."),
            ),
            UndoEffectState::AlreadyDelivered => format!("{label} already delivered."),
            UndoEffectState::Unconfirmed => format!("{label} unconfirmed."),
            UndoEffectState::NotReached => detail.map_or_else(
                || format!("{label} not reached."),
                |r| format!("{label} not reached ({r})."),
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoOutcomeKind {
    NothingToUndo,
    Complete,
    Partial,
    NoneUndone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UndoSessionOutcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub effects: Vec<UndoEffect>,
}

impl UndoSessionOutcome {
    #[must_use]
    pub fn new(effects: Vec<UndoEffect>) -> Self {
        Self {
            session_id: None,
            effects,
        }
    }

    #[must_use]
    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    fn count_state(&self, state: UndoEffectState) -> usize {
        self.effects.iter().filter(|e| e.state == state).count()
    }

    #[must_use]
    pub fn kind(&self) -> UndoOutcomeKind {
        if self.effects.is_empty() {
            return UndoOutcomeKind::NothingToUndo;
        }
        let undone = self.undone_count();
        if undone == self.effects.len() {
            UndoOutcomeKind::Complete
        } else if undone > 0 {
            UndoOutcomeKind::Partial
        } else {
            UndoOutcomeKind::NoneUndone
        }
    }

    #[must_use]
    pub fn undone_count(&self) -> usize {
        self.count_state(UndoEffectState::UndoneLocally)
    }

    #[must_use]
    pub fn already_delivered_count(&self) -> usize {
        self.count_state(UndoEffectState::AlreadyDelivered)
    }

    #[must_use]
    pub fn unconfirmed_count(&self) -> usize {
        self.count_state(UndoEffectState::Unconfirmed)
    }

    #[must_use]
    pub fn preserved_concurrent_edit_count(&self) -> usize {
        self.count_state(UndoEffectState::PreservedConcurrentEdit)
    }

    #[must_use]
    pub fn not_reached_count(&self) -> usize {
        self.count_state(UndoEffectState::NotReached)
    }

    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.kind() == UndoOutcomeKind::Complete
    }

    #[must_use]
    pub fn has_already_delivered(&self) -> bool {
        self.already_delivered_count() > 0
    }

    #[must_use]
    pub fn has_unconfirmed(&self) -> bool {
        self.unconfirmed_count() > 0
    }

    #[must_use]
    pub fn has_preserved_concurrent_edits(&self) -> bool {
        self.preserved_concurrent_edit_count() > 0
    }

    #[must_use]
    pub fn summary(&self) -> String {
        self.effects
            .iter()
            .map(UndoEffect::phrase)
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[must_use]
    pub fn unreverted_phrases(&self) -> Vec<String> {
        self.effects
            .iter()
            .filter(|e| !e.is_undone())
            .map(UndoEffect::phrase)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    #[test]
    fn undo_session_outcome_and_explain_contracts_round_trip() {
        assert_eq!(target(EXPLAIN).provider, PROVIDER);
        assert_eq!(
            target(AMBIENT).address,
            ActionAddress::new(RESOURCE, AMBIENT)
        );
        assert_eq!(
            guard_concurrent_human_edit(&[Relation::Software]),
            ConcurrentEditGuard::SafeToUndo
        );
        assert_eq!(
            guard_concurrent_human_edit(&[Relation::Software, Relation::Person]),
            ConcurrentEditGuard::PreserveConcurrentEdit
        );

        let effect_contract =
            tilo_actions::ActionContract::for_operation(tilo_actions::OperationKind::Effect);
        let outcome = UndoSessionOutcome::new(vec![
            UndoEffect::from_local_undo_attempt("Draft", &[Relation::Software], None),
            UndoEffect::from_local_undo_attempt(
                "Spec",
                &[Relation::Reader],
                Some("edited by Ada".into()),
            ),
            UndoEffect::already_delivered("Email", None),
            UndoEffect::from_lost_receipt("Webhook", &effect_contract),
        ])
        .with_session_id("sess-1");

        assert_eq!(outcome.kind(), UndoOutcomeKind::Partial);
        assert_eq!(outcome.undone_count(), 1);
        assert!(outcome.has_already_delivered());
        assert!(outcome.has_unconfirmed());
        assert!(outcome.has_preserved_concurrent_edits());
        assert_eq!(outcome.unreverted_phrases().len(), 3);
        let encoded = serde_json::to_value(&outcome).unwrap();
        assert_eq!(
            serde_json::from_value::<UndoSessionOutcome>(encoded).unwrap(),
            outcome
        );
    }
}
