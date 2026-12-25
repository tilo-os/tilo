//! The workspace's skills, as its members share them: through tl Chat's own records and
//! actions, on the daemon that serves them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]
mod personalization;

mod task_assignment;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tilo_actions::ActionAddress;
use tilo_actions::remote::{ActionCallError, ActionProvider as _, Caller, ReceiptStatus};
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_workspace_join::Role;
use tilo_workspace_service::workspaces::{AddMemberRequest, MemberPlace};
use tilolang_workspace as tl;

use crate::language::host;
use crate::language::host::Host;

use tilo_peer_state::fixture::member_cert_with;
const CHAT: &str = "so.tilo.chat";
/// The assistant a workspace starts with, as its list of agents names it, and the id a mention
/// of it carries.
const SCOUT: &str = "Scout";
const SCOUT_ID: &str = "scout";
/// What the person asks their assistant to change about a skill, and the change it makes.
const INSTRUCTIONS: &str = "Put the weekly numbers first.";
const CORRECTION: &str = "Put revenue and its source first.";
/// The provider the built-in tl Chat record of a workspace is served under.
const CHAT_PROVIDER: &str = "so.tilo.chat";
/// Chat's one root: the workspace's conversations and skills.
const CONVERSATIONS: &str = "tl:so.tilo.chat:root-lmdoxbnn";
/// Chat's package under the tree's `apps/tl`, which the device installs to run it.
pub(crate) const CHAT_PACKAGE: &str = "chat";

/// Chat started in `workspace` with no window, as the daemon runs its workspace's apps: its
/// instance opens the record there, so what Chat publishes is what the workspace's record holds.
pub(crate) async fn start_chat(host: &Host, workspace: &str) {
    start_app(host, workspace, CHAT).await;
}

/// The app `app` started in `workspace` with no window, as [`start_chat`] starts Chat.
async fn start_app(host: &Host, workspace: &str, app: &str) {
    use tilo_actions::remote::{APPLICATION_RESOURCE_PREFIX, APPLICATION_START_ACTION};
    let target = tilo_actions::remote::RemoteActionTarget {
        provider: tilo_actions::remote::workspace_provider(workspace),
        address: ActionAddress::new(
            format!("{APPLICATION_RESOURCE_PREFIX}{app}"),
            APPLICATION_START_ACTION,
        ),
    };
    host::output(host, target, Value::Null)
        .await
        .unwrap_or_else(|refused| panic!("the workspace starts {app}: {refused:?}"));
}

/// What Chat's record publishes, as `person` reads it.
fn chat_rows(
    host: &Host,
    workspace: &str,
    person: &str,
) -> Vec<tilo_actions::remote::CatalogueRow> {
    host.daemon()
        .workspaces()
        .record_rows(workspace, &route(workspace), person)
        .unwrap_or_default()
}

fn route(workspace: &str) -> collab_types::DocumentRoute {
    collab_types::DocumentRoute {
        app_id: CHAT.to_owned(),
        cluster_id: workspace.to_owned(),
        document: String::new(),
    }
}

/// The address of Chat's action `name`.
fn action(host: &Host, workspace: &str, person: &str, name: &str) -> ActionAddress {
    let row = chat_rows(host, workspace, person)
        .into_iter()
        .filter_map(|row| row.action)
        .find(|candidate| candidate.address.action == name);
    row.unwrap_or_else(|| panic!("Chat publishes no {name}"))
        .address
}

/// The person runs Chat's action `name` with `arguments`, through the daemon's dispatch, followed
/// to its end: what it answered.
pub(super) async fn invoke(
    host: &Host,
    name: &str,
    arguments: Value,
) -> Result<Value, ActionCallError> {
    let address = action(host, host.workspace(), host.person(), name);
    let output = host::output(
        host,
        tilo_actions::remote::RemoteActionTarget {
            provider: CHAT_PROVIDER.to_owned(),
            address,
        },
        arguments,
    )
    .await?;
    Ok(output.value.unwrap_or_default())
}

/// The resource `item` (a published id) of Chat's record as `person` reads it through Chat's own
/// package: its fields, each collection as a page of the rows the collection lists.
async fn read_item(host: &Host, workspace: &str, person: &str, item: String) -> Value {
    read_record(host, workspace, person, CHAT, &item).await
}

pub(super) async fn read_record(
    host: &Host,
    workspace: &str,
    person: &str,
    app: &str,
    item: &str,
) -> Value {
    use tilo_actions::MemberId;
    use tl::runtime::Actor;
    let packages = tl::records::built_in(app)
        .expect("the built-in package compiles")
        .expect("this build carries the package");
    let viewer = Actor::Member(MemberId::person(person.to_owned()));
    let reader = viewer.clone();
    let ask = json!({"item": item});
    tl::records::with_tl_record(
        host.daemon().workspaces(),
        workspace,
        &packages,
        (viewer, person),
        move |opened| opened.host().answer_read(&ask, &reader),
    )
    .await
    .unwrap_or_else(|error| panic!("{app} reads: {error}"))
}

/// What Chat's record holds of the workspace, as `person` reads it through Chat's own package.
async fn read_root(host: &Host, workspace: &str, person: &str) -> Value {
    read_item(host, workspace, person, CONVERSATIONS.to_owned()).await
}

/// Add the person `Bo` to the daemon's workspace as `role`, with a device of theirs, and answer
/// the session their device calls with.
async fn member_as(host: &Host, role: Role) -> (Caller, String, host::Member) {
    use ed25519_dalek::SigningKey;
    let (root, _) = tilo_user_identity::UserIdentity::generate("Bo", 1);
    let mut secret = [0_u8; 32];
    getrandom::fill(&mut secret).unwrap();
    let key = SigningKey::from_bytes(&secret);
    let now = tilo_clock::unix_now_ns();
    let cert = member_cert_with(
        &root,
        &key,
        "bo-browser",
        now,
        Some(now.saturating_add(86_400_000_000_000)),
    );
    let daemon = host.daemon();
    let workspaces = daemon.workspaces();
    workspaces
        .add_member(
            host.workspace(),
            workspaces.device_cert(),
            AddMemberRequest {
                request_id: *blake3::hash(format!("Bo {now}").as_bytes()).as_bytes(),
                user_public_key: root.verifying_key().to_bytes(),
                place: MemberPlace::Role(role),
                name: Some("Bo".into()),
            },
        )
        .await
        .expect("the workspace adds Bo");
    workspaces
        .enter(host.workspace(), (&cert, &key))
        .await
        .expect("Bo's device lists itself");
    let bo = hex::encode(root.verifying_key().to_bytes());
    let caller = Caller::authenticated(root.verifying_key().to_bytes(), cert.device_public_key)
        .in_workspace(host.workspace());
    let member = host.dial(key, Some(cert), host.workspace()).await;
    (caller, bo, member)
}

/// The workspace's skills are one set its members share: a viewer reads them and writes none,
/// and another workspace has a set of its own.
#[test]
fn workspace_skills_are_shared_and_a_viewers_write_is_refused() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        invoke(host, "new_skill", json!({"name": "Weekly report"}))
            .await
            .expect("the person starts a skill");
        let root = read_root(host, host.workspace(), host.person()).await;
        assert!(
            root.to_string().contains("Weekly report"),
            "the skill reads back: {root}"
        );

        // A member of the workspace reads what the person wrote.
        let (_bo_caller, bo, bo_member) = member_as(host, Role::Viewer).await;
        let reads = read_root(host, host.workspace(), &bo).await;
        assert!(
            reads.to_string().contains("Weekly report"),
            "a member reads the workspace's skills: {reads}"
        );

        // The viewer's write is refused, and the record stays as it was.
        let address = action(host, host.workspace(), host.person(), "new_skill");
        let refused = bo_member
            .call(CHAT_PROVIDER, address, &json!({"name": "Bo's report"}))
            .await;
        assert!(refused.is_err(), "a viewer writes no skill: {refused:?}");
        assert!(
            format!("{refused:?}").contains("do not let this device run"),
            "the refusal says the viewer may not invoke it: {refused:?}"
        );
        let after = read_root(host, host.workspace(), host.person()).await;
        assert!(
            !after.to_string().contains("Bo's report"),
            "the refused write left nothing: {after}"
        );

        // Another workspace has its own skills: a session in it starts Chat's record there, and
        // what it writes stays there.
        let other = host
            .daemon()
            .workspaces()
            .create("Elsewhere")
            .await
            .expect("a second workspace")
            .workspace;
        let elsewhere = host.agent_in(&other);
        // The workspace's first look at Chat makes its record there, as opening the app does.
        let _ = elsewhere
            .tool("tilo_ls", &json!({"path": "so.tilo.chat"}))
            .await;
        let (made, failed) = crate::language::chat::said(
            &elsewhere
                .tool(
                    "tilo_do",
                    &json!({"path": format!("so.tilo.chat/{CONVERSATIONS}#new_skill"),
                            "args": {"name": "Elsewhere's report"}}),
                )
                .await,
        );
        assert!(!failed, "the person starts a skill elsewhere: {made}");
        let other_root = read_root(host, &other, host.person()).await;
        assert!(
            other_root.to_string().contains("Elsewhere's report")
                && !other_root.to_string().contains("Weekly report"),
            "the other workspace has its own skills: {other_root}"
        );
    });
}

/// Make the person's assistant `Scout` in the workspace, as the Assistant app's own action does:
/// the agent whose triggers a mention fires.
pub(crate) async fn make_scout(host: &Host) {
    let target = tilo_actions::remote::RemoteActionTarget::workspace_governance(
        host.workspace(),
        tilo_actions::remote::WORKSPACE_AGENT_CREATE,
    );
    let receipt = host
        .dispatch()
        .invoke(
            &host.caller(),
            host::call(
                &target.provider,
                target.address,
                &json!({"name": SCOUT, "id": SCOUT_ID}),
            ),
        )
        .await
        .expect("the dispatch answers")
        .unwrap_or_else(|error| panic!("the person makes their assistant: {error:?}"));
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the agent is made: {receipt:?}"
    );
}

/// A value that mentions the workspace's assistant in Chat's rich text: what fires its trigger.
/// A mention's mark names its member as [`tilo_member_types::MemberId::mark_value`] writes it,
/// which is what the workspace's triggers look for in a message.
fn mentioning(person: &str, text: &str) -> Value {
    let label = format!("@{SCOUT}");
    let member = tilo_member_types::MemberId::agent(SCOUT_ID, person).mark_value();
    json!({"rich": [{
        "id": "",
        "kind": "paragraph",
        "text": format!("{label} {text}"),
        "marks": [{
            "start": 0,
            "end": label.chars().count(),
            "name": "mention",
            "value": {"Str": member},
        }],
        "attrs": {},
        "children": [],
    }]})
}

/// The provider of the workspace's running Chat, as the person's dispatch reaches it: the
/// instance that opens Chat's record there and answers its actions.
async fn chat_provider(host: &Host) -> String {
    host::listed(host, CHAT)
        .await
        .expect("Chat's catalogue reads")
        .providers
        .into_iter()
        .find(|provider| {
            provider.app_id == CHAT
                && provider.workspace == host.workspace()
                && provider.provider.parse::<u64>().is_ok()
        })
        .map_or_else(
            || panic!("Chat runs in the worker's workspace"),
            |provider| provider.provider,
        )
}

/// The person writes `words` in Chat's channel `channel`, mentioning their assistant, through
/// the app instance their page writes through and the daemon's dispatch as themselves: the
/// person's own write, not their agent's, which the agent's triggers leave out. The instance
/// takes the channel as its record delivers it, so a write that comes before it holds the
/// channel is asked again.
pub(crate) async fn write_to_scout(host: &Host, channel: &str, words: &str) -> (String, bool) {
    write_to_scout_with(host, channel, words, json!({})).await
}

/// [`write_to_scout`], the message also carrying what `extra` names of Chat's `send`: the files
/// a composer attaches (`attachments`), and whatever else a program sends beside the body.
pub(crate) async fn write_to_scout_with(
    host: &Host,
    channel: &str,
    words: &str,
    extra: Value,
) -> (String, bool) {
    let mut arguments = json!({"body": mentioning(host.person(), words)});
    if let (Some(sent), Value::Object(extra)) = (arguments.as_object_mut(), extra) {
        sent.extend(extra);
    }
    let deadline = tilo_test_env::hang_deadline();
    loop {
        // The published action names the channel as the app's record does, `tl:<app>:<path>`;
        // `channel` is the path the app answered with.
        let address = chat_rows(host, host.workspace(), host.person())
            .into_iter()
            .filter_map(|row| row.action)
            .map(|action| action.address)
            .find(|address| address.action == "send" && names_channel(&address.resource, channel));
        let Some(address) = address else {
            assert!(
                Instant::now() < deadline,
                "Chat publishes a send on {channel}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
            continue;
        };
        let target = tilo_actions::remote::RemoteActionTarget {
            provider: chat_provider(host).await,
            address: address.clone(),
        };
        match host::output(host, target, arguments.clone()).await {
            Ok(output) => {
                return (
                    output
                        .value
                        .map(|value| value.to_string())
                        .unwrap_or_default(),
                    false,
                );
            }
            Err(ActionCallError::UnknownAction | ActionCallError::Unavailable { .. })
                if Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(refused) => return (format!("{refused:?}"), true),
        }
    }
}

/// Whether the published action resource `resource` names `channel`, the path Chat's record
/// answered with: its actions are addressed as `tl:<app>:<path>`.
fn names_channel(resource: &str, channel: &str) -> bool {
    resource == channel
        || resource
            .strip_suffix(channel)
            .is_some_and(|prefix| prefix == format!("tl:{CHAT}:"))
}

/// Link a model on this computer and answer the workspace's calls through `replies`, one per
/// call: the model its agents answer a turn on.
pub(crate) fn scripted(
    host: &Host,
    replies: impl IntoIterator<Item = Reply>,
) -> Arc<ScriptedProvider> {
    host.scripted_models(replies)
}

/// Wait until a turn asked its model `count` times.
pub(crate) async fn asked(scripted: &ScriptedProvider, count: usize) {
    let deadline = tilo_test_env::hang_deadline();
    while scripted.asked().len() < count {
        assert!(
            Instant::now() < deadline,
            "the model was asked {} times of {count}",
            scripted.asked().len()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// What the tools answered in `request`, in the order asked: each answer's words, and whether
/// it failed.
pub(crate) fn tool_answers(
    request: &tilo_person_services::model_answers::protocol::ModelRequest,
) -> Vec<(String, bool)> {
    use tilo_person_services::model_answers::protocol::Content;
    request
        .messages
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|content| match content {
            Content::ToolResult(result) => Some((result.content.clone(), result.is_error)),
            _ => None,
        })
        .collect()
}

/// The person starts the skill `name` through Chat's record, named by the published id its
/// action answered with: what a resource of the record is called in the app's paths.
async fn told_skill(host: &Host, name: &str) -> String {
    let target = tilo_actions::remote::RemoteActionTarget {
        provider: CHAT_PROVIDER.to_owned(),
        address: action(host, host.workspace(), host.person(), "new_skill"),
    };
    let output = host::output(host, target, json!({"name": name}))
        .await
        .expect("the person starts a skill");
    let made = output
        .resources
        .first()
        .cloned()
        .unwrap_or_else(|| panic!("new_skill names the skill it made: {output:?}"));
    made.strip_prefix(&format!("tl:{CHAT}:"))
        .unwrap_or_else(|| panic!("the skill is a resource of Chat: {made}"))
        .to_owned()
}

/// A turn on the workspace's host changes the workspace's skill through the same actions its
/// members use: the model calls `correct_skill` on the skill the person wrote, the change lands
/// in the record members read, and the turn goes on after its tool answered.
#[test]
fn a_hosted_agent_uses_the_same_workspace_skills_actions() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        make_scout(host).await;
        let skill = told_skill(host, "Weekly report").await;
        invoke(
            host,
            "correct_skill",
            json!({"work": "Write the weekly report", "how": INSTRUCTIONS}),
        )
        .await
        .expect("the person says what the skill is for and how it is done");
        // The path a skill is called by: the resource the person's own action named it as, as
        // the app's paths name a resource of its record.
        let path = format!("so.tilo.chat/{skill}#correct_skill");

        let scripted = scripted(
            host,
            [
                Reply::tool_call(
                    "call-1",
                    "tilo_do",
                    json!({"path": path, "args": {"how": CORRECTION}}),
                ),
                Reply::text("I updated the workspace skill."),
            ],
        );
        let channel =
            crate::language::chat::made_channel(&host.agent(), crate::language::chat::CHANNEL)
                .await;
        let (wrote, failed) = write_to_scout(
            host,
            &channel,
            "In Workspace Skills, correct how the weekly report is done.",
        )
        .await;
        assert!(!failed, "the person writes to their assistant: {wrote}");

        asked(&scripted, 2).await;
        let requests = scripted.asked();
        assert!(
            requests[1..]
                .iter()
                .flat_map(|call| tool_answers(&call.request))
                .all(|(answer, failed)| !failed && !answer.contains("failed:")),
            "the turn's call is the workspace's action, as a member makes it: {:?}",
            tool_answers(&requests[1].request)
        );
        assert!(
            crate::language::chat::chat_holds_soon(host, "I updated the workspace skill.").await,
            "the turn says what it changed once its tool answered"
        );
        // The skill the person wrote, as they read it: its page holds the text, and the root the
        // workspace reads still lists one skill, not a copy the turn made. The app answers a write
        // before its changes reach the daemon's record, so the page is read until it holds the
        // correction or the deadline passes.
        let item = format!("tl:{CHAT}:{skill}");
        let deadline = tilo_test_env::hang_deadline();
        let read = loop {
            let read = read_item(host, host.workspace(), host.person(), item.clone()).await;
            if read.get("fields").and_then(|fields| fields.get("how")) == Some(&json!(CORRECTION)) {
                break read;
            }
            assert!(
                Instant::now() < deadline,
                "the workspace's one skill holds the agent's correction: {read}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        let fields = read.get("fields").cloned().unwrap_or_default();
        assert!(
            fields.get("work") == Some(&json!("Write the weekly report")),
            "the correction leaves the rest of the skill as it was: {read}"
        );
        assert!(
            !read.to_string().contains(INSTRUCTIONS),
            "the corrected skill no longer holds what the person first wrote: {read}"
        );
        let root = read_root(host, host.workspace(), host.person()).await;
        assert!(
            root["fields"]["skills"]["count"] == json!(1)
                && root["fields"]["skills"]["items"][0]["label"] == json!("Weekly report"),
            "the workspace keeps the one skill the person wrote: {root}"
        );
    });
}

/// The events the workspace's host keeps, as its person's own call lists them: the call followed
/// to its end, where the host takes it as an invocation of its own first.
async fn events_of(host: &Host) -> Vec<tilo_action_services::workspace_events::EventView> {
    use tilo_action_services::workspace_events;
    let address = ActionAddress::new(workspace_events::RESOURCE, workspace_events::LIST);
    let request = host::call(
        tilo_actions::remote::WORKSPACE_EVENTS_PROVIDER,
        address,
        &json!({}),
    );
    let output = host::output(host, request.target, Value::Null)
        .await
        .unwrap_or_else(|error| panic!("the events list: {error:?}"));
    serde_json::from_value::<workspace_events::Events>(
        output.value.expect("the events answer a value"),
    )
    .expect("the list reads as events")
    .events
}

/// The direct conversation with `label` in `read`, Chat's conversations root read as one of its
/// people, as the item it lists: its item address, and who opened it and whose it is.
fn direct_in(read: &Value, label: &str) -> Option<(String, Value)> {
    read["fields"]["channels"]["items"]
        .as_array()?
        .iter()
        .filter(|item| item["type"] == "Direct" && item["label"] == label)
        .find_map(|item| Some((item["item"].as_str()?.to_owned(), item["created"].clone())))
}

/// A reminder the person's assistant set up itself, from the asking to the answer. The person
/// writes to their assistant and nothing of theirs stays on: the assistant's own tool call sets
/// the reminder up on the host; the moment comes; the host asks the assistant itself, as the
/// person's reminder; the answer is in their conversation, once. The host starts again and
/// keeps the reminder as invoked once, asking nothing twice.
#[test]
fn a_reminder_the_assistant_set_up_itself_starts_its_turn_with_its_person_closed() {
    use tilo_action_services::workspace_events::{Ended, Sort};
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        make_scout(host).await;
        let channel =
            crate::language::chat::made_channel(&host.agent(), crate::language::chat::CHANNEL)
                .await;
        // Far enough out that setting it up, and reading that it has not run, come first: the
        // run starts at its moment, which is the point.
        let at_ms = tilo_clock::unix_now_ms_i64() + 10_000;
        let when = format!(
            "once at {}",
            tilo_ui_base::format::Timestamp::from_millisecond(at_ms).expect("a moment")
        );

        // Her one turn sets the reminder up with the host's own action, through the tools every
        // turn has, and says so.
        let scripted = scripted(
            host,
            [
                Reply::tool_call(
                    "call-1",
                    "tilo_do",
                    json!({
                        "path": "tilo.events/events#set-up",
                        "args": {
                            "name": "Call home",
                            "when": when,
                            "instruction": "Say that it is time to call home.",
                        },
                    }),
                ),
                Reply::text("I will remind you to call home."),
                Reply::text("It is time to call home."),
            ],
        );
        let (wrote, failed) =
            write_to_scout(host, &channel, "Remind me in a moment to call home.").await;
        assert!(!failed, "the person writes to their assistant: {wrote}");
        asked(&scripted, 2).await;
        let answers = tool_answers(&scripted.asked()[1].request);
        assert!(
            matches!(answers.as_slice(), [(answer, false)] if !answer.contains("failed")),
            "the assistant's own call sets the reminder up: {answers:?}"
        );
        assert!(
            crate::language::chat::chat_holds_soon(host, "I will remind you to call home.").await,
            "the assistant says it will remind her"
        );
        let kept = events_of(host).await;
        let [reminder] = kept.as_slice() else {
            panic!("the assistant's own call sets one reminder up: {kept:?}")
        };
        assert_eq!(
            (reminder.name.as_str(), reminder.sort),
            ("Call home", Sort::Scheduled),
            "it is on a clock: {reminder:?}"
        );
        // A busy machine may reach its moment before this reads it: then it ran once, and not
        // before its moment.
        assert!(
            match &reminder.last_run {
                None => reminder.runs == 0,
                Some(run) => reminder.runs == 1 && run.at_ms >= at_ms,
            },
            "it runs at its moment, never before: {reminder:?}"
        );
        assert_eq!(
            reminder.by,
            tilo_member_types::MemberId::agent(SCOUT_ID, host.person()),
            "the reminder is the assistant's own, not its person's: {reminder:?}"
        );

        // The moment comes with nothing of hers on. The host asks her assistant itself, as her
        // reminder and for her.
        asked(&scripted, 3).await;
        assert!(
            tilo_clock::unix_now_ms_i64() >= at_ms,
            "it asks at its moment, not before"
        );
        let asked_at = format!("{:?}", scripted.asked()[2].request);
        assert!(
            asked_at.contains("Call home")
                && asked_at.contains("Say that it is time to call home."),
            "the assistant is told what started the turn and what to do: {asked_at}"
        );
        let deadline = tilo_test_env::hang_deadline();
        while !crate::language::chat::chat_holds(host, "It is time to call home.")
            .await
            .unwrap_or(false)
        {
            assert!(
                Instant::now() < deadline,
                "the reminder's answer is in her conversation"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        // Both are in her own conversation with her assistant: the reminder's run writes as the
        // person who saved it, so Chat opens the direct between the two of them, never one with
        // the shortcut's run, and the assistant answers where it was written.
        let read = read_root(host, host.workspace(), host.person()).await;
        let (conversation, opened) = direct_in(&read, SCOUT).unwrap_or_else(|| {
            panic!("her reminder opens a conversation with her assistant: {read}")
        });
        assert_eq!(
            opened["who"]["actor"],
            json!({ "automation": reminder.id }),
            "her reminder's run wrote it, and history says so: {opened}"
        );
        assert!(
            opened["owner"]["actor"]
                .get("member")
                .is_some_and(|member| {
                    member
                        .get("person")
                        .is_some_and(|person| person.as_str() == Some(host.person()))
                }),
            "her reminder is hers, written by her shortcut's run for her: {opened}"
        );
        let held = read_item(host, host.workspace(), host.person(), conversation).await;
        for said in [
            "Say that it is time to call home.",
            "It is time to call home.",
        ] {
            assert!(
                held.to_string().contains(said),
                "the reminder and its answer are in her conversation with her assistant: {held}"
            );
        }
        let her = json!({ "member": { "person": host.person() } });
        let mut people: Vec<Value> = held["fields"]["people"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|person| person["actor"].clone())
            .collect();
        people.sort_by_key(Value::to_string);
        let mut hers = vec![
            her.clone(),
            json!({ "member": { "agent": { "id": SCOUT_ID, "person": host.person() } } }),
        ];
        hers.sort_by_key(Value::to_string);
        assert_eq!(
            people, hers,
            "the conversation is hers with her assistant, not the shortcut's run: {held}"
        );
        let reminded = held["fields"]["messages"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| {
                m["label"]
                    .as_str()
                    .is_some_and(|label| label.starts_with("Say that it is time to call home."))
            })
            .unwrap_or_else(|| panic!("the reminder is in her conversation: {held}"));
        assert_eq!(
            (
                &reminded["created"]["who"]["actor"],
                &reminded["created"]["owner"]["actor"]
            ),
            (&json!({ "automation": reminder.id }), &her),
            "the reminder is hers, written by her shortcut's run: {reminded}"
        );

        // It reads as having run once, at its moment, and asks nothing more.
        let ran = events_of(host).await;
        let [reminder] = ran.as_slice() else {
            panic!("one reminder: {ran:?}")
        };
        assert_eq!(
            (reminder.runs, reminder.next_at_ms),
            (1, None),
            "invoked once, and not again: {reminder:?}"
        );
        let last = reminder.last_run.as_ref().expect("the run is kept");
        assert_eq!(last.ended, Ended::Ran, "{last:?}");
        assert!(last.at_ms >= at_ms, "at its moment, not before: {last:?}");
        asked(&scripted, 3).await;

        // The host starts again: it keeps the reminder as invoked once, and asks nothing a
        // second time.
        drop(scripted);
        host.restart().await;
        let after = events_of(host).await;
        let [reminder] = after.as_slice() else {
            panic!("the reminder is kept across a restart: {after:?}")
        };
        assert_eq!(
            (reminder.name.as_str(), reminder.runs),
            ("Call home", 1),
            "kept as invoked once: {reminder:?}"
        );
    });
}

/// A message the person sends in a channel that mentions their assistant and carries a file
/// starts its turn, as one that carries none does: the trigger reads the message's body from
/// the change, and the turn is told the file the message holds.
#[test]
fn a_message_that_carries_a_file_starts_the_turn_of_the_agent_it_mentions() {
    use crate::language::files_support::{Session, put};

    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        make_scout(host).await;
        let channel =
            crate::language::chat::made_channel(&host.agent(), crate::language::chat::CHANNEL)
                .await;

        // A file in the workspace, posted with the question.
        let plan = b"The launch is Friday.\n";
        let content = put(&Session::Agent(&host.agent()), host.workspace(), plan).await;
        let scripted = scripted(host, [Reply::text("Friday, then.")]);
        let (wrote, failed) = write_to_scout_with(
            host,
            &channel,
            "When is the launch?",
            json!({"attachments": [{"file": {
                "content": content,
                "name": "launch.md",
                "size": plan.len(),
            }}]}),
        )
        .await;
        assert!(
            !failed,
            "the person posts the file to their assistant: {wrote}"
        );
        assert!(
            crate::language::chat::chat_holds_soon(host, "When is the launch?").await,
            "the message is in the workspace's Chat record"
        );

        // The mention of the assistant in the message starts its turn, which is told what the
        // message carries and where to read it.
        tokio::time::timeout(Duration::from_secs(90), asked(&scripted, 1))
            .await
            .expect("the message starts the assistant's turn");
        let told = format!("{:?}", scripted.asked()[0].request);
        assert!(
            told.contains("launch.md") && told.contains(&content),
            "the turn is told the file the message carries: {told}"
        );
        assert!(
            crate::language::chat::chat_holds_soon(host, "Friday, then.").await,
            "the turn answers in the conversation"
        );
    });
}

/// Writing to an agent starts its turn, and only someone who may write in the conversation
/// starts one there. The person writes to their assistant with Chat's `write_to`, as another of
/// their devices or an agent does, and the assistant answers in their direct conversation. An
/// editor of the workspace who is not in that conversation sends nothing there: the send is
/// refused, and the assistant's model is not asked again.
#[test]
fn writing_to_an_agent_starts_its_turn_and_a_member_outside_the_conversation_is_refused() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        make_scout(host).await;
        let scripted = scripted(host, [Reply::text("Good morning to you.")]);
        let scout = tilo_member_types::MemberId::agent(SCOUT_ID, host.person());
        invoke(
            host,
            "write_to",
            json!({"who": scout, "body": "Good morning."}),
        )
        .await
        .expect("the person writes to their assistant");
        tokio::time::timeout(Duration::from_secs(90), asked(&scripted, 1))
            .await
            .expect("the message starts the assistant's turn");
        assert!(
            crate::language::chat::chat_holds_soon(host, "Good morning to you.").await,
            "the turn answers in the conversation"
        );
        let read = read_root(host, host.workspace(), host.person()).await;
        let (conversation, _) = direct_in(&read, SCOUT)
            .unwrap_or_else(|| panic!("the person's conversation with their assistant: {read}"));

        // Bo edits the workspace but is not in the person's conversation with their assistant:
        // to him it does not exist, so neither does its send.
        let (_bo_caller, _bo, bo_member) = member_as(host, Role::Editor).await;
        let send = chat_rows(host, host.workspace(), host.person())
            .into_iter()
            .filter_map(|row| row.action)
            .map(|action| action.address)
            .find(|address| {
                address.action == "send" && names_channel(&address.resource, &conversation)
            })
            .unwrap_or_else(|| panic!("Chat publishes a send on {conversation}"));
        let refused = bo_member
            .call(CHAT_PROVIDER, send, &json!({"body": "Bo was here."}))
            .await;
        assert!(
            matches!(
                &refused,
                Ok(tilo_actions::InvocationUpdate::Failed { error, .. })
                    if error.message.contains("publishes no")
            ),
            "a member outside the conversation finds no send in it: {refused:?}"
        );
        let held = read_item(host, host.workspace(), host.person(), conversation).await;
        assert!(
            !held.to_string().contains("Bo was here."),
            "the refused send left nothing: {held}"
        );
        assert_eq!(
            scripted.asked().len(),
            1,
            "the refused send started no turn of the assistant"
        );
    });
}

/// Read both apps as the person after reopening the workspace, without starting another turn.
async fn check_saved_exchange(host: &Host, task: &str, action: &str) {
    let workspace = host.workspace();
    let person = host.person();
    let root = action.strip_suffix("#new_task").unwrap();
    assert!(root.starts_with("tl:so.tilo.tasks:"));
    let saved = read_record(host, workspace, person, "so.tilo.tasks", root).await;
    assert_eq!(saved["item"], root);
    assert_eq!(saved["kind"], "tl.so.tilo.tasks.Tasks");
    let items = &saved["fields"]["items"];
    assert_eq!(items["count"], 1);
    assert!(items.get("next").is_none());
    assert_eq!(items["items"][0]["item"], task);
    let made = read_record(host, workspace, person, "so.tilo.tasks", task).await;
    assert_eq!(made["item"], task);
    assert_eq!(made["fields"]["title"], "Buy milk");

    let root = read_root(host, workspace, person).await;
    let (direct, _) = direct_in(&root, SCOUT_ID)
        .or_else(|| direct_in(&root, SCOUT))
        .expect("the person's conversation with Scout");
    let chat = read_item(host, workspace, person, direct).await;
    let rows = chat["fields"]["messages"]["items"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, words, reply) in [
        (&rows[0], "Put buy milk on my list.", false),
        (&rows[1], "I added Buy milk to your tasks.", true),
    ] {
        let id = row["item"].as_str().unwrap().to_owned();
        let message = read_item(host, workspace, person, id).await;
        assert_eq!(message["fields"]["body"], words);
        let turn = message["fields"]["turn"].as_str().unwrap();
        assert_eq!(!turn.is_empty(), reply);
    }
}

/// What the Assistant app's `ask` does: the person writes to their assistant in Chat
/// (`write_to`), and its model answers the turn, here a scripted one that adds a task through
/// Tasks' own action. The answer lands in the person's conversation, and the step it took is on
/// the workspace's record of what ran: the step the Assistant window shows under the answer.
#[test]
fn asking_the_assistant_answers_with_the_step_it_took() {
    use tilo_action_services::workspace_invocations::InvocationStatus;
    host::run_with(&[CHAT_PACKAGE, "tasks"], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        start_app(host, host.workspace(), "so.tilo.tasks").await;
        make_scout(host).await;
        let scripted = scripted(
            host,
            [
                Reply::tool_call(
                    "call-1",
                    "tilo_do",
                    json!({"path": "so.tilo.tasks#new_task", "args": {"title": "Buy milk"}}),
                ),
                Reply::text("I added Buy milk to your tasks."),
            ],
        );
        let scout = tilo_member_types::MemberId::agent(SCOUT_ID, host.person());
        invoke(
            host,
            "write_to",
            json!({"who": scout, "body": "Put buy milk on my list."}),
        )
        .await
        .expect("the person writes to their assistant");
        tokio::time::timeout(Duration::from_secs(90), asked(&scripted, 2))
            .await
            .expect("the turn asks its model again once Tasks answered");
        let requests = scripted.asked();
        let answers = tool_answers(&requests[1].request);
        let [(answer, false)] = answers.as_slice() else {
            panic!("expected one successful Tasks answer: {answers:?}");
        };
        assert!(!answer.trim().is_empty() && !answer.contains("failed:"));
        assert!(
            crate::language::chat::chat_holds_soon(host, "I added Buy milk to your tasks.").await,
            "the turn answers in the person's conversation"
        );
        let deadline = tilo_test_env::hang_deadline();
        let step = loop {
            let found = crate::language::hosted_agent_terminal::invocations(host)
                .await
                .into_iter()
                .find(|invocation| {
                    invocation
                        .action
                        .as_deref()
                        .is_some_and(|action| action.ends_with("#new_task"))
                        && invocation.status == InvocationStatus::Ended
                });
            if let Some(found) = found {
                break found;
            }
            assert!(
                Instant::now() < deadline,
                "the workspace keeps the step the turn took"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(
            step.by.kind, "agent",
            "the step is the assistant's: {step:?}"
        );
        assert_eq!(step.by.id.as_deref(), Some(SCOUT_ID));
        assert_eq!(step.failure, None);
        let [task] = step.made.as_slice() else {
            panic!("the step names exactly one task");
        };
        let id = task.strip_prefix("tl:so.tilo.tasks:").unwrap();
        let paths: Vec<_> = answer
            .lines()
            .filter_map(|s| s.strip_prefix("-> "))
            .collect();
        assert_eq!(paths, [format!("so.tilo.tasks/{id}")]);
        assert_eq!(scripted.asked().len(), 2);
        host.restart().await;
        check_saved_exchange(host, task, step.action.as_deref().unwrap()).await;
    });
}

/// Losing the provider after a write must leave one task and a visible failure. The
/// next message in that conversation gets a new answer without repeating the write.
#[test]
fn a_provider_failure_after_a_task_write_allows_the_next_message_without_replaying() {
    use tilo_person_services::model_answers::protocol::ModelError;

    host::run_with(&[CHAT_PACKAGE, "tasks"], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        start_app(host, host.workspace(), "so.tilo.tasks").await;
        make_scout(host).await;
        let model = scripted(
            host,
            [
                Reply::tool_call(
                    "write-once",
                    "tilo_do",
                    json!({"path":"so.tilo.tasks#new_task", "args":{"title":"Review the launch"}}),
                ),
                Reply::failing(ModelError::invalid("The model rejected the follow-up.")),
                Reply::text("The launch review is on your list."),
            ],
        );
        let scout = tilo_member_types::MemberId::agent(SCOUT_ID, host.person());
        invoke(
            host,
            "write_to",
            json!({"who": scout, "body":"Add a launch review."}),
        )
        .await
        .expect("the first message reaches Scout");
        asked(&model, 2).await;
        let answers = tool_answers(&model.asked()[1].request);
        assert!(matches!(answers.as_slice(), [(_, false)]), "{answers:?}");

        let root = read_root(host, host.workspace(), host.person()).await;
        let (conversation, _) = direct_in(&root, SCOUT_ID)
            .or_else(|| direct_in(&root, SCOUT))
            .expect("the direct conversation with Scout");
        for (count, expected) in [
            (2, "The model rejected the follow-up."),
            (4, "The launch review is on your list."),
        ] {
            if count == 4 {
                invoke(
                    host,
                    "write_to",
                    json!({"who": scout, "body":"Did you add it?"}),
                )
                .await
                .expect("a new message after the failure");
            }
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                let read =
                    read_item(host, host.workspace(), host.person(), conversation.clone()).await;
                let rows = read["fields"]["messages"]["items"]
                    .as_array()
                    .expect("Chat messages");
                let labels: Vec<_> = rows
                    .iter()
                    .filter_map(|row| row["label"].as_str())
                    .collect();
                if labels.iter().any(|label| label.contains(expected)) {
                    assert_eq!(rows.len(), count, "one reply per message: {labels:?}");
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "missing {expected} in {labels:?}"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        assert_eq!(
            model.asked().len(),
            3,
            "the failed request was not replayed"
        );
        let steps = crate::language::hosted_agent_terminal::invocations(host).await;
        let writes: Vec<_> = steps
            .iter()
            .filter(|step| {
                step.action
                    .as_deref()
                    .is_some_and(|action| action.ends_with("#new_task"))
            })
            .collect();
        assert_eq!(writes.len(), 1, "one Tasks invocation");
        assert_eq!(writes[0].made.len(), 1, "one task created");
    });
}

/// The second turn must recover the first exchange from Chat even when no
/// in-memory conversation survives. Only the model's answers are scripted.
#[test]
fn direct_exchange_reaches_the_next_model_request_after_restart() {
    const FIRST: &str = "Which tree shades the courtyard?";
    const ANSWER: &str = "A silver maple shades it.";
    const SECOND: &str = "When does the ferry sail?";
    const LAST: &str = "The ferry sails at noon.";
    const ELSEWHERE: &str = "Indigo kites are airborne.";
    const OTHER_REPLY: &str = "The breeze is steady.";

    host::run(|host| async move {
        let host = host.as_ref();
        make_scout(host).await;
        let target = tilo_actions::remote::RemoteActionTarget::workspace_governance(
            host.workspace(),
            tilo_actions::remote::WORKSPACE_AGENT_CREATE,
        );
        host::output(host, target, json!({"name": "Pilot", "id": "pilot"}))
            .await
            .unwrap();
        let (key, cert) = host.browser_key();
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let mut conversation = None;
        let model = scripted(
            host,
            [
                Reply::text(ANSWER),
                Reply::text(OTHER_REPLY),
                Reply::text(LAST),
            ],
        );

        for (turn, (agent, name, question, reply, expected)) in [
            (SCOUT_ID, SCOUT, FIRST, ANSWER, &[FIRST, ANSWER][..]),
            (
                "pilot",
                "Pilot",
                ELSEWHERE,
                OTHER_REPLY,
                &[ELSEWHERE, OTHER_REPLY][..],
            ),
            (
                SCOUT_ID,
                SCOUT,
                SECOND,
                LAST,
                &[FIRST, ANSWER, SECOND, LAST][..],
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if question == SECOND {
                host.restart().await;
                // The workspace keeps its choice. Only the test responder is process local.
                tilo_person_services::PersonServices::of(host.daemon().workspaces())
                    .answer_models_with(model.clone());
            }
            let who = tilo_member_types::MemberId::agent(agent, host.person());
            let link = host
                .dial(key.clone(), Some(cert.clone()), host.workspace())
                .await;
            let mut request = host::call(
                CHAT,
                ActionAddress::new("tl:so.tilo.chat", "write_to"),
                &json!({"who": who, "body": question}),
            );
            request.signed = Some(Box::new(
                tilo_server_protocol::invocation::sign_invocation_now(
                    host.workspace(),
                    &request,
                    &cert,
                    &key,
                    tilo_clock::unix_now_ns(),
                )
                .unwrap(),
            ));
            let sent = link.send(request).await;
            assert!(
                matches!(sent, Ok(tilo_actions::InvocationUpdate::Succeeded { .. })),
                "Chat write: {sent:?}"
            );
            asked(&model, turn + 1).await;
            let root = read_root(host, host.workspace(), host.person()).await;
            let (id, _) = direct_in(&root, agent)
                .or_else(|| direct_in(&root, name))
                .expect("the direct conversation");
            if agent == SCOUT_ID {
                assert_eq!(conversation.get_or_insert_with(|| id.clone()), &id);
            } else {
                assert_ne!(conversation.as_ref(), Some(&id));
            }
            let deadline = tilo_test_env::hang_deadline();
            loop {
                let read = read_item(host, host.workspace(), host.person(), id.clone()).await;
                let rows = read["fields"]["messages"]["items"].as_array().unwrap();
                let labels: Vec<_> = rows
                    .iter()
                    .map(|row| row["label"].as_str().unwrap())
                    .collect();
                if labels.last().is_some_and(|text| text.contains(reply)) {
                    assert_eq!(labels.len(), expected.len());
                    for (label, words) in labels.iter().zip(expected.iter().copied()) {
                        assert!(label.contains(words), "Chat row should contain {words}");
                    }
                    break;
                }
                assert!(Instant::now() < deadline, "Chat did not finish the reply");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let calls = model.asked();
            assert_eq!(calls.len(), turn + 1);
            if question != SECOND {
                continue;
            }
            let messages = serde_json::to_string(&calls[turn].request.messages).unwrap();
            assert!(!messages.contains(ELSEWHERE));
            assert!(!messages.contains(OTHER_REPLY));
            let mut previous = None;
            for words in [FIRST, ANSWER, SECOND] {
                assert_eq!(messages.matches(words).count(), 1, "{words}");
                let at = messages.find(words).unwrap();
                assert!(previous.is_none_or(|before| before < at));
                previous = Some(at);
            }
        }
    });
}
