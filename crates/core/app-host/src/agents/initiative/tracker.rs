//! Workspace task-tracker integration for filing, reconciling, giving, and cancelling proposed
//! tasks against tilolang `so.tilo.tasks`.

use collab_types::DocumentRoute;
use serde_json::{Map, Value, json};
use tilo_actions::MemberId;
use tilo_actions::remote::Caller;
use tilo_actions::remote::person_initiative::ProposedTask;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::agent_shortcuts::TASKS;
use tilo_workspace_service::workspaces::Workspaces;

use super::proposals::InTracker;
use crate::agents::{EngineActions, WorkspaceActionProvider, invoke_named};

const TASK_KIND: &str = "tl.so.tilo.tasks.Task";

pub(super) struct Filed {
    pub(super) address: String,
    pub(super) title: String,
    pub(super) number: Option<u64>,
    pub(super) created_ms: i64,
    pub(super) assignee: Option<String>,
    pub(super) given: bool,
    pub(super) stands: InTracker,
    pub(super) due_ms: Option<i64>,
    pub(super) closed: bool,
}

fn scalar_text(indexed: &collab_types::store::Indexed, field: &str) -> String {
    indexed
        .scalar(field)
        .as_text()
        .map(str::to_owned)
        .unwrap_or_default()
}

fn scalar_int(indexed: &collab_types::store::Indexed, field: &str) -> Option<i64> {
    match indexed.scalar(field) {
        collab_types::store::Value::Int(n) => Some(n),
        _ => None,
    }
}

fn stands_of(status: &str, given: bool) -> (InTracker, bool) {
    match status.trim().to_ascii_lowercase().as_str() {
        "cancelled" | "canceled" => (InTracker::Dropped, true),
        "done" | "completed" => (InTracker::Given, true),
        "in_progress" | "in-progress" | "in progress" | "in_review" | "in-review" | "in review" => {
            (InTracker::Given, false)
        }
        _ if given => (InTracker::Given, false),
        _ => (InTracker::Waits, false),
    }
}

/// Read open and tracked tasks from the workspace's resource store index (zero-model).
pub(super) async fn issues(workspaces: &Workspaces, workspace: &str) -> Result<Vec<Filed>, String> {
    let query = collab_types::store::Query::of(TASK_KIND, 500);
    let found = match workspaces.store_found(workspace, query).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%workspace, %error, "tasks store query unavailable for initiative");
            return Ok(Vec::new());
        }
    };
    let mut out = Vec::with_capacity(found.len());
    for (address, item) in found {
        let title = scalar_text(&item, "title");
        let status = scalar_text(&item, "status");
        let assignee = {
            let raw = scalar_text(&item, "assignee");
            (!raw.trim().is_empty()).then_some(raw)
        };
        let assigned_ms = scalar_int(&item, "assigned_ms").unwrap_or(0);
        let assigned_by = scalar_text(&item, "assigned_by");
        let given =
            assigned_ms > 0 && !assigned_by.trim().is_empty() && !assigned_by.starts_with("agent:");
        let (stands, closed) = stands_of(&status, given);
        let number = scalar_int(&item, "number").and_then(|n| u64::try_from(n).ok());
        let created_ms = scalar_int(&item, "created_ms").unwrap_or(0);
        let due_ms = scalar_int(&item, "due_ms");
        out.push(Filed {
            address,
            title,
            number,
            created_ms,
            assignee,
            given,
            stands,
            due_ms,
            closed,
        });
    }
    Ok(out)
}

pub(super) fn in_tracker(issues: &[Filed], address: &str) -> InTracker {
    issues
        .iter()
        .find(|f| f.address == address)
        .map_or(InTracker::Dropped, |f| f.stands)
}

pub(super) struct Tracker {
    pub workspaces: Workspaces,
    pub actions: EngineActions,
    pub workspace_id: WorkspaceId,
    pub workspace: String,
    pub caller: Caller,
}

impl Tracker {
    fn service(&self) -> WorkspaceActionProvider {
        WorkspaceActionProvider::new(self.actions.clone(), self.workspace_id)
    }

    fn route(&self) -> DocumentRoute {
        DocumentRoute {
            app_id: TASKS.to_owned(),
            cluster_id: self.workspace.clone(),
            document: String::new(),
        }
    }

    async fn filed(&self, address: &str) -> Result<Filed, String> {
        issues(&self.workspaces, &self.workspace)
            .await?
            .into_iter()
            .find(|f| f.address == address)
            .ok_or_else(|| "the task is no longer in the tracker".into())
    }

    pub(super) async fn file(
        &self,
        assistant: &str,
        owner_hex: &str,
        title: &str,
        why: &str,
    ) -> Result<ProposedTask, String> {
        let assignee = MemberId::agent(assistant, owner_hex).to_string();
        let mut args = Map::new();
        args.insert("title".into(), json!(title));
        args.insert("description".into(), json!(why));
        args.insert("assignee".into(), json!(assignee));
        let made = invoke_named(
            &self.service(),
            &self.caller,
            &self.route(),
            TASKS,
            "create",
            args,
        )
        .await?;
        if let Some(id) = made
            .get("resources")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|first| {
                first
                    .as_str()
                    .or_else(|| first.get("id").and_then(Value::as_str))
            })
        {
            return Ok(ProposedTask {
                issue: id.to_owned(),
                number: None,
            });
        }
        issues(&self.workspaces, &self.workspace)
            .await?
            .into_iter()
            .filter(|f| f.title == title && !f.given)
            .max_by_key(|f| f.created_ms)
            .map(|f| ProposedTask {
                issue: f.address,
                number: f.number,
            })
            .ok_or_else(|| "the tracker does not show the task it was asked for".into())
    }

    pub(super) async fn give(&self, address: &str) -> Result<(), String> {
        let filed = self.filed(address).await?;
        let assignee = filed
            .assignee
            .clone()
            .ok_or_else(|| "the task is no longer the assistant's in the tracker".to_owned())?;
        let mut given = Map::new();
        given.insert("assignee".into(), json!(assignee));
        invoke_named(
            &self.service(),
            &self.caller,
            &self.route(),
            &filed.address,
            "assign",
            given,
        )
        .await
        .map(drop)
    }

    pub(super) async fn cancel(&self, address: &str) -> Result<(), String> {
        let filed = self.filed(address).await?;
        let mut cancelled = Map::new();
        cancelled.insert("status".into(), json!("cancelled"));
        invoke_named(
            &self.service(),
            &self.caller,
            &self.route(),
            &filed.address,
            "set_status",
            cancelled,
        )
        .await
        .map(drop)
    }
}
