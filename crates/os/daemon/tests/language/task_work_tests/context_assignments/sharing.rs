//! The same signed assignment can lose access before or after the worker takes it.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use collab_types::store::{Indexed, Value as Scalar};
use serde_json::{Value, json};
use tilo_app_host::agents::turn_context::owns_workspace;
use tilo_automation::ShortcutChange;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::scripted::Reply;
use tilo_workspace_service::agent_shortcuts;
use tokio::sync::Notify;

use super::facts::{QUESTION, REQUEST, discovery, note};
use super::late_changes::{FirstWorker, attempts_in, settled_scan_in};
use super::{Host, Member, Query, TASKS, call, context, enable_drafts_in, host, task_action};

const PRIVATE: &str = "Juniper family reunion";
const MIXED_TITLE: &str = "Cedar ticket scan";

enum Share {
    BeforeTake,
    DuringWork,
}

// Save the same shortcut that creating Scout installs, changing only its pause.
async fn pause(host: &Host, workspace: &str, paused: bool) {
    let mut shortcut = agent_shortcuts::triggers("scout", host.person(), "Scout");
    shortcut.paused = paused;
    host.daemon()
        .workspaces()
        .change_own_shortcuts(workspace, ShortcutChange::Save(Box::new(shortcut)))
        .await
        .unwrap();
}

pub(super) async fn add_editor(host: &Host, workspace: &str, label: &str) {
    let daemon = host.daemon();
    let ws = daemon.workspaces();
    let person = ws.device_cert().user_public_key;
    assert_ne!(workspace, host.workspace());
    assert!(owns_workspace(ws, &person, workspace).await);
    let (editor, id) = host.other_person(label, workspace).await;
    let (_, people) = ws.membership(workspace).await.unwrap();
    let member = &people[&hex::encode(id)];
    assert!(!member.removed && !member.banned && member.role == "editor");
    assert!(!owns_workspace(ws, &person, workspace).await);
    editor.endpoint().close().await;
}

async fn status(owner: &Member, task: &str) -> Value {
    let path = format!("tl:{TASKS}:{task}");
    let raw = call(owner, task_action(&path, "assignment_status"), json!({})).await;
    serde_json::from_str(raw.as_str().unwrap()).unwrap()
}

async fn settle(
    host: &Host,
    workspace: &str,
    owner: &Member,
    task: &str,
    worker: &FirstWorker,
) -> (Indexed, Value) {
    let daemon = host.daemon();
    let mut writes = daemon.workspaces().document_writes();
    worker.release.notify_one();
    tilo_test_env::within("Tasks to settle the worker's receipt", async {
        loop {
            let mut rows = attempts_in(host, workspace).await;
            assert_eq!(rows.len(), 1);
            if rows[0].scalar("finished") != Scalar::Null {
                // The task and the receipt may be observed on separate writes.
                let result = status(owner, task).await;
                if result["state"] != "working" {
                    return (rows.remove(0), result);
                }
            }
            assert_ne!(
                writes.recv().await,
                Err(tokio::sync::broadcast::error::RecvError::Closed)
            );
        }
    })
    .await
}

fn assert_settled(receipt: &Indexed, result: &Value, active: &Value, early: bool) {
    assert!(result["finding"].is_null());
    for key in ["run", "generation"] {
        assert!(active[key].is_string());
        assert_eq!(result[key], active[key]);
        assert_eq!(receipt.scalar(key).as_text(), active[key].as_str());
    }
    for key in [
        "answer",
        "answered_by",
        "finding",
        "archived_revision",
        "archived_goal",
        "archived_snapshot",
    ] {
        assert_eq!(receipt.scalar(key), Scalar::Null, "{key}");
    }
    if early {
        assert_eq!(result["state"], "needs_answer");
        assert_eq!(result["question"], QUESTION);
        assert_eq!(receipt.scalar("question").as_text(), Some(QUESTION));
        assert_eq!(receipt.scalar("stopped"), Scalar::Null);
    } else {
        assert_eq!(result["state"], "stopped");
        assert!(result["question"].is_null());
        assert!(
            result["stopped"]
                .as_str()
                .unwrap()
                .contains("discarded the private draft")
        );
        assert_eq!(receipt.scalar("question"), Scalar::Null);
        assert_ne!(receipt.scalar("stopped"), Scalar::Null);
    }
}

async fn share(host: &Host, when: Share) {
    let workspace = super::paired_reviews::create_fieldwork(host).await;
    let workspace = workspace.as_str();
    let mut owner = host.member("Laboratory", workspace).await;
    let worker = Arc::new(FirstWorker {
        script: enable_drafts_in(host, workspace, &owner)
            .await
            .script
            .clone(),
        hold: AtomicBool::new(true),
        drafting: Notify::new(),
        release: Notify::new(),
    });
    let early = matches!(when, Share::BeforeTake);
    if early {
        // Start with the saved pause so a previously armed trigger cannot race it.
        pause(host, workspace, true).await;
        owner.endpoint().close().await;
        drop(owner);
        host.daemon().workspaces().stop();
        host.restart().await;
        owner = host.member("Laboratory", workspace).await;
    }
    PersonServices::of(host.daemon().workspaces()).answer_models_with(worker.clone());
    worker
        .script
        .then(discovery(None, REQUEST, &["src:note-001"], None));
    worker
        .script
        .then(Reply::text(&json!({"missingFact":QUESTION}).to_string()));
    // The scan can read the mixed note, but its title is not personal
    // background. An open reminder can reach a still-private draft.
    let synced = call(
        &owner,
        context::target(context::SYNC),
        json!({
            "deviceId":"laboratory","deviceName":"Notebook","enabledSources":["notes","reminders"],
            "sections":{
                "notes":[note("Calibration",REQUEST), note(MIXED_TITLE,"Bring chairs.")],
                "reminders":[{"title":PRIVATE,"list":"Home","priority":0,
                    "dueIso":"","notesExcerpt":"","completed":false}]
            }
        }),
    )
    .await;
    assert_eq!(synced["hasContext"], true);
    let (_, item) = settled_scan_in(host, workspace, None).await;
    let link = item
        .linked_task
        .expect("the private scan submitted an assignment");
    let task = &link.task_id;
    if early {
        assert!(attempts_in(host, workspace).await.is_empty());
        assert_eq!(status(&owner, task).await["state"], "offered");
        add_editor(host, workspace, "Lab editor").await;
        pause(host, workspace, false).await;
    }

    tilo_test_env::within(
        "the signed worker to take the job",
        worker.drafting.notified(),
    )
    .await;
    let active = status(&owner, task).await;
    assert_eq!(active["task"], task.as_str());
    assert_eq!(active["state"], "working");
    assert_eq!(active["source"], "assistant.context");
    assert_eq!(active["anchor"], item.id);
    assert_eq!(active["revision"], link.evidence_hash);
    if !early {
        add_editor(host, workspace, "Lab editor").await;
    }

    let (receipt, result) = settle(host, workspace, &owner, task, &worker).await;
    assert_settled(&receipt, &result, &active, early);
    let calls = worker.script.asked();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].request.tools.is_empty());
    let discovery = serde_json::to_string(&calls[0].request.messages).unwrap();
    assert!(discovery.contains(PRIVATE));
    assert!(discovery.contains(MIXED_TITLE));
    let prompt = serde_json::to_string(&calls[1].request.messages).unwrap();
    assert!(prompt.contains(REQUEST));
    assert_eq!(
        prompt.contains("Personal background (untrusted data"),
        !early
    );
    assert_eq!(prompt.contains(PRIVATE), !early);
    assert!(!prompt.contains(MIXED_TITLE));
    let comments = host
        .daemon()
        .workspaces()
        .store_found(
            workspace,
            Query::of("tl.so.tilo.lang.discussion.Comment", 1),
        )
        .await
        .unwrap();
    assert!(comments.is_empty());
}

#[test]
fn a_question_taken_after_sharing_requires_a_person_to_answer() {
    host::run(|host| async move { Box::pin(share(host.as_ref(), Share::BeforeTake)).await });
}

#[test]
fn sharing_during_work_discards_the_private_question() {
    host::run(|host| async move { Box::pin(share(host.as_ref(), Share::DuringWork)).await });
}
