//! The proposals a workspace files in Tasks. Only the package's returned resource identity
//! can connect a proposal and a task. The title is never an address.

use std::sync::Arc;

use collab_types::DocumentRoute;
use serde_json::{Map, Value, json};
use tilo_actions::MemberId;
use tilo_actions::remote::person_device_context::{DeviceContextSections, OpenLoopItem};
use tilo_actions::remote::person_initiative::{Proposal, ProposedTask};
use tilo_actions::remote::{Caller, InvokeArgument};
use tilo_workspace_service::agent_shortcuts::{TASK, TASKS};
use tilo_workspace_service::workspaces::Workspaces;

use super::proposals::InTracker;
use crate::agents::{invocation_of, invoke_at, invoke_request, target_named, task_work, triggered};

/// A task's id in the store. Older versions kept the raw id and newer ones keep the
/// published address. Never redirect a reference to another app into Tasks.
fn task_id(address: &str) -> Option<&str> {
    let id = if let Some(rest) = address.strip_prefix("tl:") {
        rest.strip_prefix(TASKS)?.strip_prefix(':')?
    } else {
        address
    };
    (!id.is_empty()).then_some(id)
}

pub(super) fn member(text: &str) -> Option<MemberId> {
    if text.is_empty() {
        return None;
    }
    triggered::participant(&Value::String(text.to_owned()))
}

/// `Query::limit` is the page size. The workspace reads all pages. A read failure must not
/// advance the look-round's cursor.
pub(super) async fn issues(
    workspaces: &Workspaces,
    workspace: &str,
) -> Result<Vec<task_work::Held>, String> {
    workspaces
        .store_found(workspace, collab_types::store::Query::of(TASK, 500))
        .await
        .map(|rows| {
            rows.into_iter()
                .map(|(id, item)| task_work::Held::of(id, &item))
                .collect()
        })
}

/// Read exactly the linked task. A missing projection, a deleted task, an unfamiliar status
/// or a different assignee is no evidence of what this particular person decided.
pub(super) async fn in_tracker(
    workspaces: &Workspaces,
    workspace: &str,
    address: &str,
    proposer: &MemberId,
) -> InTracker {
    let Some(id) = task_id(address) else {
        return InTracker::Unknown;
    };
    let Some(task) = task_work::task(workspaces, workspace, id).await else {
        return InTracker::Unknown;
    };
    match task.status.as_str() {
        "cancelled" => InTracker::Dropped,
        "backlog" | "todo" | "in_progress" | "in_review" | "done" => {
            if member(&task.assignee).as_ref() == Some(proposer)
                && let Some(person) = member(&task.assigned_by)
                && person.as_person() == proposer.agent_person()
            {
                InTracker::Given
            } else if task.status == "backlog" && task.assignee.is_empty() {
                InTracker::Waits
            } else {
                InTracker::Unknown
            }
        }
        _ => InTracker::Unknown,
    }
}

/// Only a new assignment consumes the allowance for this check. A pending
/// human decision or a worker already in progress leaves the update pending.
pub(super) enum Draft {
    Offered(String),
    AlreadySeen(String),
    Busy,
    Waiting,
    NeedsFact,
}

pub(super) enum Withdrawal {
    Retired,
    Busy,
    Kept,
}

pub(super) struct Tracker {
    pub workspaces: Workspaces,
    pub dispatch: super::manual::Dispatch,
    pub workspace: String,
    pub caller: Caller,
}

impl super::Initiative {
    /// The index can identify an attempt. Only Tasks can check its full
    /// history, including an edit that put a field back to its old value.
    pub(in crate::agents) async fn assignment_for_review(
        &self,
        caller: &Caller,
        item: &OpenLoopItem,
        generation: &str,
        run: &str,
    ) -> Option<String> {
        let link = item.linked_task.as_ref()?;
        let workspace = tilo_server_protocol::WorkspaceId::parse(&link.workspace)?;
        let asked = Self::asked(workspace, caller).ok()?;
        if caller.turn().is_some()
            || self.kept(&asked.owner).draft_seconds == 0
            || !self.may_publish_as(&asked).await
        {
            return None;
        }
        let tracker = self.tracker(&asked)?;
        let target = target_named(
            &tracker.route(),
            &triggered::published(TASKS, &link.task_id),
            "assignment_for_review",
        );
        let args = Map::from_iter([
            ("anchor".into(), json!(item.id)),
            ("revision".into(), json!(link.evidence_hash)),
            ("generation".into(), json!(generation)),
            ("run".into(), json!(run)),
        ]);
        let answer = invoke_at(tracker.dispatch, caller, target, InvokeArgument::Json(args))
            .await
            .ok()?;
        answer
            .get("value")?
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    }
}

impl Tracker {
    fn route(&self) -> DocumentRoute {
        DocumentRoute {
            app_id: TASKS.to_owned(),
            cluster_id: self.workspace.clone(),
            document: String::new(),
        }
    }

    fn submission(&self, item: &OpenLoopItem) -> uuid::Uuid {
        let key = format!("{}\0{}\0{}", self.workspace, item.id, item.opened_at_ms);
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes())
    }

    /// The stored link names the last revision Tasks accepted. A newer observation
    /// may still have been waiting on an unanswered question.
    pub(super) async fn retire_draft(&self, item: &OpenLoopItem) -> Result<Withdrawal, String> {
        let linked = item
            .linked_task
            .as_ref()
            .filter(|link| {
                link.workspace == self.workspace
                    && !link.task_id.is_empty()
                    && !link.evidence_hash.is_empty()
            })
            .ok_or("missing draft in this workspace")?;
        let target = target_named(
            &self.route(),
            &triggered::published(TASKS, &linked.task_id),
            "retire_assignment",
        );
        let args = Map::from_iter([
            ("submission".into(), json!(self.submission(item))),
            ("anchor".into(), json!(item.id)),
            ("revision".into(), json!(linked.evidence_hash)),
        ]);
        let output = invoke_at(
            Arc::clone(&self.dispatch),
            &self.caller,
            target,
            InvokeArgument::Json(args),
        )
        .await?;
        match output.get("value").and_then(Value::as_str) {
            Some("retired") => Ok(Withdrawal::Retired),
            Some("busy") => Ok(Withdrawal::Busy),
            Some("closed" | "kept") => Ok(Withdrawal::Kept),
            _ => Err("Tasks did not confirm the withdrawal".to_owned()),
        }
    }

    /// Use the same frozen input and result as a handoff from a person. The
    /// first pass can only return text. There is no second task to approve.
    pub(super) async fn draft(
        &self,
        item: &OpenLoopItem,
        sections: &DeviceContextSections,
        seconds: u32,
        fact: Option<&crate::agents::device_context::ConfirmedFact>,
    ) -> Result<Draft, String> {
        let agent = self
            .caller
            .acting()
            .member_id()
            .ok_or("missing assistant")?;
        let revision = tilo_person_services::person_device_context::open_loops::evidence_hash(item);
        let selection = json!({
            "subject": item.title,
            "evidence": item.opened_evidence,
            "date": item.evidence_date_iso,
            "next": item.suggested_action,
            "references": item.source_refs,
            "sources": crate::agents::device_context::cited_sources(sections, &item.source_refs)?,
        });
        let mut args = Map::from_iter([
            ("anchor".into(), json!(item.id)),
            ("revision".into(), json!(revision)),
            ("snapshot".into(), json!(selection.to_string())),
            ("goal".into(), json!(item.title)),
        ]);
        if let Some(previous) = &item.linked_task {
            if previous.workspace != self.workspace || previous.task_id.is_empty() {
                return Err("the task is outside this workspace".into());
            }
            args.insert("previous_revision".into(), json!(previous.evidence_hash));
            if let Some(fact) = fact {
                args.insert("question_generation".into(), json!(fact.generation));
                args.insert("question_run".into(), json!(fact.run));
            }
            let target = target_named(
                &self.route(),
                &triggered::published(TASKS, &previous.task_id),
                "refresh_assignment",
            );
            // A waiting task may become ready between requests, so read its
            // state again. Tasks compares the previous revision atomically.
            let output = invoke_at(
                Arc::clone(&self.dispatch),
                &self.caller,
                target,
                InvokeArgument::Json(args),
            )
            .await?;
            return match output.get("value").and_then(Value::as_str) {
                Some("updated") => Ok(Draft::Offered(previous.task_id.clone())),
                Some("current" | "closed") => Ok(Draft::AlreadySeen(previous.task_id.clone())),
                Some("busy") => Ok(Draft::Busy),
                Some("waiting") => Ok(Draft::Waiting),
                Some("needs_fact") => Ok(Draft::NeedsFact),
                _ => Err("Tasks did not confirm the revision".to_owned()),
            };
        }
        let id = self.submission(item);
        args.extend([
            ("submission".to_owned(), json!(id)),
            ("who".to_owned(), json!(agent)),
            ("source".to_owned(), json!("assistant.context")),
            ("independent".to_owned(), json!(true)),
            ("seconds".to_owned(), json!(seconds)),
        ]);
        let target = target_named(&self.route(), &format!("tl:{TASKS}"), "submit_assignment");
        let mut request = invocation_of(target, InvokeArgument::Json(args));
        request.invocation = tilo_actions::InvocationId(id);
        let output = invoke_request(Arc::clone(&self.dispatch), &self.caller, request).await?;
        output
            .get("value")
            .filter(|task| {
                task.get("app").and_then(Value::as_str) == Some(TASKS)
                    && task.get("kind").and_then(Value::as_str) == Some(TASK)
            })
            .and_then(|task| task.get("id")?.as_str())
            .filter(|id| !id.is_empty())
            .map(|id| Draft::Offered(id.to_owned()))
            .ok_or_else(|| "Tasks did not confirm the draft".to_owned())
    }

    /// While it waits, a proposal has neither an assignee nor a trigger. A kind the person
    /// previously authorized for immediate work is already started.
    pub(super) async fn file(
        &self,
        proposal: &Proposal,
        proposer: &MemberId,
        start: bool,
    ) -> Result<ProposedTask, String> {
        if proposal.from_context && (start || proposal.event.is_some()) {
            return Err("a context suggestion must be filed unassigned".into());
        }
        let mut args = Map::new();
        args.insert("title".into(), json!(proposal.title));
        args.insert("notes".into(), json!(proposal.why));
        if start {
            args.insert("assignee".into(), json!(proposer));
        }
        let target = target_named(&self.route(), &format!("tl:{TASKS}"), "new_task");
        let mut request = invocation_of(target, InvokeArgument::Json(args));
        // A crash after creation but before saving its address must not create a second
        // task. The host generated and persisted this UUID before dispatching the write.
        request.invocation = proposal.id.parse().map_err(|_| "invalid proposal id")?;
        let made = invoke_request(Arc::clone(&self.dispatch), &self.caller, request).await?;
        let id = made
            .get("value")
            .and_then(|value| task_work::made_by(value, TASKS))
            .ok_or("Tasks did not return the task it made")?;
        let number = task_work::task(&self.workspaces, &self.workspace, id)
            .await
            .map(|task| task.number)
            .filter(|n| *n > 0);
        Ok(ProposedTask {
            issue: triggered::published(TASKS, id),
            number,
        })
    }

    /// Check the reviewed task and take the decision together, in Tasks. A read of the
    /// host's index before the call could race a person's reassignment on another device.
    pub(super) async fn decide(
        &self,
        proposal: &Proposal,
        proposer: &MemberId,
        accept: bool,
    ) -> Result<(), String> {
        let id = proposal
            .task
            .as_ref()
            .and_then(|task| task_id(&task.issue))
            .ok_or("the proposed task has no usable address")?;
        let args = Map::from_iter([
            ("proposer".to_owned(), json!(proposer)),
            ("title".to_owned(), json!(proposal.title)),
            ("notes".to_owned(), json!(proposal.why)),
            ("accept".to_owned(), json!(accept)),
        ]);
        let target = target_named(
            &self.route(),
            &triggered::published(TASKS, id),
            "decide_proposal",
        );
        invoke_at(
            Arc::clone(&self.dispatch),
            &self.caller,
            target,
            InvokeArgument::Json(args),
        )
        .await
        .map(drop)
    }
}
