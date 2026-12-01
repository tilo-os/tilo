//! Server-side `tilo.activity / workspace.activity` (`summary`, `explain`, and `ambient`).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_action_services::workspace_activity::{
    self, Ambient, AttentionSummary, ClosureState, Explain, ExplainQuery, SourceHealth,
};
use tilo_actions::remote::person_day::DayTime;
use tilo_actions::remote::person_telling::Told;
use tilo_actions::remote::{ActionCallError, Caller, InvokeRequest};
use tilo_lock::RwLockRecover as _;
use tilo_server_protocol::WorkspaceId;

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_settings::answer;

/// Action name for reading a workspace activity summary.
pub const SUMMARY: &str = "summary";

const DEFAULT_EXPLAIN_LIMIT: usize = 10;
const MAX_EXPLAIN_LIMIT: usize = 30;

/// Wire payload answered by `tilo.activity / workspace.activity#summary`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub workspace: String,
    #[serde(default)]
    pub away: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attention: Option<AttentionSummary>,
}

#[derive(Clone, Debug, Default)]
pub struct ActivityWorkspaceSnapshot {
    pub tasks_needing_you: Vec<Value>,
    pub tasks_ready_for_review: Vec<Value>,
    pub tasks_stopped: Vec<Value>,
    pub tasks_working: usize,
    pub tasks_waiting: usize,
    pub workspace_skills: Vec<String>,
    pub task_read_error: Option<String>,
}

pub trait ActivitySources: Send + Sync {
    fn held_drops(&self, workspace: &str, person_hex: &str) -> Vec<Value>;
    fn source_health(&self, workspace: &str, person_hex: &str) -> Vec<SourceHealth>;
    fn workspace_snapshot<'a>(
        &'a self,
        workspace: &'a str,
    ) -> Pin<Box<dyn Future<Output = ActivityWorkspaceSnapshot> + Send + 'a>>;
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SummaryArgs {
    #[serde(alias = "left_at_ms")]
    left_at_ms: Option<u64>,
    #[serde(alias = "back_at_ms")]
    back_at_ms: Option<u64>,
}

fn is_degraded_source(e: &SourceHealth) -> bool {
    e.stale
        || matches!(
            e.status.trim().to_ascii_lowercase().as_str(),
            "stale" | "unreachable" | "backlogged" | "degraded" | "error"
        )
}

#[must_use]
pub fn derive_closure(attention_count: usize, sources: &[SourceHealth]) -> ClosureState {
    if attention_count > 0 {
        ClosureState::AttentionNeeded
    } else if sources.iter().any(is_degraded_source) {
        ClosureState::UncertainDegradedSources
    } else {
        ClosureState::Clear
    }
}

impl PersonServices {
    pub fn set_activity_sources(&self, sources: Arc<dyn ActivitySources>) {
        *self.inner.activity_sources.write_recover() = Some(sources);
    }

    #[must_use]
    pub fn activity_sources(&self) -> Option<Arc<dyn ActivitySources>> {
        self.inner.activity_sources.read_recover().clone()
    }

    pub(crate) async fn activity_invoke(
        &self,
        workspace_id: Option<WorkspaceId>,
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
                (workspace_activity::PROVIDER, workspace_activity::RESOURCE),
                |_, a| {
                    matches!(
                        a,
                        SUMMARY | workspace_activity::EXPLAIN | workspace_activity::AMBIENT
                    )
                },
            )
            .await?;
        match request.target.address.action.as_str() {
            SUMMARY => self.activity_summary(&resolved.caller, request).await,
            workspace_activity::EXPLAIN => self.activity_explain(&resolved.caller, request).await,
            workspace_activity::AMBIENT => self.activity_ambient(resolved.caller.workspace()).await,
            _ => Err(ActionCallError::UnknownAction),
        }
    }

    async fn activity_summary(
        &self,
        asking: &PersonCaller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let args: SummaryArgs = argument_or_default(request, "activity summary arguments")?;
        let (person, workspace, person_hex) = (
            asking.person(),
            asking.workspace(),
            hex::encode(asking.person()),
        );
        if asking.is_person() && args.left_at_ms.is_none() && args.back_at_ms.is_none() {
            self.note_person_looked(person);
        }
        let stretch = self.since_left_for_activity(person, args.left_at_ms, args.back_at_ms);
        let waiting_questions: Vec<Value> = if asking.is_person() {
            self.waiting_for(person)
                .questions
                .into_iter()
                .map(|q| {
                    serde_json::to_value(q).map_err(|e| ActionCallError::Refused {
                        reason: e.to_string(),
                    })
                })
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        let all_told = self.told_after_wire(person, 0).told;
        let (waiting_notices, away) = (
            all_told.iter().filter(|i| i.waits()).count(),
            stretch.left_at_ms.is_some(),
        );
        let (waits, came_in, did_alone, back_at_ms) = if away {
            (
                stretch.waits,
                stretch.came_in,
                stretch.did_alone,
                stretch.back_at_ms,
            )
        } else {
            (
                all_told.into_iter().filter(Told::waits).collect(),
                Vec::new(),
                Vec::new(),
                None,
            )
        };
        let (held_drops, mut source_health, snap) = match self.activity_sources() {
            Some(s) => (
                s.held_drops(workspace, &person_hex).len(),
                s.source_health(workspace, &person_hex),
                s.workspace_snapshot(workspace).await,
            ),
            None => (0, Vec::new(), ActivityWorkspaceSnapshot::default()),
        };
        if let Some(error) = snap.task_read_error {
            source_health.push(SourceHealth {
                source: "workspace.tasks".to_owned(),
                status: "unreachable".to_owned(),
                detail: Some(error),
                last_ok_ms: None,
                stale: true,
            });
        }
        let attention_count = waiting_questions
            .len()
            .saturating_add(waiting_notices)
            .saturating_add(snap.tasks_needing_you.len())
            .saturating_add(snap.tasks_ready_for_review.len())
            .saturating_add(snap.tasks_stopped.len());
        let degraded_sources = source_health
            .iter()
            .filter(|e| is_degraded_source(e))
            .map(|e| match e.detail.as_deref().map(str::trim) {
                Some(d) if !d.is_empty() => format!("{}: {d}", e.source),
                _ => format!("{}: {}", e.source, e.status),
            })
            .collect();
        answer(&Ok::<_, String>(Summary {
            workspace: workspace.to_owned(),
            away,
            back_at_ms,
            attention: Some(AttentionSummary {
                state: derive_closure(attention_count, &source_health),
                attention_count,
                degraded_sources,
                sources: source_health,
                waiting_questions,
                waits,
                came_in,
                did_alone,
                tasks_needing_you: snap.tasks_needing_you,
                tasks_ready_for_review: snap.tasks_ready_for_review,
                tasks_stopped: snap.tasks_stopped,
                held_drops,
            }),
        }))
    }

    async fn activity_explain(
        &self,
        asking: &PersonCaller,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let query: ExplainQuery = argument_or_default(request, "activity explain query")?;
        let limit = query
            .limit
            .unwrap_or(DEFAULT_EXPLAIN_LIMIT)
            .clamp(1, MAX_EXPLAIN_LIMIT);
        let include_personal = query.include_personal == Some(true);
        let (person, workspace, person_hex) = (
            asking.person(),
            asking.workspace(),
            hex::encode(asking.person()),
        );
        let importance = self.importance_of(person);
        let (day, zone) = self.person_day_and_zone_in(person, Some(workspace));
        let in_quiet_window = day.has_schedule()
            && day.time_at_in(tilo_clock::unix_now_ms_i64(), &zone) == DayTime::Quiet;
        let recent_notices = self
            .told_after_wire(person, 0)
            .told
            .into_iter()
            .rev()
            .filter(|i| i.about.as_ref().is_none_or(|a| a.workspace == workspace))
            .take(limit)
            .collect();
        let (workspace_skills, held_drops) = match self.activity_sources() {
            Some(s) => (
                s.workspace_snapshot(workspace).await.workspace_skills,
                include_personal.then(|| s.held_drops(workspace, &person_hex)),
            ),
            None => (Vec::new(), include_personal.then(Vec::new)),
        };
        answer(&Ok::<_, String>(Explain {
            workspace: workspace.to_owned(),
            rule_revision: importance.revision,
            in_quiet_window,
            workspace_skills,
            recent_notices,
            held_drops,
        }))
    }

    async fn activity_ambient(&self, workspace: &str) -> Result<Value, ActionCallError> {
        let active_members = self.membership(workspace).await.map_or(0, |(_, p)| {
            p.values().filter(|m| !m.removed && !m.banned).count()
        });
        let snap = match self.activity_sources() {
            Some(s) => s.workspace_snapshot(workspace).await,
            None => ActivityWorkspaceSnapshot::default(),
        };
        answer(&Ok::<_, String>(Ambient {
            workspace: workspace.to_owned(),
            active_members,
            tasks_working: snap.tasks_working,
            tasks_waiting: snap.tasks_waiting,
            tasks_ready_for_review: snap.tasks_ready_for_review.len(),
            tasks_needing_input: snap.tasks_needing_you.len(),
            tasks_stopped: snap.tasks_stopped.len(),
            workspace_skills: snap.workspace_skills,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(source: &str, status: &str, stale: bool, detail: Option<&str>) -> SourceHealth {
        SourceHealth {
            source: source.into(),
            status: status.into(),
            detail: detail.map(str::to_owned),
            last_ok_ms: Some(1_000),
            stale,
        }
    }

    #[test]
    fn derive_closure_never_gives_false_green_on_degraded_sources() {
        let fresh = health("mail", "fresh", false, None);
        let stale = health("mail", "stale", true, Some("overdue 5m"));
        let unreach = health("cal", "unreachable", false, Some("timeout"));
        assert_eq!(derive_closure(0, &[]), ClosureState::Clear);
        assert_eq!(
            derive_closure(0, std::slice::from_ref(&fresh)),
            ClosureState::Clear
        );
        assert_eq!(
            derive_closure(0, &[fresh.clone(), stale]),
            ClosureState::UncertainDegradedSources
        );
        assert_eq!(
            derive_closure(0, std::slice::from_ref(&unreach)),
            ClosureState::UncertainDegradedSources
        );
        assert_eq!(
            derive_closure(2, &[fresh, unreach]),
            ClosureState::AttentionNeeded
        );
    }
}
