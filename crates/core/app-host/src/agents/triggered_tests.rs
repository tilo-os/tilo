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
