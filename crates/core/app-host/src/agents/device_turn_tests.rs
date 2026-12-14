//! A turn answered by the engine on a person's own device: the same engine a workspace's host
//! runs, in the device's own service, its calls decided by the device's broker and signed with the
//! key the device makes for the agent.
//!
//! Everything here is the production path a native desktop takes: the workspace is the device's
//! own, the agent is the record the agent app publishes, the turn is started by the change its
//! trigger fired on (`ServerAgents::triggered`), and the answer goes through the agent's tools as
//! the agent into a reply of Chat — here a scripted model standing where the workspace's linked
//! model would be.

#![allow(
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture failing is its test failing"
)]

use std::sync::{Arc, Mutex};

use serde_json::Value;
use tilo_actions::remote::InvokeRequest;
use tilo_agent_session::model::PlanTurns;
use tilo_model_gateway::host_backend::protocol::{
    Content, ErrorKind, Message, ModelError, ModelRequest, ModelResponse, Role, StopReason,
    StreamEvent, Usage,
};
use tilo_workspace_agent::{WorkspaceAgents, workspace_agents};

use super::{FixedKeys, Model, ServerAgents};
use tilo_workspace_service::workspaces::fixtures::TestHost;

const CHAT: &str = "so.tilo.chat";
const SCOUT: &str = "scout";

/// The workspace of a person's own device, with Chat and their assistant `Scout` on it: what the
/// tests below answer a turn in.
async fn scout_on_a_device(scratch: &std::path::Path) -> (TestHost, String, String) {
    let (key, cert) = tilo_workspace_service::workspaces::fixtures::hosting_device();
    // The native apps name their surfaces as the host first runs them.
    crate::decide_receipt_against_surfaces(|_, hash| tilo_workspace_service::surfaces::read(hash));
    let server =
        tilo_workspace_service::workspaces::fixtures::test_host(scratch, &key, &cert).await;
    let workspaces = server.workspaces().clone();
    let workspace = workspaces.create("Launch").await.unwrap().workspace;
    let person = hex::encode(cert.user_public_key);

    // The workspace's record of the agents it keeps.
    workspaces
        .author_agents(&workspace, |doc| {
            let mut made = tilo_resource::Replica::<WorkspaceAgents>::from_doc(std::mem::take(doc))
                .in_app("so.tilo.model", "Model")
                .as_author(&person)
                .in_app(tilo_workspace_agent::OWNER, "Workspace");
            made.apply(
                WorkspaceAgents::CREATE_AGENT.with(workspace_agents::CreateAgent {
                    avatar: None,
                    name: tilo_resource::NonBlank::parse("Scout").unwrap(),
                    id: Some(SCOUT.into()),
                    model: None,
                    mcp_client: None,
                }),
            )
            .map_err(|error| error.to_string())?;
            std::mem::swap(doc, made.doc_mut());
            Ok(())
        })
        .await
        .unwrap();
    (server, workspace, person)
}

/// A provider answering Chat's calls: a `send` makes the reply, and every call after it changes
/// the reply it names.
fn chat_provider() -> Arc<tilo_actions::remote::TestProvider> {
    Arc::new(
        tilo_actions::remote::TestProvider::new().completing(|request| {
            tilo_actions::ActionOutput {
                value: None,
                resources: if request.target.address.action == "send" {
                    vec!["tl:so.tilo.chat:reply-1".to_owned()]
                } else {
                    Vec::new()
                },
            }
        }),
    )
}

/// The body of the reply the last of Chat's `edit` calls wrote: what the person reads there.
fn last_edit(invoked: &[InvokeRequest]) -> String {
    invoked
        .iter()
        .filter(|request| request.target.address.action == "edit")
        .filter_map(|request| argument(request, "body").as_str().map(str::to_owned))
        .next_back()
        .unwrap_or_else(|| panic!("the reply is written into by an edit: {invoked:?}"))
}

/// An answer of `text`, ended.
fn words(text: &str) -> ModelResponse {
    ModelResponse {
        message: Message {
            role: Role::Assistant,
            content: vec![Content::Text { text: text.into() }],
        },
        stop_reason: StopReason::EndTurn,
        usage: Usage::default(),
        cost_micros: 0,
    }
}

/// A model whose turns are written out: what each request asked is kept, so a test reads what the
/// engine on this device told it.
struct Scripted {
    asked: Arc<Mutex<Vec<ModelRequest>>>,
}

impl PlanTurns for Scripted {
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: std::time::Instant,
        retry: bool,
    ) -> Result<ModelResponse, ModelError> {
        self.turn_streaming(request, key, deadline, retry, &mut |_| {})
    }

    fn turn_streaming(
        &mut self,
        request: &ModelRequest,
        _: &str,
        _: std::time::Instant,
        _: bool,
        written: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, ModelError> {
        self.asked.lock().unwrap().push(request.clone());
        let answer = if self.asked.lock().unwrap().len() == 1 {
            // What it says before it uses a tool stays in the reply, above the answer.
            written(StreamEvent::TextDelta {
                text: "I look through the workspace first.".into(),
            });
            ModelResponse {
                message: Message {
                    role: Role::Assistant,
                    content: vec![Content::ToolCall(
                        tilo_model_gateway::host_backend::protocol::ToolCall {
                            id: "call-1".into(),
                            name: "tilo_ls".into(),
                            input: serde_json::json!({}),
                            extra_content: None,
                        },
                    )],
                },
                stop_reason: StopReason::ToolCalls,
                usage: Usage::default(),
                cost_micros: 0,
            }
        } else {
            words("The plan is ready for you.")
        };
        Ok(answer)
    }

    fn model(&self) -> &'static str {
        "scripted"
    }
}

/// A model that writes a sentence and, while it writes, its person stops the turn: what it
/// wrote is all that came.
struct Stopping {
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl PlanTurns for Stopping {
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: std::time::Instant,
        retry: bool,
    ) -> Result<ModelResponse, ModelError> {
        self.turn_streaming(request, key, deadline, retry, &mut |_| {})
    }

    fn turn_streaming(
        &mut self,
        _: &ModelRequest,
        _: &str,
        _: std::time::Instant,
        _: bool,
        written: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, ModelError> {
        written(StreamEvent::TextDelta {
            text: "The launch is ".into(),
        });
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(words("never read"))
    }

    fn model(&self) -> &'static str {
        "stopping"
    }
}

/// A model whose call breaks off in the middle, in a way asking again does not cure.
struct Breaking;

impl PlanTurns for Breaking {
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: std::time::Instant,
        retry: bool,
    ) -> Result<ModelResponse, ModelError> {
        self.turn_streaming(request, key, deadline, retry, &mut |_| {})
    }

    fn turn_streaming(
        &mut self,
        _: &ModelRequest,
        _: &str,
        _: std::time::Instant,
        _: bool,
        written: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, ModelError> {
        written(StreamEvent::TextDelta {
            text: "The launch is ".into(),
        });
        Err(ModelError::new(ErrorKind::Authentication))
    }

    fn model(&self) -> &'static str {
        "breaking"
    }
}

type Report = (String, Option<u64>, Option<u64>);
/// The run whose calls a turn named as its steps, and the resource it left out of them.
type Noted = (Option<uuid::Uuid>, String);
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_turn_of_a_persons_own_agent_is_answered_on_their_device() {
    let scratch = tempfile::tempdir().unwrap();
    let (server, workspace, person) = scout_on_a_device(scratch.path()).await;

    // The person writes to it in their direct conversation with it, and the agent's trigger
    // invokes its answer with that change.
    let wrote = message_written(&workspace, &person, "what is planned?");
    let provider = chat_provider();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let model: Model = {
        let asked = Arc::clone(&asked);
        Arc::new(move || {
            Some(Box::new(Scripted {
                asked: Arc::clone(&asked),
            }) as Box<dyn PlanTurns>)
        })
    };
    let agents = ServerAgents::on_device(
        server.workspaces().clone(),
        provider.clone(),
        Arc::new(FixedKeys),
    )
    .scripted(model);
    let invocation = tilo_actions::InvocationId::new();
    let reported: Arc<Mutex<Vec<Report>>> = Arc::default();
    let noted: Arc<Mutex<Vec<Noted>>> = Arc::default();
    let progress = {
        let reported = Arc::clone(&reported);
        Arc::new(move |phase: &str, done: Option<u64>, total: Option<u64>| {
            reported
                .lock()
                .unwrap()
                .push((phase.to_owned(), done, total));
        })
    };
    let started = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered_reporting(
            &workspace,
            SCOUT,
            tilo_workspace_service::work::Where::of(&wrote)
                .expect("a message is a change an agent answers"),
            wrote,
            person.clone(),
            (invocation, Arc::default()),
            tilo_workspace_service::work::TurnReports {
                progress,
                steps: {
                    let noted = Arc::clone(&noted);
                    Arc::new(
                        move |run: &tilo_actions::remote::Caller, leaves_out: &str| {
                            noted
                                .lock()
                                .unwrap()
                                .push((run.execution_id(), leaves_out.to_owned()));
                        },
                    )
                },
            },
        ),
    )
    .await
    .expect("the turn ends")
    .unwrap();
    assert!(
        matches!(started, tilo_workspace_service::work::Started::Taken(_)),
        "this device took the turn: {started:?}"
    );
    // Its invocation says it started, and how far it got through its calls.
    let reported = reported.lock().unwrap().clone();
    assert!(
        reported.first() == Some(&("working".to_owned(), Some(0), None))
            && reported
                .iter()
                .any(|(phase, done, total)| phase == "working"
                    && done.is_some_and(|done| done > 0)
                    && total.is_some_and(|total| total > 0))
    );

    // Its run's calls are its steps, all but its reply into the conversation it answers.
    let noted = noted.lock().unwrap().clone();
    assert!(
        matches!(noted.as_slice(), [(Some(_), leaves_out)] if leaves_out.starts_with("tl:so.tilo.chat:")),
        "the turn names its run's calls as its steps: {noted:?}"
    );

    // The model was told the person's day and what was asked, on this device.
    let requests = asked.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "one tool call and one answer");
    let system = requests[0]
        .messages
        .iter()
        .find(|message| message.role == Role::System)
        .map(text_of)
        .unwrap_or_default();
    assert!(
        system.contains("Today is"),
        "the model reads the day: {system}"
    );
    assert!(
        requests[0]
            .messages
            .iter()
            .any(|message| text_of(message).contains("what is planned?")),
        "the model reads what the person asked"
    );

    // The reply is a message of Chat answering the person's, naming the turn's invocation, and
    // the answer is written into it, all as the agent.
    let invoked = provider.asked();
    let sent = invoked
        .iter()
        .find(|request| request.target.address.action == "send")
        .unwrap_or_else(|| panic!("the reply is sent: {invoked:?}"));
    assert_eq!(
        argument(sent, "turn"),
        Value::String(invocation.to_string())
    );
    assert_eq!(
        argument(sent, "reply_to")["id"],
        Value::String("asked-1".to_owned()),
        "it answers the message that asked"
    );
    assert_eq!(
        last_edit(&invoked),
        "I look through the workspace first.\n\nThe plan is ready for you.",
        "what it said before its tool stays, and the answer stands below it: {invoked:?}"
    );
    assert!(
        provider
            .callers()
            .iter()
            .any(|caller| caller.acting().agent_id() == Some(SCOUT)),
        "every call is the agent's own"
    );
}

/// A turn its person stops while its model writes keeps what came in its reply, and says below
/// it that it was stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stopped_reply_keeps_what_came_and_says_it_was_stopped() {
    let scratch = tempfile::tempdir().unwrap();
    let (server, workspace, person) = scout_on_a_device(scratch.path()).await;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let provider = chat_provider();
    let model: Model = {
        let stop = Arc::clone(&stop);
        Arc::new(move || {
            Some(Box::new(Stopping {
                stop: Arc::clone(&stop),
            }) as Box<dyn PlanTurns>)
        })
    };
    let agents = ServerAgents::on_device(
        server.workspaces().clone(),
        provider.clone(),
        Arc::new(FixedKeys),
    )
    .scripted(model);
    let invocation = tilo_actions::InvocationId::new();
    let wrote = message_written(&workspace, &person, "plan the launch");
    let started = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered(
            &workspace,
            SCOUT,
            tilo_workspace_service::work::Where::of(&wrote)
                .expect("a message is a change an agent answers"),
            wrote,
            person.clone(),
            (invocation, stop),
        ),
    )
    .await
    .expect("the turn ends")
    .unwrap();
    assert!(
        matches!(started, tilo_workspace_service::work::Started::Taken(_)),
        "this device took the turn: {started:?}"
    );

    assert_eq!(
        last_edit(&provider.asked()),
        "The launch is\n\nI was stopped.",
        "the reply keeps what came and says below it that it was stopped"
    );
}

/// A turn whose model call breaks off in the middle keeps what came in its reply, and says below
/// it, in plain words, why it could not go on. It is not kept done: its answer fails with that
/// reason, so the trigger's one retry asks it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reply_that_breaks_off_keeps_what_came_and_says_why() {
    let scratch = tempfile::tempdir().unwrap();
    let (server, workspace, person) = scout_on_a_device(scratch.path()).await;
    let provider = chat_provider();
    let model: Model = Arc::new(|| Some(Box::new(Breaking) as Box<dyn PlanTurns>));
    let agents = ServerAgents::on_device(
        server.workspaces().clone(),
        provider.clone(),
        Arc::new(FixedKeys),
    )
    .scripted(model);
    let invocation = tilo_actions::InvocationId::new();
    let wrote = message_written(&workspace, &person, "plan the launch");
    let started = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered(
            &workspace,
            SCOUT,
            tilo_workspace_service::work::Where::of(&wrote)
                .expect("a message is a change an agent answers"),
            wrote,
            person.clone(),
            (invocation, Arc::default()),
        ),
    )
    .await
    .expect("the turn ends");
    let why = started.expect_err("a turn whose model gave no answer fails, so it is asked again");
    assert_eq!(
        why,
        "My model did not answer: Provider authentication failed; check the credential in \
         Settings",
        "the turn fails with the reason it could not go on"
    );

    assert_eq!(
        last_edit(&provider.asked()),
        "The launch is\n\nMy model did not answer: Provider authentication failed; check the \
         credential in Settings",
        "the reply keeps what came and says below it why its model gave no answer"
    );
}

/// A real failed provider turn (permanent authentication refusal) records one Chat reply and marks
/// the turn done so an automatic re-trigger does not duplicate it; an explicit retry after fixing
/// the provider recovers and executes its tool call cleanly, and a subsequent user message in the
/// same conversation triggers and completes with its own `reply_to` and `turn`.
///
/// Verified strictly through structured `Started` / `TurnFailure` results, recorded model calls,
/// and Chat tool invocations (`send`, `edit`, `reply_to`, `turn`) with no fixed English fragment
/// assertions.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_provider_turn_recovers_on_explicit_retry_and_next_message() {
    let scratch = tempfile::tempdir().unwrap();
    let (server, workspace, person) = scout_on_a_device(scratch.path()).await;
    let provider = chat_provider();
    let fail_provider = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let model: Model = {
        let fail_provider = Arc::clone(&fail_provider);
        let asked = Arc::clone(&asked);
        Arc::new(move || {
            if fail_provider.load(std::sync::atomic::Ordering::SeqCst) {
                Some(Box::new(Breaking) as Box<dyn PlanTurns>)
            } else {
                Some(Box::new(Scripted {
                    asked: Arc::clone(&asked),
                }) as Box<dyn PlanTurns>)
            }
        })
    };
    let agents = ServerAgents::on_device(
        server.workspaces().clone(),
        provider.clone(),
        Arc::new(FixedKeys),
    )
    .scripted(model);

    let first_msg = message_written(&workspace, &person, "plan the launch");
    let first_place = tilo_workspace_service::work::Where::of(&first_msg).unwrap();
    let inv_fail = tilo_actions::InvocationId::new();
    let failed = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered_turn(
            &workspace,
            SCOUT,
            first_place.clone(),
            first_msg.clone(),
            person.clone(),
            (inv_fail, Arc::default()),
            tilo_workspace_service::work::TurnReports::default(),
            false,
        ),
    )
    .await
    .expect("first turn ends")
    .expect_err("permanent provider auth failure returns Err(TurnFailure)");
    assert!(
        !failed.retryable,
        "provider authentication failure must be marked non-retryable: {failed:?}"
    );
    let sends_after_fail: Vec<_> = provider
        .asked()
        .into_iter()
        .filter(|req| req.target.address.action == "send")
        .collect();
    assert_eq!(
        sends_after_fail.len(),
        1,
        "failed provider turn writes strictly one Chat reply"
    );
    assert_eq!(
        argument(&sends_after_fail[0], "turn"),
        Value::String(inv_fail.to_string())
    );
    assert_eq!(
        argument(&sends_after_fail[0], "reply_to")["id"],
        Value::String("asked-1".to_owned())
    );

    // An automatic re-trigger for the same change must not duplicate the error reply.
    let inv_dup = tilo_actions::InvocationId::new();
    let retriggered = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered_turn(
            &workspace,
            SCOUT,
            first_place.clone(),
            first_msg.clone(),
            person.clone(),
            (inv_dup, Arc::default()),
            tilo_workspace_service::work::TurnReports::default(),
            false,
        ),
    )
    .await
    .expect("automatic re-trigger ends")
    .expect("already-handled turn returns Ok(Elsewhere)");
    assert!(
        matches!(
            retriggered,
            tilo_workspace_service::work::Started::Elsewhere(_)
        ),
        "automatic re-trigger must be Elsewhere, got {retriggered:?}"
    );
    assert_eq!(
        provider
            .asked()
            .iter()
            .filter(|req| req.target.address.action == "send")
            .count(),
        1,
        "automatic re-trigger must not send a duplicate reply"
    );

    // Fix the provider and perform an explicit user retry (`explicit_retry = true`).
    fail_provider.store(false, std::sync::atomic::Ordering::SeqCst);
    let inv_retry = tilo_actions::InvocationId::new();
    let retried = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered_turn(
            &workspace,
            SCOUT,
            first_place,
            first_msg,
            person.clone(),
            (inv_retry, Arc::default()),
            tilo_workspace_service::work::TurnReports::default(),
            true,
        ),
    )
    .await
    .expect("explicit retry ends")
    .expect("explicit retry succeeds once provider recovers");
    assert!(
        matches!(retried, tilo_workspace_service::work::Started::Taken(_)),
        "explicit retry must bypass Done and claim the turn: {retried:?}"
    );
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "explicit retry executes tool call then final answer"
    );
    let invoked_after_retry = provider.asked();
    let sends_after_retry: Vec<_> = invoked_after_retry
        .iter()
        .filter(|req| req.target.address.action == "send")
        .collect();
    assert_eq!(
        sends_after_retry.len(),
        1,
        "explicit retry reuses the existing Chat reply in place instead of posting a duplicate bubble"
    );
    let edits_after_retry: Vec<_> = invoked_after_retry
        .iter()
        .filter(|req| req.target.address.action == "edit")
        .collect();
    assert!(
        edits_after_retry.len() >= 2,
        "explicit retry updates the reused reply via Chat edit"
    );
    let final_retry_edit = edits_after_retry.last().unwrap();
    assert_eq!(
        final_retry_edit.target.address.resource, "tl:so.tilo.chat:reply-1",
        "explicit retry edits the existing reply resource in place"
    );
    let failed_body_val = argument(edits_after_retry[0], "body");
    let failed_body = failed_body_val.as_str().unwrap_or_default();
    let recovered_body_val = argument(final_retry_edit, "body");
    let recovered_body = recovered_body_val.as_str().unwrap_or_default();
    assert!(
        !recovered_body.is_empty() && recovered_body != failed_body,
        "explicit retry replaces the failed reply body with the recovered answer"
    );
    assert_eq!(
        argument(final_retry_edit, "turn"),
        Value::String(inv_retry.to_string()),
        "reused reply links its updated turn to the explicit retry invocation"
    );
    assert_eq!(
        argument(sends_after_retry[0], "reply_to")["id"],
        Value::String("asked-1".to_owned()),
        "single visible reply remains linked to asked-1"
    );

    // A subsequent user message in the same conversation triggers cleanly on its own change.
    let mut second_msg = message_written(&workspace, &person, "now summarize the launch");
    second_msg.record = "asked-2".to_owned();
    second_msg.change = "change-2".to_owned();
    if let Some(item) = second_msg.item.as_mut() {
        item.id = "asked-2".to_owned();
    }
    let second_place = tilo_workspace_service::work::Where::of(&second_msg).unwrap();
    let inv_next = tilo_actions::InvocationId::new();
    let next_started = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        agents.triggered_turn(
            &workspace,
            SCOUT,
            second_place,
            second_msg,
            person.clone(),
            (inv_next, Arc::default()),
            tilo_workspace_service::work::TurnReports::default(),
            false,
        ),
    )
    .await
    .expect("next message turn ends")
    .expect("next message succeeds after earlier failure");
    assert!(
        matches!(
            next_started,
            tilo_workspace_service::work::Started::Taken(_)
        ),
        "next message claims a fresh turn: {next_started:?}"
    );
    let sends_after_next: Vec<_> = provider
        .asked()
        .into_iter()
        .filter(|req| req.target.address.action == "send")
        .collect();
    assert_eq!(
        sends_after_next.len(),
        2,
        "next message writes its own fresh reply"
    );
    assert_eq!(
        argument(&sends_after_next[1], "turn"),
        Value::String(inv_next.to_string())
    );
    assert_eq!(
        argument(&sends_after_next[1], "reply_to")["id"],
        Value::String("asked-2".to_owned())
    );
}

/// What the trigger hands on when `person` wrote `text` to the agent in their direct
/// conversation with it in `workspace`.
fn message_written(
    workspace: &str,
    person: &str,
    text: &str,
) -> tilo_automation::dispatch::DocumentEvent {
    tilo_automation::dispatch::DocumentEvent {
        invoked: None,
        workspace: workspace.to_owned(),
        record: "asked-1".to_owned(),
        app: CHAT.to_owned(),
        kind: tilo_workspace_service::agent_shortcuts::MESSAGE.to_owned(),
        change: "change-1".to_owned(),
        actor: tilo_member_types::Acting::person(person.to_owned()),
        did: tilo_actions::Did::verb(
            tilo_actions::ActionKey::new(
                CHAT,
                tilo_workspace_service::agent_shortcuts::MESSAGE,
                "send",
            ),
            [],
        ),
        arguments: serde_json::Map::new(),
        item: Some(tilo_automation::dispatch::ItemRef {
            kind: tilo_workspace_service::agent_shortcuts::MESSAGE.to_owned(),
            id: "asked-1".to_owned(),
            label: String::new(),
        }),
        before: None,
        after: Some(serde_json::json!({
            "body": text,
            "$in": {"$id": "direct-1", "people": [{"person": person}, {"agent": {"id": SCOUT, "person": person}}]},
        })),
        origin: None,
        caused_by: None,
        incoming_message: false,
        housekeeping: false,
        shortcut: None,
        invocation: None,
    }
}

/// The text of `message`, whichever content part it holds it in.
fn text_of(message: &Message) -> String {
    message
        .content
        .iter()
        .filter_map(|content| match content {
            Content::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The argument `name` of `request`, as JSON.
fn argument(request: &InvokeRequest, name: &str) -> Value {
    match &request.argument {
        tilo_actions::remote::InvokeArgument::Json(arguments) => {
            arguments.get(name).cloned().unwrap_or(Value::Null)
        }
        other => panic!("the call carries JSON arguments: {other:?}"),
    }
}
