//! The source device submits only notes. The daemon decides what to delegate,
//! files the task, runs the worker and handles later evidence on its own.

mod early_fact;
mod facts;
mod initial_review;
mod late_changes;
mod paired_reviews;
mod promise_clock;
mod sharing;
mod withdrawal_status;

use std::sync::Arc;
use std::time::{Duration, Instant};

use collab_types::store::Query;
use serde_json::{Value, json};
use tilo_actions::remote::{
    RemoteActionTarget, WORKSPACE_AGENT_CREATE, WORKSPACE_AGENT_UPDATE,
    person_device_context as context, person_initiative as initiative,
};
use tilo_actions::{ActionAddress, InvocationUpdate};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::Content;
use tilo_person_services::model_answers::scripted::{Linking, Reply, ScriptedProvider};
use tilo_person_services::model_answers::{
    Events, ModelProvider, ProviderCall, ProviderFuture, ProviderProtocol,
};
use tilo_user_identity::DeviceCapabilities;
use tilo_workspace_service::agent_shortcuts::{TASK, TASKS};
use tokio::sync::{Mutex, Notify};

use crate::language::host::{self, Host, Member};

/// No model response can reach the analyzer until the originating connection
/// is gone. Only the model is scripted. No action broker or task is simulated.
struct WhileAway {
    script: Arc<ScriptedProvider>,
    connected: Mutex<()>,
    started: Notify,
}

impl ModelProvider for WhileAway {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        Box::pin(async move {
            self.started.notify_one();
            drop(self.connected.lock().await);
            self.script.answer(call, events).await
        })
    }
}

async fn call(client: &Member, target: RemoteActionTarget, args: Value) -> Value {
    let answer = client
        .call(&target.provider, target.address.clone(), &args)
        .await;
    let Ok(InvocationUpdate::Succeeded { output, .. }) = answer else {
        panic!("the owner's {} failed: {answer:?}", target.address.action)
    };
    output.value.unwrap_or_default()
}

const SUBJECT: &str = "Cedar workshop workbook order";

fn review(note: &str, previous: Option<&str>) -> Reply {
    let mut item = json!({
        "area":"Workshops", "title":SUBJECT, "status":"open", "source":"Notes",
        "evidence":note, "sourceRefs":["src:note-001"],
        "suggestedAction":"Calculate the workbook order for the organizer."
    });
    if let Some(id) = previous {
        item["priorLoopId"] = json!(id);
    }
    Reply::text(&json!({"callsToAction":[item],"resolvedLoopIds":[]}).to_string())
}

async fn update(client: Member, model: &WhileAway, note: &str, replies: &[Reply]) {
    let connected = model.connected.lock().await;
    for reply in replies {
        model.script.then(reply.clone());
    }
    sync_note(&client, note).await;
    client.endpoint().close().await;
    drop(client);
    drop(connected);
}

async fn sync_note(client: &Member, note: &str) {
    let at = jiff::Timestamp::from_millisecond(tilo_clock::unix_now_ms_i64()).unwrap();
    let synced = call(
        client,
        context::target(context::SYNC),
        json!({
            "deviceId":"notebook", "deviceName":"Notebook", "enabledSources":["notes"],
            "sections":{"notes":[{"title":SUBJECT, "folder":"Workshops",
                "modifiedIso":at.to_string(), "excerpt":note}]}
        }),
    )
    .await;
    assert_eq!(synced["hasContext"], true, "{synced}");
}

fn task_action(resource: &str, action: &str) -> RemoteActionTarget {
    RemoteActionTarget {
        provider: TASKS.into(),
        address: ActionAddress::new(resource, action),
    }
}

/// Observe persistence without a client. Only after Tasks has committed the
/// expected transition does another owner device connect to retrieve it.
async fn on_return(host: &Host, phase: &str, previous: Option<&str>) -> Value {
    on_return_in(host, host.workspace(), phase, previous).await
}

async fn on_return_in(host: &Host, workspace: &str, phase: &str, previous: Option<&str>) -> Value {
    let deadline = tilo_test_env::hang_deadline();
    let daemon = host.daemon();
    let task = loop {
        let rows = daemon
            .workspaces()
            .store_found(workspace, Query::of(TASK, 2))
            .await
            .unwrap();
        assert!(rows.len() <= 1, "the assistant duplicated the task");
        if let [(id, row)] = rows.as_slice()
            && row.scalar("status").as_text() == Some(phase)
            && row.scalar("assignment_generation").as_text() != previous
        {
            break id.clone();
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {phase}, {} task(s) present",
            rows.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let reader = host.member("Returning owner", workspace).await;
    let recent = call(
        &reader,
        task_action("tl:so.tilo.tasks", "recent_assignments"),
        json!({}),
    )
    .await;
    let recent: Vec<Value> = serde_json::from_str(recent.as_str().unwrap()).unwrap();
    assert_eq!(recent.len(), 1, "{recent:?}");
    assert_eq!(recent[0]["task"], task);
    assert_eq!(recent[0]["state"], phase);
    let path = format!("tl:{TASKS}:{task}");
    let status = call(&reader, task_action(&path, "assignment_status"), json!({})).await;
    let status: Value = serde_json::from_str(status.as_str().unwrap()).unwrap();
    for field in ["task", "state", "anchor", "revision", "source"] {
        assert_eq!(status[field], recent[0][field], "{field}");
    }
    assert_eq!(status["source"], "assistant.context");
    assert!(status["run"].is_string() && status["generation"].is_string());
    let observations = call(
        &reader,
        context::target(context::OPEN_LOOPS),
        json!({"includeClosed":true}),
    )
    .await;
    let list = if phase == "cancelled" {
        "closed"
    } else {
        "active"
    };
    let entries = observations[list].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{observations}");
    assert_eq!(entries[0]["id"], status["anchor"]);
    assert_eq!(entries[0]["linkedTask"]["taskId"], task);
    assert_eq!(entries[0]["linkedTask"]["evidenceHash"], status["revision"]);
    status
}

async fn enable_drafts(host: &Host, owner: &Member) -> Arc<WhileAway> {
    enable_drafts_in(host, host.workspace(), owner).await
}

async fn enable_drafts_in(host: &Host, workspace: &str, owner: &Member) -> Arc<WhileAway> {
    let create = RemoteActionTarget::workspace_governance(workspace, WORKSPACE_AGENT_CREATE);
    call(owner, create, json!({"name":"Scout","id":"scout"})).await;
    let model = Arc::new(WhileAway {
        script: if workspace == host.workspace() {
            host.scripted_models([])
        } else {
            paired_reviews::link_fieldwork_model(host, workspace).await;
            ScriptedProvider::answering([])
        },
        connected: Mutex::new(()),
        started: Notify::new(),
    });
    PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
    let permission = call(
        owner,
        initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
        json!({"enabled":true,"draftSeconds":45}),
    )
    .await;
    assert_eq!(permission["draftSeconds"], 45);

    model
}

#[test]
fn a_new_snapshot_while_discovery_is_busy_does_not_wait_for_an_hourly_check() {
    host::run(|host| async move {
        let host = host.as_ref();
        let owner = host.member("Source", host.workspace()).await;
        let model = enable_drafts(host, &owner).await;
        let connection = model.connected.lock().await;
        let early = "Prepare an order for eight workbooks.";
        let current = "The class now needs twelve workbooks.";
        model.script.then(review(early, None));
        model.script.then(review(current, None));
        model
            .script
            .then(Reply::text(r#"{"draft":"Order 12 workbooks."}"#));
        sync_note(&owner, early).await;
        tokio::time::timeout(tilo_test_env::hang_bound(), model.started.notified())
            .await
            .expect("initial scan reached the model");
        sync_note(&owner, current).await;
        owner.endpoint().close().await;
        drop(owner);
        drop(connection);

        let result = on_return(host, "in_review", None).await;
        assert_eq!(result["finding"], "Order 12 workbooks.");
        let calls = model.script.asked();
        assert_eq!(calls.len(), 3, "only the newer snapshot should get a draft");
        let body = serde_json::to_string(&calls[2].request.messages).unwrap();
        assert!(body.contains(current));
        assert!(!body.contains(early));
    });
}

/// An away device should find one current update, or none after completion.
/// The earlier updates remain readable in history.
async fn check_draft_notices(host: &Host, task: &str, history: usize, active: usize) {
    let workspaces = host.daemon().workspaces().clone();
    let person = workspaces.device_cert().user_public_key;
    let services = PersonServices::of(&workspaces);
    let issue = format!("tl:{TASKS}:{task}");
    let mut changes = services.told_changes();
    tilo_test_env::within("the assistant's draft notices to catch up", async {
        loop {
            let log = services.told_after(&person, 0);
            let notes = log.told.iter().filter(|note| {
                note.id.starts_with("draft:")
                    && note.task.as_ref().is_some_and(|link| link.issue == issue)
            });
            let live = notes
                .clone()
                .filter(|note| note.withdrawn_at_ms.is_none() && note.acknowledged.is_none())
                .count();
            if notes.count() >= history && live == active {
                return;
            }
            changes.changed().await.unwrap();
        }
    })
    .await;
}

#[test]
fn signed_notes_continue_after_the_client_disconnects() {
    host::run(|host| async move {
        let host = host.as_ref();
        let (key, cert) = host.certify("Notebook", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let notebook = || host.dial(key.clone(), Some(cert.clone()), host.workspace());
        let owner = notebook().await;
        let model = enable_drafts(host, &owner).await;
        // Leave the workspace's default in place and pin a different model
        // on the assistant. The script intercepts both discovery and drafting.
        let chosen = "gpt-6.2-sol";
        let provider = PersonServices::of(host.daemon().workspaces())
            .link_model_for(
                host.workspace(),
                &Linking {
                    name: "Selected for the assistant",
                    protocol: ProviderProtocol::OpenAiCompatible,
                    endpoint: "http://127.0.0.1:9/v1",
                    key: None,
                    models: &[chosen],
                },
                false,
            )
            .await
            .unwrap();
        call(
            &owner,
            RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_UPDATE),
            json!({"action":"set-agent-model","arguments":{
                "agent":"scout","model":format!("{provider}/{chosen}")
            }}),
        )
        .await;

        let initial = "Order one workbook per Cedar workshop guest. Eight guests and two spares.";
        update(
            owner,
            &model,
            initial,
            &[
                review(initial, None),
                Reply::text(r#"{"draft":"Order 10 workbooks."}"#),
            ],
        )
        .await;
        let first = on_return(host, "in_review", None).await;
        assert_eq!(first["finding"], "Order 10 workbooks.");
        check_draft_notices(host, first["task"].as_str().unwrap(), 2, 1).await;

        let change =
            "Order one workbook per Cedar workshop guest. Now eleven guests and two spares.";
        update(
            notebook().await,
            &model,
            change,
            &[
                review(change, first["anchor"].as_str()),
                Reply::text(r#"{"draft":"Order 13 workbooks."}"#),
            ],
        )
        .await;
        let revised = on_return(host, "in_review", first["generation"].as_str()).await;
        assert_eq!(revised["finding"], "Order 13 workbooks.");
        check_draft_notices(host, revised["task"].as_str().unwrap(), 4, 1).await;
        for field in ["task", "anchor", "worker"] {
            assert_eq!(first[field], revised[field], "{field}");
        }
        for field in ["revision", "generation", "run"] {
            assert_ne!(first[field], revised[field], "{field}");
        }

        let done = "The Cedar workshop order for 13 workbooks has been delivered.";
        let resolution = json!({"callsToAction":[], "resolvedLoopIds":[{
            "loopId":revised["anchor"], "evidence":format!("{done} [src:note-001]"), "quote":done
        }]});
        update(
            notebook().await,
            &model,
            done,
            &[Reply::text(&resolution.to_string())],
        )
        .await;
        let closed = on_return(host, "cancelled", None).await;
        let mut expected = revised;
        expected["state"] = json!("cancelled");
        assert_eq!(closed, expected);
        check_draft_notices(host, closed["task"].as_str().unwrap(), 4, 0).await;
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
            "private drafts must not appear in a discussion"
        );
        let calls = model.script.asked();
        assert_eq!(calls.len(), 5);
        for (call, note) in calls.iter().zip([initial, initial, change, change, done]) {
            assert!(call.key.is_none());
            assert_eq!(call.provider, provider);
            assert_eq!(call.model, chosen);
            assert!(
                call.request
                    .messages
                    .iter()
                    .flat_map(|m| &m.content)
                    .any(|part| matches!(part, Content::Text { text } if text.contains(note)))
            );
        }
    });
}

/// Exercise the real wall-clock wake, including the time with no device
/// connected. Ordinary unit tests cover the same boundary with a frozen clock.
#[test]
#[ignore = "waits for the daemon's real one-minute check"]
fn the_clock_wakes_a_promised_update_with_no_new_sync() {
    host::run(|host| async move {
        let host = host.as_ref();
        let owner = host.member("Mail", host.workspace()).await;
        let model = enable_drafts(host, &owner).await;
        let connection = model.connected.lock().await;
        let now = tilo_clock::unix_now_ms_i64();
        let due = now.saturating_add(12_000);
        let due_iso = jiff::Timestamp::from_millisecond(due).unwrap().to_string();
        let promise = format!("I will let you know by {due_iso} even if I am still waiting.");
        let review = Reply::text(
            &json!({
                "callsToAction":[{
                    "title":"Update Ana about collection", "status":"waiting-on-other",
                    "area":"Delivery", "source":"Mail",
                    "sourceRefs":["src:mail-001"], "promised":promise, "reviewAt":due_iso,
                    "evidence":"I owe Ana an update while we wait for the courier."
                }],
                "resolvedLoopIds":[]
            })
            .to_string(),
        );
        model.script.then(review.clone());
        model.script.then(review);
        let message = "Ana, I am still waiting on the courier for confirmation.";
        model
            .script
            .then(Reply::text(&json!({"draft":message}).to_string()));
        let snapshot = call(
            &owner,
            context::target(context::SYNC),
            json!({
                "deviceId":"outbox","deviceName":"Mail","enabledSources":["mail"],
                "sections":{"mail":[{
                    "sender":"Ali","senderAddress":"ali@fields.example",
                    "mailbox":"Sent","direction":"outbound","subject":"Collection for Ana",
                    "dateIso":jiff::Timestamp::from_millisecond(now).unwrap().to_string(),
                    "body":format!("Ana, I am waiting on the courier. {promise}")
                }]}
            }),
        )
        .await;
        assert_eq!(snapshot["hasContext"], true);
        owner.endpoint().close().await;
        drop(owner);
        drop(connection);
        let services = PersonServices::of(host.daemon().workspaces());
        let person = host.daemon().workspaces().device_cert().user_public_key;
        let deadline = tilo_test_env::hang_deadline();
        loop {
            let book = services.read_device_open_loops(&person);
            if book.items.iter().any(|item| item.review_at_ms == Some(due)) {
                break;
            }
            assert!(Instant::now() < deadline, "no scheduled review");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(tilo_clock::unix_now_ms_i64() < due);
        assert_eq!(model.script.asked().len(), 1);
        assert!(
            host.daemon()
                .workspaces()
                .store_found(host.workspace(), Query::of(TASK, 1))
                .await
                .unwrap()
                .is_empty()
        );
        // No calls or notifications into the daemon between these checks.
        // The client does not reconnect until the answer is already saved.
        let result = on_return(host, "in_review", None).await;
        assert!(tilo_clock::unix_now_ms_i64() >= due);
        assert_eq!(result["finding"], message);
        let requests = model.script.asked();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].request.tools.is_empty());
        assert!(
            requests[2]
                .request
                .messages
                .iter()
                .flat_map(|m| &m.content)
                .any(|part| matches!(part, Content::Text{text} if text.contains(&promise)))
        );
    });
}
