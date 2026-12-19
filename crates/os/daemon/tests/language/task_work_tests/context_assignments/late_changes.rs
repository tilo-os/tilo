//! A newer scan settles while Tasks is still waiting for its first answer.
//! Nothing else is synced after the worker returns.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use collab_types::store::{Indexed, Query};
use serde_json::{Value, json};
use tilo_actions::remote::person_device_context::{OpenLoopItem, OpenLoopState};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::Content;
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Events, ModelProvider, ProviderCall, ProviderFuture};
use tilo_workspace_service::agent_shortcuts::TASK;
use tokio::sync::Notify;

use super::{
    Host, call, check_draft_notices, enable_drafts, host, on_return, review, sync_note, task_action,
};

const INITIAL: &str = "Order eight Cedar workshop workbooks and two spares.";
const CHANGED: &str = "Order eleven Cedar workshop workbooks and two spares.";
const DONE: &str = "The Cedar workshop order for 10 workbooks has been delivered.";
const FIRST: &str = "Order 10 workbooks.";
const REVISED: &str = "Order 13 workbooks.";

pub(super) struct FirstWorker {
    pub(super) script: Arc<ScriptedProvider>,
    pub(super) hold: AtomicBool,
    pub(super) drafting: Notify,
    pub(super) release: Notify,
}

impl ModelProvider for FirstWorker {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let worker = call.request.messages.iter().flat_map(|m| &m.content).any(
            |part| matches!(part, Content::Text { text } if text.contains("Source reference (metadata only):") && text.contains("assistant.context")),
        );
        // Reserve this answer now, before the second scan asks the same model.
        // Polling the future would stream the text and finish the assignment.
        let answer = self.script.answer(call, events);
        Box::pin(async move {
            if worker && self.hold.swap(false, Ordering::Relaxed) {
                self.drafting.notify_one();
                self.release.notified().await;
            }
            answer.await
        })
    }
}

pub(super) async fn settled_scan(host: &Host, previous: Option<&str>) -> (String, OpenLoopItem) {
    settled_scan_in(host, host.workspace(), previous).await
}

pub(super) async fn settled_scan_in(
    host: &Host,
    workspace: &str,
    previous: Option<&str>,
) -> (String, OpenLoopItem) {
    let daemon = host.daemon();
    let services = PersonServices::of(daemon.workspaces());
    let person = daemon.workspaces().device_cert().user_public_key;
    let mut changes = services.device_context_changes();
    tilo_test_env::within("the changed note to finish analysis", async {
        loop {
            let status = services.person_device_context_status(&person, Some(workspace));
            assert_ne!(status.distillation_stage.as_deref(), Some("failed"));
            if let [device] = status.devices.as_slice()
                && previous != Some(device.content_hash.as_str())
                && !status.distillation_pending
                && device.distilled_hash == device.content_hash
                && status.distillation_stage.as_deref() == Some("ready")
            {
                let mut book = services.read_device_open_loops(&person);
                assert_eq!(book.items.len(), 1);
                return (device.content_hash.clone(), book.items.remove(0));
            }
            changes.changed().await.unwrap();
        }
    })
    .await
}

pub(super) async fn attempts(host: &Host) -> Vec<Indexed> {
    attempts_in(host, host.workspace()).await
}

pub(super) async fn attempts_in(host: &Host, workspace: &str) -> Vec<Indexed> {
    host.daemon()
        .workspaces()
        .store_found(workspace, Query::of("tl.so.tilo.tasks.Attempt", 3))
        .await
        .unwrap()
        .into_iter()
        .map(|(_, row)| row)
        .collect()
}

/// Listen before releasing the worker, so even immediate completion cannot
/// race the check. Only reconnect once the newer result is already persisted.
async fn release_and_return(
    host: &Host,
    model: &FirstWorker,
    phase: &str,
    previous: Option<&str>,
) -> Value {
    let daemon = host.daemon();
    let mut writes = daemon.workspaces().document_writes();
    model.release.notify_one();
    tilo_test_env::within(
        "Tasks to apply the second scan without another sync",
        async {
            loop {
                let rows = daemon
                    .workspaces()
                    .store_found(host.workspace(), Query::of(TASK, 2))
                    .await
                    .unwrap();
                assert_eq!(rows.len(), 1);
                let task = &rows[0].1;
                if task.scalar("status").as_text() == Some(phase)
                    && task.scalar("assignment_generation").as_text() != previous
                {
                    return;
                }
                assert_ne!(
                    writes.recv().await,
                    Err(tokio::sync::broadcast::error::RecvError::Closed),
                    "the daemon stopped before the task settled"
                );
            }
        },
    )
    .await;
    on_return(host, phase, previous).await
}

enum DuringWork {
    Correction,
    Completion,
    CompletionAndAnotherSync,
}

async fn late_change(host: &Host, change: DuringWork) {
    let completed = !matches!(change, DuringWork::Correction);
    let owner = host.member("Notebook", host.workspace()).await;
    let model = Arc::new(FirstWorker {
        script: enable_drafts(host, &owner).await.script.clone(),
        hold: AtomicBool::new(true),
        drafting: Notify::new(),
        release: Notify::new(),
    });
    PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
    model.script.then(review(INITIAL, None));
    model
        .script
        .then(Reply::text(&json!({"draft":FIRST}).to_string()));
    sync_note(&owner, INITIAL).await;
    tilo_test_env::within(
        "the first worker to take the assignment",
        model.drafting.notified(),
    )
    .await;
    let (hash, original) = settled_scan(host, None).await;
    assert!(
        original.linked_task.is_some(),
        "Tasks did not accept the draft"
    );
    let active = attempts(host).await;
    assert_eq!(active.len(), 1);
    let run = active[0].scalar("run");
    let generation = active[0].scalar("generation");
    assert!(run.as_text().is_some() && generation.as_text().is_some());
    assert_eq!(model.script.asked().len(), 2);

    if completed {
        let resolution = json!({"callsToAction":[], "resolvedLoopIds":[{
            "loopId":original.id, "evidence":format!("{DONE} [src:note-001]"), "quote":DONE
        }]});
        model.script.then(Reply::text(&resolution.to_string()));
    } else {
        model.script.then(review(CHANGED, Some(&original.id)));
        model
            .script
            .then(Reply::text(&json!({"draft":REVISED}).to_string()));
    }
    sync_note(&owner, if completed { DONE } else { CHANGED }).await;
    let (hash, latest) = settled_scan(host, Some(&hash)).await;
    assert_eq!(latest.id, original.id);
    if completed {
        assert_eq!(latest.state, OpenLoopState::Resolved);
        assert!(latest.resolved_evidence.contains(DONE));
    } else {
        assert_eq!(latest.state, OpenLoopState::Open);
        assert!(latest.opened_evidence.contains(CHANGED));
    }
    assert_eq!(model.script.asked().len(), 3);
    if matches!(change, DuringWork::CompletionAndAnotherSync) {
        model
            .script
            .then(Reply::text(r#"{"callsToAction":[],"resolvedLoopIds":[]}"#));
        sync_note(&owner, &format!("{DONE} The library is open today.")).await;
        let (_, quiet) = settled_scan(host, Some(&hash)).await;
        assert_eq!(quiet, latest);
        assert_eq!(model.script.asked().len(), 4);
    }
    let reviews_and_first_draft = model.script.asked().len();
    let still_active = attempts(host).await;
    assert_eq!(still_active.len(), 1);
    assert_eq!(still_active[0].scalar("run"), run);
    assert_eq!(
        still_active[0].scalar("finished"),
        collab_types::store::Value::Null
    );
    owner.endpoint().close().await;
    drop(owner);

    verify_settlement(
        host,
        &model,
        &original,
        &active[0],
        completed,
        reviews_and_first_draft,
    )
    .await;
}

async fn verify_settlement(
    host: &Host,
    model: &FirstWorker,
    original: &OpenLoopItem,
    attempt: &Indexed,
    completed: bool,
    reviews_and_first_draft: usize,
) {
    let link = original
        .linked_task
        .as_ref()
        .expect("Tasks accepted the draft");
    let run = attempt.scalar("run");
    let generation = attempt.scalar("generation");
    let status = if completed {
        release_and_return(host, model, "cancelled", None).await
    } else {
        release_and_return(host, model, "in_review", generation.as_text()).await
    };
    assert_eq!(status["task"], link.task_id);
    if completed {
        check_draft_notices(host, &link.task_id, 1, 0).await;
    } else {
        check_draft_notices(host, &link.task_id, 3, 1).await;
    }
    assert_eq!(status["anchor"], original.id);
    let receipts = attempts(host).await;
    assert_eq!(receipts.len(), if completed { 1 } else { 2 });
    let first = receipts.iter().find(|r| r.scalar("run") == run).unwrap();
    assert_eq!(first.scalar("generation"), generation);
    assert_eq!(first.scalar("finding").as_text(), Some(FIRST));
    let reader = host.member("Results", host.workspace()).await;
    let saved = call(
        &reader,
        task_action("tl:so.tilo.tasks", "recent_assignments"),
        json!({"results_only":true}),
    )
    .await;
    let results: Vec<Value> = serde_json::from_str(saved.as_str().unwrap()).unwrap();
    let calls = model.script.asked();
    if completed {
        assert_eq!(
            calls.len(),
            reviews_and_first_draft,
            "completion needs no further model call"
        );
        assert_eq!(status["run"].as_str(), run.as_text());
        assert_eq!(status["revision"], link.evidence_hash);
        assert!(results.is_empty(), "the obsolete draft is still offered");
    } else {
        assert_eq!(calls.len(), 4, "only the corrected worker should run");
        assert!(
            calls[3]
                .request
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|part| matches!(part, Content::Text { text } if text.contains(CHANGED)))
        );
        assert_ne!(status["run"].as_str(), run.as_text());
        assert_eq!(status["finding"], REVISED);
        assert_ne!(status["revision"], link.evidence_hash);
        assert_eq!(
            first.scalar("archived_revision").as_text(),
            Some(link.evidence_hash.as_str())
        );
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["revision"], status["revision"]);
    }
    let comments = host
        .daemon()
        .workspaces()
        .store_found(
            host.workspace(),
            Query::of("tl.so.tilo.lang.discussion.Comment", 1),
        )
        .await
        .unwrap();
    assert!(
        comments.is_empty(),
        "a private result was posted to a discussion"
    );
}

#[test]
fn a_correction_during_drafting_revises_the_same_task_after_settlement() {
    host::run(|host| async move { Box::pin(late_change(&host, DuringWork::Correction)).await });
}

#[test]
fn a_verified_completion_during_drafting_retires_the_task_after_settlement() {
    host::run(|host| async move { Box::pin(late_change(&host, DuringWork::Completion)).await });
}

#[test]
fn an_unrelated_sync_does_not_erase_a_verified_completion_while_drafting() {
    host::run(|host| async move {
        Box::pin(late_change(&host, DuringWork::CompletionAndAnotherSync)).await;
    });
}
