//! The Assistant app, as a person meets it: it asks for a model while the workspace has none,
//! makes the workspace's assistant and shows its assignments and quick questions.
//! An answer stands with the steps its turn took,
//! read from the system's dispatch as the window reads them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value as Json, json};
use tilolang_runtime::rich::RichValue;
use tilolang_runtime::{Actor, InvokeOutcome, Invoked, ResourceRef, UiNode, Value, ViewInstance};

use crate::fixtures::{Replica, Sent, Workspace, drawn, nodes, rows, target};

const CHAT_APP: &str = "so.tilo.chat";
const ASSISTANT_APP: &str = "so.tilo.assistant";
use crate::common::CHAT_PKG as CHAT;
const ASSISTANT: (&str, &str) = (
    include_str!("../../../../apps/tl/assistant/app.tl"),
    include_str!("../../../../apps/tl/assistant/app.ids"),
);

/// A platform resource a window reads, as the session publishes it.
fn reading(ada: &Replica, id: &str, ty: &str, value: &Json) {
    ada.host
        .runtime()
        .set_reading(
            &ResourceRef::parse_id(id, ty).expect("a resource id"),
            &value.to_string(),
        )
        .expect("the reading takes");
}

/// The workspace's model providers: one offered to agents with its key kept, or none.
fn models(ada: &Replica, configured: bool) {
    let providers = if configured {
        json!([{
            "id": "fake", "name": "Fake", "protocol": "open-ai-compatible",
            "endpoint": "http://127.0.0.1:1/v1", "configured": true, "enabled": true,
            "signs_in": false, "account": null, "models": [], "default_model": "fake-model",
            "reasoning": null, "headers": [],
        }])
    } else {
        json!([])
    };
    reading(
        ada,
        "models",
        "tilo.models#ModelProviders",
        &json!({"providers": providers, "defaultProvider": null, "assignments": [], "presets": [], "local": null}),
    );
}

/// The workspace's model providers as the host publishes them with the providers a person may add.
fn models_with_presets(ada: &Replica) {
    reading(
        ada,
        "models",
        "tilo.models#ModelProviders",
        &json!({
            "providers": [],
            "defaultProvider": null,
            "assignments": [],
            "presets": [{
                "preset": "openai", "name": "OpenAI", "protocol": "open-ai-compatible",
                "description": "OpenAI's own API",
            }],
            "local": null,
        }),
    );
}

/// The providers a person may add reach a window already asking for a model, as the host
/// publishes the workspace's reading after it.
#[test]
fn a_reading_that_arrives_later_offers_the_providers_it_names() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    assert_shows(&mut open, "Sign in with ChatGPT");
    models_with_presets(&ada);
    open.poll_patches().expect("the reading reaches the window");
    assert_shows(&mut open, "Use an API key");
}

/// The workspace's record of its agents, holding the assistant or nobody.
fn agents(ada: &Replica, assistant: bool) {
    let agents = if assistant {
        json!([{
            "id": "assistant", "name": "Assistant", "acts_for": "ada", "model": null,
            "mcp_client": null, "spend_limit_micros": null, "spent": null, "state": "active",
            "created_at": 1, "instruction": null, "sub": null, "sub_depth": null,
            "sub_at_once": null,
        }])
    } else {
        json!([])
    };
    reading(
        ada,
        "workspace:tilo.workspace.agent",
        "tilo.workspace#WorkspaceAgent",
        &json!({"agents": agents}),
    );
}

/// Ada's assistant, as the workspace's members name it.
fn assistant() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::agent(
        "assistant",
        "ada",
    ))
}

/// Ada's workspace with Chat and Assistant, whose policy admits her assistant as a member that
/// writes and tells people, as its answers do. The host decides as Ada, and as her assistant
/// acting for her while `answering` holds.
fn workspace(answering: Arc<AtomicBool>) -> Replica {
    use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, TreePath, WorkspacePolicy};
    use tilo_action_types::KindSet;
    let mut policy = WorkspacePolicy::new("workspace", "ada");
    policy.grants.push(Grant::new(
        "agent-member:assistant",
        Grantee::agent("assistant", "ada"),
        TreePath::workspace("workspace"),
        KindSet::ALL,
        Answer::Allow,
        Grantee::person("ada"),
    ));
    let policy = Arc::new(policy);
    let mut packages = crate::fixtures::TASKS_SET.to_vec();
    packages.insert(0, CHAT);
    packages.push(ASSISTANT);
    packages.push((
        include_str!("../../../../apps/tl/views/app.tl"),
        include_str!("../../../../apps/tl/views/app.ids"),
    ));
    let (ada, _) = Replica::following("ada", Workspace::new(), &packages, move || {
        let ada = MemberAccess::person(policy.clone(), "ada");
        Some(if answering.load(Ordering::Relaxed) {
            ada.acting_as(assistant(), [])
        } else {
            ada
        })
    });
    ada.host.set_clock(|| "2026-10-29T10:00:00Z".to_owned());
    let metas = tilolang_tilo::platform::platform_packages().expect("the platform reads");
    for app in ["tilo.workspace", "tilo.models"] {
        let meta = metas
            .iter()
            .find(|meta| meta.app == app)
            .unwrap_or_else(|| panic!("the platform's {app}"))
            .clone();
        let _ = ada.host.runtime().load_foreign(meta);
    }
    reading(
        &ada,
        "session:apps",
        "so.tilo.device#Apps",
        &json!({"installed": [{"key": "so.tilo.tasks", "name": "Tasks", "icon": "list-todo", "category": "work", "pending": ""}]}),
    );
    ada
}

/// The Assistant window, opened on its root.
fn window(ada: &Replica) -> ViewInstance {
    let all = ada.host.root_of(ASSISTANT_APP).expect("the app's root");
    let view = ada
        .host
        .package(ASSISTANT_APP)
        .expect("Assistant runs here")
        .meta
        .views
        .iter()
        .find(|view| view.name == "window")
        .expect("the window view")
        .id
        .clone();
    let mut open = ada
        .host
        .open_resource(&all, Some(&view))
        .unwrap_or_else(|why| panic!("the window opens: {why}"));
    open.poll_patches().expect("the window answers");
    open
}

/// The window's tree and the rows its conversation's list draws.
fn drawn_all(view: &mut ViewInstance) -> Vec<UiNode> {
    let mut all = vec![view.tree().clone()];
    if view.tree().first_of_kind("ui.VirtualList").is_some() {
        all.extend(rows(view));
    }
    all
}

/// Every word the window shows, its list's rows included.
fn shown(view: &mut ViewInstance) -> Vec<String> {
    let all = drawn_all(view);
    all.iter()
        .flat_map(|tree| nodes(tree))
        .flat_map(|node| {
            ["value", "title", "secondary", "label", "message", "text"]
                .into_iter()
                .filter_map(|prop| node.props.get(prop))
        })
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            Value::Rich(rich) => Some(rich.written_text()),
            _ => None,
        })
        .collect()
}

#[track_caller]
fn assert_shows(view: &mut ViewInstance, wanted: &str) {
    let said = shown(view);
    assert!(
        said.iter().any(|said| said.contains(wanted)),
        "the window shows {wanted:?}: {said:?}\n{}",
        drawn(view.tree())
    );
}

/// The key of the first node of `kind` the window draws.
fn key_of(view: &ViewInstance, kind: &str) -> String {
    view.tree()
        .first_of_kind(kind)
        .unwrap_or_else(|| panic!("a {kind}:\n{}", drawn(view.tree())))
        .key
        .clone()
}

fn select(view: &mut ViewInstance, label: &str) {
    let key = view
        .tree()
        .of_kind("ui.NavItem")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
        .unwrap_or_else(|| panic!("missing {label}"))
        .key
        .clone();
    view.fire(&key, "select").unwrap();
    view.poll_patches().unwrap();
}

#[test]
fn an_agent_missing_from_membership_is_not_an_invitation_to_create_another() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    assert_shows(&mut open, "No open tasks");
    // Agent membership comes from policy, independently of the roster reading.
    let mut members = ada.host.runtime().member_policy();
    members.retain(|member| member.who() != assistant());
    ada.host.take_member_policy(members, None);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Assistant is unavailable");
    assert!(
        open.tree()
            .of_kind("ui.EmptyState")
            .iter()
            .all(|node| !node.events.contains_key("act"))
    );
}

#[test]
fn assignments_are_independent_tasks_and_follow_changes_outside_assistant() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    assert_shows(&mut open, "No open tasks");
    for title in ["Review launch notes", "Check the invoice"] {
        let input = key_of(&open, "ui.TextInput");
        open.edit(&input, &Value::text(title)).unwrap();
        open.poll_patches().unwrap();
        open.fire_with(&input, "submit", Some(&Value::text(title)))
            .unwrap();
        open.poll_patches().unwrap();
        assert_shows(&mut open, title);
    }
    let tasks = ada.host.root_of("so.tilo.tasks").unwrap();
    let Value::List(items) = ada.read(&tasks, "items") else {
        panic!("task list")
    };
    assert_eq!(items.len(), 2);
    for task in &items {
        assert_eq!(
            ada.read(&target(task), "assignee"),
            Value::some(Value::Actor(assistant()))
        );
    }
    let chat = ada.host.root_of(CHAT_APP).unwrap();
    assert_eq!(ada.read(&chat, "channels"), Value::List(vec![]));
    let first = items
        .iter()
        .find(|t| ada.read(&target(t), "title") == Value::text("Review launch notes"))
        .unwrap();
    ada.call("so.tilo.tasks", "check", vec![first.clone()]);
    ada.commit();
    assert_eq!(ada.read(&target(first), "done"), Value::Bool(true));
    open.poll_patches().unwrap();
    // Tasks keeps the checked row in place until the person leaves, so they can undo it.
    assert_shows(&mut open, "Done");
    assert_shows(&mut open, "Check the invoice");
    select(&mut open, "Ask a question");
    assert_shows(&mut open, "What can I do for you?");
    select(&mut open, "Assigned work");
    assert!(
        !shown(&mut open)
            .iter()
            .any(|line| line.contains("Review launch notes"))
    );
    assert_shows(&mut open, "Check the invoice");
}

/// The model boundary is a small authored view. Everything after it travels
/// through the same actions, compiler and resource store as an actual reply.
#[test]
fn an_inline_answer_and_its_saved_view_follow_the_same_task() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    let input = key_of(&open, "ui.TextInput");
    open.fire_with(&input, "submit", Some(&Value::text("Read the proposal")))
        .unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Read the proposal");
    select(&mut open, "Ask a question");
    ada.call(
        ASSISTANT_APP,
        "ask",
        vec![
            Value::resource(&ada.root(ASSISTANT_APP)),
            Value::Rich(RichValue::from_text("Show my tasks")),
        ],
    );
    let direct = conversation(&ada);
    answering.store(true, Ordering::Relaxed);
    let message = ada.call_as(
        &assistant(),
        CHAT_APP,
        "send_view",
        vec![
            Value::resource(&direct),
            Value::text("Your list"),
            Value::text(
                r#"view current() {
                    for t in tasks.tasks.items {
                        ui.Button(t.title) {
                            on press: tasks.retitle(t, "Review the revised proposal")
                        }
                    }
                }"#,
            ),
        ],
    );
    answering.store(false, Ordering::Relaxed);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Read the proposal");
    let views = "so.tilo.lang.views";
    let kept = ada.call(
        views,
        "add",
        vec![Value::resource(&ada.root(views)), message],
    );
    let saved = target(&kept);
    assert_eq!(ada.read(&saved, "author"), Value::Actor(assistant()));
    let mut separate = ada.host.open_resource(&saved, None).unwrap();
    separate.poll_patches().unwrap();
    assert_shows(&mut separate, "Read the proposal");
    let update = separate
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text("Read the proposal")))
        .expect("the task in the saved view")
        .key
        .clone();
    ada.host.runtime().set_foreign_invoker(Sent::new());
    let first = separate.fire(&update, "press").unwrap();
    assert!(matches!(first, InvokeOutcome::Asked(_)), "{first:?}");
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Read the proposal");
    ada.host
        .authority()
        .trust(&tilolang_runtime::ModuleHash::written_by(&assistant()));
    let trusted = separate.fire(&update, "press").unwrap();
    assert!(matches!(trusted, InvokeOutcome::Done(_)), "{trusted:?}");
    ada.commit();
    for view in [&mut open, &mut separate] {
        view.poll_patches().unwrap();
        assert_shows(view, "Review the revised proposal");
    }
    assert!(ada.undo_last());
    for view in [&mut open, &mut separate] {
        view.poll_patches().unwrap();
        assert_shows(view, "Read the proposal");
    }
}

/// The direct conversation Chat keeps for Ada, the one her assistant answers in.
fn conversation(ada: &Replica) -> ResourceRef {
    let all = ada.host.root_of(CHAT_APP).expect("the conversations");
    match ada.read(&all, "channels") {
        Value::List(items) => items.first().map(target).expect("one conversation"),
        other => panic!("the conversations list their channels: {other:?}"),
    }
}

/// The task the assistant's step made, by the address the step's answer named it by.
const MILK: &str = "tl:so.tilo.tasks:root-tasks/milk";

/// An invocation on the dispatch, as the window reads it.
fn invoked(id: &str, state: &str, action: &str, title: &str, calls: &[&str]) -> Invoked {
    Invoked {
        workspace: "workspace".to_owned(),
        id: id.to_owned(),
        state: state.to_owned(),
        action: action.to_owned(),
        title: title.to_owned(),
        summary: String::new(),
        failure: String::new(),
        calls: calls.iter().map(|call| (*call).to_owned()).collect(),
        provider: String::new(),
        model: String::new(),
        cost: 0.0,
        made: Vec::new(),
        ..Invoked::default()
    }
}

/// Ada's assistant answers in Chat's conversation, through Chat's own send, with its turn.
fn answer(ada: &Replica, answering: &AtomicBool, words: &str, turn: &str) {
    let direct = conversation(ada);
    let chat_send = ada
        .host
        .package(CHAT_APP)
        .expect("Chat runs here")
        .meta
        .actions
        .iter()
        .find(|action| action.name == "send")
        .expect("Chat's send")
        .id
        .clone();
    answering.store(true, Ordering::Relaxed);
    let answered = ada.host.runtime().invoke_action(
        &assistant(),
        (
            chat_send.as_str(),
            vec![
                Value::resource(&direct),
                Value::Rich(RichValue::from_text(words)),
                Value::none(),
                Value::List(Vec::new()),
                Value::text(turn),
            ],
        ),
    );
    answering.store(false, Ordering::Relaxed);
    assert!(
        matches!(answered, Ok(InvokeOutcome::Done(_))),
        "the assistant answers: {answered:?}"
    );
}

/// The key of the chip labelled `label` the window or its rows draw.
fn chip_of(view: &mut ViewInstance, label: &str) -> String {
    let all = drawn_all(view);
    all.iter()
        .flat_map(|tree| nodes(tree))
        .find(|node| node.kind == "ui.Chip" && node.props.get("label") == Some(&Value::text(label)))
        .unwrap_or_else(|| panic!("a chip {label:?}: {all:#?}"))
        .key
        .clone()
}

/// The menu of the conversation's first row, as the window asks for it when the person opens
/// it: each item's group and label.
fn menu_of_first_row(view: &mut ViewInstance) -> Vec<(Option<String>, String)> {
    let list = key_of(view, "ui.VirtualList");
    let row = view.row_key(&list, 0);
    view.menu_row(&list, row.as_deref());
    view.poll_patches().expect("the menu is built");
    let text = |value: Option<&Value>| match value {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    };
    rows(view)
        .iter()
        .flat_map(|row| row.of_kind("ui.MenuItem"))
        .filter_map(|item| {
            Some((
                text(item.props.get("group")),
                text(item.props.get("label"))?,
            ))
        })
        .collect()
}

#[test]
fn the_assistant_asks_for_a_model_makes_itself_and_shows_what_its_answer_did() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    assert_shows(&mut open, "Choose the AI your assistant uses");
    assert_shows(&mut open, "Sign in with ChatGPT");

    // A model set up in Settings: the window offers to make the assistant, and makes nothing
    // until the person presses for it.
    models(&ada, true);
    open.poll_patches().expect("the model reaches the window");
    assert_shows(&mut open, "Your assistant is almost ready");
    let sent = Sent::new();
    ada.host.runtime().set_foreign_invoker(sent.clone());
    let set_up = key_of(&open, "ui.EmptyState");
    open.fire(&set_up, "act").expect("the person presses");
    open.poll_patches().expect("the window asks");
    let made = sent.last_args("create-agent");
    assert!(
        made.iter()
            .any(|(key, value)| key == "name" && *value == Value::text("Assistant")),
        "the workspace's record makes the assistant: {:?}",
        sent.names()
    );

    // The record holds it: the window is the conversation, which starts with what to ask.
    agents(&ada, true);
    open.poll_patches()
        .expect("the assistant reaches the window");
    select(&mut open, "Ask a question");
    assert_shows(&mut open, "What can I do for you?");
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &Value::Rich(RichValue::from_text("Plan my week")))
        .expect("the composer takes the words");
    open.poll_patches().expect("the words stand");
    open.fire(&input, "submit").expect("Enter sends");
    open.poll_patches().expect("the message is sent");
    assert_shows(&mut open, "Plan my week");
    assert_shows(&mut open, "Thinking…");
    // A message's menu here is the message's, not Chat's sidebar: nothing of Chat's to make.
    let made_here = menu_of_first_row(&mut open);
    assert!(
        !made_here.is_empty()
            && !made_here
                .iter()
                .any(|(group, _)| group.as_deref() == Some("Make")),
        "the message offers what it does, and none of Chat's channels to make: {made_here:?}"
    );

    answer(&ada, &answering, "I added the task.", "turn-1");
    let runtime = ada.host.runtime();
    runtime.set_invoked(
        "turn-1",
        Some(&invoked(
            "turn-1",
            "ended",
            "agents.agent:assistant#answer",
            "",
            &["step-1"],
        )),
    );
    open.poll_patches().expect("the turn reaches the window");
    runtime.set_invoked(
        "step-1",
        Some(&Invoked {
            made: vec![MILK.to_owned()],
            ..invoked(
                "step-1",
                "ended",
                "so.tilo.tasks#new_task",
                "Added Buy milk",
                &[],
            )
        }),
    );
    open.poll_patches().expect("the step reaches the window");
    assert_shows(&mut open, "I added the task.");
    assert_shows(&mut open, "Added Buy milk");
    // The step names the app it acted in, as a chip that opens the task it made there.
    let chip = chip_of(&mut open, "Tasks");
    open.fire(&chip, "press").expect("the chip is pressed");
    open.poll_patches().expect("the press runs");
    let opened = sent.last_args("open");
    assert!(
        opened.iter().any(|(key, value)| key == "resource"
            && matches!(value, Value::Ref(r) if r.target.id_string() == MILK)),
        "the chip opens the task the step made: {opened:?} of {:?}",
        sent.names()
    );
    // The session is handed the task's address whole, its app with it.
    let handed = sent
        .0
        .borrow()
        .iter()
        .rev()
        .find(|asked| {
            matches!(asked, tilolang_runtime::delegate::Invocation::Action { name, .. } if name == "open")
        })
        .map(tilolang_runtime::delegate::Invocation::api_arguments);
    assert_eq!(
        handed.and_then(|arguments| arguments.get("resource").cloned()),
        Some(json!(MILK)),
    );
}

/// What a person presses in the Assistant's window is published where they press it: its root
/// keeps no field, so nothing is ever written to make it, and its window is still the resource
/// whose actions (making the assistant) the dispatch finds the person's press of there.
#[test]
fn the_window_of_a_root_that_keeps_nothing_publishes_its_actions() {
    use tilolang_tilo::publish::{PlanRequest, Planner, Publications};

    use crate::common::NoPlanner as Refusing;

    let ada = workspace(Arc::new(AtomicBool::new(false)));
    let root = ada.host.root_of(ASSISTANT_APP).expect("the app's root");
    let shown = tilolang_tilo::naming::resource_id(ASSISTANT_APP, &root.doc);
    let planner: Arc<dyn Planner> = Arc::new(Refusing);
    let mut published = Publications::new(&ada.host);
    let reached = published.reached(&ada.host, &planner, ASSISTANT_APP, &[shown]);
    let window = reached
        .iter()
        .find(|resource| resource.id.as_str().ends_with(root.doc.as_str()))
        .unwrap_or_else(|| {
            let ids: Vec<&str> = reached
                .iter()
                .map(|resource| resource.id.as_str())
                .collect();
            panic!("the window's root is published: {ids:?}")
        });
    assert!(
        window
            .actions
            .iter()
            .any(|offered| offered.action_type().id == "make_assistant"),
        "the window offers to make the assistant"
    );
    assert!(
        window
            .actions
            .iter()
            .any(|offered| offered.action_type().id == "start_sub_agent"),
        "the window offers to start a sub-agent"
    );
}

/// Once the workspace has a model and an assistant, the Assistant window opens with its full
/// sidebar (Assistant, Sub-agents, Start a sub-agent, Skills, Supervision), and calling `ask` or
/// `start_sub_agent` before setup or with invalid input fails cleanly with a readable message.
#[test]
fn ready_workspace_shows_sidebar_places_and_validates_actions() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, false);

    // Asking before an assistant exists fails legibly instead of silently succeeding.
    let root = ada.host.root_of(ASSISTANT_APP).expect("the app's root");
    let ask_id = ada
        .host
        .package(ASSISTANT_APP)
        .expect("Assistant runs here")
        .meta
        .actions
        .iter()
        .find(|action| action.name == "ask")
        .expect("ask action")
        .id
        .clone();
    let denied = ada.host.runtime().invoke_action(
        &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (
            ask_id.as_str(),
            vec![
                Value::resource(&root),
                Value::Rich(RichValue::from_text("Hello")),
            ],
        ),
    );
    assert!(
        format!("{denied:?}").contains("Your assistant isn't set up yet"),
        "asking before setup should fail legibly: {denied:?}"
    );

    // Now set up the assistant and verify the full sidebar renders.
    agents(&ada, true);
    let mut open = window(&ada);
    assert_shows(&mut open, "Sub-agents");
    assert_shows(&mut open, "Start a sub-agent");
    assert_shows(&mut open, "Skills");
    assert_shows(&mut open, "Supervision");

    // Starting a sub-agent with a blank job fails legibly.
    let start_id = ada
        .host
        .package(ASSISTANT_APP)
        .expect("Assistant runs here")
        .meta
        .actions
        .iter()
        .find(|action| action.name == "start_sub_agent")
        .expect("start_sub_agent action")
        .id
        .clone();
    let blank_job = ada.host.runtime().invoke_action(
        &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (
            start_id.as_str(),
            vec![Value::resource(&root), Value::text("   ")],
        ),
    );
    assert!(
        format!("{blank_job:?}").contains("Say what the job is first"),
        "blank sub-agent job should fail legibly: {blank_job:?}"
    );
}

#[test]
fn separate_chats_keep_their_messages_in_their_own_threads() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);

    fn select(open: &mut ViewInstance, path: &str) {
        let row = open
            .tree()
            .of_kind("ui.NavItem")
            .into_iter()
            .find(|row| row.props.get("key") == Some(&Value::text(path)))
            .unwrap_or_else(|| panic!("no sidebar item for {path}: {}", drawn(open.tree())))
            .key
            .clone();
        open.fire(&row, "select").expect("the chat can be selected");
        open.poll_patches().expect("the selected chat is shown");
    }

    select(&mut open, "/new-chat");
    let first = match ada.read(&conversation(&ada), "threads") {
        Value::List(threads) => target(threads.first().expect("the first chat was made")),
        other => panic!("the direct conversation holds its threads: {other:?}"),
    };
    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text("First chat only")),
    )
    .expect("the first chat takes the message");
    open.poll_patches().expect("the draft reaches the window");
    open.fire(&input, "submit").expect("the first chat sends");
    open.poll_patches().expect("the message reaches the window");
    assert_shows(&mut open, "First chat only");

    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text("First chat draft")),
    )
    .expect("the first chat takes a draft");
    open.poll_patches().expect("the draft reaches the window");
    select(&mut open, "/new-chat");
    assert_shows(&mut open, "What can I do for you?");
    assert!(
        shown(&mut open)
            .iter()
            .all(|word| !word.contains("First chat"))
    );

    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text("Second chat only")),
    )
    .expect("the second chat takes the message");
    open.poll_patches().expect("the draft reaches the window");
    open.fire(&input, "submit").expect("the second chat sends");
    open.poll_patches().expect("the message reaches the window");
    assert_shows(&mut open, "Second chat only");

    select(&mut open, &format!("/thread/{}", first.id_string()));
    assert_shows(&mut open, "First chat only");
    assert!(
        shown(&mut open)
            .iter()
            .all(|word| !word.contains("Second chat"))
    );
    select(&mut open, "/chat");
    assert_shows(&mut open, "What can I do for you?");
}

/// Multi-step assistant turns render an inline plan progress card, typed action calls with
/// duration and expandable output, and an inline workspace change summary with Undo.
#[test]
fn rich_turn_trace_shows_plan_progress_action_details_output_and_undo() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Ask a question");

    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text("Organize my tasks")),
    )
    .expect("composer takes text");
    open.poll_patches().expect("text stands");
    open.fire(&input, "submit").expect("submit sends");
    open.poll_patches().expect("message sent");

    answer(&ada, &answering, "Updated your tasks.", "turn-rich");
    let runtime = ada.host.runtime();
    runtime.set_invoked(
        "turn-rich",
        Some(&Invoked {
            duration_ms: 1450,
            changes: 0,
            undoable: true,
            ..invoked(
                "turn-rich",
                "running",
                "agents.agent:assistant#answer",
                "",
                &["step-a", "step-b"],
            )
        }),
    );
    runtime.set_invoked(
        "step-a",
        Some(&Invoked {
            duration_ms: 240,
            output: "Created task #42".to_owned(),
            changes: 1,
            undoable: true,
            made: vec![MILK.to_owned()],
            ..invoked(
                "step-a",
                "ended",
                "so.tilo.tasks#new_task",
                "Added Buy milk",
                &[],
            )
        }),
    );
    runtime.set_invoked(
        "step-b",
        Some(&Invoked {
            changes: 1,
            ..invoked(
                "step-b",
                "running",
                "so.tilo.notes#append",
                "Updating weekly note",
                &[],
            )
        }),
    );
    open.poll_patches().expect("rich turn reaches window");
    assert_shows(&mut open, "1 of 2 steps");
    assert_shows(&mut open, "so.tilo.tasks#new_task");
    assert_shows(&mut open, "240 ms");
    assert_shows(&mut open, "Created task #42");
    assert_shows(&mut open, "2 workspace changes");
    assert_shows(&mut open, "Undo");
}
