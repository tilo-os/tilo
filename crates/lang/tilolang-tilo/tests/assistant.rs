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

/// Answer through the published provider surface, with an id unrelated to
/// the preset name. The key must go to this id even before the next reading.
fn provider_host(ada: &Replica) -> Sent {
    use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
    use tilolang_tilo::{call::Callees, task::Answered};

    struct ProviderHost(Sent, Callees);
    impl Invoker for ProviderHost {
        fn invoke(&self, invocation: &Invocation) -> Invoked {
            let result = self.0.invoke(invocation);
            if matches!(invocation, Invocation::Action {name, ..} if name == "add-preset") {
                return self.1.answered(invocation, Answered::Done(json!({"value": {
                    "id": "new-connection", "name": "Provider", "protocol": "open-ai-compatible",
                    "endpoint": "https://example.com", "enabled": true, "configured": false,
                    "models": [], "headers": []
                }})));
            }
            result
        }
    }
    let sent = Sent::new();
    let meta = tilolang_tilo::platform::platform_package("tilo.models").unwrap();
    ada.host.runtime().set_foreign_invoker(ProviderHost(
        sent.clone(),
        Callees {
            apps: std::collections::HashMap::from([(meta.app.clone(), meta)]),
            ..Callees::default()
        },
    ));
    sent
}

fn activate_row(open: &mut ViewInstance, title: &str) {
    let row = open
        .tree()
        .of_kind("ui.ListRow")
        .into_iter()
        .find(|node| node.props.get("title") == Some(&Value::text(title)))
        .unwrap_or_else(|| panic!("missing row {title}"));
    let key = row.key.clone();
    open.fire(&key, "activate").unwrap();
    open.poll_patches().unwrap();
}

fn submit_provider(open: &mut ViewInstance, sent: &Sent, enter: bool) {
    assert!(sent.calls().is_empty(), "choosing a provider is local");
    let input = key_of(open, "ui.TextInput");
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    assert!(
        sent.calls().is_empty(),
        "empty submission created a profile"
    );
    open.edit(&input, &Value::text("sample")).unwrap();
    open.poll_patches().unwrap();
    if enter {
        open.fire(&input, "submit").unwrap();
    } else {
        let save = button_in(open, "Use this key");
        open.fire(&save, "press").unwrap();
    }
    open.poll_patches().unwrap();
    assert_eq!(sent.calls().len(), 2);
    assert!(
        sent.last_args("set-key")
            .contains(&("key".to_owned(), Value::text("sample")))
    );
    assert!(
        sent.last_args("set-key")
            .contains(&("provider".to_owned(), Value::text("new-connection")))
    );
}

#[test]
fn setup_help_is_an_editable_unsent_question_before_and_after_connecting() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let chat = ada.host.root_of(CHAT_APP).unwrap();
    let channels = ada.read(&chat, "channels");
    let offer = "Help me set up Tilo";
    let starter = button_in(&mut open, offer);
    open.fire(&starter, "press").unwrap();
    open.poll_patches().unwrap();
    let input = key_of(&open, "ui.RichInput");
    let Some(Value::Rich(question)) = open.bound_value(&input) else {
        panic!("expected a draft");
    };
    assert!(question.written_text().contains("back up my identity"));
    assert!(!shown(&mut open).iter().any(|line| line.contains(offer)));

    assert_shows(&mut open, "Identity and devices");
    let edited = Value::Rich(RichValue::from_text("Only help me add my laptop"));
    open.edit(&input, &edited).unwrap();
    models(&ada, true);
    agents(&ada, true);
    open.poll_patches().unwrap();
    let input = key_of(&open, "ui.RichInput");
    assert_shows(&mut open, "Identity and devices");
    assert_eq!(open.bound_value(&input), Some(edited));
    assert!(!shown(&mut open).iter().any(|line| line.contains(offer)));

    open.edit(&input, &Value::Rich(RichValue::from_text("")))
        .unwrap();
    open.poll_patches().unwrap();
    let starter = button_in(&mut open, offer);
    open.fire(&starter, "press").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(open.bound_value(&input), Some(Value::Rich(question)));
    assert!(sent.calls().is_empty());
    assert_eq!(ada.read(&chat, "channels"), channels);
}

#[test]
fn setup_tracks_the_destination_without_adding_it_to_the_question() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let mut access: Json =
        serde_json::from_str(include_str!("fixtures/workspace-access.json")).unwrap();
    let publish = |value: &Json| reading(&ada, "workspace/access", "tilo.workspace#Access", value);
    publish(&access);
    let starter = button_in(&mut open, "Help me set up Tilo");
    open.fire(&starter, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "You share Harbour");
    let question = open.bound_value(&key_of(&open, "ui.RichInput"));
    let Some(Value::Rich(body)) = &question else {
        panic!("the guide offers a question");
    };
    assert!(!body.written_text().contains("Harbour"));

    access["governance"]["sole_member"] = json!(true);
    publish(&access);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "only member");

    // A lost reading can retain the previous snapshot. Stop claiming sole membership.
    access["known"] = json!(false);
    publish(&access);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Check who can see imported files");
    assert!(!shown(&mut open).iter().any(|text| text.contains("Harbour")));
    assert_eq!(open.bound_value(&key_of(&open, "ui.RichInput")), question);
    assert!(sent.calls().is_empty());
}

#[test]
fn setup_shows_pending_identity_records_locally_before_an_import() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let starter = button_in(&mut open, "Help me set up Tilo");
    open.fire(&starter, "press").unwrap();
    open.poll_patches().unwrap();
    let question = open.bound_value(&key_of(&open, "ui.RichInput"));
    let recent = "Review recent changes";
    assert!(!shown(&mut open).iter().any(|line| line.contains(recent)));

    let publish = |value: &Json| reading(&ada, "session:devices", "so.tilo.device#Devices", value);
    let mut devices = json!({
        "signed_in": true,
        "arriving": [{
            "device": "02".repeat(32), "label": "Ada’s desktop", "keys": true, "records": 3
        }]
    });
    publish(&devices);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "receive your keys");
    assert_shows(&mut open, recent);

    devices["arriving"][0]["keys"] = json!(false);
    publish(&devices);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "can’t open some of your records yet");
    assert_eq!(open.bound_value(&key_of(&open, "ui.RichInput")), question);
    assert!(sent.calls().is_empty());
    activate_row(&mut open, recent);
    assert!(
        sent.last_args("open-app")
            .contains(&("app".to_owned(), Value::text("so.tilo.activity")))
    );

    devices["signed_in"] = json!(false);
    publish(&devices);
    open.poll_patches().unwrap();
    for line in shown(&mut open) {
        assert!(!line.contains(recent) && !line.contains("your records yet"));
    }
    assert_eq!(sent.calls().len(), 1);
}

#[test]
fn setup_shortcuts_open_the_chosen_destination_without_a_model_or_a_send() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let place = tilo_app_id::assistant::SETUP_HELP
        .strip_prefix("show-")
        .unwrap();
    assert!(open.show_place(place).unwrap());
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Set up your workspace");
    let draft = Value::Rich(RichValue::from_text("Help me with my calendar"));
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &draft).unwrap();
    open.poll_patches().unwrap();
    assert!(sent.calls().is_empty());
    for (title, action, arg, destination) in [
        (
            "Identity and devices",
            "open-settings",
            "link",
            "settings://devices_sync",
        ),
        (
            "People and access",
            "open-settings",
            "link",
            "settings://workspace",
        ),
        ("Bring files over", "open-app", "app", "so.tilo.migrate"),
        (
            "Connect accounts",
            "open-settings",
            "link",
            "settings://accounts",
        ),
        ("Workspace backups", "open-app", "app", "so.tilo.backups"),
    ] {
        activate_row(&mut open, title);
        assert!(
            sent.last_args(action)
                .contains(&(arg.to_owned(), Value::text(destination)))
        );
    }
    assert_eq!(sent.calls().len(), 5);
    let close = button_in(&mut open, "Close guide");
    open.fire(&close, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "What would you like to do?");
    assert_eq!(
        open.bound_value(&key_of(&open, "ui.RichInput")),
        Some(draft)
    );
}

#[test]
fn setup_keeps_local_tools_and_the_unsent_draft_when_chat_is_unavailable() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let place = tilo_app_id::assistant::SETUP_HELP
        .strip_prefix("show-")
        .unwrap();
    let unavailable = json!({tilolang_runtime::store::UNREADABLE: "Service unavailable"});
    reading(&ada, "models", "tilo.models#ModelProviders", &unavailable);
    open.poll_patches().unwrap();
    assert!(open.show_place(place).unwrap());
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Couldn’t load models");
    activate_row(&mut open, "Workspace backups");
    assert!(
        sent.last_args("open-app")
            .contains(&("app".into(), Value::text("so.tilo.backups")))
    );

    models(&ada, true);
    open.poll_patches().unwrap();
    let draft = Value::Rich(RichValue::from_text("Help me move my files"));
    open.edit(&key_of(&open, "ui.RichInput"), &draft).unwrap();
    reading(
        &ada,
        "workspace:tilo.workspace.agent",
        "tilo.workspace#WorkspaceAgent",
        &unavailable,
    );
    open.poll_patches().unwrap();
    assert_shows(&mut open, "The workspace's agents could not be read");
    assert_shows(&mut open, "People and access");
    agents(&ada, false);
    open.poll_patches().unwrap();
    assert_eq!(
        open.bound_value(&key_of(&open, "ui.RichInput")),
        Some(draft)
    );
    assert_eq!(sent.calls().len(), 1);
}

#[test]
fn setup_opens_an_unsent_draft_even_when_a_skill_replaces_the_starter() {
    use tilo_app_id::assistant::{ROOT, SETUP_HELP};
    use tilolang_runtime::SourceWords;
    use tilolang_tilo::naming::resource_id;
    use tilolang_tilo::surface::package_surfaces;

    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let _ = ada.call(
        CHAT_APP,
        "new_skill",
        vec![
            Value::resource(&ada.root(CHAT_APP)),
            Value::text("Planning"),
        ],
    );
    // A closed app needs to advertise that this action opens a window.
    let root = ada.host.root_of(ASSISTANT_APP).unwrap();
    assert_eq!(resource_id(ASSISTANT_APP, &root.id_string()), ROOT);
    let pkg = ada.host.package(ASSISTANT_APP).unwrap();
    let surfaces = package_surfaces(&pkg.meta, &SourceWords);
    assert!(
        surfaces
            .iter()
            .any(|s| s.shows.iter().any(|a| a == SETUP_HELP))
    );

    let sent = provider_host(&ada);
    let chat = ada.host.root_of(CHAT_APP).unwrap();
    let before = ada.read(&chat, "channels");
    let mut open = window(&ada);
    let suggestion = "Use the Planning skill";
    assert_shows(&mut open, suggestion);
    let place = SETUP_HELP.strip_prefix("show-").unwrap();
    assert!(open.show_place(place).unwrap());
    open.poll_patches().unwrap();
    let input = key_of(&open, "ui.RichInput");
    let Some(Value::Rich(question)) = open.bound_value(&input) else {
        panic!("expected a setup question");
    };
    assert!(question.written_text().contains("add another device"));

    let edited = Value::Rich(RichValue::from_text("Just help me with backups"));
    open.edit(&input, &edited).unwrap();
    open.poll_patches().unwrap();
    assert!(open.show_place(place).unwrap());
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Set up your workspace");
    assert!(!shown(&mut open).iter().any(|s| s.contains(suggestion)));
    assert!(sent.calls().is_empty());
    activate_row(&mut open, "Connect accounts");
    assert!(
        sent.last_args("open-settings")
            .contains(&("link".to_owned(), Value::text("settings://accounts")))
    );
    let close = button_in(&mut open, "Close guide");
    open.fire(&close, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "What can I do for you?");
    assert_eq!(open.bound_value(&input), Some(edited));
    assert_eq!(sent.calls().len(), 1);
    assert_eq!(ada.read(&chat, "channels"), before);
}

#[test]
fn setup_in_an_existing_chat_keeps_the_draft_and_returns_to_history_after_send() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &Value::Rich(RichValue::from_text("First message")))
        .unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "First message");
    let direct = conversation(&ada);
    let before = ada.read(&direct, "messages");

    let setup = tilo_app_id::assistant::SETUP_HELP
        .strip_prefix("show-")
        .unwrap();
    assert!(open.show_place(setup).unwrap());
    open.poll_patches().unwrap();
    assert_shows(&mut open, "People and access");
    let draft = Value::Rich(RichValue::from_text("Help me connect my laptop"));
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &draft).unwrap();
    open.poll_patches().unwrap();
    assert!(open.show_place(setup).unwrap());
    open.poll_patches().unwrap();
    assert_eq!(open.bound_value(&input), Some(draft));
    assert_eq!(ada.read(&direct, "messages"), before);

    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "First message");
    assert_shows(&mut open, "Help me connect my laptop");
    assert!(!shown(&mut open).iter().any(|s| s == "Close guide"));
}

#[test]
fn leaving_model_setup_keeps_the_first_question_in_the_same_composer() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    let input = key_of(&open, "ui.RichInput");
    let question = "Which meetings moved this week?";
    open.edit(&input, &Value::Rich(RichValue::from_text(question)))
        .unwrap();
    open.poll_patches().unwrap();
    for exit in ["act_secondary", "dismiss"] {
        let choose = button_in(&mut open, "Choose a model");
        open.fire(&choose, "press").unwrap();
        open.poll_patches().unwrap();
        activate_row(&mut open, "Claude");
        let key = key_of(&open, "ui.TextInput");
        assert_eq!(open.bound_value(&key), Some(Value::text("")));
        open.edit(&key, &Value::text("discarded")).unwrap();
        open.poll_patches().unwrap();
        let dialog = key_of(&open, "ui.ModalDialog");
        open.fire(&dialog, exit).unwrap();
        open.poll_patches().unwrap();
        assert!(open.tree().first_of_kind("ui.ModalDialog").is_none());
        assert_eq!(key_of(&open, "ui.RichInput"), input);
        assert!(
            matches!(open.bound_value(&input), Some(Value::Rich(r)) if r.written_text() == question)
        );
        assert!(sent.calls().is_empty());
    }
}

#[test]
fn choosing_an_api_key_adds_the_matching_provider_only_on_submit() {
    for (title, preset) in [("Claude", "anthropic"), ("Gemini", "gemini")] {
        let ada = workspace(Arc::new(AtomicBool::new(false)));
        models(&ada, false);
        agents(&ada, false);
        let mut open = window(&ada);
        let sent = provider_host(&ada);
        let choose = button_in(&mut open, "Choose a model");
        open.fire(&choose, "press").unwrap();
        open.poll_patches().unwrap();
        activate_row(&mut open, title);
        submit_provider(&mut open, &sent, title == "Claude");
        assert!(
            sent.last_args("add-preset")
                .contains(&("preset".to_owned(), Value::text(preset)))
        );
    }
}

#[test]
fn going_back_preserves_a_connection_and_clears_the_secret_before_switching() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    agents(&ada, false);
    reading(
        &ada,
        "models",
        "tilo.models#ModelProviders",
        &json!({
            "providers": [{"id": "kept", "name": "Workspace model", "protocol": "anthropic", "icon": "claude",
            "endpoint": "https://api.anthropic.com", "configured": false, "enabled": true, "models": []}],
            "defaultProvider": null, "assignments": [], "presets": [], "local": null
        }),
    );
    let mut open = window(&ada);
    let sent = provider_host(&ada);
    assert_shows(&mut open, "https://api.anthropic.com");
    assert!(
        open.tree()
            .of_kind("ui.Icon")
            .into_iter()
            .any(|node| { node.props.get("icon") == Some(&Value::text("claude")) })
    );
    let input = key_of(&open, "ui.TextInput");
    open.edit(&input, &Value::text("discarded")).unwrap();
    open.poll_patches().unwrap();
    let back = button_in(&mut open, "Choose another way");
    open.fire(&back, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Workspace model");
    assert!(open.tree().of_kind("ui.ListRow").into_iter().any(|node| {
        node.props.get("title") == Some(&Value::text("Workspace model"))
            && node.props.get("icon") == Some(&Value::text("claude"))
    }));
    activate_row(&mut open, "Gemini");
    submit_provider(&mut open, &sent, true);
}

#[test]
fn a_refused_provider_never_receives_the_key_and_a_retry_can_connect() {
    use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
    struct Refuse {
        sent: Sent,
    }
    impl Invoker for Refuse {
        fn invoke(&self, invocation: &Invocation) -> Invoked {
            self.sent.0.borrow_mut().push(invocation.clone());
            Invoked::Refused("Not permitted".into())
        }
    }
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let choose = button_in(&mut open, "Choose a model");
    open.fire(&choose, "press").unwrap();
    open.poll_patches().unwrap();
    activate_row(&mut open, "Claude");
    let sent = Sent::new();
    ada.host
        .runtime()
        .set_foreign_invoker(Refuse { sent: sent.clone() });
    let input = key_of(&open, "ui.TextInput");
    open.edit(&input, &Value::text("sample")).unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(sent.calls().len(), 1);
    assert_eq!(sent.called().1, "add-preset");
    let retry = provider_host(&ada);
    let save = button_in(&mut open, "Use this key");
    open.fire(&save, "press").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(retry.called().1, "set-key");
}

/// The providers a person may add reach a window already asking for a model, as the host
/// publishes the workspace's reading after it.
#[test]
fn a_reading_that_arrives_later_offers_the_providers_it_names() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    let choose = button_in(&mut open, "Choose a model");
    open.fire(&choose, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "ChatGPT");
    models_with_presets(&ada);
    open.poll_patches().expect("the reading reaches the window");
    assert_shows(&mut open, "Other provider or API key");
    assert_shows(&mut open, "OpenAI");

    let sent = provider_host(&ada);
    let openai_key = open
        .tree()
        .of_kind("ui.MenuItem")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text("OpenAI")))
        .unwrap_or_else(|| panic!("expected selectable OpenAI preset:\n{}", drawn(open.tree())))
        .key
        .clone();
    open.fire(&openai_key, "choose")
        .expect("OpenAI preset is selectable");
    open.poll_patches().expect("choosing preset settles");
    submit_provider(&mut open, &sent, false);
    let added = sent.last_args("add-preset");
    assert!(
        added
            .iter()
            .any(|(key, value)| key == "preset" && *value == Value::text("openai")),
        "choosing OpenAI adds the openai preset: {added:?}"
    );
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

/// Packages loaded into the Assistant test workspace.
fn assistant_packages() -> Vec<(&'static str, &'static str)> {
    let mut packages = crate::fixtures::TASKS_SET.to_vec();
    packages.insert(0, CHAT);
    packages.push(ASSISTANT);
    packages.push((
        include_str!("../../../../apps/tl/views/app.tl"),
        include_str!("../../../../apps/tl/views/app.ids"),
    ));
    packages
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
    let packages = assistant_packages();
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
    for app in ["tilo.workspace", "tilo.models", "tilo.invocations"] {
        let meta = metas
            .iter()
            .find(|meta| meta.app == app)
            .unwrap_or_else(|| panic!("the platform's {app}"))
            .clone();
        let _ = ada.host.runtime().load_foreign(meta);
    }
    let _ = ada.host.runtime().load_foreign(tilolang::actions_meta());
    reading(
        &ada,
        "session:apps",
        "so.tilo.device#Apps",
        &json!({"installed": [{"key": "so.tilo.tasks", "name": "Tasks", "icon": "list-todo", "category": "work", "pending": ""}]}),
    );
    ada
}

fn window_view(ada: &Replica) -> String {
    ada.host
        .package(ASSISTANT_APP)
        .expect("Assistant runs here")
        .meta
        .views
        .iter()
        .find(|view| view.name == "window")
        .expect("the window view")
        .id
        .clone()
}

/// The Assistant window, opened on its root.
fn window(ada: &Replica) -> ViewInstance {
    let all = ada.host.root_of(ASSISTANT_APP).expect("the app's root");
    let view = window_view(ada);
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
            [
                "value",
                "title",
                "secondary",
                "label",
                "message",
                "text",
                "action",
            ]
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
fn a_workspace_skill_prepares_an_editable_question_in_the_selected_chat() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let _ = ada.call(
        CHAT_APP,
        "new_skill",
        vec![
            Value::resource(&ada.root(CHAT_APP)),
            Value::text("Release Notes"),
        ],
    );
    let mut open = window(&ada);
    let prompt = "Use the Release Notes skill";
    let start = button_in(&mut open, prompt);
    open.fire(&start, "press").unwrap();
    open.poll_patches().unwrap();
    let main = key_of(&open, "ui.RichInput");
    assert_eq!(
        open.bound_value(&main),
        Some(Value::Rich(RichValue::from_text(prompt)))
    );
    let original = "Keep my main draft";
    open.edit(&main, &Value::Rich(RichValue::from_text(original)))
        .unwrap();
    open.poll_patches().unwrap();
    assert!(!shown(&mut open).iter().any(|s| s == "Help me set up Tilo"));
    select(&mut open, "New chat");
    let start = button_in(&mut open, prompt);
    assert!(
        !shown(&mut open)
            .iter()
            .any(|s| s == "Write a note with my ideas for this week")
    );
    open.fire(&start, "press").unwrap();
    open.poll_patches().unwrap();
    let Value::List(threads) = ada.read(&conversation(&ada), "threads") else {
        panic!("the assistant has a thread list");
    };
    let thread = target(threads.first().unwrap());
    assert!(matches!(ada.read(&thread, "messages"), Value::List(messages) if messages.is_empty()));
    let input = key_of(&open, "ui.RichInput");
    assert_eq!(
        open.bound_value(&input),
        Some(Value::Rich(RichValue::from_text(prompt)))
    );
    let edited = "Use the Release Notes skill for June";
    open.edit(&input, &Value::Rich(RichValue::from_text(edited)))
        .unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(ada.read(&thread, "name"), Value::text(edited));
    assert!(matches!(ada.read(&thread, "messages"), Value::List(messages) if messages.len() == 1));
    assert_shows(&mut open, "Waiting for a reply");
    assert!(
        !shown(&mut open)
            .iter()
            .any(|text| text.starts_with("Thinking"))
    );
    select(&mut open, "Main chat");
    let main = key_of(&open, "ui.RichInput");
    assert_eq!(
        open.bound_value(&main),
        Some(Value::Rich(RichValue::from_text(original)))
    );
}

#[test]
fn an_agent_missing_from_membership_is_not_an_invitation_to_create_another() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    assert_shows(&mut open, "What can I do for you?");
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
fn the_setup_checklist_is_opt_in_and_stays_dismissed_after_completion() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Assigned work");
    let tasks = ada.host.root_of("so.tilo.tasks").unwrap();
    assert_eq!(ada.read(&tasks, "items"), Value::List(vec![]));
    let plan = shown(&mut open)
        .into_iter()
        .find(|line| line.starts_with("Draft a Tilo setup checklist"))
        .unwrap();
    let offer = key_of(&open, "ui.EmptyState");
    open.fire(&offer, "act").unwrap();
    open.poll_patches().unwrap();
    let Value::List(items) = ada.read(&tasks, "items") else {
        panic!("task list")
    };
    assert_eq!(items.len(), 1);
    let task = target(&items[0]);
    assert_eq!(ada.read(&task, "title"), Value::text(plan));
    assert_eq!(
        ada.read(&task, "assignee"),
        Value::some(Value::Actor(assistant()))
    );
    ada.call("so.tilo.tasks", "check", items);
    ada.commit();
    let mut reopened = window(&ada);
    select(&mut reopened, "Assigned work");
    assert_shows(&mut reopened, "No open tasks");
}

#[test]
fn assignments_are_independent_tasks_and_follow_changes_outside_assistant() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Assigned work");
    assert_shows(&mut open, "Draft a Tilo setup checklist");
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
    select(&mut open, "Main chat");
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
    select(&mut open, "Assigned work");
    let input = key_of(&open, "ui.TextInput");
    open.fire_with(&input, "submit", Some(&Value::text("Read the proposal")))
        .unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Read the proposal");
    select(&mut open, "Main chat");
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

/// The turn publishes one result, then a step reports it and another.
fn open_second_result(ada: &Replica, open: &mut ViewInstance) {
    let runtime = ada.host.runtime();
    let first = "tl:so.tilo.tasks:root-tasks/bread";
    let Value::List(conversation) = ada.read(&conversation(ada), "messages") else {
        panic!("the conversation lists its messages")
    };
    let address = |m| format!("tl:{CHAT_APP}:{}", target(m).id_string());
    let prompt = address(conversation.first().expect("the prompt"));
    let reply = address(conversation.last().expect("the reply"));
    runtime.set_invoked(
        "turn-1",
        Some(&Invoked {
            // The broker counts revealed addresses even for a read.
            changes: 1,
            made: vec![first.to_owned()],
            ..invoked(
                "turn-1",
                "ended",
                "agents.agent:assistant#answer",
                "",
                &["step-1"],
            )
        }),
    );
    open.poll_patches().expect("the turn reaches the window");
    runtime.set_invoked(
        "step-1",
        Some(&Invoked {
            made: vec![first.to_owned(), MILK.to_owned(), prompt.clone(), reply],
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
    assert_shows(open, "I added the task.");
    assert_shows(open, "Added Buy milk");
    assert!(
        !shown(open)
            .iter()
            .any(|text| text == "Workspace updated" || text.contains("workspace change"))
    );
    // The first result was reported twice. Both addresses must be reachable
    // from the reply even before the Tasks reading arrives.
    let messages = rows(open);
    let results: Vec<_> = messages
        .iter()
        .flat_map(|tree| tree.of_kind("ui.DragSource"))
        .collect();
    assert_eq!(results.len(), 3, "the reply never links to itself");
    for (label, address) in [
        ("Tasks 1", first),
        ("Tasks 2", MILK),
        ("Plan my week", &prompt),
    ] {
        assert!(
            results.iter().any(|row| {
                row.props.get("title") == Some(&Value::text(label))
                    && row.props.get("resource") == Some(&Value::text(address))
                    && row.props.get("opens_resource") == Some(&Value::Bool(true))
            }),
            "missing draggable result {label}"
        );
    }
    let milk = results
        .iter()
        .find(|row| row.props.get("title") == Some(&Value::text("Tasks 2")))
        .expect("the additional result from the step");
    open.fire(&milk.key, "activate")
        .expect("open the second result");
    open.poll_patches().expect("the press runs");
}

#[test]
fn setup_refusal_stays_in_the_requesting_window_and_can_be_retried() {
    use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};

    struct Refuse;
    impl Invoker for Refuse {
        fn invoke(&self, _: &Invocation) -> Invoked {
            Invoked::Refused("Ask a workspace owner".into())
        }
    }

    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, false);
    let mut open = window(&ada);
    ada.host.runtime().set_foreign_invoker(Refuse);
    let start = button_in(&mut open, "Start chat");
    open.fire(&start, "press").expect("request setup");
    open.poll_patches().expect("show the refusal");
    let refusal = "You couldn’t start a chat. Check your workspace permissions.";
    assert_shows(&mut open, refusal);
    let root = ada.host.root_of(ASSISTANT_APP).expect("Assistant root");
    let mut other = ada
        .host
        .runtime()
        .open_window(
            ada.host.viewer(),
            "other",
            &window_view(&ada),
            vec![Value::resource(&root)],
        )
        .expect("another window on the same resource");
    assert_shows(&mut other, "Start chat");
    assert!(!shown(&mut other).iter().any(|text| text == refusal));

    let sent = Sent::new();
    ada.host.runtime().set_foreign_invoker(sent.clone());
    open.fire(&start, "press").expect("retry setup");
    open.poll_patches().expect("clear the refusal");
    assert_eq!(sent.called().1, "create-agent");
    assert_shows(&mut open, "Start chat");
}

#[test]
fn the_assistant_asks_for_a_model_makes_itself_and_shows_what_its_answer_did() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, false);
    agents(&ada, false);
    let mut open = window(&ada);
    assert_shows(&mut open, "Choose a model");

    // A model set up in Settings: the window offers to make the assistant, and makes nothing
    // until the person presses for it.
    models(&ada, true);
    open.poll_patches().expect("the model reaches the window");
    assert_shows(&mut open, "Start chat");
    let sent = Sent::new();
    ada.host.runtime().set_foreign_invoker(sent.clone());
    let model = button_in(&mut open, "fake-model");
    open.fire(&model, "press").unwrap();
    assert!(
        sent.last_args("open-settings")
            .contains(&("link".to_owned(), Value::text("settings://agent_models")))
    );
    assert_eq!(sent.calls().len(), 1);
    let set_up = button_in(&mut open, "Start chat");
    open.fire(&set_up, "press").expect("the person presses");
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
    select(&mut open, "Main chat");
    assert_shows(&mut open, "What can I do for you?");
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &Value::Rich(RichValue::from_text("Plan my week")))
        .expect("the composer takes the words");
    open.poll_patches().expect("the words stand");
    open.fire(&input, "submit").expect("Enter sends");
    open.poll_patches().expect("the message is sent");
    assert_shows(&mut open, "Plan my week");
    assert_shows(&mut open, "Waiting for a reply");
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
    open_second_result(&ada, &mut open);
    let opened = sent.last_args("open");
    assert!(
        opened.iter().any(|(key, value)| key == "resource"
            && matches!(value, Value::Ref(r) if r.target.id_string() == MILK)),
        "the result opens the task the step made: {opened:?} of {:?}",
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
/// sidebar (Assistant, Sub-agents, Skills, Supervision), and calling `ask` or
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

    // Now set up the assistant and verify the clean sidebar renders (Chats, Assigned work,
    // Manage: Models & keys, Skills, Supervision — without a top-level "Start a sub-agent" item).
    agents(&ada, true);
    let mut open = window(&ada);
    assert_shows(&mut open, "Main chat");
    assert_shows(&mut open, "Assigned work");
    assert_shows(&mut open, "Models & keys");
    assert_shows(&mut open, "Skills");
    assert_shows(&mut open, "Supervision");
    assert!(
        open.tree()
            .of_kind("ui.NavItem")
            .iter()
            .all(|item| item.props.get("key") != Some(&Value::text("/start-sub-agent"))),
        "starting a job is a command, not a sidebar destination"
    );
    let command = open
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|button| button.props.get("label") == Some(&Value::text("Start a sub-agent")))
        .expect("start a job from the menu");
    assert_eq!(command.props.get("in_menu"), Some(&Value::Bool(true)));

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
fn a_blank_job_is_explained_on_the_field_until_the_description_is_valid() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Sub-agents");
    let empty = key_of(&open, "ui.EmptyState");
    open.fire(&empty, "act").unwrap();
    open.poll_patches().unwrap();
    let field = key_of(&open, "ui.TextInput");
    let submit = open
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .find(|button| button.props.get("label") == Some(&Value::text("Start")))
        .expect("the job can be submitted")
        .key
        .clone();
    open.fire(&submit, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Say what the job is first");
    for (text, invalid) in [("   ", true), ("Draft a release summary", false)] {
        open.edit(&field, &Value::text(text)).unwrap();
        open.poll_patches().unwrap();
        let input = open.tree().first_of_kind("ui.TextInput").unwrap();
        assert_eq!(input.key, field);
        assert_eq!(input.props.get("invalid"), Some(&Value::Bool(invalid)));
        let expected = if invalid {
            "Say what the job is first"
        } else {
            ""
        };
        assert_eq!(input.props.get("message"), Some(&Value::text(expected)));
    }
}

#[test]
fn separate_chats_keep_their_messages_in_their_own_threads() {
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

    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);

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
    // The first thread auto-titled from its first prompt in the sidebar, while its draft and
    // messages stay isolated from the newly opened chat.
    let input = key_of(&open, "ui.RichInput");
    assert!(
        matches!(open.bound_value(&input), Some(Value::Rich(r)) if r.is_empty()),
        "the first chat's unsent draft must not leak into a new chat"
    );
    assert!(
        open.tree().of_kind("ui.ListItem").is_empty(),
        "the newly opened chat has no messages from the first chat"
    );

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
    let input = key_of(&open, "ui.RichInput");
    assert!(
        matches!(open.bound_value(&input), Some(Value::Rich(r)) if r.written_text() == "First chat draft"),
        "returning to the first chat restores its unsent message"
    );
    let first_messages: Vec<String> = open
        .tree()
        .of_kind("ui.ListItem")
        .into_iter()
        .flat_map(nodes)
        .filter_map(|n| match n.props.get("value") {
            Some(Value::Rich(r)) => Some(r.written_text()),
            Some(Value::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert!(
        first_messages
            .iter()
            .all(|word| !word.contains("Second chat")),
        "the first chat's messages must stay isolated from the second chat: {first_messages:?}"
    );
    select(&mut open, "/chat");
    assert_shows(&mut open, "What can I do for you?");
}

#[test]
fn a_thread_accepts_a_queued_file_alone_but_never_an_empty_message() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);
    let root = Value::resource(&ada.root(ASSISTANT_APP));
    let thread = ada.call(
        ASSISTANT_APP,
        "new_chat",
        vec![root.clone(), Value::text("Review")],
    );
    let ask = || {
        invoke_as_ada(
            &ada,
            ASSISTANT_APP,
            "ask_in_thread",
            vec![
                root.clone(),
                thread.clone(),
                Value::Rich(RichValue::from_text("")),
            ],
        )
    };
    assert!(format!("{:?}", ask()).contains("Type a message first"));
    let file = Value::file(tilolang_runtime::blob::FileValue::new(
        "review.pdf",
        "application/pdf",
        1200,
        "ab".repeat(32),
    ));
    let other = Value::file(tilolang_runtime::blob::FileValue::new(
        "additional-notes.txt",
        "text/plain",
        720,
        "cd".repeat(32),
    ));
    ada.call(
        CHAT_APP,
        "attach_to",
        vec![
            Value::resource(&ada.root(CHAT_APP)),
            thread.clone(),
            Value::List(vec![file, other]),
        ],
    );
    let mut open = window(&ada);
    select(&mut open, "Review");
    let remove = open
        .tree()
        .of_kind("ui.Chip")
        .into_iter()
        .find(|chip| chip.props.get("label") == Some(&Value::text("additional-notes.txt")))
        .expect("a queued file can be removed from the composer")
        .key
        .clone();
    open.fire(&remove, "remove").unwrap();
    open.poll_patches().unwrap();
    assert!(!shown(&mut open).contains(&"additional-notes.txt".to_owned()));
    assert_shows(&mut open, "review.pdf");
    assert!(matches!(ask(), Ok(InvokeOutcome::Done(_))));
    assert!(
        format!("{:?}", ask()).contains("Type a message first"),
        "send consumes the queued file"
    );
    assert!(matches!(ada.read(&target(&thread), "messages"), Value::List(rows) if rows.len() == 1));
}

#[test]
fn a_live_reply_stays_with_its_prompt_only_in_the_window_that_showed_it() {
    fn send(view: &mut ViewInstance, words: &str) {
        let input = key_of(view, "ui.RichInput");
        view.edit(&input, &Value::Rich(RichValue::from_text(words)))
            .unwrap();
        view.poll_patches().unwrap();
        view.fire(&input, "submit").unwrap();
        view.poll_patches().unwrap();
    }

    fn boundary(view: &ViewInstance) -> Option<String> {
        let list = view.tree().first_of_kind("ui.VirtualList").unwrap();
        list.props
            .get("unseen_from")
            .map(|value| target(value).id_string())
    }

    for (visible, lazy) in [(false, true), (true, true), (true, false)] {
        let answering = Arc::new(AtomicBool::new(false));
        let ada = workspace(answering.clone());
        models(&ada, true);
        agents(&ada, true);
        let mut open = window(&ada);
        select(&mut open, "Main chat");
        send(&mut open, "When does the meeting start?");
        ada.commit();
        let direct = conversation(&ada);
        let Value::List(messages) = ada.read(&direct, "messages") else {
            panic!("missing prompt")
        };
        let prompt = messages.last().unwrap();
        answering.store(true, Ordering::Relaxed);
        let answer = ada.call_as(
            &assistant(),
            CHAT_APP,
            "send",
            vec![
                Value::resource(&direct),
                Value::Rich(RichValue::from_text("At")),
                Value::some(prompt.clone()),
                Value::List(Vec::new()),
                Value::text("meeting"),
            ],
        );
        ada.commit();
        ada.call_as(
            &assistant(),
            CHAT_APP,
            "edit",
            vec![
                answer.clone(),
                Value::Rich(RichValue::from_text("At noon.")),
                Value::text("meeting"),
                Value::text(""),
            ],
        );
        answering.store(false, Ordering::Relaxed);
        ada.commit();
        open.poll_patches().unwrap();
        assert_shows(&mut open, "At noon.");
        assert!(
            rows(&mut open)
                .iter()
                .all(|row| row.first_of_kind("ui.ChangeMark").is_none()),
            "the first presentation of a live reply already shows the author"
        );
        let reply = target(&answer).id_string();
        let earlier = target(prompt).id_string();
        let transcript = key_of(&open, "ui.VirtualList");
        let last = if lazy {
            open.row_key(&transcript, usize::from(visible)).unwrap()
        } else {
            reply.clone()
        };
        open.fire_with(
            &transcript,
            "in_view",
            Some(&Value::List(vec![Value::text(&earlier), Value::text(last)])),
        )
        .unwrap();
        open.poll_patches().unwrap();
        send(&mut open, "Who is coming?");
        assert_eq!(boundary(&open), (!visible).then_some(reply.clone()));

        let root = ada.host.root_of(ASSISTANT_APP).expect("Assistant root");
        let mut other = ada
            .host
            .runtime()
            .open_window(
                ada.host.viewer(),
                "other",
                &window_view(&ada),
                vec![Value::resource(&root)],
            )
            .expect("another window on the same resource");
        assert_shows(&mut other, "At noon.");
        assert_eq!(boundary(&other), Some(reply));
    }
}

/// A reply may stream text without ever calling a tool. Its Stop button
/// must remain usable while writing the next question.
#[test]
fn drafting_during_a_stream_keeps_one_stop_and_the_next_message() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Main chat");
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &Value::Rich(RichValue::from_text("Plan tomorrow")))
        .unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();
    answer(&ada, &answering, "Tomorrow starts with", "stream");
    let runtime = ada.host.runtime();
    let update = |state| {
        runtime.set_invoked(
            "stream",
            Some(&invoked(
                "stream",
                state,
                "agents.agent:assistant#answer",
                "",
                &[],
            )),
        );
    };
    update("running");
    open.poll_patches().unwrap();
    let stops = |view: &mut ViewInstance| {
        drawn_all(view)
            .iter()
            .flat_map(nodes)
            .filter(|button| button.kind == "ui.Button")
            // The test host returns the shared composer's phrase key.
            // An inline tool control uses the app's translated label.
            .filter(|button| {
                matches!(button.props.get("label"), Some(Value::Text(label))
                    if matches!(label.as_str(), "tilolang-stop" | "Stop"))
            })
            .map(|button| button.key.clone())
            .collect::<Vec<_>>()
    };
    let before = stops(&mut open);
    assert_eq!(before.len(), 1);
    let next = "Leave the afternoon free";
    open.edit(&input, &Value::Rich(RichValue::from_text(next)))
        .unwrap();
    open.poll_patches().unwrap();
    assert_eq!(stops(&mut open), before);
    let send = button_in(&mut open, "Send");
    update("cancelled");
    open.poll_patches().unwrap();
    assert!(stops(&mut open).is_empty());
    // Submit the untouched draft with the same button after the stream ends.
    open.fire(&send, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, next);
}

/// Finished steps stay inspectable without pushing the live action out of the reply.
#[test]
fn rich_turn_trace_shows_plan_progress_action_details_output_and_undo() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Main chat");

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
    publish_task_steps(&ada);
    open.poll_patches().expect("rich turn reaches window");
    let trees = drawn_all(&mut open);
    let history = trees
        .iter()
        .flat_map(|tree| tree.of_kind("ui.DisclosureRow"))
        .find(|row| row.props.get("title") == Some(&Value::text("Completed 1 of 2 steps")))
        .expect("the progress summary opens the completed steps");
    assert_ne!(history.props.get("expanded"), Some(&Value::Bool(true)));
    let details = crate::fixtures::text_words(history);
    assert!(details.iter().any(|text| text == "Created task #42"));
    assert!(!details.iter().any(|text| text == "Updating weekly note"));
    assert!(
        drawn_all(&mut open)
            .iter()
            .flat_map(crate::fixtures::text_words)
            .any(|text| text == "Updating weekly note"),
        "the running action needs visible text alongside its spinner"
    );
    assert_shows(&mut open, "so.tilo.tasks#new_task");
    assert_shows(&mut open, "240 ms");
    assert_shows(&mut open, "Created task #42");
    assert_shows(&mut open, "2 workspace changes");
    assert!(
        !shown(&mut open)
            .iter()
            .any(|text| text == "Created Buy milk")
    );
    assert_shows(&mut open, "Undo");
    assert_shows(&mut open, "Stop");

    assert_failed_step(&ada, &mut open);
    let final_trees = drawn_all(&mut open);
    let same_history = final_trees
        .iter()
        .flat_map(|tree| tree.of_kind("ui.DisclosureRow"))
        .find(|row| row.key == history.key)
        .expect("the open step history survives the end of the turn");
    assert!(
        crate::fixtures::text_words(same_history)
            .iter()
            .any(|text| text == "Created task #42")
    );
}

/// One completed task creation and a second edit still in progress.
fn publish_task_steps(ada: &Replica) {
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
            summary: "Created Buy milk".to_owned(),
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
}

/// A turn can propagate the same failure as the step that stopped it.
fn assert_failed_step(ada: &Replica, open: &mut ViewInstance) {
    let runtime = ada.host.runtime();
    let failure = "The weekly note was moved.";
    runtime.set_invoked(
        "step-b",
        Some(&Invoked {
            failure: failure.to_owned(),
            ..invoked(
                "step-b",
                "failed",
                "so.tilo.notes#append",
                "Update weekly note",
                &[],
            )
        }),
    );
    runtime.set_invoked(
        "turn-rich",
        Some(&Invoked {
            failure: failure.to_owned(),
            ..invoked(
                "turn-rich",
                "failed",
                "agents.agent:assistant#answer",
                "",
                &["step-a", "step-b"],
            )
        }),
    );
    open.poll_patches()
        .expect("the failure reaches the conversation");
    // Once only one edit stands, the reply identifies what Undo affects.
    assert_shows(open, "Created Buy milk");
    assert!(rows(open).iter().any(|row| {
        row.of_kind("ui.ListRow")
            .iter()
            .any(|item| item.props.get("title") == Some(&Value::text("Added Buy milk")))
    }));
    assert_shows(open, "Try again");
    assert!(
        !shown(open).iter().any(|text| text == "Retry"),
        "a failed step already has a retry action in the reply"
    );
    let messages = rows(open);
    let reply = messages.last().expect("the answer with the failed step");
    let words = crate::fixtures::text_words(reply);
    assert_eq!(
        words.iter().filter(|s| *s == failure).count(),
        1,
        "{words:?}"
    );
}

/// Helper to invoke a named action on `app` as Ada and return the raw `Result`.
#[allow(
    clippy::panic_in_result_fn,
    reason = "test helper asserts the package and action exist before returning the action outcome"
)]
fn invoke_as_ada(
    ada: &Replica,
    app: &str,
    action_name: &str,
    args: Vec<Value>,
) -> Result<InvokeOutcome, tilolang_runtime::RuntimeError> {
    let action_id = ada
        .host
        .package(app)
        .unwrap_or_else(|| panic!("{app} runs here"))
        .meta
        .actions
        .iter()
        .find(|action| action.name == action_name)
        .unwrap_or_else(|| panic!("{app}#{action_name}"))
        .id
        .clone();
    ada.host.runtime().invoke_action(
        &Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        (action_id.as_str(), args),
    )
}

/// `ask_in_thread` and `archive_chat` refuse any `chat.Thread` that does not belong to the
/// invoker's direct conversation with their live authorized assistant.
#[test]
fn ask_in_thread_and_archive_chat_refuse_wrong_thread() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);

    let chat_root = ada.root(CHAT_APP);
    let channel = ada.call(
        CHAT_APP,
        "new_channel",
        vec![Value::resource(&chat_root), Value::text("general")],
    );
    let msg = ada.call(
        CHAT_APP,
        "send",
        vec![
            channel.clone(),
            Value::Rich(RichValue::from_text("Topic starter")),
        ],
    );
    let foreign_thread = ada.call(
        CHAT_APP,
        "start_thread",
        vec![channel, msg, Value::text("General thread")],
    );
    let foreign_ref = target(&foreign_thread);
    let assistant_root = ada.root(ASSISTANT_APP);

    let denied_ask = invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "ask_in_thread",
        vec![
            Value::resource(&assistant_root),
            foreign_thread.clone(),
            Value::Rich(RichValue::from_text("Sneak into general")),
        ],
    );
    assert!(
        format!("{denied_ask:?}").contains("doesn't belong to your assistant conversation"),
        "wrong-thread ask_in_thread must be refused: {denied_ask:?}"
    );
    assert_eq!(
        ada.read(&foreign_ref, "messages"),
        Value::List(vec![]),
        "no message may be written into the foreign thread"
    );

    let denied_archive = invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "archive_chat",
        vec![Value::resource(&assistant_root), foreign_thread],
    );
    assert!(
        format!("{denied_archive:?}").contains("doesn't belong to your assistant conversation"),
        "wrong-thread archive_chat must be refused: {denied_archive:?}"
    );
    assert_eq!(
        ada.read(&foreign_ref, "archived"),
        Value::Bool(false),
        "foreign thread must remain unarchived"
    );
}

/// Revoking the assistant's live workspace membership causes `ask`, `ask_in_thread`, and
/// `archive_chat` to refuse cleanly even for an existing assistant thread.
#[test]
fn ask_and_thread_actions_refuse_when_assistant_membership_is_revoked() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    agents(&ada, true);

    let assistant_root = ada.root(ASSISTANT_APP);
    let own_thread = ada.call(
        ASSISTANT_APP,
        "new_chat",
        vec![Value::resource(&assistant_root), Value::text("Planning")],
    );
    let own_ref = target(&own_thread);

    // Revoke assistant membership from policy while roster reading still lists it.
    let mut members = ada.host.runtime().member_policy();
    members.retain(|member| member.who() != assistant());
    ada.host.take_member_policy(members, None);

    let denied_ask = invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "ask",
        vec![
            Value::resource(&assistant_root),
            Value::Rich(RichValue::from_text("Still there?")),
        ],
    );
    assert!(
        format!("{denied_ask:?}").contains("Your assistant is unavailable"),
        "ask must refuse when assistant membership is revoked: {denied_ask:?}"
    );

    let denied_thread = invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "ask_in_thread",
        vec![
            Value::resource(&assistant_root),
            own_thread.clone(),
            Value::Rich(RichValue::from_text("Still there in thread?")),
        ],
    );
    assert!(
        format!("{denied_thread:?}").contains("Your assistant is unavailable"),
        "ask_in_thread must refuse when assistant membership is revoked: {denied_thread:?}"
    );
    assert_eq!(
        ada.read(&own_ref, "messages"),
        Value::List(vec![]),
        "no message may be written after membership revocation"
    );

    let denied_archive = invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "archive_chat",
        vec![Value::resource(&assistant_root), own_thread],
    );
    assert!(
        format!("{denied_archive:?}").contains("Your assistant is unavailable"),
        "archive_chat must refuse when assistant membership is revoked: {denied_archive:?}"
    );
    assert_eq!(
        ada.read(&own_ref, "archived"),
        Value::Bool(false),
        "thread must remain unarchived after membership revocation"
    );
}

type OpenedLog = Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;

/// Bridges `tilo.actions#call` for `so.tilo.lang.views/views#add` and
/// `so.tilo.session/shell#open` so tests exercise the real Save / Edit / Open beside buttons in
/// `apps/tl/chat/app.tl`, including permission denials, reuse without duplicates, and exact
/// target navigation.
struct ViewActionBridge {
    host: tilolang_tilo::host::Host,
    callees: tilolang_tilo::call::Callees,
    deny_save: Arc<AtomicBool>,
    save_calls: Arc<std::sync::atomic::AtomicUsize>,
    opened: OpenedLog,
}

impl tilolang_runtime::delegate::Invoker for ViewActionBridge {
    #[allow(
        clippy::too_many_lines,
        reason = "test foreign invoker bridge routing views#add and shell#open"
    )]
    fn invoke(
        &self,
        invocation: &tilolang_runtime::delegate::Invocation,
    ) -> tilolang_runtime::delegate::Invoked {
        use tilolang_runtime::delegate::{Invocation, Invoked as DelegateInvoked};
        use tilolang_tilo::task::Answered;
        let Invocation::Action {
            app, name, args, ..
        } = invocation
        else {
            return DelegateInvoked::Refused("unexpected non-action invocation".to_owned());
        };
        if app.as_str() != tilolang::ACTIONS_APP || name != "call" {
            return DelegateInvoked::Refused(format!("unexpected foreign action {app}#{name}"));
        }
        let address = args
            .iter()
            .find_map(|(k, v)| match (k.as_str(), v) {
                ("address", Value::Text(text)) => Some(text.as_str()),
                _ => None,
            })
            .unwrap_or_default();
        let arguments = args
            .iter()
            .find_map(|(k, v)| match (k.as_str(), v) {
                ("arguments", Value::Json(doc)) => Some(doc.as_ref()),
                _ => None,
            })
            .cloned()
            .unwrap_or(Json::Null);

        match address {
            "so.tilo.lang.views/views#add" => {
                self.save_calls.fetch_add(1, Ordering::Relaxed);
                if self.deny_save.load(Ordering::Relaxed) {
                    return self.callees.answered(
                        invocation,
                        Answered::Done(json!({
                            "value": {
                                "id": "inv-save-denied",
                                "status": "failed",
                                "failure": "Not permitted to save views",
                                "action": address,
                                "started_ms": 1,
                                "ended_ms": 2,
                            },
                            "resources": [],
                        })),
                    );
                }
                let msg_id = arguments
                    .pointer("/m/id")
                    .and_then(Json::as_str)
                    .expect("views#add receives message id");
                let chat_meta = self.host.package(CHAT_APP).expect("chat loaded").meta;
                let msg_ty = crate::fixtures::type_id(&chat_meta, "Message");
                let msg_ref = ResourceRef::parse_id(msg_id, msg_ty).expect("message ref");
                let views_app = "so.tilo.lang.views";
                let views_meta = self.host.package(views_app).expect("views loaded").meta;
                let add_id = crate::fixtures::action_id(&views_meta, "add");
                let views_root = self.host.root_of(views_app).expect("views root");
                let outcome = self
                    .host
                    .runtime()
                    .invoke_action(
                        self.host.viewer(),
                        (
                            add_id.as_str(),
                            vec![Value::resource(&views_root), Value::resource(&msg_ref)],
                        ),
                    )
                    .expect("views#add runs");
                let InvokeOutcome::Done(kept) = outcome else {
                    panic!("views#add completed: {outcome:?}");
                };
                let saved_ref = target(&kept);
                let published = format!("tl:{views_app}:{}", saved_ref.id_string());
                self.callees.answered(
                    invocation,
                    Answered::Done(json!({
                        "value": {
                            "id": "inv-save-ok",
                            "status": "ended",
                            "action": address,
                            "started_ms": 1,
                            "ended_ms": 2,
                            "output": { "resource": published },
                            "records": [{
                                "app": "Views",
                                "app_id": views_app,
                                "record": saved_ref.id_string(),
                            }],
                        },
                        "resources": [],
                    })),
                )
            }
            "so.tilo.session/shell#open" => {
                let resource = arguments
                    .get("resource")
                    .and_then(Json::as_str)
                    .expect("shell#open receives resource")
                    .to_owned();
                let beside = arguments
                    .get("beside")
                    .and_then(Json::as_str)
                    .map(str::to_owned);
                self.opened.lock().unwrap().push((resource, beside));
                self.callees.answered(
                    invocation,
                    Answered::Done(json!({
                        "value": {
                            "id": "inv-open-ok",
                            "status": "ended",
                            "action": address,
                            "started_ms": 1,
                            "ended_ms": 2,
                        },
                        "resources": [],
                    })),
                )
            }
            other => DelegateInvoked::Refused(format!("unexpected actions.call address {other}")),
        }
    }
}

/// Finds a `ui.Button` by exact label across the window tree and any materialized virtual list rows.
fn button_in(view: &mut ViewInstance, label: &str) -> String {
    let all = drawn_all(view);
    all.iter()
        .flat_map(|tree| nodes(tree))
        .find(|node| {
            node.kind == "ui.Button" && node.props.get("label") == Some(&Value::text(label))
        })
        .unwrap_or_else(|| {
            panic!(
                "missing ui.Button labelled {label:?} among shown: {:?}",
                shown(view)
            )
        })
        .key
        .clone()
}

/// Exercises the real Save to Views / Edit / Open beside buttons on an agent-authored view:
/// - Denials surface visibly with zero navigation and no saved copy.
/// - Saving once then pressing Open beside and Edit reuses the saved view (no duplicate) and
///   opens that specific saved view resource rather than the generic Views app.
/// - Reopening that saved view performs a real bound task edit visible in a second session, and
///   Undo reverts both sessions cleanly.
/// - `chat#rewrite_view` updates the view in place and Undo restores the earlier version.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end Assistant integration test"
)]
fn generated_view_is_saved_reopened_rewritten_and_undone() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);

    let mut open = window(&ada);
    select(&mut open, "Assigned work");
    // Create a real workspace task that the generated view binds to.
    let task_input = key_of(&open, "ui.TextInput");
    open.fire_with(
        &task_input,
        "submit",
        Some(&Value::text("Draft launch checklist")),
    )
    .unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Draft launch checklist");

    select(&mut open, "Main chat");
    ada.call(
        ASSISTANT_APP,
        "ask",
        vec![
            Value::resource(&ada.root(ASSISTANT_APP)),
            Value::Rich(RichValue::from_text("Show my launch task")),
        ],
    );
    let direct = conversation(&ada);
    let asked_msg = match ada.read(&direct, "messages") {
        Value::List(items) => items.last().cloned().expect("user ask message"),
        other => panic!("messages list: {other:?}"),
    };

    answering.store(true, Ordering::Relaxed);
    let view_msg = ada.call_as(
        &assistant(),
        CHAT_APP,
        "send_view",
        vec![
            Value::resource(&direct),
            Value::text("Launch Tasks"),
            Value::text(
                r#"view launch_tasks() {
                    for t in tasks.tasks.items {
                        ui.Button(t.title) {
                            on press: tasks.retitle(t, "Launch checklist approved")
                        }
                    }
                }"#,
            ),
            Value::some(asked_msg),
            Value::text("turn-view-1"),
        ],
    );
    answering.store(false, Ordering::Relaxed);
    let view_msg_ref = target(&view_msg);
    assert_eq!(ada.read(&view_msg_ref, "turn"), Value::text("turn-view-1"));
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Draft launch checklist");
    assert_shows(&mut open, "Save to Views");
    assert_shows(&mut open, "Edit");
    assert_shows(&mut open, "Open beside");

    // Wire the foreign invoker bridge for `actions.call` (`views#add` and `shell#open`).
    let deny_save = Arc::new(AtomicBool::new(true));
    let save_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let opened: OpenedLog = Arc::default();
    let actions_meta = tilolang::actions_meta();
    let invocations_meta =
        tilolang_tilo::platform::platform_package("tilo.invocations").expect("invocations surface");
    let callees = tilolang_tilo::call::Callees {
        apps: std::collections::HashMap::from([
            (actions_meta.app.clone(), actions_meta),
            (invocations_meta.app.clone(), invocations_meta),
        ]),
        ..tilolang_tilo::call::Callees::default()
    };
    ada.host.runtime().set_foreign_invoker(ViewActionBridge {
        host: ada.host.clone(),
        callees,
        deny_save: deny_save.clone(),
        save_calls: save_calls.clone(),
        opened: opened.clone(),
    });

    let views_app = "so.tilo.lang.views";
    let views_root = ada.root(views_app);

    // 1. Permission denial: pressing Save to Views, Open beside, and Edit surfaces the error
    // visibly, saves nothing, and performs ZERO navigation.
    let save_key = button_in(&mut open, "Save to Views");
    open.fire(&save_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Not permitted to save views");
    assert_eq!(ada.read(&views_root, "items"), Value::List(vec![]));
    assert!(
        opened.lock().unwrap().is_empty(),
        "denied save must not navigate"
    );

    let beside_key = button_in(&mut open, "Open beside");
    open.fire(&beside_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Not permitted to save views");
    assert_eq!(ada.read(&views_root, "items"), Value::List(vec![]));
    assert!(
        opened.lock().unwrap().is_empty(),
        "denied Open beside must not navigate"
    );

    let edit_key = button_in(&mut open, "Edit");
    open.fire(&edit_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Not permitted to save views");
    assert_eq!(ada.read(&views_root, "items"), Value::List(vec![]));
    assert!(
        opened.lock().unwrap().is_empty(),
        "denied Edit must not navigate"
    );

    // 2. Allow save: Save to Views saves once; subsequent Open beside and Edit reuse the saved
    // view (no duplicate) and open THAT specific saved view resource.
    deny_save.store(false, Ordering::Relaxed);
    save_calls.store(0, Ordering::Relaxed);

    let save_key = button_in(&mut open, "Save to Views");
    open.fire(&save_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(save_calls.load(Ordering::Relaxed), 1);
    assert_shows(&mut open, "Saved to Views");
    assert!(!shown(&mut open).iter().any(|text| text == "Save to Views"));
    assert!(
        opened.lock().unwrap().is_empty(),
        "Save to Views stays in place without navigating"
    );
    let saved_ref = match ada.read(&views_root, "items") {
        Value::List(items) => {
            assert_eq!(items.len(), 1, "exactly one saved view");
            target(&items[0])
        }
        other => panic!("views.items list: {other:?}"),
    };
    assert_eq!(ada.read(&saved_ref, "author"), Value::Actor(assistant()));
    let expected_addr = format!("tl:{views_app}:{}", saved_ref.id_string());

    let beside_key = button_in(&mut open, "Open beside");
    open.fire(&beside_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(
        save_calls.load(Ordering::Relaxed),
        1,
        "Open beside after Save must reuse the saved view without duplicating"
    );
    assert_eq!(
        match ada.read(&views_root, "items") {
            Value::List(items) => items.len(),
            other => panic!("views.items list: {other:?}"),
        },
        1
    );
    assert_eq!(
        opened.lock().unwrap().as_slice(),
        &[(expected_addr.clone(), Some("right".to_owned()))],
        "Open beside targets the exact saved view resource beside right"
    );

    let edit_key = button_in(&mut open, "Edit");
    open.fire(&edit_key, "press").unwrap();
    open.poll_patches().unwrap();
    assert_eq!(
        save_calls.load(Ordering::Relaxed),
        1,
        "Edit after Save must reuse the saved view without duplicating"
    );
    assert_eq!(
        opened.lock().unwrap().last(),
        Some(&(expected_addr, None)),
        "Edit on an agent-authored view opens the exact saved view resource"
    );

    // 3. Reopen the saved view, perform a real bound task edit, verify a second session sees it,
    // and verify Undo reverts both sessions.
    ada.commit();
    let second = ada.fork("ada", &assistant_packages());
    let mut second_tasks = second.view("so.tilo.tasks");
    second_tasks.poll_patches().unwrap();
    select(&mut second_tasks, "Tasks");
    assert_shows(&mut second_tasks, "Draft launch checklist");

    let mut reopened = ada.host.open_resource(&saved_ref, None).unwrap();
    reopened.poll_patches().unwrap();
    assert_shows(&mut reopened, "Draft launch checklist");

    ada.host
        .authority()
        .trust(&tilolang_runtime::ModuleHash::written_by(&assistant()));
    let task_btn = button_in(&mut reopened, "Draft launch checklist");
    let outcome = reopened.fire(&task_btn, "press").unwrap();
    assert!(matches!(outcome, InvokeOutcome::Done(_)), "{outcome:?}");
    ada.commit();
    reopened.poll_patches().unwrap();
    assert_shows(&mut reopened, "Launch checklist approved");

    ada.sync_with(&second);
    second_tasks.poll_patches().unwrap();
    assert_shows(&mut second_tasks, "Launch checklist approved");

    assert!(ada.undo_last());
    ada.commit();
    reopened.poll_patches().unwrap();
    assert_shows(&mut reopened, "Draft launch checklist");
    ada.sync_with(&second);
    second_tasks.poll_patches().unwrap();
    assert_shows(&mut second_tasks, "Draft launch checklist");

    // 4. Assistant rewrites the view in place and Undo restores the earlier version.
    answering.store(true, Ordering::Relaxed);
    ada.call_as(
        &assistant(),
        CHAT_APP,
        "rewrite_view",
        vec![
            view_msg,
            Value::text("Live Counter v2"),
            Value::text(r#"view counter() { ui.Text("Count: 2") }"#),
        ],
    );
    answering.store(false, Ordering::Relaxed);
    ada.commit();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Count: 2");
    assert_shows(&mut open, "Save to Views");
    assert!(!shown(&mut open).iter().any(|text| text == "Saved to Views"));

    assert!(ada.host.store().undo_last(Some(&assistant())).unwrap());
    ada.commit();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Draft launch checklist");
}

/// Waiting approval controls in Assistant & Chat (shared `chat.step_approval`):
/// - When the matching `tilo.invocations#Invocation` record has not arrived yet (delayed), shows
///   a loading state and NEVER offers a blind Allow or Always button.
/// - For a one-shot vault web call (`offers: [approve, decline]`, `plural: null`), shows the
///   reason and destination (`GET https://...`) before approval, offers Allow/Deny, and does NOT
///   offer Always.
/// - For a persistent-grantable action (`offers: [approve, approve_and_grant, decline]`, non-empty
///   verb + plural, non-destructive), offers Always (sending `"approve_and_grant"`).
/// - When the waiting record disappears / is revoked, approval buttons disappear with no blind Allow.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end Assistant integration test"
)]
fn waiting_step_approval_derives_decisions_from_host_offers_and_never_offers_blind_allow() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Main chat");

    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text("Check this month's balance")),
    )
    .unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();

    answer(&ada, &answering, "Waiting on your approval.", "turn-wait");
    let runtime = ada.host.runtime();
    runtime.set_invoked(
        "turn-wait",
        Some(&invoked(
            "turn-wait",
            "waiting",
            "agents.agent:assistant#answer",
            "",
            &["step-vault", "step-task"],
        )),
    );
    runtime.set_invoked(
        "step-vault",
        Some(&invoked(
            "step-vault",
            "waiting",
            "so.tilo.vault#web-call",
            "Read account balance",
            &[],
        )),
    );
    runtime.set_invoked(
        "step-task",
        Some(&invoked(
            "step-task",
            "waiting",
            "so.tilo.tasks#new_task",
            "Create task",
            &[],
        )),
    );

    // 1. Delayed / missing asked records: loading state shown, ZERO blind Allow or Always buttons.
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Waiting for approval details…");
    let labels = |view: &mut ViewInstance| -> Vec<String> {
        drawn_all(view)
            .iter()
            .flat_map(|tree| nodes(tree))
            .filter(|n| n.kind == "ui.Button")
            .filter_map(|n| match n.props.get("label") {
                Some(Value::Text(s)) => Some(s.clone()),
                _ => None,
            })
            .collect()
    };
    let initial_buttons = labels(&mut open);
    assert!(
        !initial_buttons
            .iter()
            .any(|b| b == "Allow" || b == "Always"),
        "missing asked record must never offer blind Allow/Always: {initial_buttons:?}"
    );

    // 2. One-shot vault web call arrives via the workspace invocations listing: reason +
    // destination shown, Allow + Deny offered, NO Always.
    let listing_target = tilolang_runtime::foreign::listing_of("tilo.invocations#Invocation");
    let vault_record = json!({
        "id": "step-vault",
        "by": {"name": "Ada Lovelace", "kind": "person"},
        "status": "waiting",
        "started_ms": 1,
        "changes": 0,
        "undone": 0,
        "undoable": false,
        "recorded": true,
        "remembered": true,
        "asked": {
            "record": {"workspace": "workspace", "record": "step-vault"},
            "workspace": "workspace",
            "workspaceName": "Workspace",
            "app": "so.tilo.vault",
            "action": "web-call",
            "name": "Allow once",
            "askedAtMs": 1,
            "by": {"agent": null, "app": null, "device": null, "program": null},
            "offers": ["approve", "decline"],
            "words": "To read this month's numbers.",
            "facts": [{"label": "Calls", "value": "GET https://api.example.test/v1/balance"}],
            "effects": [],
            "destructive": false,
            "choices": [],
            "verb": "Call",
            "plural": null,
            "conversation": null,
            "takes": [],
            "many": false,
            "kind": "",
            "form": []
        }
    });
    ada.host
        .runtime()
        .set_reading(
            &listing_target,
            &json!({ tilolang_runtime::foreign::LISTED: [vault_record] }).to_string(),
        )
        .unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Approval needed");
    assert_shows(&mut open, "To read this month's numbers.");
    assert_shows(&mut open, "GET https://api.example.test/v1/balance");
    let vault_buttons = labels(&mut open);
    assert!(
        vault_buttons.iter().any(|b| b == "Allow once"),
        "one-shot call should offer its approve button: {vault_buttons:?}"
    );
    assert!(
        vault_buttons.iter().any(|b| b == "Deny"),
        "one-shot call should offer Deny: {vault_buttons:?}"
    );
    assert!(
        !vault_buttons.iter().any(|b| b == "Always"),
        "one-shot vault web call must NEVER offer Always: {vault_buttons:?}"
    );

    // 3. Persistent-grantable step arrives alongside the vault call: offers Always in addition to
    // Allow/Deny.
    let task_record = json!({
        "id": "step-task",
        "by": {"name": "Ada Lovelace", "kind": "person"},
        "status": "waiting",
        "started_ms": 2,
        "changes": 0,
        "undone": 0,
        "undoable": false,
        "recorded": true,
        "remembered": true,
        "asked": {
            "record": {"workspace": "workspace", "record": "step-task"},
            "workspace": "workspace",
            "workspaceName": "Workspace",
            "app": "so.tilo.tasks",
            "action": "new_task",
            "name": "Create task",
            "askedAtMs": 2,
            "by": {"agent": null, "app": null, "device": null, "program": null},
            "offers": ["approve", "approve_and_grant", "decline"],
            "words": "To track the follow-up.",
            "facts": [{"label": "Title", "value": "Review monthly numbers"}],
            "effects": [],
            "destructive": false,
            "choices": [],
            "verb": "Create",
            "plural": "tasks",
            "conversation": null,
            "takes": [],
            "many": false,
            "kind": "",
            "form": []
        }
    });
    ada.host
        .runtime()
        .set_reading(
            &listing_target,
            &json!({ tilolang_runtime::foreign::LISTED: [vault_record, task_record] }).to_string(),
        )
        .unwrap();
    open.poll_patches().unwrap();
    assert_shows(&mut open, "To track the follow-up.");
    assert_shows(&mut open, "Review monthly numbers");
    let both_buttons = labels(&mut open);
    assert!(
        both_buttons.iter().any(|b| b == "Always"),
        "persistent-grantable step should offer Always: {both_buttons:?}"
    );

    // When the first step finishes, only that step belongs inside history.
    runtime.set_invoked(
        "step-vault",
        Some(&invoked(
            "step-vault",
            "ended",
            "so.tilo.vault#web-call",
            "Read account balance",
            &[],
        )),
    );
    open.poll_patches().unwrap();
    let trees = drawn_all(&mut open);
    let completed = trees
        .iter()
        .flat_map(|tree| tree.of_kind("ui.DisclosureRow"))
        .find(|row| row.props.get("title") == Some(&Value::text("Completed 1 of 2 steps")))
        .expect("history names completed work while the other step waits");
    assert!(
        !crate::fixtures::text_words(completed)
            .iter()
            .any(|text| text == "To track the follow-up.")
    );
    assert_shows(&mut open, "To track the follow-up.");
    assert!(labels(&mut open).iter().any(|label| label == "Always"));

    // 4. Revoked / cleared asked records remove all approval buttons with no blind Allow.
    ada.host
        .runtime()
        .set_reading(
            &listing_target,
            &json!({ tilolang_runtime::foreign::LISTED: [] }).to_string(),
        )
        .unwrap();
    open.poll_patches().unwrap();
    let cleared_buttons = labels(&mut open);
    assert!(
        !cleared_buttons
            .iter()
            .any(|b| b == "Allow" || b == "Allow once" || b == "Always"),
        "cleared/revoked asked records must not fall back to blind Allow/Always: {cleared_buttons:?}"
    );
}

#[test]
fn the_assistant_offers_only_the_hosts_enabled_keyless_local_models() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    agents(&ada, true);
    let local = json!({
        "id": "local", "name": "Local", "protocol": "open-ai-compatible",
        "endpoint": "http://127.0.0.1:1/v1", "configured": false, "enabled": true,
        "models": [{"id": "small", "label": "Small"}, {"id": "large", "label": "Large"}],
        "defaultModel": "small", "headers": [],
    });
    let publish = |provider: &Json| {
        reading(
            &ada,
            "models",
            "tilo.models#ModelProviders",
            &json!({"providers": [provider], "defaultProvider": "local", "assignments": [], "presets": []}),
        );
    };
    publish(&local);
    let mut open = window(&ada);
    let asks_for_key = |view: &ViewInstance| {
        view.tree()
            .of_kind("ui.TextInput")
            .into_iter()
            .any(|node| node.props.get("placeholder") == Some(&Value::text("Your Local API key")))
    };
    assert!(asks_for_key(&open));

    let mut offered = local;
    offered["keylessLocal"] = json!(true);
    offered["enabled"] = json!(false);
    publish(&offered);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Choose a model");
    assert!(!asks_for_key(&open));

    offered["enabled"] = json!(true);
    let models = offered["models"].take();
    offered["models"] = json!([]);
    publish(&offered);
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Choose a model");

    offered["models"] = models;
    publish(&offered);
    open.poll_patches().unwrap();
    select(&mut open, "Main chat");
    assert_shows(&mut open, "Small");
    assert_shows(&mut open, "Large");
}

/// Model picker + effort picker in the main conversation composer, model handoff banners when the
/// model changes between assistant turns, live "Reasoning…" streaming that folds once the answer
/// arrives, and zero trace-row slop on plain-text replies with no tool calls.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end Assistant integration test"
)]
fn model_picker_effort_picker_model_switches_live_reasoning_and_no_plain_reply_slop() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    reading(
        &ada,
        "models",
        "tilo.models#ModelProviders",
        &json!({
            "providers": [
                {
                    "id": "openai", "name": "OpenAI", "protocol": "open-ai-compatible",
                    "icon": "openai", "endpoint": "http://127.0.0.1:1/v1", "configured": true, "enabled": true,
                    "signs_in": false, "account": null,
                    "models": [
                        {"id": "gpt-5", "label": "GPT-5"}
                    ],
                    "default_model": "gpt-5",
                    "reasoning": null,
                    "headers": [],
                },
                {
                    "id": "anthropic", "name": "Anthropic", "protocol": "anthropic",
                    "endpoint": "http://127.0.0.1:2/v1", "configured": true, "enabled": true,
                    "signs_in": false, "account": null,
                    "models": [
                        {"id": "claude-sonnet-4", "label": "Claude Sonnet 4"}
                    ],
                    "default_model": "claude-sonnet-4",
                    "reasoning": "medium",
                    "headers": [],
                }
            ],
            "defaultProvider": "openai",
            "assignments": [],
            "presets": [],
            "local": null,
        }),
    );
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Main chat");

    // 1. Model picker and reasoning effort picker are directly available in the main composer.
    assert_shows(&mut open, "GPT-5");
    assert!(
        open.tree()
            .of_kind("ui.PopoverButton")
            .into_iter()
            .any(|node| {
                node.props.get("label") == Some(&Value::text("GPT-5"))
                    && node.props.get("icon") == Some(&Value::text("openai"))
            })
    );
    assert_shows(&mut open, "Effort");
    let sent = Sent::new();
    ada.host.runtime().set_foreign_invoker(sent.clone());

    let claude_row = open
        .tree()
        .of_kind("ui.ListRow")
        .into_iter()
        .find(|n| n.props.get("title") == Some(&Value::text("Claude Sonnet 4")))
        .expect("Claude Sonnet 4 option in model picker")
        .key
        .clone();
    open.fire(&claude_row, "activate").unwrap();
    open.poll_patches().unwrap();
    let default_args = sent.last_args("set-default");
    assert!(
        default_args
            .iter()
            .any(|(k, v)| k == "provider" && *v == Value::text("anthropic"))
            && default_args
                .iter()
                .any(|(k, v)| k == "model" && *v == Value::text("claude-sonnet-4")),
        "selecting model in picker calls models#set-default: {default_args:?}"
    );

    let high_effort = open
        .tree()
        .of_kind("ui.ListRow")
        .into_iter()
        .find(|n| n.props.get("title") == Some(&Value::text("High")))
        .expect("High effort option in effort picker")
        .key
        .clone();
    open.fire(&high_effort, "activate").unwrap();
    open.poll_patches().unwrap();
    let effort_args = sent.last_args("set-reasoning");
    assert!(
        effort_args
            .iter()
            .any(|(k, v)| k == "effort" && *v == Value::some(Value::text("high"))),
        "selecting effort calls models#set-reasoning: {effort_args:?}"
    );

    // 2. Ask a question and receive a plain-text reply (0 tool calls): ZERO DisclosureRow slop!
    let input = key_of(&open, "ui.RichInput");
    open.edit(&input, &Value::Rich(RichValue::from_text("Hi there")))
        .unwrap();
    open.poll_patches().unwrap();
    open.fire(&input, "submit").unwrap();
    open.poll_patches().unwrap();

    answer(&ada, &answering, "Hello! How can I help?", "turn-plain");
    let runtime = ada.host.runtime();
    open.poll_patches().unwrap();
    let pending = shown(&mut open);
    assert!(
        !pending
            .iter()
            .any(|s| s == "Model unavailable" || s.starts_with("Answered by ")),
        "a pending caption must not claim a failure or attribute the reply to the picker"
    );
    let receipt = serde_json::from_value(json!({
        "status": "ended",
        "action": "agents.agent:assistant#answer",
        "started_ms": 1000,
        "ended_ms": 1350,
        "output": {
            "provider": "openai",
            "model": "gpt-5",
            "input_tokens": 1200,
            "output_tokens": 300,
            "cost_usd": 0.0123
        }
    }))
    .unwrap();
    let reply = tilolang_tilo::invocations::invoked("workspace", "turn-plain", &receipt);
    runtime.set_invoked("turn-plain", Some(&reply));
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Hello! How can I help?");
    assert_shows(&mut open, "Answered by GPT-5");
    assert_shows(&mut open, "Usage");
    assert_shows(&mut open, "350 ms");
    let reply = rows(&mut open)
        .iter()
        .map(crate::fixtures::text_words)
        .find(|words| words.iter().any(|word| word == "Answered by GPT-5"))
        .expect("the answer carries its receipt");
    for fact in [
        "gpt-5",
        "1.5k tokens",
        "1.2k input",
        "300 output",
        "$0.0123",
    ] {
        assert!(reply.iter().any(|word| word == fact), "{fact}: {reply:?}");
    }
    assert!(
        !shown(&mut open).iter().any(|s| s.starts_with("GPT-5 ·")),
        "duration and usage must not repeat the model caption"
    );
    let disclosures_after_plain: Vec<UiNode> = drawn_all(&mut open)
        .iter()
        .flat_map(|t| t.of_kind("ui.DisclosureRow"))
        .cloned()
        .collect();
    assert!(
        disclosures_after_plain.is_empty(),
        "plain-text reply with 0 tool calls must have zero trace DisclosureRow slop: {disclosures_after_plain:?}"
    );
    assert!(
        !shown(&mut open).iter().any(|s| s.contains("Switched to")),
        "first assistant turn must not show a model handoff"
    );

    answer(&ada, &answering, "One more detail.", "turn-plain");
    open.poll_patches().unwrap();
    assert_shows(&mut open, "One more detail.");
    // The composer totals count a multi-part answer once. Its receipt
    // also appears in the message, alongside the input and output counts.
    assert!(nodes(open.tree()).iter().any(|node| {
        node.children.len() == 2 && crate::fixtures::text_words(node) == ["1.5k tokens", "$0.0123"]
    }));
    let parts: Vec<_> = rows(&mut open)
        .iter()
        .map(crate::fixtures::text_words)
        .collect();
    let captions: Vec<_> = parts
        .iter()
        .enumerate()
        .filter_map(|(i, words)| words.iter().any(|s| s == "Answered by GPT-5").then_some(i))
        .collect();
    assert_eq!(
        captions,
        [2],
        "only the final part carries the receipt: {parts:?}"
    );

    // 3. Second turn switches to Claude Sonnet 4 with live streaming reasoning -> model handoff +
    // expanded "Reasoning…" while actively reasoning, then folded "Reasoning" once answer arrives!
    let direct = conversation(&ada);
    let chat_send = ada
        .host
        .package(CHAT_APP)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == "send")
        .unwrap()
        .id
        .clone();
    let chat_edit = ada
        .host
        .package(CHAT_APP)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == "edit")
        .unwrap()
        .id
        .clone();

    answering.store(true, Ordering::Relaxed);
    let InvokeOutcome::Done(reply2) = runtime
        .invoke_action(
            &assistant(),
            (
                chat_send.as_str(),
                vec![
                    Value::resource(&direct),
                    Value::Rich(RichValue::from_text("")),
                    Value::none(),
                    Value::List(Vec::new()),
                    Value::text("turn-handoff"),
                ],
            ),
        )
        .unwrap()
    else {
        panic!("reply2 created");
    };
    runtime.set_invoked(
        "turn-handoff",
        Some(&Invoked {
            provider: "anthropic".to_owned(),
            model: "claude-sonnet-4".to_owned(),
            ..invoked(
                "turn-handoff",
                "running",
                "agents.agent:assistant#answer",
                "",
                &[],
            )
        }),
    );
    open.poll_patches().unwrap();
    assert_shows(&mut open, "Thinking…");
    // A realized list item can also be present in the window tree.
    let progress: std::collections::BTreeSet<_> = drawn_all(&mut open)
        .iter()
        .flat_map(|tree| tree.of_kind("ui.Spinner"))
        .map(|spinner| spinner.key.clone())
        .collect();
    assert_eq!(progress.len(), 1, "pending indicators: {progress:?}");
    for _ in 0..2 {
        let clock = rows(&mut open)
            .iter()
            .find_map(|row| row.first_of_kind("ui.Timer"))
            .expect("the wait runs on the pending reply")
            .key
            .clone();
        open.fire(&clock, "tick").unwrap();
        open.poll_patches().unwrap();
    }
    assert_shows(&mut open, "2s");
    let _ = runtime
        .invoke_action(
            &assistant(),
            (
                chat_edit.as_str(),
                vec![
                    reply2.clone(),
                    Value::Rich(RichValue::from_text("")),
                    Value::text("turn-handoff"),
                    Value::text("Comparing schedule options carefully…"),
                ],
            ),
        )
        .unwrap();
    answering.store(false, Ordering::Relaxed);

    open.poll_patches().unwrap();
    assert_shows(&mut open, "Switched to Claude Sonnet 4");
    assert_shows(&mut open, "Reasoning…");
    assert_shows(&mut open, "Comparing schedule options carefully…");
    assert!(
        !shown(&mut open).iter().any(|s| s.starts_with("Thinking")),
        "the live reasoning already shows progress"
    );
    let live_reasoning = drawn_all(&mut open)
        .iter()
        .flat_map(|t| t.of_kind("ui.DisclosureRow"))
        .find(|n| n.props.get("title") == Some(&Value::text("Reasoning…")))
        .cloned()
        .expect("live Reasoning… disclosure");
    assert_eq!(
        live_reasoning.props.get("expanded"),
        Some(&Value::Bool(true)),
        "live reasoning while body is empty should auto-expand"
    );

    // Answer arrives and turn finishes -> reasoning auto-folds cleanly to "Reasoning".
    answering.store(true, Ordering::Relaxed);
    let _ = runtime
        .invoke_action(
            &assistant(),
            (
                chat_edit.as_str(),
                vec![
                    reply2,
                    Value::Rich(RichValue::from_text("You are free after 3pm.")),
                    Value::text("turn-handoff"),
                    Value::text("Comparing schedule options carefully…"),
                ],
            ),
        )
        .unwrap();
    answering.store(false, Ordering::Relaxed);
    runtime.set_invoked(
        "turn-handoff",
        Some(&Invoked {
            provider: "anthropic".to_owned(),
            model: "claude-sonnet-4".to_owned(),
            duration_ms: 920,
            ..invoked(
                "turn-handoff",
                "ended",
                "agents.agent:assistant#answer",
                "",
                &[],
            )
        }),
    );
    open.poll_patches().unwrap();
    assert_shows(&mut open, "You are free after 3pm.");
    assert_shows(&mut open, "Answered by GPT-5");
    assert_shows(&mut open, "Answered by Claude Sonnet 4");
    let folded_reasoning = drawn_all(&mut open)
        .iter()
        .flat_map(|t| t.of_kind("ui.DisclosureRow"))
        .find(|n| n.props.get("title") == Some(&Value::text("Reasoning")))
        .cloned()
        .expect("folded Reasoning disclosure");
    assert_eq!(
        folded_reasoning.props.get("expanded"),
        None,
        "completed reasoning should auto-fold once the answer arrives"
    );
}

/// Real cross-app `UsedApp` reading (exact production Assistant <-> Chat topology):
/// `created(m)` on foreign `chat.Message` carries author, owner, and timestamp so Assistant renders
/// avatars, author names, message timestamps, AND live embedded custom views (`m.sent_view`).
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end Assistant integration test"
)]
fn foreign_chat_messages_carry_created_author_time_and_render_embedded_views() {
    use tilolang_tilo::used::{UsedApp, answer as answer_used};

    let (chat_owner, _) = Replica::new("ada", Workspace::new(), &[CHAT]);
    chat_owner
        .host
        .set_clock(|| "2026-10-29T14:35:00Z".to_owned());
    let chat_root = chat_owner.root(CHAT_APP);
    let ada_actor = Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"));
    let _ = chat_owner.call(
        CHAT_APP,
        "write_to",
        vec![
            Value::resource(&chat_root),
            Value::Actor(ada_actor.clone()),
            Value::Rich(RichValue::from_text("Hello across processes")),
        ],
    );
    let direct_ref = conversation(&chat_owner);
    chat_owner.call(
        CHAT_APP,
        "send_view",
        vec![
            Value::resource(&direct_ref),
            Value::text("Live Widget"),
            Value::text(r#"view live_widget() { ui.Text("Rendered from foreign chat") }"#),
        ],
    );
    chat_owner.commit();

    // Consumer runtime loads Chat ONLY as a foreign package via UsedApp (exact Assistant topology).
    let chat_compiled = chat_owner.host.package(CHAT_APP).expect("chat compiled");
    let reading = tilolang_tilo::readings::reading_of(
        &chat_owner.host,
        &tilolang_tilo::naming::resource_id(CHAT_APP, &direct_ref.id_string()),
    )
    .expect("direct reading");
    let messages = reading
        .as_object()
        .and_then(|map| {
            map.values().find_map(|v| {
                v.get("list")
                    .and_then(Json::as_array)
                    .filter(|arr| arr.len() == 2)
            })
        })
        .expect("two messages in direct reading");
    let first_msg_id = messages[0]
        .get("ref")
        .and_then(Json::as_str)
        .expect("first message ref");
    let msg_reading = tilolang_tilo::readings::reading_of(&chat_owner.host, first_msg_id)
        .expect("message reading");
    assert_eq!(
        msg_reading.pointer("/$created/at").and_then(Json::as_str),
        Some("2026-10-29T14:35:00Z"),
        "foreign message reading must carry $created.at: {msg_reading}"
    );
    assert!(
        msg_reading.pointer("/$created/who").is_some(),
        "foreign message reading must carry $created.who: {msg_reading}"
    );

    // Verify a consumer runtime calling `created(m)` on the foreign message gets both `who` and `at`.
    let (consumer, _) = Replica::new("ada", Workspace::new(), &[]);
    consumer
        .host
        .load_foreign_package(&chat_compiled.wasm, &chat_compiled.meta)
        .expect("load foreign chat");
    let mut used = UsedApp::new(
        chat_owner.doc.store(),
        &[(&chat_compiled.wasm, &chat_compiled.meta)],
        "ada",
    )
    .expect("used chat");
    let probe_src = r#"app test.foreign_created "Probe"
use so.tilo.chat as chat
type Probe {}
root probe: Probe
default view show_it for Probe
view show_it(p: Probe) {
    for c in chat.conversations.channels {
        match c {
            d: chat.Direct => {
                for m in d.messages {
                    let made = created(m)
                    ui.ListItem(item: m, author: made?.who, time: made?.at) {
                        stack {
                            ui.Text(m.body.text)
                            if m.sent_view != "" {
                                if let made = created(m) {
                                    embed(m.sent_view, author: made.who, invocation: .none)
                                }
                            }
                        }
                    }
                }
            }
            cat: chat.Category => {}
            ch: chat.TextChannel => {}
            v: chat.VoiceChannel => {}
        }
    }
}
"#;
    let probe_compiled = tilolang::compile_package(
        probe_src,
        &tilolang::IdsLock::default(),
        std::slice::from_ref(&chat_compiled.meta),
    )
    .unwrap_or_else(|d| panic!("{d:#?}"));
    consumer.host.load_compiled(&probe_compiled).unwrap();
    let probe_root = consumer.host.root_of("test.foreign_created").unwrap();
    let mut open = consumer.host.open_resource(&probe_root, None).unwrap();
    for _ in 0..8 {
        open.poll_patches().unwrap();
        if !answer_used(consumer.host.runtime(), &mut [&mut used]) {
            break;
        }
    }
    open.poll_patches().unwrap();

    let items: Vec<UiNode> = open
        .tree()
        .of_kind("ui.ListItem")
        .into_iter()
        .cloned()
        .collect();
    assert_eq!(
        items.len(),
        2,
        "both messages rendered: {:?}",
        drawn(open.tree())
    );
    for item in &items {
        assert_eq!(
            item.props.get("author"),
            Some(&Value::Actor(ada_actor.clone())),
            "foreign ListItem must carry author for avatar & name: {item:?}"
        );
        assert_eq!(
            item.props.get("time"),
            Some(&Value::text("2026-10-29T14:35:00Z")),
            "foreign ListItem must carry created timestamp: {item:?}"
        );
    }
    assert_shows(&mut open, "Rendered from foreign chat");
}

/// Large-conversation scalability: opening a conversation with thousands of messages in Assistant
/// renders only the visible viewport window in `O(visible_rows)` (never scanning or materializing
/// every message in `working_turn`, `answers_cost`, `previous_assistant_model`, or `answer`),
/// scrolls smoothly to arbitrary slices, and search finds messages inside it cleanly.
#[test]
fn large_conversation_renders_visible_window_in_constant_items_and_searches() {
    use tilolang_runtime::origin::OriginWrite;

    const TOTAL_MESSAGES: usize = 2_000;
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering);
    models(&ada, true);
    agents(&ada, true);
    let mut open = window(&ada);
    select(&mut open, "Main chat");

    // Start the conversation with one message so the Direct record exists.
    ada.call(
        ASSISTANT_APP,
        "ask",
        vec![
            Value::resource(&ada.root(ASSISTANT_APP)),
            Value::Rich(RichValue::from_text("First message")),
        ],
    );
    let direct = conversation(&ada);
    let chat_meta = ada.host.package(CHAT_APP).unwrap().meta;
    let msg_ty = crate::fixtures::type_id(&chat_meta, "Message");
    let body_field = crate::fixtures::field_id(&chat_meta, "Message", "body");
    let messages_field = crate::fixtures::field_id(&chat_meta, "Direct", "messages");

    // Seed TOTAL_MESSAGES - 1 additional messages directly in batches (with a unique needle).
    let mut written = 1;
    while written < TOTAL_MESSAGES {
        let end = TOTAL_MESSAGES.min(written + 500);
        let writes: Vec<OriginWrite> = (written..end)
            .map(|i| {
                let text = if i == 1234 {
                    "Needle message quartz-7741 in long chat".to_owned()
                } else {
                    format!("History line #{i}")
                };
                OriginWrite::Insert {
                    owner: direct.clone(),
                    field: messages_field.clone(),
                    ty: msg_ty.clone(),
                    fields: vec![(body_field.clone(), Value::Rich(RichValue::from_text(&text)))],
                }
            })
            .collect();
        ada.host
            .runtime()
            .write_origin_for("seed", Some(ada.host.viewer().clone()), None, |change| {
                change.write(writes)
            })
            .unwrap();
        written = end;
    }
    ada.commit();

    // Reset the runtime's built-item counter, poll the window, and fetch a 20-row window at the end.
    let runtime = ada.host.runtime();
    let before = runtime.items_built();
    open.poll_patches().expect("window updates on large chat");
    let list_key = key_of(&open, "ui.VirtualList");
    let count = open
        .list_len(&list_key)
        .expect("VirtualList reports total count");
    assert_eq!(count, TOTAL_MESSAGES);
    let tail_rows: Vec<UiNode> = (TOTAL_MESSAGES - 20..TOTAL_MESSAGES)
        .filter_map(|i| open.row(&list_key, i).expect("tail row renders").cloned())
        .collect();
    let built = runtime.items_built().saturating_sub(before);
    assert_eq!(tail_rows.len(), 20);
    // Must stay strictly O(viewport + tail window), nowhere near TOTAL_MESSAGES (2000).
    assert!(
        built < 400,
        "rendering a 20-row window of a {TOTAL_MESSAGES}-message chat built {built} items (must be O(viewport), not O(N))"
    );
    let tail_text: Vec<String> = tail_rows
        .iter()
        .flat_map(|r| nodes(r))
        .filter_map(|n| match n.props.get("value") {
            Some(Value::Rich(r)) => Some(r.written_text()),
            Some(Value::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert!(
        tail_text
            .iter()
            .any(|t| t.contains(&format!("History line #{}", TOTAL_MESSAGES - 1))),
        "tail window shows newest message: {tail_text:?}"
    );

    // Scrolling to the middle around index 1234 renders the needle cleanly.
    let mid_rows: Vec<UiNode> = (1230..1240)
        .filter_map(|i| open.row(&list_key, i).expect("middle row renders").cloned())
        .collect();
    let mid_text: Vec<String> = mid_rows
        .iter()
        .flat_map(|r| nodes(r))
        .filter_map(|n| match n.props.get("value") {
            Some(Value::Rich(r)) => Some(r.written_text()),
            Some(Value::Text(t)) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert!(
        mid_text
            .iter()
            .any(|t| t.contains("Needle message quartz-7741")),
        "scrolling to middle renders needle message: {mid_text:?}"
    );
}

/// Quality-of-life features across Assistant chats: auto-titling new threads, manual rename,
/// archive & restore (tucked behind the Archived toggle while archived), message hover actions
/// (Copy text, Reply, Edit message, Regenerate, Continue, Pin, Delete), file attach trigger, and
/// Skills quick-picker.
#[test]
#[allow(
    clippy::too_many_lines,
    reason = "end-to-end Assistant integration test"
)]
fn assistant_qol_threads_hover_actions_attachments_and_skills() {
    let answering = Arc::new(AtomicBool::new(false));
    let ada = workspace(answering.clone());
    models(&ada, true);
    agents(&ada, true);

    // Seed a workspace skill so the composer's Skills quick-picker appears.
    let chat_root = ada.root(CHAT_APP);
    let _ = ada.call(
        CHAT_APP,
        "new_skill",
        vec![Value::resource(&chat_root), Value::text("Release Notes")],
    );

    let mut open = window(&ada);
    let new_chat_row = open
        .tree()
        .of_kind("ui.NavItem")
        .into_iter()
        .find(|n| n.props.get("key") == Some(&Value::text("/new-chat")))
        .expect("/new-chat nav item")
        .key
        .clone();
    open.fire(&new_chat_row, "select").unwrap();
    open.poll_patches().unwrap();

    // 1. First prompt auto-titles the new thread cleanly from its first line.
    let input = key_of(&open, "ui.RichInput");
    open.edit(
        &input,
        &Value::Rich(RichValue::from_text(
            "Plan Q4 launch roadmap\nwith milestones",
        )),
    )
    .expect("composer takes text");
    open.poll_patches().expect("draft synced");
    open.fire(&input, "submit").expect("submit sends");
    open.poll_patches().expect("message sent");

    let threads = match ada.read(&conversation(&ada), "threads") {
        Value::List(items) => items,
        other => panic!("threads list: {other:?}"),
    };
    let thread_ref = target(threads.first().expect("thread exists"));
    assert_eq!(
        ada.read(&thread_ref, "name"),
        Value::text("Plan Q4 launch roadmap"),
        "first message auto-titles a fresh 'New chat' thread from its first line"
    );

    // 2. Rename chat via typed action, archive it (tucked under Archived (1)), and restore it.
    let assistant_root = ada.root(ASSISTANT_APP);
    invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "rename_chat",
        vec![
            Value::resource(&assistant_root),
            Value::resource(&thread_ref),
            Value::text("Q4 Launch"),
        ],
    )
    .expect("rename_chat succeeds on own assistant thread");
    assert_eq!(ada.read(&thread_ref, "name"), Value::text("Q4 Launch"));

    invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "archive_chat",
        vec![
            Value::resource(&assistant_root),
            Value::resource(&thread_ref),
            Value::Bool(true),
        ],
    )
    .expect("archive_chat archives thread");
    open.poll_patches().expect("archived state synced");
    assert_shows(&mut open, "Archived (1)");
    assert!(
        shown(&mut open).iter().all(|w| w != "Q4 Launch"),
        "archived chat stays tucked under Archived (1) until expanded"
    );

    invoke_as_ada(
        &ada,
        ASSISTANT_APP,
        "archive_chat",
        vec![
            Value::resource(&assistant_root),
            Value::resource(&thread_ref),
            Value::Bool(false),
        ],
    )
    .expect("archive_chat restores thread");
    open.poll_patches().expect("restored state synced");
    assert_shows(&mut open, "Q4 Launch");

    // 3. Open the thread, post an assistant reply, and verify all composer + hover QoL controls.
    let thread_path = format!("/thread/{}", thread_ref.id_string());
    let row = open
        .tree()
        .of_kind("ui.NavItem")
        .into_iter()
        .find(|n| n.props.get("key") == Some(&Value::text(&thread_path)))
        .expect("Q4 Launch nav item")
        .key
        .clone();
    open.fire(&row, "select").unwrap();
    open.poll_patches().unwrap();

    let send_id = ada
        .host
        .package(CHAT_APP)
        .unwrap()
        .meta
        .actions
        .iter()
        .find(|a| a.name == "send")
        .unwrap()
        .id
        .clone();
    answering.store(true, Ordering::Relaxed);
    let answered = ada.host.runtime().invoke_action(
        &assistant(),
        (
            send_id.as_str(),
            vec![
                Value::resource(&thread_ref),
                Value::Rich(RichValue::from_text("Here is the Q4 launch plan.")),
                Value::none(),
                Value::List(Vec::new()),
                Value::text("turn-qol"),
            ],
        ),
    );
    answering.store(false, Ordering::Relaxed);
    assert!(
        matches!(answered, Ok(InvokeOutcome::Done(_))),
        "assistant reply in thread succeeded: {answered:?}"
    );
    ada.host.runtime().set_invoked(
        "turn-qol",
        Some(&Invoked {
            provider: "openai".to_owned(),
            model: "gpt-5.4".to_owned(),
            ..invoked(
                "turn-qol",
                "ended",
                "agents.agent:assistant#answer",
                "",
                &[],
            )
        }),
    );
    open.poll_patches().expect("reply reaches thread window");

    let list_key = key_of(&open, "ui.VirtualList");
    assert_eq!(
        open.list_len(&list_key).expect("thread has 2 messages"),
        2,
        "thread contains both the user prompt and the assistant reply"
    );
    let reply_row = open
        .row(&list_key, 1)
        .expect("assistant reply row renders")
        .expect("row 1 exists")
        .clone();

    let mut labels: Vec<String> = open
        .tree()
        .of_kind("ui.Button")
        .into_iter()
        .chain(open.tree().of_kind("ui.PopoverButton"))
        .chain(open.tree().of_kind("ui.MenuButton"))
        .chain(open.tree().of_kind("ui.MenuItem"))
        .chain(
            nodes(&reply_row)
                .into_iter()
                .filter(|n| n.kind == "ui.Button"),
        )
        .filter_map(|n| {
            n.props
                .get("label")
                .and_then(Value::as_text)
                .map(str::to_owned)
        })
        .collect();
    labels.sort();
    labels.dedup();
    for expected in [
        "New chat",
        "Chat actions",
        "Export markdown",
        "Attach files",
        "Skills",
        "Copy text",
        "Reply",
        "Edit message",
        "Regenerate",
        "Continue",
        "Pin",
        "Delete",
    ] {
        assert!(
            labels.iter().any(|l| l == expected),
            "expected QoL control '{expected}' in Assistant thread view, got {labels:?}"
        );
    }

    // Revising the prompt uses Chat's editor. Escape keeps the original
    // prompt and the next edit starts with it, not the discarded draft.
    for _ in 0..2 {
        let edit = button_in(&mut open, "Edit message");
        open.fire(&edit, "press").unwrap();
        open.poll_patches().unwrap();
        let prompt = open.row(&list_key, 0).unwrap().unwrap();
        let field = prompt.first_of_kind("ui.RichInput").expect("inline editor");
        assert_eq!(field.props.get("autofocus"), Some(&Value::Bool(true)));
        let key = field.key.clone();
        assert!(matches!(open.bound_value(&key), Some(Value::Rich(body))
            if body.written_text() == "Plan Q4 launch roadmap\nwith milestones"));
        open.edit(&key, &Value::Rich(RichValue::from_text("Discard this")))
            .unwrap();
        open.poll_patches().unwrap();
        open.fire_with(&key, "cancel", Some(&Value::text("Discard this")))
            .unwrap();
        open.poll_patches().unwrap();
    }

    // 4. Exercise real QoL interactions: Pin marks the message pinned, Reply opens the reply
    //    banner, and switching to another chat never leaks the reply banner across threads.
    let pin_key = button_in(&mut open, "Pin");
    open.fire(&pin_key, "press").expect("pin presses");
    open.poll_patches().expect("pinned state syncs");
    assert_shows(&mut open, "Pinned");

    let reply_btn = button_in(&mut open, "Reply");
    open.fire(&reply_btn, "press").expect("reply presses");
    open.poll_patches().expect("reply banner appears");
    assert_shows(&mut open, "Plan Q4 launch roadmap");

    select(&mut open, "Main chat");
    assert_shows(&mut open, "What can I do for you?");
    assert!(
        open.tree()
            .of_kind("ui.Icon")
            .iter()
            .all(|n| { !matches!(n.props.get("name").and_then(Value::as_text), Some("reply")) })
            && shown(&mut open)
                .iter()
                .all(|w| !w.contains("Plan Q4 launch roadmap")),
        "switching chats must not leak the reply banner from another thread"
    );
}

/// Multi-level sub-agents render as a real hierarchical tree in the sidebar under their parent
/// (`Main chat` -> depth-1 sub-agent -> depth-2 nested sub-agent) with `parent:` links.
#[test]
fn sub_agents_render_as_hierarchical_tree_under_parent() {
    let ada = workspace(Arc::new(AtomicBool::new(false)));
    models(&ada, true);
    reading(
        &ada,
        "workspace:tilo.workspace.agent",
        "tilo.workspace#WorkspaceAgent",
        &json!({
            "agents": [
                {
                    "id": "assistant", "name": "Assistant", "acts_for": "ada", "model": null,
                    "mcp_client": null, "spend_limit_micros": null, "spent": null, "state": "active",
                    "created_at": 1, "instruction": null, "sub": null, "sub_depth": null,
                    "sub_at_once": null,
                },
                {
                    "id": "lead", "name": "Lead", "acts_for": "ada", "model": null,
                    "mcp_client": null, "spend_limit_micros": null, "spent": null, "state": "active",
                    "created_at": 2, "instruction": null, "sub_depth": null, "sub_at_once": null,
                    "sub": {
                        "started_by": "assistant", "job": "Audit codebase", "role": "Researcher",
                        "kind": "assistant", "depth": 1, "task": null, "stands": "working",
                        "since": 2, "line": "Scanning modules", "notes": [], "produced": [], "coding": null,
                    },
                },
                {
                    "id": "leaf", "name": "Leaf", "acts_for": "ada", "model": null,
                    "mcp_client": null, "spend_limit_micros": null, "spent": null, "state": "active",
                    "created_at": 3, "instruction": null, "sub_depth": null, "sub_at_once": null,
                    "sub": {
                        "started_by": "lead", "job": "Verify auth rules", "role": "Reviewer",
                        "kind": "assistant", "depth": 2, "task": null, "stands": "done",
                        "since": 3, "line": "All grants valid", "notes": [], "produced": [], "coding": null,
                    },
                }
            ]
        }),
    );

    let open = window(&ada);
    let nav_items = open.tree().of_kind("ui.NavItem");
    let lead_item = nav_items
        .iter()
        .find(|n| n.props.get("key") == Some(&Value::text("/sub/lead")))
        .expect("depth-1 sub-agent in sidebar tree");
    assert_eq!(
        lead_item.props.get("parent"),
        Some(&Value::text("/chat")),
        "depth-1 sub-agent should nest under /chat"
    );
    let leaf_item = nav_items
        .iter()
        .find(|n| n.props.get("key") == Some(&Value::text("/sub/leaf")))
        .expect("depth-2 nested sub-agent in sidebar tree");
    assert_eq!(
        leaf_item.props.get("parent"),
        Some(&Value::text("/sub/lead")),
        "depth-2 sub-agent should nest under its parent sub-agent /sub/lead"
    );
}
