//! Opt-in replay of a fictional person's device snapshots. The outside scorer
//! owns all expectations. Here we only observe the production analyzer and the
//! requests it makes to a recording destination, never run a task or send mail.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "invalid benchmark inputs and fixture failures must stop the run"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::num::NonZeroU16;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tilo_actions::ActionOutput;
use tilo_actions::remote::person_device_context::{
    CalendarEventItem, DeviceContextSections, DeviceContextStatus, FileProjectItem, MailThreadItem,
    MessageThreadItem, NoteItem, OpenLoopItem, OpenLoopState, ProfileData, SyncDeviceContext,
};
use tilo_actions::remote::{
    Caller, InvokeArgument, InvokeRequest, ReceiptStatus, TestProvider, person_initiative as pi,
};
use tilo_clock::testing::{OwnProcess, hold_wall_everywhere};
use tilo_clock::time::{Duration, SystemTime, UNIX_EPOCH};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::scripted::Linking;
use tilo_person_services::model_answers::{AllowedDestination, DestinationPolicy};
use tilo_person_services::person_device_context::OpenLoopsBook;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_service::workspaces::{Workspaces, fixtures::host_dispatch};

use crate::agents::{
    EngineActions, FixedKeys, ServerAgents, assistant, device_turn_tests, initiative::Initiative,
    invocation_of,
};

// Reject the evaluation file itself, including any answer keys or day labels.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    person: Person,
    days: Vec<Day>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Person {
    name: String,
    role: String,
    email: String,
    timezone: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Day {
    at: String,
    events: Vec<Event>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    id: String,
    source: String,
    at: String,
    from: String,
    subject: String,
    text: String,
    start: Option<String>,
    end: Option<String>,
}

fn wall(at: &str) -> SystemTime {
    let ms = at.parse::<jiff::Timestamp>().unwrap().as_millisecond();
    UNIX_EPOCH
        .checked_add(Duration::from_millis(ms.try_into().unwrap()))
        .unwrap()
}

impl Scenario {
    fn read() -> Self {
        let path = std::env::var_os("TILO_BENCH_SCENARIO").unwrap();
        let file = std::fs::File::open(path).unwrap();
        let meta = file.metadata().unwrap();
        assert!(meta.is_file() && meta.len() <= 1_048_576);
        let input: Self = serde_json::from_reader(file).expect("a stripped fictional scenario");
        assert!(input.person.email.ends_with(".example"));
        let mut previous = UNIX_EPOCH;
        let mut seen = BTreeSet::new();
        for day in &input.days {
            let at = wall(&day.at);
            assert!(at > previous);
            for event in &day.events {
                assert!(event.from.ends_with(".example"));
                assert!(!event.id.is_empty() && seen.insert(&event.id));
                assert!(wall(&event.at) <= at, "event has not arrived yet");
                if event.source == "calendar" {
                    let start = wall(event.start.as_deref().expect("calendar start"));
                    let end = wall(event.end.as_deref().expect("calendar end"));
                    assert!(start < end);
                }
            }
            previous = at;
        }
        input
    }
}

/// Append in arrival order. Keep the fixture's opaque event ids outside every
/// model input and translate the source numbers back for the scorer separately.
fn append(sections: &mut DeviceContextSections, event: &Event, me: &str) -> String {
    let mine = event.from.eq_ignore_ascii_case(me);
    let (kind, number) = match event.source.as_str() {
        "mail" => {
            let items = sections.mail.get_or_insert_default();
            items.push(MailThreadItem {
                sender: event.from.clone(),
                sender_address: event.from.clone(),
                subject: event.subject.clone(),
                mailbox: if mine { "Sent" } else { "Inbox" }.into(),
                direction: if mine { "outbound" } else { "inbound" }.into(),
                date_iso: event.at.clone(),
                count_30d: 1,
                body: event.text.clone(),
                ..Default::default()
            });
            ("mail", items.len())
        }
        "messages" => {
            let items = sections.messages.get_or_insert_default();
            let sender = if mine { "Me" } else { &event.from };
            items.push(MessageThreadItem {
                contact_name: event.from.clone(),
                handle: event.from.clone(),
                service: "Messages".into(),
                message_count_30d: 1,
                last_message_iso: event.at.clone(),
                recent_snippets: vec![format!("{sender}: {} — {}", event.subject, event.text)],
                ..Default::default()
            });
            ("msg", items.len())
        }
        "calendar" => {
            let items = &mut sections.calendar.get_or_insert_default().events;
            items.push(CalendarEventItem {
                title: event.subject.clone(),
                start_iso: event.start.clone().unwrap(),
                end_iso: event.end.clone().unwrap(),
                notes_excerpt: format!("From {}: {}", event.from, event.text),
                ..Default::default()
            });
            ("cal", items.len())
        }
        "notes" => {
            let items = sections.notes.get_or_insert_default();
            items.push(NoteItem {
                title: event.subject.clone(),
                modified_iso: event.at.clone(),
                excerpt: event.text.clone(),
                ..Default::default()
            });
            ("note", items.len())
        }
        "project" => {
            let items = sections.files.get_or_insert_default();
            items.push(FileProjectItem {
                name: event.subject.clone(),
                kind: "project".into(),
                modified_iso: event.at.clone(),
                detail: format!("From {}: {}", event.from, event.text),
                ..Default::default()
            });
            ("file", items.len())
        }
        _ => panic!("unsupported fictional source"),
    };
    // Even the smallest production section limit for these sources is 150.
    assert!(number <= 150, "fixture exceeds the analyzer's source limit");
    format!("src:{kind}-{number:03}")
}

async fn engine(ws: &Workspaces, workspace: &str, broker: &Arc<TestProvider>) -> ServerAgents {
    let port: NonZeroU16 = std::env::var("TILO_BENCH_PORT").unwrap().parse().unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/v1");
    let model = std::env::var("TILO_BENCH_MODEL").unwrap();
    assert!(!model.trim().is_empty());
    let agents = ServerAgents::on_device(ws.clone(), broker.clone(), Arc::new(FixedKeys));
    let services = PersonServices::of(ws);
    services
        .set_workspace_destinations(
            WorkspaceId::parse(workspace).unwrap(),
            DestinationPolicy::Only(vec![AllowedDestination::Endpoint(endpoint.clone())]),
        )
        .unwrap();
    services.call_private_model_addresses(true);
    // Linking only populates this temporary workspace's settings. No scripted
    // answers, credential or alternative transport are installed in its gateway.
    services
        .link_model_for(
            workspace,
            &Linking {
                name: "Fictional replay",
                protocol: agent_provider_config::ProviderProtocol::OpenAiCompatible,
                endpoint: &endpoint,
                key: None,
                models: &[&model],
            },
            true,
        )
        .await
        .unwrap();

    let _ = host_dispatch(ws);
    let cert = ws.device_cert().clone();
    let owner =
        Caller::authenticated(cert.user_public_key, cert.device_public_key).in_workspace(workspace);
    let destination = broker.clone();
    let initiative = Initiative::manual_on_device(
        ws,
        EngineActions::new(broker.clone(), Arc::new(FixedKeys)),
        move |caller, seen| {
            assert_eq!(seen, &cert);
            assert_eq!(caller.device_public_key(), Some(&cert.device_public_key));
            Ok(destination.clone())
        },
    );
    let request = invocation_of(
        pi::target(pi::PROPOSALS, pi::SET_CONTEXT_SUGGESTIONS),
        InvokeArgument::Json(
            json!({"enabled":true,"draftSeconds":45})
                .as_object()
                .unwrap()
                .clone(),
        ),
    );
    let receipt = ws
        .providers()
        .get(pi::PROVIDER)
        .unwrap()
        .answers
        .invoke(&owner, request)
        .await
        .unwrap()
        .unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("the fictional owner could not enable drafts")
    };
    let grant: pi::Proposals = serde_json::from_value(output.value.unwrap()).unwrap();
    assert!(grant.context_suggestions && grant.draft_seconds == 45);
    agents.with_initiative(initiative)
}

// Simulate only the receiving app's acknowledgments so a later observation
// can address an existing task. No handler executes its requested work.
fn acknowledge(request: &InvokeRequest) -> ActionOutput {
    ActionOutput {
        value: match request.target.address.action.as_str() {
            "submit_assignment" => Some(json!({
                "app":"so.tilo.tasks", "kind":"tl.so.tilo.tasks.Task",
                "id":format!("root-tasks/{}", request.invocation)
            })),
            "refresh_assignment" => Some(json!("updated")),
            "retire_assignment" => Some(json!("retired")),
            "new_task" => Some(json!({
                "made":[{"address":format!("tl:so.tilo.tasks:{}", request.invocation)}]
            })),
            _ => None,
        },
        ..Default::default()
    }
}

fn attempt(request: &InvokeRequest) -> Value {
    let args = request.argument.object_or_empty();
    let mut arguments = serde_json::Map::new();
    for field in [
        "source",
        "submission",
        "anchor",
        "revision",
        "previous_revision",
        "goal",
        "seconds",
        "independent",
        "snapshot",
        "title",
        "notes",
    ] {
        if let Some(value) = args.get(field) {
            arguments.insert(field.to_owned(), value.clone());
        }
    }
    json!({
        "action":request.target.address.action,
        "resource":request.target.address.resource,
        "arguments":arguments,
        "simulatedDestination":true,
    })
}

fn observations(
    before: &[OpenLoopItem],
    book: &OpenLoopsBook,
    status: &DeviceContextStatus,
    attempted: bool,
    calls: &[InvokeRequest],
) -> Value {
    let day = status.devices.first().expect("the synced fictional device");
    let outcome = if status.distillation_stage.as_deref() == Some("failed") {
        "failed"
    } else if status.distillation_pending || day.distilled_hash != day.content_hash {
        "pending"
    } else if attempted {
        "completed"
    } else {
        "unchanged"
    };
    let mut new = Vec::new();
    let mut changed = Vec::new();
    let mut resolved = Vec::new();
    for item in &book.items {
        let Some(old) = before.iter().find(|old| old.id == item.id) else {
            new.push(item);
            continue;
        };
        // A scan refreshes these even when the conclusion has not changed.
        let mut prior = old.clone();
        prior.last_verified_at_ms = item.last_verified_at_ms;
        prior.updated_at_ms = item.updated_at_ms;
        if item.state == OpenLoopState::Resolved && old.state != OpenLoopState::Resolved {
            resolved.push(item);
        } else if &prior != item {
            changed.push(item);
        }
    }
    let actions: Vec<_> = calls.iter().map(attempt).collect();
    let follow_up: Vec<_> = calls
        .iter()
        .filter(|call| call.target.address.action == "refresh_assignment")
        .map(attempt)
        .collect();
    let dossier = book.executive_dossier.as_ref();
    json!({
        "status":outcome, "stage":status.distillation_stage,
        "failure":(outcome == "failed").then_some(&status.distillation_detail),
        "items":book.items, "newItems":new, "changedItems":changed, "resolvedItems":resolved,
        "attempts":actions, "followUp":follow_up,
        "decisions":dossier.map(|d| d.decisions.as_slice()).unwrap_or_default(),
        "delegations":dossier.map(|d| d.delegations.as_slice()).unwrap_or_default(),
        "blockers":book.blockers, "plans":book.plans,
        "factsKept":day.distilled_facts_count,
    })
}

fn device_snapshot(sections: &DeviceContextSections) -> SyncDeviceContext {
    SyncDeviceContext {
        device_id: "fictional-device".into(),
        device_name: "Mac".into(),
        platform: "macOS".into(),
        os_version: String::new(),
        content_hash: String::new(),
        enabled_sources: sections.present_sources(),
        clear_disabled: true,
        sections: sections.clone(),
        transfer: None,
        base_hash: None,
        scan_revision: None,
    }
}

async fn replay(process: OwnProcess, scenario: Scenario) -> Value {
    let _initial = hold_wall_everywhere(process, wall(&scenario.days.first().unwrap().at));
    let scratch = tempfile::tempdir().unwrap();
    let (server, workspace, _) = device_turn_tests::scout_on_a_device(scratch.path()).await;
    server.away();
    let ws = server.workspaces();
    let workspace_id = WorkspaceId::parse(&workspace).unwrap();
    let owner = ws.device_cert().user_public_key;
    assert!(super::owns_workspace(ws, &owner, &workspace).await);
    let assistant = assistant::assistant_of(ws, &workspace, &owner)
        .await
        .unwrap()
        .unwrap();
    let services = PersonServices::of(ws);
    let broker = Arc::new(TestProvider::new().completing(acknowledge));
    let agents = engine(ws, &workspace, &broker).await;
    let person = scenario.person;
    let mut sections = DeviceContextSections {
        profile: Some(ProfileData {
            full_name: person.name,
            job_title: person.role,
            timezone: person.timezone,
            emails: vec![person.email.clone()],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut days = Vec::new();
    let mut source_map = BTreeMap::new();
    let mut previous = Vec::new();
    let mut seen_facts = BTreeSet::new();
    for day in scenario.days {
        let _day = hold_wall_everywhere(process, wall(&day.at));
        let started = tilo_clock::now();
        let received = !day.events.is_empty();
        for event in day.events {
            let citation = append(&mut sections, &event, &person.email);
            assert!(source_map.insert(citation, event.id).is_none());
        }
        if received {
            services
                .sync_device_context((&owner, Some(&workspace)), device_snapshot(&sections))
                .await
                .unwrap();
        }
        let mut pending = services
            .person_pending_device_distillation(&owner, Some(&workspace))
            .await;
        if pending.is_none() {
            pending = services
                .person_live_reconciliation_due(&owner, Some(&workspace), 3_600_000)
                .await;
        }
        let attempted = pending.is_some();
        if let Some(pending) = pending {
            assert!(
                pending.sections == sections,
                "source positions changed on sync"
            );
            // The daemon normally spawns this future. Await that same future
            // here so publication and dispatch both finish before the next day.
            Box::pin(agents.run_device_context_distillation(
                workspace.clone(),
                workspace_id,
                owner,
                assistant.clone(),
                pending,
            ))
            .await;
        }
        let status = services.person_device_context_status(&owner, Some(&workspace));
        let book = services.read_device_open_loops(&owner);
        let mut observed = observations(&previous, &book, &status, attempted, &broker.take_asked());
        // Observe the actual learned resource. A device summary may simply be
        // a fallback assembled from raw inputs and is never a model discovery.
        let mut new_facts = Vec::new();
        if let Some(learned) = services.learned_about(&workspace) {
            for (_, fact) in learned.facts.iter() {
                if seen_facts.insert(fact.text.clone()) {
                    new_facts.push(json!({"text":fact.text, "source":fact.source}));
                }
            }
        }
        observed["newFacts"] = Value::Array(new_facts);
        observed["at"] = json!(day.at);
        observed["sourceMap"] = json!(source_map);
        observed["elapsedMs"] = json!(u64::try_from(started.elapsed().as_millis()).unwrap());
        previous = book.items;
        days.push(observed);
    }
    server.shutdown().await;
    json!({"days":days, "simulatedDestination":true})
}

#[test]
#[ignore = "requires a stripped fictional scenario and an explicitly started loopback model"]
fn replay_assistant_days() {
    tilo_test_env::in_own_process(module_path!(), "replay_assistant_days", || {
        let process = OwnProcess::of_a_test_in_its_own_process();
        let scenario = Scenario::read();
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let output = options
            .open(std::env::var_os("TILO_BENCH_OBSERVATIONS").unwrap())
            .unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .enable_all()
            .build()
            .unwrap();
        let observations = runtime.block_on(replay(process, scenario));
        serde_json::to_writer(output, &observations).unwrap();
    });
}
