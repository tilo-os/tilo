//! A worker uses the references in its assignment verbatim, on the turn that received them.

use std::sync::Arc;

use serde_json::json;
use tilo_action_policy::{Answer, agent_answers::AnswerScope};
use tilo_action_types::ActionKind;
use tilo_app_host::agents::task_work::Work;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::protocol::Content;
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Events, ModelProvider, ProviderCall, ProviderFuture};
use tilo_runtime::RuntimeServices as _;
use tilo_workspace_service::agent_shortcuts::{TASK, TASKS};

use super::{SCOUT_ID, asked, host, make_scout, read_record, tool_answers};
use crate::language::hosted_agent_terminal::{answer, invocations};

const NOTES: &str = "so.tilo.notes";

/// Only the model is scripted. It has no access to the ids returned to the person.
struct Worker(Arc<ScriptedProvider>);

impl ModelProvider for Worker {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        if self.0.asked().is_empty() {
            let path = |prefix| {
                call.request
                    .messages
                    .iter()
                    .flat_map(|m| &m.content)
                    .find_map(|part| {
                        let Content::Text { text } = part else {
                            return None;
                        };
                        text.split_once(prefix)?
                            .1
                            .split_once('`')
                            .map(|(path, _)| path)
                    })
                    .unwrap_or_default()
            };
            let task = path("in Tasks (`");
            let note = path("in Notes (`");
            self.0.then(Reply::tool_call(
                "list",
                "tilo_ls",
                json!({
                    "paths": [format!("{task}#label"), format!("{note}#add_text")]
                }),
            ));
            self.0.then(Reply::tool_call(
                "read",
                "tilo_read",
                json!({"paths": [task, note]}),
            ));
            self.0.then(Reply::tool_call(
                "work",
                "tilo_do",
                json!({"calls": [
                    {"path": format!("{note}#add_text"), "args": {"text":"Use the east gate."}},
                    {"path": format!("{task}#label"), "args": {"name":"delivery"}},
                    {"path": format!("{note}#export_markdown")}
                ]}),
            ));
            self.0.then(Reply::tool_call(
                "rename",
                "tilo_do",
                json!({
                    "path": format!("{note}#retitle"), "args":{"title":"Other"}
                }),
            ));
            self.0.then(Reply::text("I recorded the entrance."));
        }
        self.0.answer(call, events)
    }
}

#[test]
fn a_worker_can_act_on_the_task_and_note_it_was_given() {
    host::run_with(&["tasks", "notes", "discussion"], |host| async move {
        let host = host.as_ref();
        make_scout(host).await;
        let rename = AnswerScope::action(NOTES, "tl.so.tilo.notes.Note", "retitle");
        answer(host, (&rename, ActionKind::Undoable), Answer::Deny).await;
        let script = host.scripted_models([]);
        PersonServices::of(host.daemon().workspaces())
            .answer_models_with(Arc::new(Worker(script.clone())));
        let person = tilo_mcp::McpServer::for_person(
            host.daemon().action_provider().unwrap(),
            host.workspace().to_owned(),
            host.person(),
        )
        .with_programs_on_device();
        let create = |path: &'static str, args| {
            person.typed("tilo_do", json!({"path":path,"args":args}), None)
        };
        // The same names already exist. Neither is the worker's record.
        let other = create(
            "so.tilo.notes#new_note",
            json!({"title":"#2 Delivery","body":"Old entrance"}),
        )
        .await
        .unwrap();
        let previous = create("so.tilo.tasks#new_task", json!({"title":"Delivery"}))
            .await
            .unwrap();
        let assigned = create(
            "so.tilo.tasks#new_task",
            json!({
                "title":"Delivery", "notes":"Find the entrance",
                "assignee":tilo_member_types::MemberId::agent(SCOUT_ID, host.person())
            }),
        )
        .await
        .unwrap();
        assert_eq!(assigned["status"], "ok", "{assigned}");
        asked(&script, 5).await;
        let calls = script.asked();
        let results = tool_answers(&calls[4].request);
        let [(list, false), (read, false), (work, false), (refused, true)] = results.as_slice()
        else {
            panic!("expected successful listing, reading and work, then a refusal: {results:?}")
        };
        assert!(list.contains("name") && list.contains("text"), "{list}");
        assert!(
            read.contains("Find the entrance") && read.contains("Still open"),
            "{read}"
        );
        assert!(work.contains("Use the east gate."), "{work}");
        assert!(refused.starts_with("not_permitted:"), "{refused}");

        // Compare the worker's steps with what Tasks actually saved for later sessions.
        let id = assigned["result"]["id"].as_str().unwrap();
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        let command = collab_types::store::wire::Command::Content {
            kind: TASK.to_owned(),
            id: id.to_owned(),
        };
        let Ok(collab_types::store::wire::Reply::Content(Some(task))) = workspaces
            .read_store_as(host.workspace(), host.person(), &command)
            .await
        else {
            panic!("the person can read the assigned task")
        };
        let saved = Work::where_kept(workspaces, host.workspace(), task.get("work")).await;
        let note = &saved.note;
        assert!(note.starts_with("tl:so.tilo.notes:"), "{saved:?}");
        let steps = invocations(host).await;
        for action in [format!("{note}#add_text"), format!("tl:{TASKS}:{id}#label")] {
            assert!(
                steps.iter().any(|step| {
                    step.by.kind == "agent"
                        && step.by.id.as_deref() == Some(SCOUT_ID)
                        && step.action.as_deref() == Some(action.as_str())
                        && step.failure.is_none()
                }),
                "missing agent step {action}: {steps:?}"
            );
        }
        let read = |app, record| read_record(host, host.workspace(), host.person(), app, record);
        let kept = read(NOTES, note).await;
        assert_eq!(kept["fields"]["title"], "#2 Delivery");
        assert!(
            kept["fields"]["body"]
                .as_str()
                .unwrap()
                .contains("Use the east gate.")
        );
        let other_id = format!("tl:{NOTES}:{}", other["result"]["id"].as_str().unwrap());
        let other = read(NOTES, &other_id).await;
        assert_eq!(other["fields"]["body"], "Old entrance");
        let previous_id = format!("tl:{TASKS}:{}", previous["result"]["id"].as_str().unwrap());
        let previous = read(TASKS, &previous_id).await;
        assert!(
            !previous["fields"]["labels"]
                .to_string()
                .contains("delivery")
        );
    });
}

/// Keep the same worker on the assignment while the person answers the two requests.
struct Scheduling {
    script: Arc<ScriptedProvider>,
    answered: tokio::sync::Notify,
}

impl ModelProvider for Scheduling {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let wait = self.script.asked().len() == 6;
        let reply = self.script.answer(call, events);
        Box::pin(async move {
            if wait {
                self.answered.notified().await;
            }
            reply.await
        })
    }
}

#[test]
fn a_worker_schedules_on_the_workspace_calendar() {
    use tilo_action_services::workspace_invocations::InvocationStatus;
    use tilo_app_id::apps::CALENDAR;

    host::run_with(&["chat", "tasks", "calendar"], |host| async move {
        let host = host.as_ref();
        for app in [super::CHAT, TASKS, CALENDAR] {
            host::open_app(host, app).await;
        }
        // A start can finish before the live provider has published its directory.
        // Observe the two addresses there. Scout receives only the task.
        let package = format!("tl:{CALENDAR}");
        let deadline = tilo_test_env::hang_deadline();
        let root = loop {
            let page = host::listed(host, CALENDAR).await.unwrap();
            if let Some(provider) = page.providers.iter().find(|p| {
                p.app_id == CALENDAR && p.workspace == host.workspace() && p.live && p.browsable
            }) {
                let offers = |verb: &'static str| {
                    page.rows
                        .iter()
                        .filter(|row| row.provider == provider.provider)
                        .filter_map(|row| row.action.as_ref())
                        .filter(move |action| action.address.action == verb)
                        .map(|action| action.address.resource.as_str())
                };
                if let Some(root) =
                    offers("new_event").find(|id| id.starts_with(&format!("{package}:root-")))
                {
                    assert!(offers("busy").any(|id| id == root));
                    assert!(offers("busy").any(|id| id == package));
                    assert!(offers("new_event").any(|id| id == package));
                    break root.to_owned();
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "Calendar did not publish its root"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        };
        let busy =
            json!({"path":"so.tilo.calendar#busy","args":{"from":"2030-01-08", "to":"2030-01-09"}});
        let event = |title, at| json!({"path":"so.tilo.calendar#new_event","args":{"title":title,"at":at,"minutes":15}});
        make_scout(host).await;
        let script = host.scripted_models([
            Reply::tool_call("list", "tilo_ls", json!({"path":CALENDAR})),
            Reply::tool_call("read", "tilo_read", json!({"path":CALENDAR})),
            Reply::tool_call(
                "foreign",
                "tilo_ls",
                json!({"path":"so.tilo.calendar#new_contact"}),
            ),
            Reply::tool_call("free", "tilo_do", busy.clone()),
            Reply::tool_call("elm", "tilo_do", event("Read Elm", "2030-01-08T12:00:00Z")),
            Reply::tool_call("ash", "tilo_do", event("Read Ash", "2030-01-09T12:00:00Z")),
            Reply::tool_call("taken", "tilo_do", busy),
            Reply::tool_call("saved", "tilo_read", json!({"path":CALENDAR})),
            Reply::text("Checked the workspace calendar."),
        ]);
        let worker = Arc::new(Scheduling {
            script: script.clone(),
            answered: tokio::sync::Notify::new(),
        });
        PersonServices::of(host.daemon().workspaces()).answer_models_with(worker.clone());
        let person = tilo_mcp::McpServer::for_person(
            host.daemon().action_provider().unwrap(),
            host.workspace().to_owned(),
            host.person(),
        )
        .with_programs_on_device();
        let assigned = person
            .typed(
                "tilo_do",
                json!({"path":"so.tilo.tasks#new_task", "args":{
                    "title":"Schedule Read Elm and Read Ash",
                    "notes":"January 8 and 9, 2030, each 12:00–12:15 on My calendar only.",
                    "assignee":tilo_member_types::MemberId::agent(SCOUT_ID, host.person())
                }}),
                None,
            )
            .await
            .unwrap();
        assert_eq!(assigned["status"], "ok", "{assigned}");
        asked(&script, 7).await;
        let before = tool_answers(&script.asked()[6].request);
        let [
            (list, false),
            (empty, false),
            (foreign, true),
            (free, false),
            (elm, false),
            (ash, false),
        ] = before.as_slice()
        else {
            panic!(
                "expected Calendar discovery, an unknown Contacts action and two requests: {before:?}"
            );
        };
        assert!(
            list.contains("#busy") && list.contains("#new_event") && !list.contains("#new_contact"),
            "{list}"
        );
        assert!(empty.contains("tl.so.tilo.calendar.Calendars"), "{empty}");
        assert!(foreign.starts_with("unknown_action:"), "{foreign}");
        assert!(free.ends_with("[]"), "{free}");
        let steps = invocations(host).await;
        // Only the test shell can answer. Approve Elm once and decline Ash.
        for (request, answer, expected) in [
            (elm, "approve", InvocationStatus::Ended),
            (ash, "decline", InvocationStatus::Cancelled),
        ] {
            let waiting = steps
                .iter()
                .find(|step| {
                    step.status == InvocationStatus::Waiting
                        && step.by.kind == "agent"
                        && step.by.id.as_deref() == Some(SCOUT_ID)
                        && step.action.as_deref() == Some(&format!("{package}#new_event"))
                        && step.id.as_deref().is_some_and(|id| request.contains(id))
                })
                .unwrap_or_else(|| panic!("no matching Scout request: {request}"));
            let id = waiting.id.as_deref().unwrap();
            host::answer_ask(host, &format!("{}/{id}", host.workspace()), answer).await;
            let deadline = tilo_test_env::hang_deadline();
            loop {
                let step = invocations(host)
                    .await
                    .into_iter()
                    .find(|s| s.id.as_deref() == Some(id))
                    .unwrap();
                if step.ended_ms.is_some() {
                    assert_eq!(step.status, expected, "{step:?}");
                    assert_eq!(step.by.id.as_deref(), Some(SCOUT_ID));
                    if expected == InvocationStatus::Ended {
                        assert!(
                            step.made
                                .iter()
                                .any(|id| id.starts_with(&format!("{root}/"))),
                            "{step:?}"
                        );
                    } else {
                        assert!(step.made.is_empty() && step.changes == 0, "{step:?}");
                    }
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "{step:?}");
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        }
        worker.answered.notify_one();
        asked(&script, 9).await;
        let calls = script.asked();
        let id = assigned["result"]["id"].as_str().unwrap();
        let assignment = format!("in Tasks (`{TASKS}/{id}`)");
        for call in &calls {
            assert!(
                call.request.messages.iter().flat_map(|m| &m.content).any(
                    |part| matches!(part, Content::Text { text } if text.contains(&assignment))
                )
            );
        }
        let results = tool_answers(&calls[8].request);
        let [.., (busy, false), (saved, false)] = results.as_slice() else {
            panic!("the worker can check the calendar after the answers: {results:?}");
        };
        assert!(
            busy.contains("2030-01-08T12:00:00Z")
                && busy.contains("2030-01-08T12:15:00Z")
                && !busy.contains("2030-01-09"),
            "busy {busy}, saved {saved}"
        );
        assert!(
            saved.contains("Read Elm")
                && saved.contains("My calendar")
                && !saved.contains("Read Ash"),
            "busy {busy}, saved {saved}"
        );
    });
}
