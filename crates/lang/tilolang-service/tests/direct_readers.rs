//! A direct conversation is read by its people alone: in a workspace of Ada, Bo and the agent
//! Scout, Ada's conversation with Scout is Ada's and Scout's. Bo is not shown it in the sidebar,
//! cannot open it, search finds nothing of it for him, `std.may_read` says he does not read it,
//! his History lists none of its changes to him, and an agent mentioned in it that is not one of
//! its people reads nothing of it. A channel is everyone's. Two devices opening the same
//! conversation apart make one, and a conversation an earlier Chat kept with one person alone
//! comes in with both of its people, or with that person alone when no person opened it.

use collab_types::history::verbs::{HistoryEdit, HistoryView};
use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, Role, TreePath, WorkspacePolicy};
use tilo_action_types::KindSet;
use tilo_actions::ResourceSpec;
use tilo_member_types::PersonId;
use tilolang_runtime::rich::{Reference, RichValue};
use tilolang_runtime::{Actor, InvokeOutcome, ResourceRef, Value};
use tilolang_tilo::naming::resource_id;
use tilolang_tilo::publish::{ActionTypes, Planner, publish_resource};
use tilolang_tilo::runtime::ids::{AppId, MemberId};

use crate::fixtures::{Replica, target};

use tilolang_tilo::fixtures::CHAT;
const BEFORE: (&str, &str) = (
    include_str!("chat_before_direct_people/app.tl"),
    include_str!("chat_before_direct_people/app.ids"),
);
const APP: &str = "so.tilo.chat";
const WORKSPACE: &str = "workspace";

fn person(id: &str) -> Actor {
    Actor::from(MemberId::person(id))
}

fn agent(id: &str) -> Actor {
    Actor::from(MemberId::agent(id, "ada"))
}

/// Ada's workspace: Bo edits it, and Scout and Helper are admitted to it: Scout by Ada, Helper
/// by Bo. An agent is the pair of its id and its person, so an agent a person's record names is
/// their own, reading no more than they do.
fn policy() -> WorkspacePolicy {
    let mut policy = WorkspacePolicy::new(WORKSPACE, "ada");
    policy.members.insert("bo".to_owned(), Role::Editor.into());
    for (agent, person) in [("scout", "ada"), ("helper", "bo")] {
        policy.grants.push(Grant::new(
            format!("agent-member:{agent}"),
            Grantee::agent(agent, person),
            TreePath::workspace(WORKSPACE),
            KindSet::READ_UNDOABLE,
            Answer::Allow,
            Grantee::person(person),
        ));
    }
    policy
}

/// `name`'s device holding `doc`, its runtime told the workspace's members and who of them
/// reads what, as the window's instance tells it.
fn device(name: &str, doc: crate::fixtures::Workspace, packages: &[(&str, &str)]) -> Replica {
    device_with(name, policy(), doc, packages)
}

/// As [`device`], in a workspace with `policy`: a test of who reads what names the
/// members and grants that decide it.
fn device_with(
    name: &str,
    policy: WorkspacePolicy,
    doc: crate::fixtures::Workspace,
    packages: &[(&str, &str)],
) -> Replica {
    let access = MemberAccess::person(policy, name);
    let (replica, _) = Replica::access(name, doc, packages, Some(access.clone()));
    let me = PersonId::from(name);
    // The workspace's people are in its members' resource, written by its add-member action.
    for person in access
        .policy
        .owner
        .iter()
        .chain(access.policy.members.keys())
    {
        replica
            .host
            .add_workspace_member(&tilolang_tilo::personal::actor(person))
            .expect("the workspace adds its people");
    }
    replica.host.take_member_policy(
        tilolang_tilo::members::members_of(&access, &me),
        Some(tilolang_tilo::members::reads_of(
            &access,
            &me,
            &replica.host,
        )),
    );
    replica
}

fn chat(name: &str, doc: crate::fixtures::Workspace) -> Replica {
    device(name, doc, &[CHAT])
}

/// The action `action` of Chat, invoked by the person of `r`.
fn call(r: &Replica, action: &str, args: Vec<Value>) -> Value {
    call_as(r, &person(&r.name), action, args)
}

/// The action `action` of Chat, invoked by `by`: whichever of the device's packages offers it,
/// as the earlier Chat and the one that replaces it name an action alike.
fn call_as(r: &Replica, by: &Actor, action: &str, args: Vec<Value>) -> Value {
    invoke_as(r, by, action, args).unwrap_or_else(|why| panic!("{action}: {why}"))
}

/// `action` of Chat invoked by `by`, answering what it returned or why it was not done.
fn invoke_as(r: &Replica, by: &Actor, action: &str, args: Vec<Value>) -> Result<Value, String> {
    let id = action_id(r, action);
    r.host
        .runtime()
        .invoke_action(by, (id.as_str(), args))
        .map_err(|error| error.to_string())
        .and_then(|done| match done {
            InvokeOutcome::Done(v) => Ok(v),
            other => Err(format!("{other:?}")),
        })
}

/// The id of `action` among the device's packages.
fn action_id(r: &Replica, action: &str) -> String {
    r.host
        .find_in_packages(|package| {
            package
                .meta
                .actions
                .iter()
                .find(|a| a.name == action)
                .map(|a| a.id.clone())
        })
        .unwrap_or_else(|| panic!("no action {action}"))
}

/// Commit everything the runtime committed, the asks its mentions made included.
fn settle(r: &Replica) {
    while r.commit() > 0 {}
}

fn rich(text: &str) -> Value {
    Value::Rich(RichValue::from_text(text))
}

fn listed(r: &Replica, at: &ResourceRef, field: &str) -> Vec<ResourceRef> {
    match r.host.runtime().read(at, field).unwrap() {
        Value::List(items) => items.iter().map(target).collect(),
        other => panic!("a collection reads as a list: {other:?}"),
    }
}

/// `who` in the order a set keeps them: an assertion about who is in a conversation does not
/// depend on the order the set reads them in.
fn sorted(mut who: Vec<Actor>) -> Vec<Actor> {
    who.sort();
    who
}

fn people(r: &Replica, direct: &ResourceRef) -> Vec<Actor> {
    match r.host.runtime().read(direct, "people").unwrap() {
        Value::List(people) => people
            .into_iter()
            .map(|who| match who {
                Value::Actor(who) => who,
                other => panic!("a person: {other:?}"),
            })
            .collect(),
        other => panic!("its people are a list: {other:?}"),
    }
}

/// The conversations the sidebar of `r` places, by the item each place opens.
fn placed(r: &Replica) -> Vec<String> {
    let sidebar = r.view(APP);
    sidebar
        .tree()
        .of_kind("ui.NavItem")
        .into_iter()
        .filter_map(|place| match place.props.get("item") {
            Some(Value::Ref(item)) => Some(item.target.id_string()),
            _ => None,
        })
        .collect()
}

/// Every text search finds for the person of `r`.
fn found(r: &Replica) -> Vec<String> {
    tilolang_tilo::search::every_hit(&r.host)
        .into_iter()
        .flat_map(|hit| hit.texts)
        .collect()
}

/// Ada's workspace on her device and on Bo's: a channel everyone talks in, and Ada's direct
/// conversation with Scout, each with a message.
struct Workspace {
    ada: Replica,
    bo: Replica,
    general: Value,
    with_scout: Value,
}

fn workspace() -> Workspace {
    let ada = chat("ada", crate::fixtures::Workspace::new());
    let all = Value::resource(&ada.host.root_of(APP).unwrap());
    ada.commit();
    let general = call(
        &ada,
        "new_channel",
        vec![all.clone(), Value::text("general")],
    );
    let with_scout = call(
        &ada,
        "message_person",
        vec![all, Value::Actor(agent("scout"))],
    );
    settle(&ada);
    call(
        &ada,
        "send",
        vec![general.clone(), rich("Lunch at noon"), Value::none()],
    );
    call(
        &ada,
        "send",
        vec![
            with_scout.clone(),
            rich("The salaries sheet is ready"),
            Value::none(),
        ],
    );
    settle(&ada);
    let bo = chat("bo", ada.doc.fork());
    bo.commit();
    Workspace {
        ada,
        bo,
        general,
        with_scout,
    }
}

#[test]
fn a_direct_conversation_is_read_by_its_people_and_a_channel_by_everyone() {
    let Workspace {
        ada,
        bo,
        general,
        with_scout,
    } = workspace();
    let with_scout = target(&with_scout);
    let general = target(&general);
    assert_eq!(
        sorted(people(&ada, &with_scout)),
        sorted(vec![person("ada"), agent("scout")])
    );

    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    for r in [&ada, &bo] {
        let runtime = r.host.runtime();
        for at in [&with_scout, &message] {
            assert!(
                runtime.may_read(&person("ada"), at),
                "Ada reads her conversation"
            );
            assert!(
                runtime.may_read(&agent("scout"), at),
                "and Scout, who is in it"
            );
            assert!(
                !runtime.may_read(&person("bo"), at),
                "Bo, who is not in it, does not, though he edits the workspace"
            );
            assert!(
                !runtime.may_read(&agent("helper"), at),
                "nor an agent admitted to all of the workspace"
            );
        }
        for who in [person("ada"), person("bo"), agent("scout")] {
            assert!(
                runtime.may_read(&who, &general),
                "{who:?} reads the channel"
            );
        }
    }

    let shown = with_scout.id_string();
    assert!(placed(&ada).contains(&shown), "Ada's sidebar shows it");
    assert!(
        !placed(&bo).contains(&shown),
        "Bo's does not: {:?}",
        placed(&bo)
    );
    assert!(
        placed(&bo).contains(&general.id_string()),
        "the channel is his too"
    );
    assert!(
        bo.host.open_resource(&with_scout, None).is_err(),
        "Bo cannot open it"
    );
    // Ada opens it: the sidebar places it for her, search finds what is said in it and
    // `std.may_read` answers she reads it, all above. Its default view is not opened here: a
    // conversation `message_person` makes has no `person`, which that view reads.

    let ada_finds = found(&ada);
    assert!(
        ada_finds.iter().any(|t| t.contains("salaries")),
        "{ada_finds:?}"
    );
    let bo_finds = found(&bo);
    assert!(
        bo_finds.iter().any(|t| t.contains("Lunch at noon")),
        "Bo finds the channel's message: {bo_finds:?}"
    );
    assert!(
        !bo_finds.iter().any(|t| t.contains("salaries")),
        "and nothing of Ada's conversation with Scout: {bo_finds:?}"
    );
}

/// What Ada's window publishes to the device's search index names the readers of her
/// conversation with Scout on every entry of it: the index keeps all of Chat's entries in one
/// slot, which Bo passes as a member who reads Chat, so the entry itself says it is Ada's and
/// Scout's alone. The channel's message names nobody: whoever reads Chat finds it.
#[test]
fn the_entries_a_window_publishes_name_who_alone_reads_a_direct_conversation() {
    let Workspace { ada, .. } = workspace();
    let entries = tilolang_tilo::search::entries(&ada.host);
    let readers_of = |text: &str| {
        let entry = entries
            .iter()
            .find(|entry| entry.title.contains(text))
            .unwrap_or_else(|| panic!("an entry reads {text:?}: {entries:?}"));
        entry.readers.clone().map(|mut readers| {
            readers.sort();
            readers
        })
    };
    assert_eq!(
        readers_of("salaries"),
        Some(vec!["ada".to_owned(), "agent:ada/scout".to_owned()]),
        "Ada's message to Scout is found by the two of them alone"
    );
    assert_eq!(
        readers_of("Lunch at noon"),
        None,
        "the channel's message by whoever reads Chat"
    );
    let found_by = |text: &str, reader: Option<&str>| {
        entries
            .iter()
            .filter(|entry| entry.title.contains(text))
            .all(|entry| entry.found_by(reader))
    };
    assert!(found_by("salaries", Some("ada")));
    assert!(found_by("salaries", Some("agent:ada/scout")));
    assert!(!found_by("salaries", Some("bo")), "Bo finds nothing of it");
    assert!(
        !found_by("salaries", Some("agent:bo/helper")),
        "nor an agent admitted to all of the workspace"
    );
    assert!(!found_by("salaries", None), "nor a caller who is no member");
    assert!(found_by("Lunch at noon", Some("bo")));
}

#[test]
fn bo_messaging_scout_opens_his_own_conversation_with_scout() {
    let Workspace { bo, with_scout, .. } = workspace();
    let all = Value::resource(&bo.host.root_of(APP).unwrap());
    let his = call(
        &bo,
        "message_person",
        vec![all.clone(), Value::Actor(agent("scout"))],
    );
    settle(&bo);
    assert_ne!(
        target(&his).id_string(),
        target(&with_scout).id_string(),
        "Bo's conversation with Scout is not Ada's"
    );
    assert_eq!(
        sorted(people(&bo, &target(&his))),
        sorted(vec![person("bo"), agent("scout")])
    );
    let again = call(
        &bo,
        "message_person",
        vec![all, Value::Actor(agent("scout"))],
    );
    assert_eq!(
        target(&again).id_string(),
        target(&his).id_string(),
        "and pressing Scout again opens it again"
    );
    assert!(placed(&bo).contains(&target(&his).id_string()));
}

#[test]
fn an_agent_mentioned_in_a_conversation_it_is_not_in_reads_nothing_of_it() {
    let Workspace {
        ada, with_scout, ..
    } = workspace();
    let mut body = RichValue::from_text("Can ");
    body.push_reference(
        "@Helper",
        &Reference::Member(MemberId::agent("helper", "ada")),
    );
    body.push_text(" check the numbers?");
    call(
        &ada,
        "send",
        vec![with_scout.clone(), Value::Rich(body), Value::none()],
    );
    settle(&ada);
    // The mention starts Helper's turn, which reads the conversation as Helper: nothing of it.
    let message = listed(&ada, &target(&with_scout), "messages")
        .pop()
        .expect("Ada's message");
    let runtime = ada.host.runtime();
    assert!(
        !runtime.may_read(&agent("helper"), &message),
        "Helper, mentioned where it does not read, reads nothing of what was said"
    );
    assert!(
        runtime.may_read(&agent("scout"), &message),
        "Scout, who is in it, reads what Ada wrote"
    );
}

#[test]
fn two_devices_opening_the_same_conversation_apart_make_one() {
    // Ada presses Bo on her device and Bo presses Ada on his, neither online: one conversation
    // of the two of them once they meet.
    let ada = chat("ada", crate::fixtures::Workspace::new());
    let root = ada.host.root_of(APP).unwrap();
    ada.commit();
    let bo = chat("bo", ada.doc.fork());
    let all = Value::resource(&root);
    let on_ada = call(
        &ada,
        "message_person",
        vec![all.clone(), Value::Actor(person("bo"))],
    );
    let on_bo = call(
        &bo,
        "message_person",
        vec![all, Value::Actor(person("ada"))],
    );
    settle(&ada);
    settle(&bo);
    ada.sync_with(&bo);
    assert_eq!(target(&on_ada).id_string(), target(&on_bo).id_string());
    for r in [&ada, &bo] {
        assert_eq!(
            listed(r, &root, "channels").len(),
            1,
            "one conversation of Ada and Bo, not two"
        );
        assert!(placed(r).contains(&target(&on_ada).id_string()));
    }
}

#[test]
fn a_conversation_an_earlier_chat_kept_with_one_person_comes_in_with_both() {
    let before = device("ada", crate::fixtures::Workspace::new(), &[BEFORE]);
    let all = Value::resource(&before.host.root_of(APP).unwrap());
    before.commit();
    let with_scout = call(
        &before,
        "message_person",
        vec![all, Value::Actor(agent("scout"))],
    );
    before.commit();
    call(
        &before,
        "send",
        vec![with_scout.clone(), rich("The salaries sheet is ready")],
    );
    before.commit();
    let with_scout = target(&with_scout);
    assert!(
        before.host.runtime().may_read(&person("bo"), &with_scout),
        "the earlier Chat let every member read it"
    );

    let now = chat("ada", before.doc.fork());
    assert!(now.host.migrate() >= 1, "its migration runs");
    settle(&now);
    assert_eq!(
        sorted(people(&now, &with_scout)),
        sorted(vec![person("ada"), agent("scout")]),
        "who opened it, and who it was with"
    );
    assert!(!now.host.runtime().may_read(&person("bo"), &with_scout));
    assert!(now.host.runtime().may_read(&agent("scout"), &with_scout));
    assert!(placed(&now).contains(&with_scout.id_string()));
    assert_eq!(now.host.migrate(), 0, "it runs once");
}

/// The published id of the resource `at`.
fn published(at: &ResourceRef) -> String {
    resource_id(APP, &at.id_string())
}

/// The published resources `at`, as the app on `r` publishes them: what a history verb is
/// addressed to.
fn trees_of(r: &Replica, at: &[&ResourceRef]) -> Vec<ResourceSpec> {
    let meta = r.host.package(APP).unwrap().meta;
    let planner: std::sync::Arc<dyn Planner> = std::sync::Arc::new(r.host.handle());
    let words = r.host.runtime().words();
    let types = ActionTypes::new(&meta, &planner, &*words);
    at.iter()
        .map(|at| {
            let declared = meta
                .type_named(&at.ty)
                .unwrap_or_else(|| panic!("the type of {}", at.id_string()));
            publish_resource(&types, &declared.name, &at.id_string(), "")
        })
        .collect()
}

/// The versions of the resources `at`, as the app's History lists them to `who` on `r`: what the
/// store holds of each, oldest first, as that reader reads them.
fn history_of(r: &Replica, who: &str, at: &[&ResourceRef]) -> Vec<serde_json::Value> {
    let trees = trees_of(r, at);
    let trees: Vec<&ResourceSpec> = trees.iter().collect();
    let listed = tilolang_service::history(
        &r.host,
        &trees,
        &HistoryView::History { last: Some(1000) },
        &person(who),
    )
    .unwrap();
    listed["versions"].as_array().unwrap().clone()
}

#[test]
fn bo_s_history_lists_nothing_of_ada_s_conversation_with_scout() {
    let Workspace {
        ada,
        bo,
        general,
        with_scout,
    } = workspace();
    let with_scout = target(&with_scout);
    let general = target(&general);
    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    let channel_message = listed(&ada, &general, "messages")
        .pop()
        .expect("the channel's message");
    let theirs = [published(&with_scout), published(&message)];
    let is_theirs = |version: &serde_json::Value| {
        version["resource"]
            .as_str()
            .is_some_and(|resource| theirs.iter().any(|id| id == resource))
    };
    let all = [&with_scout, &message, &general, &channel_message];

    let ada_sees = history_of(&bo, "ada", &all);
    let of_theirs = ada_sees.iter().filter(|version| is_theirs(version)).count();
    assert!(
        of_theirs > 0,
        "Ada's History lists the changes of her conversation with Scout: {ada_sees:?}"
    );
    let bo_sees = history_of(&bo, "bo", &all);
    assert!(
        bo_sees.iter().all(|version| !is_theirs(version)),
        "Bo's lists none of them: {bo_sees:?}"
    );
    assert_eq!(
        bo_sees.len(),
        ada_sees.len() - of_theirs,
        "and every other change"
    );
    // The channel is everyone's: its changes are listed to both.
    let channel = published(&general);
    assert!(
        ada_sees
            .iter()
            .any(|version| version["resource"] == serde_json::json!(channel)),
        "Ada's History lists the channel's changes: {ada_sees:?}"
    );
    assert!(
        bo_sees
            .iter()
            .any(|version| version["resource"] == serde_json::json!(channel)),
        "Bo's History lists the channel's changes: {bo_sees:?}"
    );
    // Nor does an entry of his name them anywhere: the change of Chat that placed her
    // conversation is his to see, the conversation it placed is not. The id of a direct
    // conversation is made of its people, so naming it says whom Ada talks to.
    let chat = bo.host.root_of(APP).expect("the chat root");
    let kept = [with_scout.id_string(), message.id_string()];
    let names_kept = |version: &serde_json::Value| {
        let said = version.to_string();
        kept.iter().any(|id| said.contains(id.as_str()))
    };
    let his: Vec<_> = history_of(&bo, "bo", &[&chat])
        .into_iter()
        .filter(names_kept)
        .collect();
    assert!(
        his.is_empty(),
        "Bo's entries name what is kept from him: {his:?}"
    );
    assert!(
        history_of(&bo, "ada", &[&chat])
            .iter()
            .any(|version| version["placed"].to_string().contains(kept[0].as_str())),
        "Ada's History says where her conversation was placed"
    );
}

/// A version named by a checkpoint's name is the newest checkpoint of that name its reader
/// reads: Ada naming a checkpoint of her conversation with Scout as Bo named one of Chat leaves
/// his diff from that name where his checkpoint stands.
#[test]
fn a_checkpoints_name_finds_only_a_checkpoint_its_reader_reads() {
    let Workspace {
        ada,
        general,
        with_scout,
        ..
    } = workspace();
    let general = target(&general);
    let with_scout = target(&with_scout);
    let chat = ada.host.root_of(APP).expect("the chat root");
    let edit = |at: &ResourceRef, who: &str| {
        let trees = trees_of(&ada, &[at]);
        let trees: Vec<&ResourceSpec> = trees.iter().collect();
        let name = HistoryEdit::Checkpoint {
            name: "before lunch".to_owned(),
        };
        tilolang_service::version_edit(&ada.host, &trees, &name, &person(who))
            .expect("the checkpoint");
    };
    edit(&chat, "bo");
    call(
        &ada,
        "send",
        vec![
            Value::resource(&general),
            rich("Lunch again"),
            Value::none(),
        ],
    );
    settle(&ada);
    let sent = listed(&ada, &general, "messages")
        .pop()
        .expect("the new message");
    edit(&with_scout, "ada");
    let trees = trees_of(&ada, &[&chat]);
    let trees: Vec<&ResourceSpec> = trees.iter().collect();
    let diff = HistoryView::Diff {
        from: "before lunch".to_owned(),
        to: None,
    };
    let his = tilolang_service::history(&ada.host, &trees, &diff, &person("bo"));
    assert!(
        format!("{his:?}").contains(&published(&sent)),
        "Bo's diff from his checkpoint names what was sent since: {his:?}"
    );
}

/// A history edit writes only what its actor reads: Bo restoring Ada's conversation with Scout,
/// whose changes are not his, leaves her message exactly as it was. The restore is refused as a
/// version he does not hold, never carried out behind his back; one who reads it all restores it
/// as before.
#[test]
fn bo_s_restore_changes_nothing_of_a_conversation_he_cannot_read() {
    use crate::IntoService as _;
    use tilo_service::Service as _;

    let Workspace {
        ada,
        bo,
        with_scout,
        ..
    } = workspace();
    let with_scout = target(&with_scout);
    let conversation = published(&with_scout);
    // The app's own root, the resource its History edits are addressed to: the conversation is
    // one of the records nested in it.
    let root = published(&ada.host.root_of(APP).expect("the chat root"));
    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    let before = ada
        .host
        .runtime()
        .read(&message, "body")
        .expect("Ada's message reads on her device");
    // The version the conversation was created at, before Ada wrote: a restore to it takes her
    // message away.
    let change = history_of(&ada, "ada", &[&with_scout])
        .iter()
        .find(|version| {
            version["resource"] == serde_json::json!(conversation)
                && version["happened"] == serde_json::json!("created")
        })
        .and_then(|version| version["change"].as_str().map(str::to_owned))
        .expect("the conversation's creation");

    // Bo restores it through the session's service, as `tilo do` does. He may read none of it, so
    // it is refused as a version he does not hold, and nothing of it moves on his device.
    let mut service = bo.into_service("bo");
    service.settle();
    let refused = service
        .invoke_for(
            &tilo_actions::ActionInvoker::person("bo"),
            "",
            &root,
            "restore",
            &crate::args(serde_json::json!({
                "version": change,
                "ids": [conversation, published(&message)],
            })),
        )
        .expect_err("Bo's restore of a conversation he cannot read is refused");
    assert!(
        refused.to_string().contains("not in this record's history"),
        "it is refused as a version he does not hold: {refused}"
    );
    let after = service
        .host()
        .runtime()
        .read(&message, "body")
        .expect("Ada's message is still there after Bo's restore");
    assert_eq!(after, before, "Bo's restore left Ada's message unchanged");

    // One who reads it all restores it: Ada's own restore takes her message away.
    let mut hers = ada.into_service("ada");
    hers.settle();
    hers.invoke_for(
        &tilo_actions::ActionInvoker::person("ada"),
        "",
        &root,
        "restore",
        &crate::args(serde_json::json!({
            "version": change,
            "ids": [conversation, published(&message)],
        })),
    )
    .expect("Ada restores her own conversation");
    let left = hers
        .host()
        .runtime()
        .read(&with_scout, "messages")
        .expect("the conversation's messages read");
    assert_eq!(
        left,
        Value::List(Vec::new()),
        "Ada's restore took her message away"
    );
}

#[test]
fn a_conversation_an_earlier_chat_kept_that_no_person_opened_is_its_one_person_s_alone() {
    let before = device("ada", crate::fixtures::Workspace::new(), &[BEFORE]);
    let all = Value::resource(&before.host.root_of(APP).unwrap());
    before.commit();
    // The app made it by itself, as an automation or a migration does: no person opened it.
    // It names a person: an agent is the pair of its id and its person, and a record no person
    // made names no agent's person.
    let made = call_as(
        &before,
        &Actor::App(AppId::from(APP)),
        "message_person",
        vec![all, Value::Actor(person("bo"))],
    );
    before.commit();
    let with_bo = target(&made);

    let now = chat("ada", before.doc.fork());
    assert!(now.host.migrate() >= 1, "its migration runs");
    settle(&now);
    assert_eq!(
        people(&now, &with_bo),
        [person("bo")],
        "the one person it was with, never everyone"
    );
    assert!(!now.host.runtime().may_read(&person("ada"), &with_bo));
    assert!(now.host.runtime().may_read(&person("bo"), &with_bo));
}

/// A reader field naming an agent whose own grant is smaller than its person's reads none of it:
/// the conversation is refused rather than sealed to the agent's person.
#[test]
fn a_conversation_naming_an_agent_a_denied_grant_stops_is_refused() {
    let mut policy = policy();
    policy.grants.push(Grant::new(
        "scout-denied",
        Grantee::agent("scout", "ada"),
        TreePath::workspace(WORKSPACE),
        KindSet::READ,
        Answer::Deny,
        Grantee::person("ada"),
    ));
    let ada = device_with("ada", policy, crate::fixtures::Workspace::new(), &[CHAT]);
    let all = Value::resource(&ada.host.root_of(APP).unwrap());
    ada.commit();
    let invoked = invoke_as(
        &ada,
        &person("ada"),
        "message_person",
        vec![all, Value::Actor(agent("scout"))],
    );
    let refused = ada.host.store().take_refusal().or_else(|| invoked.err());
    assert!(
        refused
            .as_ref()
            .is_some_and(|why| why.contains("reads none of it")),
        "an agent its grant does not reach places nothing, got {refused:?}"
    );
}

/// What `verb` on the published `root` answers through `service` as `who`, its value left out:
/// what an ask that was refused and one that was done can be compared by.
fn asked(
    service: &mut tilolang_service::ResourceService,
    who: &str,
    root: &str,
    verb: &str,
    arguments: serde_json::Value,
) -> Result<(), String> {
    use tilo_service::Service as _;
    service
        .invoke_for(
            &tilo_actions::ActionInvoker::person(who),
            "",
            root,
            verb,
            &crate::args(arguments),
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// The session's German catalogue, as a device speaking German reads a history answer: the same
/// refusal a person reads in one language must read in the other.
struct GermanWords;

impl tilolang_tilo::runtime::Words for GermanWords {
    fn add(&self, _catalogues: &[(String, String)]) {}

    fn add_used(&self, _catalogues: &[(String, String)]) {}

    fn word(&self, key: &str, _args: &[(String, String)], source: &str) -> String {
        include_str!("../../../sdk/tilo-app-window/locales/de-DE.ftl")
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key} = ")))
            .unwrap_or(source)
            .to_owned()
    }
}

/// A step through history takes back nothing its actor may not read: Bo's undo of a change of
/// Ada's private conversation, by a prefix of the change and by its invocation, takes nothing
/// back and answers as an invocation this history does not hold. Ada's message stays.
#[test]
fn bo_s_undo_takes_back_nothing_of_a_conversation_he_cannot_read() {
    use crate::IntoService as _;
    use tilo_service::Service as _;
    let Workspace {
        ada,
        bo,
        with_scout,
        ..
    } = workspace();
    let with_scout = target(&with_scout);
    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    let sent = history_of(&ada, "ada", &[&with_scout, &message])
        .into_iter()
        .find(|version| {
            version["resource"] == serde_json::json!(published(&message))
                && version["invocation"].is_string()
        })
        .expect("Ada's private send");
    let change = sent["change"].as_str().expect("its change").to_owned();
    let invocation = sent["invocation"]
        .as_str()
        .expect("its invocation")
        .to_owned();
    let prefix = change.get(..8).expect("a change's prefix").to_owned();
    let root = published(&bo.host.root_of(APP).expect("the chat root"));
    let mut service = bo.into_service("bo");
    service.settle();
    let by_step = asked(
        &mut service,
        "bo",
        &root,
        "undo",
        serde_json::json!({ "step": prefix }),
    );
    let by_invocation = asked(
        &mut service,
        "bo",
        &root,
        "undo",
        serde_json::json!({ "invocation": invocation }),
    );
    let absent = asked(
        &mut service,
        "bo",
        &root,
        "undo",
        serde_json::json!({ "invocation": "0".repeat(64) }),
    );
    assert!(
        by_step.is_err(),
        "a step of a conversation Bo does not read is no step of his: {by_step:?}"
    );
    assert_eq!(
        by_step, by_invocation,
        "by a prefix of its change and by its invocation alike"
    );
    assert_eq!(
        by_invocation, absent,
        "and as an invocation this history does not hold"
    );
    let left = service
        .host()
        .runtime()
        .read(&with_scout, "messages")
        .expect("the conversation's messages read");
    let Value::List(left) = left else {
        panic!("its messages are a list");
    };
    assert_eq!(
        left.len(),
        1,
        "Bo's undo took nothing of Ada's conversation back"
    );
}

/// A restore writes only what would change of the records its actor reads: Ada restores the
/// whole of Chat to a version in her History at which Bo's draft, kept from her, already stood
/// as it does now, and it is restored.
#[test]
fn a_whole_restore_writes_only_what_differs_of_what_its_actor_reads() {
    use crate::IntoService as _;
    use tilo_service::Service as _;
    let Workspace { ada, general, .. } = workspace();
    let general_ref = target(&general);
    let root_ref = ada.host.root_of(APP).expect("the chat root");
    // Bo opens the channel: his draft, which Ada does not read, stands from then on.
    call_as(&ada, &person("bo"), "open_channel", vec![general.clone()]);
    settle(&ada);
    let drafts = listed(&ada, &root_ref, "drafts");
    assert!(
        drafts
            .iter()
            .any(|draft| !ada.host.runtime().may_read(&person("ada"), draft)),
        "Bo's draft is kept from Ada: {drafts:?}"
    );
    // Ada renames the channel, so a version in her History stands after Bo's draft.
    call(
        &ada,
        "rename_channel",
        vec![general.clone(), Value::text("renamed")],
    );
    settle(&ada);
    let after_bo_s_draft = history_of(&ada, "ada", &[&general_ref])
        .last()
        .and_then(|version| version["change"].as_str().map(str::to_owned))
        .expect("the rename's version");
    call(&ada, "rename_channel", vec![general, Value::text("again")]);
    settle(&ada);
    let root = published(&root_ref);
    let mut service = ada.into_service("ada");
    service.settle();
    asked(
        &mut service,
        "ada",
        &root,
        "restore",
        serde_json::json!({ "version": after_bo_s_draft }),
    )
    .expect("Ada restores the whole of Chat to a version after Bo's draft");
    assert_eq!(
        service
            .host()
            .runtime()
            .read(&general_ref, "name")
            .expect("the channel's name reads"),
        Value::text("renamed"),
        "the channel's name went back"
    );
    let Value::List(now) = service
        .host()
        .runtime()
        .read(&root_ref, "drafts")
        .expect("the drafts read")
    else {
        panic!("its drafts are a list");
    };
    assert_eq!(
        now.len(),
        drafts.len(),
        "Bo's draft, which stood as it does then, stands"
    );
}

/// What Bo's restore answers given the ids `kept`, `absent` and `readable`, and the version
/// `version`: naming a conversation kept from him, an id that is not there, and a version that
/// is not there.
fn three_restores(
    service: &mut tilolang_service::ResourceService,
    root: &str,
    version: &str,
    (kept, absent, readable): (&str, &str, &str),
) -> (Result<(), String>, Result<(), String>, Result<(), String>) {
    let hidden = asked(
        service,
        "bo",
        root,
        "restore",
        serde_json::json!({ "version": version, "ids": [kept] }),
    );
    let missing = asked(
        service,
        "bo",
        root,
        "restore",
        serde_json::json!({ "version": version, "ids": [absent] }),
    );
    let no_version = asked(
        service,
        "bo",
        root,
        "restore",
        serde_json::json!({ "version": "0".repeat(64), "ids": [readable] }),
    );
    (hidden, missing, no_version)
}

/// Denied equals missing: naming a conversation kept from Bo, an id that is not there, and a
/// version that is not there are answered in the same words, in English and in German.
#[test]
fn a_restore_denied_answers_as_a_restore_of_something_missing() {
    use crate::IntoService as _;
    use tilo_service::Service as _;
    let Workspace {
        bo,
        general,
        with_scout,
        ..
    } = workspace();
    let general_ref = target(&general);
    let with_scout = target(&with_scout);
    let version = history_of(&bo, "bo", &[&general_ref])
        .first()
        .and_then(|version| version["change"].as_str().map(str::to_owned))
        .expect("a version in Bo's History");
    let root = published(&bo.host.root_of(APP).expect("the chat root"));
    let mut service = bo.into_service("bo");
    service.settle();
    let kept = published(&with_scout);
    let absent = format!("{}zz", published(&with_scout));
    let readable = published(&general_ref);
    let (hidden, missing, no_version) =
        three_restores(&mut service, &root, &version, (&kept, &absent, &readable));
    assert!(
        hidden.is_err(),
        "a conversation kept from Bo is not his to restore"
    );
    assert_eq!(
        hidden, missing,
        "a kept conversation answers as an id that is not there"
    );
    assert_eq!(missing, no_version, "and as a version that is not there");
    let english = hidden.expect_err("it is refused");
    service.set_words(std::rc::Rc::new(GermanWords));
    let (hidden, missing, no_version) =
        three_restores(&mut service, &root, &version, (&kept, &absent, &readable));
    assert_eq!(
        hidden, missing,
        "a kept conversation answers as an id that is not there, in German"
    );
    assert_eq!(
        missing, no_version,
        "and as a version that is not there, in German"
    );
    assert_eq!(
        hidden.expect_err("it is refused"),
        "sie steht nicht im Verlauf dieses Datensatzes",
        "the catalogue's German words, not the English source"
    );
    assert_ne!(english, "sie steht nicht im Verlauf dieses Datensatzes");
}

/// What a history verb answers `who` through the session's service, asked of the resource
/// `root`: the value it returned, or why it was refused.
fn answered(
    service: &mut tilolang_service::ResourceService,
    who: &str,
    root: &str,
    verb: &str,
    arguments: serde_json::Value,
) -> Result<Option<serde_json::Value>, String> {
    use tilo_service::Service as _;
    service
        .invoke_for(
            &tilo_actions::ActionInvoker::person(who),
            "",
            root,
            verb,
            &crate::args(arguments),
        )
        .map(|started| match started {
            tilo_service::Started::Done(output) => output.value,
            _ => None,
        })
        .map_err(|error| error.to_string())
}

/// Bo's diff and review of a restore of Chat, from a version in his own History, name nothing of
/// Ada's conversation with Scout, which he does not read, and a version of that conversation
/// answers as one that is not there. Ada's diff from the same version still names her message,
/// and Bo's names his own.
#[test]
fn a_diff_and_a_review_name_nothing_kept_from_their_reader() {
    use crate::IntoService as _;
    use tilo_service::Service as _;
    let Workspace {
        ada,
        bo,
        general,
        with_scout,
        ..
    } = workspace();
    let general = target(&general);
    let with_scout = target(&with_scout);
    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    let version = history_of(&bo, "bo", &[&general])
        .first()
        .and_then(|version| version["change"].as_str().map(str::to_owned))
        .expect("a version in Bo's History");
    let chat = bo.host.root_of(APP).expect("the chat root");
    let his_versions: Vec<String> = history_of(&bo, "bo", &[&chat])
        .into_iter()
        .filter_map(|version| version["change"].as_str().map(str::to_owned))
        .collect();
    // The change that placed her conversation in Chat is in his History of Chat too.
    let hidden = history_of(&ada, "ada", &[&with_scout, &message])
        .into_iter()
        .filter_map(|version| version["change"].as_str().map(str::to_owned))
        .find(|change| !his_versions.contains(change))
        .expect("a version of Ada's conversation kept from Bo");
    let before = listed(&bo, &general, "messages");
    call(
        &bo,
        "send",
        vec![Value::resource(&general), rich("On my way"), Value::none()],
    );
    settle(&bo);
    let his = listed(&bo, &general, "messages")
        .into_iter()
        .find(|sent| !before.contains(sent))
        .expect("Bo's message");
    let root = published(&bo.host.root_of(APP).expect("the chat root"));
    let kept = [published(&with_scout), published(&message)];
    let diff_from = serde_json::json!({ "from": version });

    let mut theirs = ada.into_service("ada");
    theirs.settle();
    let hers = answered(&mut theirs, "ada", &root, "diff", diff_from.clone());
    let hers = format!("{hers:?}");
    assert!(
        hers.contains(kept[1].as_str()),
        "Ada's diff names her message: {hers}"
    );

    let mut service = bo.into_service("bo");
    service.settle();
    let mut ask = |verb: &str, arguments: serde_json::Value| {
        answered(&mut service, "bo", &root, verb, arguments)
    };
    let diff = ask("diff", diff_from);
    let review = ask(
        "review-restore",
        serde_json::json!({ "version": version, "paths": kept }),
    );
    let hidden_diff = ask("diff", serde_json::json!({ "from": hidden }));
    let absent_diff = ask("diff", serde_json::json!({ "from": "0".repeat(64) }));
    let hidden_review = ask(
        "review-restore",
        serde_json::json!({ "version": hidden, "paths": [published(&with_scout)] }),
    );
    let absent_review = ask(
        "review-restore",
        serde_json::json!({ "version": version, "paths": [format!("{}zz", kept[0])] }),
    );
    let said = format!("{diff:?}{review:?}{hidden_diff:?}{hidden_review:?}");
    let leaked: Vec<&String> = kept
        .iter()
        .filter(|id| said.contains(id.as_str()))
        .collect();
    assert!(
        leaked.is_empty(),
        "Bo was shown ids kept from him: {leaked:?}"
    );
    assert!(
        format!("{diff:?}").contains(&published(&his)),
        "Bo's diff names his own message: {diff:?}"
    );
    assert_eq!(
        hidden_diff, absent_diff,
        "a hidden version answers as one that is not there"
    );
    assert_eq!(
        hidden_review, absent_review,
        "a hidden version answers as a record that is not there"
    );
    assert_eq!(
        review, absent_review,
        "a review naming only what is kept from him"
    );
}

/// A review of a restore names the heads only of documents its reader reads: Bo's review of his
/// own message names none of Ada's conversation with Scout, nor does Helper's of her message in
/// General, though Helper asks Ada's own device, whose store and person read that conversation.
#[test]
fn a_review_names_no_head_kept_from_its_reader() {
    use crate::IntoService as _;
    use tilo_service::Service as _;
    let Workspace {
        ada,
        bo,
        general,
        with_scout,
        ..
    } = workspace();
    let general = target(&general);
    let with_scout = target(&with_scout);
    let message = listed(&ada, &with_scout, "messages")
        .pop()
        .expect("Ada's message");
    let hers: Vec<String> = history_of(&ada, "ada", &[&with_scout, &message])
        .into_iter()
        .filter_map(|version| version["change"].as_str().map(str::to_owned))
        .collect();
    assert!(!hers.is_empty(), "Ada's conversation has versions");
    let version = history_of(&bo, "bo", &[&general])
        .first()
        .and_then(|version| version["change"].as_str().map(str::to_owned))
        .expect("a version in Bo's History");
    let before = listed(&bo, &general, "messages");
    call(
        &bo,
        "send",
        vec![Value::resource(&general), rich("On my way"), Value::none()],
    );
    settle(&bo);
    let his = listed(&bo, &general, "messages")
        .into_iter()
        .find(|sent| !before.contains(sent))
        .expect("Bo's message");
    let root = published(&bo.host.root_of(APP).expect("the chat root"));
    let mut service = bo.into_service("bo");
    service.settle();
    let bos = answered(
        &mut service,
        "bo",
        &root,
        "review-restore",
        serde_json::json!({ "version": version, "paths": [published(&his)] }),
    )
    .expect("Bo's review");

    let before = listed(&ada, &general, "messages");
    call(
        &ada,
        "send",
        vec![Value::resource(&general), rich("Lunch?"), Value::none()],
    );
    settle(&ada);
    let lunch = listed(&ada, &general, "messages")
        .into_iter()
        .find(|sent| !before.contains(sent))
        .expect("Ada's message in General");
    let mut theirs = ada.into_service("ada");
    theirs.settle();
    let helpers = theirs
        .invoke_for(
            &tilo_actions::ActionInvoker::agent("helper", "bo"),
            "",
            &root,
            "review-restore",
            &crate::args(serde_json::json!({ "version": version, "paths": [published(&lunch)] })),
        )
        .map(|started| match started {
            tilo_service::Started::Done(output) => output.value,
            _ => None,
        })
        .expect("Helper's review");
    let mut leaked = Vec::new();
    for (who, review) in [("Bo", bos), ("Helper", helpers)] {
        let heads = review
            .as_ref()
            .and_then(|review| review["review"]["live_heads"].as_array().cloned())
            .unwrap_or_else(|| panic!("{who}'s review names heads: {review:?}"));
        assert!(
            !heads.is_empty(),
            "{who}'s review holds the heads of what he reads"
        );
        leaked.extend(
            hers.iter()
                .filter(|head| {
                    heads
                        .iter()
                        .any(|said| said.as_str() == Some(head.as_str()))
                })
                .map(|head| format!("{who}: {head}")),
        );
    }
    assert!(
        leaked.is_empty(),
        "heads kept from their reader: {leaked:?}"
    );
}
