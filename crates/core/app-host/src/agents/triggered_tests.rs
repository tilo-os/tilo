//! A triggered turn's read is decided as the agent its certificate delegates, not as a caller
//! that only says it is an agent: the latter reads nothing anywhere.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion"
)]

use super::{CHAT, turn_caller, typed};
use serde_json::{Map, json};
use tilo_action_policy::Answer;
use tilo_action_types::ActionKind;
use tilo_actions::ActionKey;
use tilo_actions::entry::{Did, VerbCall};
use tilo_actions::remote::Caller;
use tilo_automation::dispatch::DocumentEvent;
use tilo_member_types::{Acting, PersonId};
use tilo_workspace_service::agent_shortcuts::MESSAGE;
use tilo_workspace_service::work::Where;

/// The change `actor` made to a message in Chat.
fn posted(actor: Acting) -> DocumentEvent {
    DocumentEvent {
        invoked: None,
        workspace: "ws-1".into(),
        record: "general".into(),
        app: CHAT.to_owned(),
        kind: MESSAGE.to_owned(),
        change: "c1".into(),
        actor,
        did: Did::Verb(VerbCall::new(ActionKey::new(CHAT, MESSAGE, "send"), [])),
        arguments: Map::from_iter([("body".to_owned(), json!("hi"))]),
        item: None,
        before: None,
        after: Some(json!({"body": "hi"})),
        caused_by: None,
        origin: None,
        incoming_message: false,
        housekeeping: false,
        shortcut: None,
        invocation: None,
    }
}

#[test]
fn a_message_waits_for_its_words_or_files_before_starting_a_reply() {
    let mut event = posted(Acting::person("ada"));
    event.item = Some(tilo_automation::dispatch::ItemRef {
        id: "m1".into(),
        label: "Question".into(),
        kind: MESSAGE.into(),
    });
    let place = Where::of(&event).unwrap();
    event.after = Some(json!({"body":{"blocks":[]}}));
    assert!(super::ignored_change(&place, &event).is_some());
    event.after = Some(json!({"body":{"blocks":[{"spans":[{"text":"hello"}]}]}}));
    assert!(super::ignored_change(&place, &event).is_none());
    event.after = Some(json!({"$held":[{"blob":"tilo-blob://file", "name":"report"}]}));
    assert!(super::ignored_change(&place, &event).is_none());
}

fn reply_request(question: &DocumentEvent) -> tilo_actions::remote::InvokeRequest {
    use tilo_actions::remote::{InvokeRequest, RemoteActionTarget};
    use tilo_workspace_service::agent_shortcuts::{PROVIDER, answer_address};

    InvokeRequest::plain(
        RemoteActionTarget {
            provider: PROVIDER.into(),
            address: answer_address("scout"),
        },
        Map::from_iter([
            ("event".into(), json!(question)),
            (
                "cause".into(),
                json!({"app":CHAT,"kind":MESSAGE,"resource":question.record,"change":question.change}),
            ),
            ("secret".into(), json!("never display an argument")),
        ]),
    )
}

fn completed_reply(
    invocation: tilo_actions::InvocationId,
    value: serde_json::Value,
) -> tilo_actions::remote::InvocationState {
    use tilo_actions::{ActionOutput, InvocationUpdate};

    tilo_actions::remote::InvocationState::new(
        invocation,
        InvocationUpdate::Succeeded {
            invocation,
            output: ActionOutput {
                value: Some(value),
                resources: vec!["private-resource".into()],
            },
        },
    )
}

#[test]
fn reply_model_is_only_the_completed_answer_in_the_askers_direct_conversation() {
    use std::sync::Arc;

    use crate::collab_app_broker::AppBrokerState;
    use crate::test_support::{Workspace, WorkspaceId, WorkspaceTree};
    use tilo_actions::remote::ResourceCopy;
    use tilo_invocations::Invocations;
    use tilo_member_types::MemberId;
    use tilo_workspace_service::workspaces::app_invocations::AppInvocations;

    let person = hex::encode([7; 32]);
    let mut workspace = Workspace::new(WorkspaceId::from_u128(46), "Studio");
    workspace.policy.set_owner(&person);
    let id = workspace.id().to_string();
    let mut tree = WorkspaceTree::default();
    tree.workspaces.push(workspace);
    let members = tree.shared();
    let state = AppBrokerState::test_state_only(Some(members.authority()), members.services());
    let records = Arc::new(Invocations::default());
    state.serve_invocations(Arc::clone(&records));
    let reader = Caller::local_person(&person).in_workspace(&id);
    let actor = MemberId::person(&person);
    let agent = MemberId::agent("scout", &person);
    let mut event = posted(Acting::person(&person));
    event.workspace.clone_from(&id);
    event.record = "root-chat/question".into();
    event.item = Some(tilo_automation::dispatch::ItemRef {
        kind: MESSAGE.into(),
        id: event.record.clone(),
        label: "Private prompt".into(),
    });
    event.after = Some(json!({"$in":{"$id":"root-chat/direct", "people":[actor, agent]}}));
    let start = |question: &DocumentEvent| {
        let request = reply_request(question);
        records.record_elsewhere(&reader, &request, Some(&id), [8; 32]);
        let turn = request.invocation;
        (
            turn,
            format!("reply-model/{}/scout/root-chat/direct", turn.0),
        )
    };
    let read = |who: &Caller, record: &str| state.read_invocations(who, &id, record, Vec::new());
    let (turn, key) = start(&event);
    assert_eq!(read(&reader, &key).unwrap(), ResourceCopy::Absent);
    records.note_waiting(&turn);
    assert_eq!(read(&reader, &key).unwrap(), ResourceCopy::Absent);
    let answer = json!({
        "taken":true, "provider":"local", "model":"first-model",
        "summary":"private transcript", "approval":"private card",
        "tokens":500, "cost_usd":2.0, "output":"private tool result"
    });
    records.answered(completed_reply(turn, answer.clone()));
    assert_eq!(
        read(&reader, &key).unwrap(),
        ResourceCopy::reading(json!({"provider":"local", "model":"first-model"}), None),
    );
    for other in [
        key.replace("scout", "sibling"),
        key.replace("/direct", "/elsewhere"),
        key.replace(&turn.0.to_string(), "workspace"),
    ] {
        assert_eq!(read(&reader, &other).unwrap(), ResourceCopy::Absent);
    }
    let delegated = reader.clone().delegated_to("other").in_new_execution();
    assert_eq!(read(&delegated, &key).unwrap(), ResourceCopy::Absent);
    let stranger = Caller::local_person(hex::encode([9; 32])).in_workspace(&id);
    assert_eq!(read(&stranger, &key).unwrap(), ResourceCopy::Absent);
    records.keep_on_device(&id, &turn);
    assert_eq!(read(&reader, &key).unwrap(), ResourceCopy::Absent);

    for value in [
        json!({"taken":false, "model":"other-model"}),
        json!({"taken":true, "model":"", "summary":"no proof"}),
        json!({"model":"other-model", "approval":"pending"}),
    ] {
        let (other, record) = start(&event);
        records.answered(completed_reply(other, value));
        assert_eq!(read(&reader, &record).unwrap(), ResourceCopy::Absent);
    }
    let (secret, record) = start(&event);
    records.keep_secret(&secret);
    records.answered(completed_reply(secret, answer.clone()));
    assert_eq!(read(&reader, &record).unwrap(), ResourceCopy::Absent);

    let sibling = MemberId::agent("helper", &person);
    let mut delegated = event.clone();
    delegated.actor = Acting::agent("helper", &person).acting_for(Acting::person(&person));
    let mut another = event.clone();
    another.after = Some(json!({"$in":{"$id":"root-chat/direct","people":[actor,sibling]}}));
    let mut group = event;
    group.after = Some(json!({"$in":{"$id":"root-chat/direct","people":[actor,agent,sibling]}}));
    for question in [delegated, another, group] {
        let (other, record) = start(&question);
        records.answered(completed_reply(other, answer.clone()));
        assert_eq!(read(&reader, &record).unwrap(), ResourceCopy::Absent);
    }
}

#[test]
fn private_context_requires_the_person_and_the_exact_agent() {
    use tilo_member_types::{Actor, MemberId};

    let person = hex::encode([7; 32]);
    let owner = MemberId::person(person.clone());
    let agent = MemberId::agent("scout", person.clone());
    let sibling = MemberId::agent("helper", person.clone());
    let private = |people| {
        let mut event = posted(Acting::person(person.clone()));
        event.after = Some(json!({"$in": {"people": people}}));
        super::alone_with(&event, &agent, &person)
    };
    let stored = |id: &MemberId| serde_json::to_string(&Actor::Member(id.clone())).unwrap();

    assert!(private(json!([stored(&agent), stored(&owner)])));
    assert!(private(json!([owner, agent])));
    assert!(private(json!([{"member": owner}, {"member": agent}])));
    assert!(!private(json!([owner, sibling])));
    assert!(!private(json!([agent, sibling])));
    assert!(!private(json!([owner, agent, sibling])));
    assert!(!private(json!([agent])));
    assert!(!private(json!([agent, agent])));
    assert!(!private(json!([stored(&agent), "invalid"])));
    let mut unrelated = posted(Acting::person(person.clone()));
    unrelated.after = Some(json!({"$in": {"people": [owner, agent]}}));
    unrelated.kind = tilo_workspace_service::agent_shortcuts::TASK.to_owned();
    assert!(!super::alone_with(&unrelated, &agent, &person));
    unrelated.kind = MESSAGE.to_owned();
    unrelated.app = tilo_app_id::apps::ASSISTANT.to_owned();
    assert!(super::alone_with(&unrelated, &agent, &person));
    unrelated.app = "other.app".to_owned();
    assert!(!super::alone_with(&unrelated, &agent, &person));
}

/// The person's own words reach a turn of theirs that is going; a reminder, an event or software
/// acting for them asks a turn of its own, which waits for the one going.
#[test]
fn a_persons_words_are_typed_and_a_causes_are_not() {
    assert!(
        typed(&posted(Acting::person("ada"))),
        "the person wrote it themselves"
    );
    assert!(
        !typed(&posted(
            Acting::automation("reminder").acting_for(Acting::person("ada"))
        )),
        "a reminder asks for them, so it waits its turn"
    );
    assert!(
        !typed(&posted(
            Acting::agent("scout", "ada").acting_for(Acting::person("ada"))
        )),
        "an agent acting for them asks too, so it waits"
    );
}

#[test]
fn assignment_wakes_the_assignee_once_even_if_it_assigned_itself_the_piece() {
    use tilo_automation::dispatch::{Armed, Event, Firer, ItemRef, dispatch};
    use tilo_workspace_service::agent_shortcuts::{self, TASK, TASKS};

    let person = hex::encode([7; 32]);
    let assigned = tilo_member_types::MemberId::agent("scout", &person);
    let shortcut = agent_shortcuts::triggers("scout", &person, "Scout");
    let armed = [Armed {
        firer: Firer {
            shortcut: &shortcut.id,
            saver: &person,
        },
        shortcut: &shortcut,
    }];
    let count = |event: &DocumentEvent| dispatch(&armed, Event::Record(event)).firings.len();
    let mut event = posted(Acting::agent("scout", &person));
    event.kind = TASK.to_owned();
    event.app = TASKS.to_owned();
    event.record = "piece".to_owned();
    event.item = Some(ItemRef {
        kind: TASK.to_owned(),
        id: event.record.clone(),
        label: String::new(),
    });
    event.did = Did::verb(ActionKey::new(TASKS, TASK, "assign"), []);
    event.after = Some(json!({
        "assignee": assigned.mark_value(),
        "assignment_generation": "first",
        "$changed": ["assignment_generation", "assignee"]
    }));
    let place = Where::of(&event).unwrap();
    assert_eq!(place.assignment_generation.as_deref(), Some("first"));
    assert_eq!(count(&event), 1);
    assert!(super::offers_work(&event));
    event.origin = Some(String::from_utf8_lossy(&assigned.actor_bytes()).into_owned());
    assert_eq!(count(&event), 0, "a copy of its work");
    event.origin = None;
    for verb in ["edit-text", "$restore", "$undo", "migrate"] {
        event.did = Did::verb(ActionKey::new(TASKS, TASK, verb), []);
        assert!(!super::offers_work(&event), "{verb} issued work");
    }
    event.did = Did::verb(ActionKey::new(TASKS, TASK, "session_began"), []);
    event.after.as_mut().unwrap()["$changed"] = json!(["work", "status"]);
    assert_eq!(
        count(&event),
        0,
        "recording progress cannot start another session"
    );
    event.actor = Acting::person(&person);
    assert_eq!(
        count(&event),
        0,
        "editing someone else's work is not an assignment"
    );
    assert!(!super::offers_work(&event), "even with a legacy shortcut");
    event.after = Some(json!({
        "assignee": assigned.mark_value(),
        "title": "Check assignment_generation on older tasks"
    }));
    let old = Where::of(&event).unwrap();
    assert_eq!(count(&event), 1, "an old Tasks package can still give work");
    assert_eq!(
        old.inputs(),
        json!({"app": TASKS, "kind": TASK, "resource": "piece"})
    );
}

#[test]
fn a_child_only_answers_mentions_and_explicit_assignments_to_it() {
    use tilo_automation::dispatch::{Armed, Event, Firer, dispatch};
    use tilo_workspace_service::agent_shortcuts::{self, MAIL_MESSAGE, TASK};

    let person = hex::encode([7; 32]);
    let worker = tilo_member_types::MemberId::agent("reviewer", &person);
    let shortcut = agent_shortcuts::mentions("reviewer", &person, "Reviewer");
    let armed = [Armed {
        firer: Firer {
            shortcut: &shortcut.id,
            saver: &person,
        },
        shortcut: &shortcut,
    }];
    let count = |event: &DocumentEvent| dispatch(&armed, Event::Record(event)).firings.len();
    let mut event = posted(Acting::agent("lead", &person));
    event.after = Some(json!({"body": {"marks":[{"value": worker.mark_value()}]}}));
    assert_eq!(count(&event), 1, "the starter's note reaches its worker");
    event.actor = Acting::agent("reviewer", &person);
    assert_eq!(count(&event), 0);
    event.actor = Acting::person(&person);
    event.after = Some(json!({"$in":{"people":[worker.mark_value()]}}));
    assert_eq!(count(&event), 0, "a direct message without a mention");
    event.kind = TASK.to_owned();
    event.after = Some(json!({"assignee":worker.mark_value()}));
    assert_eq!(count(&event), 0);
    event.after = Some(json!({
        "assignee": worker.mark_value(),
        "assignment_generation": "review",
        "$changed": ["assignment_generation", "assignee"]
    }));
    assert_eq!(count(&event), 1);
    event.after.as_mut().unwrap()["assignee"] =
        json!(tilo_member_types::MemberId::agent("lead", &person).mark_value());
    assert_eq!(count(&event), 0);
    event.kind = MAIL_MESSAGE.to_owned();
    event.incoming_message = true;
    event.after = Some(json!({"mailbox":"inbox"}));
    assert_eq!(count(&event), 0, "the worker is not an inbox monitor");
}

/// The saved trigger filters mail before spending anything. The check in the answer
/// provider must enforce the same boundary for shortcuts signed by older clients.
#[test]
fn only_unread_inbox_arrivals_offer_an_agent_mail() {
    use tilo_automation::dispatch::{Armed, Event, Firer, ItemRef, dispatch};
    use tilo_workspace_service::agent_shortcuts::{self, MAIL, MAIL_MESSAGE};
    let person = hex::encode([7; 32]);
    let shortcut = agent_shortcuts::triggers("scout", &person, "Scout");
    let armed = [Armed {
        firer: Firer {
            shortcut: &shortcut.id,
            saver: &person,
        },
        shortcut: &shortcut,
    }];
    let mut event = posted(Acting::from(tilo_member_types::Actor::App(
        tilo_member_types::AppId::new(MAIL),
    )));
    event.app = MAIL.to_owned();
    event.kind = MAIL_MESSAGE.to_owned();
    event.item = Some(ItemRef {
        kind: event.kind.clone(),
        id: event.record.clone(),
        label: String::new(),
    });
    event.did = Did::verb(ActionKey::new(MAIL, MAIL_MESSAGE, "$origin"), []);
    let check = |event: &DocumentEvent, expected: bool| {
        assert_eq!(super::offers_mail(event), expected);
        assert_eq!(
            dispatch(&armed, Event::Record(event)).firings.len(),
            usize::from(expected)
        );
    };
    event.incoming_message = true;
    for mailbox in ["drafts", "junk", "trash", "archive", "sent", "", "inbox"] {
        event.after = Some(json!({
            "mailbox": mailbox, "unread": true, "inbox_arrival": true,
            "from": "ada@example.test", "subject": "Question", "body": "Please confirm.",
            "account": "not evidence", "$held": [{"blob": "unrelated"}]
        }));
        check(&event, mailbox == "inbox");
    }
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&super::said(&event)).unwrap(),
        json!({"from":"ada@example.test", "subject":"Question", "body":"Please confirm."})
    );
    event.incoming_message = false;
    check(&event, false);
    event.incoming_message = true;
    for fields in [
        json!({"mailbox":"inbox", "unread":true}),
        json!({"mailbox":"inbox", "unread":true, "inbox_arrival":false}),
        json!({"mailbox":"inbox", "unread":false, "inbox_arrival":true}),
        json!({"mailbox":"inbox", "inbox_arrival":true}),
    ] {
        event.after = Some(fields);
        check(&event, false);
    }
}

/// A refusal, silence or unstructured response never falls back to a send action.
#[tokio::test]
async fn an_explicit_mail_suggestion_is_a_draft_for_the_original_message_only() {
    use crate::agents::{EngineActions, FixedKeys, WorkspaceActionProvider};
    use std::sync::Arc;
    use tilo_actions::remote::{ActionCallError, Pending, TestProvider};
    use tilo_workspace_service::agent_shortcuts::{MAIL, MAIL_MESSAGE};

    let workspace = tilo_server_protocol::WorkspaceId::from_u128(303);
    let who = Caller::authenticated([7; 32], [8; 32])
        .in_workspace(workspace.to_string())
        .delegated_to("scout");
    let place = Where {
        app: MAIL.to_owned(),
        kind: MAIL_MESSAGE.to_owned(),
        item: "message-1".to_owned(),
        record: "thread-3".to_owned(),
        change: "abc".to_owned(),
        assignment_generation: None,
    };
    let service = |provider: Arc<TestProvider>| {
        WorkspaceActionProvider::new(EngineActions::new(provider, Arc::new(FixedKeys)), workspace)
    };
    let sink = Arc::new(TestProvider::new());
    let provider = service(sink.clone());
    for words in [
        "",
        "SKIP",
        "Do this",
        "DRAFT",
        "DRAFT\n  ",
        "DRAFT\nSKIP",
        "DRAFT\nDRAFT\nHi",
        "DRAFT\nHi\nSKIP",
        "DRAFT\nHi\0",
        "Do this\nDRAFT\nHi",
    ] {
        super::write_answer(&provider, &who, &workspace.to_string(), &place, words)
            .await
            .unwrap();
    }
    assert!(sink.asked().is_empty());
    let draft = "DRAFT\nThanks for the update.";
    super::write_answer(&provider, &who, &workspace.to_string(), &place, draft)
        .await
        .unwrap();
    let requests = sink.asked();
    let [request] = requests.as_slice() else {
        panic!("one draft request: {requests:?}")
    };
    assert_eq!(request.target.provider, MAIL);
    assert_eq!(
        request.target.address.resource,
        super::published(MAIL, &place.item)
    );
    assert_eq!(request.target.address.action, "draft_answer");
    assert_eq!(
        request.argument.object_or_empty()["body"],
        "Thanks for the update."
    );
    let denied = Arc::new(TestProvider::new().answering(|_, _| {
        Pending::ready(Err(ActionCallError::Refused {
            reason: "no draft access".to_owned(),
        }))
    }));
    assert!(
        super::write_answer(
            &service(denied.clone()),
            &who,
            &workspace.to_string(),
            &place,
            draft
        )
        .await
        .is_err()
    );
    assert_eq!(denied.asked().len(), 1);
}

/// A workspace `id` owned by `person`, as the governance keeps it: the owner's role's grants,
/// and no grant naming any agent.
fn owned_workspace(id: &str, person: &str) -> tilo_desktop_model::Workspace {
    let mut workspace = tilo_desktop_model::Workspace::new(
        tilo_server_protocol::WorkspaceId::parse(id).expect("a workspace id"),
        "Chat",
    );
    workspace.policy.set_owner(person.to_owned());
    workspace
}

/// The agent a turn acts as reads the message that started it, as its certificate delegates it:
/// the same grants every call of its turn carries. A caller that only says it is an agent holds
/// no grant at all, and is refused the read.
#[test]
fn a_turns_read_is_decided_as_the_agents_delegation() {
    let id = tilo_server_protocol::WorkspaceId::from_u128(91).to_string();
    let person = hex::encode([7_u8; 32]);
    let workspace = owned_workspace(&id, &person);
    let place = Where {
        app: CHAT.to_owned(),
        kind: MESSAGE.to_owned(),
        item: "m-1".to_owned(),
        record: "general".to_owned(),
        change: "c1".to_owned(),
        assignment_generation: None,
    };
    let message = tilo_actions::resource_node(&workspace.policy.node(), CHAT, MESSAGE, &place.item);
    let asked = PersonId::parse(&person).expect("a person");

    let bare = Caller::agent_turn(
        ("scout", asked.clone()),
        asked.clone(),
        tilo_action_policy::turn::Turn::new(place.conversation(), place.item.clone()),
    );
    assert_eq!(
        tilo_broker_core::BrokerActor::for_caller(&bare).answer_in(
            &workspace,
            &message,
            ActionKind::Read,
            0,
        ),
        Answer::Deny,
        "a caller that only says it is an agent reads nothing"
    );

    let caller = turn_caller(&id, "scout", &person, asked, &place);
    let actor = tilo_broker_core::BrokerActor::for_caller(&caller);
    assert!(
        actor.reads_in(&workspace, 0),
        "the turn takes part in the workspace"
    );
    assert_eq!(
        actor.answer_in(&workspace, &message, ActionKind::Read, 0),
        Answer::Allow,
        "the agent reads the message its certificate delegates"
    );
}

/// A cross-app write is still answered on the resource it changed. The calling
/// app owns neither the task nor a thread's messages.
#[test]
fn assignments_and_questions_reach_their_own_resources() {
    use tilo_actions::remote::{InvokeArgument, InvokeRequest, RemoteActionTarget};
    use tilo_automation::dispatch::{Armed, Event, Firer, dispatch};
    use tilo_workspace_service::agent_shortcuts::{self, TASK, TASKS};

    let person = hex::encode([7u8; 32]);
    let caller = Caller::local_person(person.clone()).in_workspace("ws-1");
    let agent = tilo_member_types::MemberId::agent("scout", person.clone()).mark_value();
    let shortcut = agent_shortcuts::triggers("scout", &person, "Scout");
    let armed = [Armed {
        firer: Firer {
            shortcut: &shortcut.id,
            saver: &person,
        },
        shortcut: &shortcut,
    }];
    for (kind, app, id, parent, fields) in [
        (TASK, TASKS, "invoice", "tasks", json!({"assignee": agent})),
        (TASK, TASKS, "launch", "tasks", json!({"assignee": agent})),
        (
            MESSAGE,
            CHAT,
            "question",
            "thread",
            json!({"$in":{"$in":{"people":[agent]}}}),
        ),
    ] {
        let mut event = posted(Acting::person(person.clone()));
        event.kind = kind.into();
        event.item = Some(tilo_automation::dispatch::ItemRef {
            kind: kind.into(),
            id: id.into(),
            label: String::new(),
        });
        event.record = id.into();
        event.app = "so.tilo.assistant".into();
        event.change = format!("change-{id}");
        let mut after = fields;
        after["$in"]["$id"] = json!(parent);
        event.after = Some(after);
        let fired = dispatch(&armed, Event::Record(&event));
        let [firing] = fired.firings.as_slice() else {
            panic!("expected one turn for {id}")
        };
        let request = InvokeRequest {
            invocation: tilo_actions::InvocationId::new(),
            target: RemoteActionTarget {
                provider: agent_shortcuts::PROVIDER.into(),
                address: agent_shortcuts::answer_address("scout"),
            },
            argument: InvokeArgument::json(json!({
                "event": firing.inputs["event"],
                "cause": {"app": event.app, "kind": kind, "resource": id, "in": parent, "change": event.change},
            })),
            asks: false,
            on_behalf_of: None,
            context: None,
            confirmation: None,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        let answer = super::answer_of(&caller, &request).unwrap();
        assert_eq!(answer.place.app, app);
        assert_eq!(answer.place.item, id);
        assert_eq!(answer.place.record, parent);
        assert_eq!(super::answered(&request), Some((answer.place, event)));
        let elsewhere = Caller::local_person(person.clone()).in_workspace("other");
        assert!(super::answer_of(&elsewhere, &request).is_err());
    }
}

/// Messages in a direct conversation and in a `"New chat"` thread nested inside that direct
/// conversation both count as private (`alone_with == true`), while channels and multi-person
/// threads do not.
#[test]
fn new_chat_threads_nested_in_direct_conversation_are_private() {
    let person = hex::encode([7u8; 32]);
    let other = hex::encode([9u8; 32]);
    let agent = tilo_member_types::MemberId::agent("scout", person.clone());
    let agent_mark = serde_json::to_value(&agent).unwrap();
    let person_mark =
        serde_json::to_value(tilo_member_types::MemberId::person(person.clone())).unwrap();
    let other_mark = serde_json::to_value(tilo_member_types::MemberId::person(other)).unwrap();

    // Direct conversation message (`/$in/people`).
    let mut direct_msg = posted(Acting::person(person.clone()));
    direct_msg.after = Some(json!({
        "body": "hi",
        "$in": {"$id": "direct-1", "people": [person_mark, agent_mark]},
    }));
    assert!(
        super::alone_with(&direct_msg, &agent, &person),
        "direct conversation with person and agent alone is private"
    );

    // `"New chat"` thread nested inside direct conversation (`/$in/$in/people`).
    let mut thread_msg = posted(Acting::person(person.clone()));
    thread_msg.after = Some(json!({
        "body": "follow up in new chat",
        "$in": {
            "$id": "thread-1",
            "$in": {"$id": "direct-1", "people": [person_mark, agent_mark]},
        },
    }));
    assert!(
        super::alone_with(&thread_msg, &agent, &person),
        "New chat thread nested inside direct conversation must be private"
    );

    // Thread with a third member is NOT private.
    let mut group_thread = posted(Acting::person(person.clone()));
    group_thread.after = Some(json!({
        "body": "group chat",
        "$in": {
            "$id": "thread-2",
            "$in": {"$id": "direct-2", "people": [person_mark, agent_mark, other_mark]},
        },
    }));
    assert!(
        !super::alone_with(&group_thread, &agent, &person),
        "thread with another person is not private"
    );

    // Channel thread (no `people`) is NOT private.
    let mut channel_thread = posted(Acting::person(person.clone()));
    channel_thread.after = Some(json!({
        "body": "channel message",
        "$in": {"$id": "thread-3", "$in": {"$id": "general"}},
    }));
    assert!(
        !super::alone_with(&channel_thread, &agent, &person),
        "channel thread is not private"
    );
}
