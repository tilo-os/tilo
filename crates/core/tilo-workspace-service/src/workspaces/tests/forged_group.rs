//! A change's entry can say it was one step of a group of actions. Each action that group names is
//! one its author must hold: a member denied an action makes none of its writes by stamping a
//! change as part of a group that names it.
#![allow(
    clippy::large_futures,
    reason = "a fixture failing is its test failing, and each test keeps the serving device to the end"
)]

use std::collections::BTreeMap;

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};
use tilo_actions::{ActionKey, Did};
use tilo_resource_store::Stamp;

use super::super::MemberDevice;
use super::super::fixtures::{
    commit_member_change, group_keys, shared, test_host_holding, write_store,
};

const APP: &str = "test.issues";
const KIND: &str = "tl.test.issues.Issue";

/// An issue whose `state` is a storage unit of its own: `rename` writes its name, and only
/// `close` writes its state.
fn declare_issues(workspaces: &super::super::Workspaces) {
    let surface = collab_types::surface::canonical(&serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": KIND,
            "label": "Issue",
            "version": 1,
            "fields": [
                {"path": "name", "type": "text"},
                {"path": "state", "type": "text", "unit": true},
            ],
            "verbs": [
                {"id": "rename", "kind": "undoable"},
                {"id": "close", "kind": "undoable", "writes": ["state"]},
            ],
        }],
    }))
    .into_bytes();
    workspaces.declare_package_surface(APP, &surface);
}

/// A write of issue `id` holding `fields`, stamped as `verb` by `person`, and as one step of the
/// group of `group`'s actions when it names any.
fn issue(id: &str, fields: &[(&str, &str)], verb: &str, group: &[&str], person: &str) -> Command {
    let context = (!group.is_empty()).then(|| {
        Box::new(tilo_actions::ActionContext {
            what: Some(Did::group(
                group
                    .iter()
                    .map(|action| Did::verb(ActionKey::new(APP, KIND, *action), [])),
            )),
            ..tilo_actions::ActionContext::default()
        })
    });
    Command::Put {
        kind: KIND.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: collab_types::EVERY_MEMBER.to_owned(),
            parent: None,
            order: None,
            fields: fields
                .iter()
                .map(|(field, value)| ((*field).to_owned(), Cell::One(Value::from(*value))))
                .collect::<BTreeMap<_, _>>(),
            read: None,
        },
        stamp: Stamp {
            verb: verb.to_owned(),
            invoker: person.to_owned(),
            invocation: format!("{verb}-{id}"),
            at: "2026-12-09T12:00:00Z".to_owned(),
            context,
            ..Stamp::default()
        },
    }
}

/// A member the workspace denies `close`: closing an issue is refused, and so is a `rename` whose
/// entry says it was one step with a `close`, or with a verb the platform writes under, that
/// closes it. Renaming, alone or as a group of
/// actions they hold, stands.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one workspace, the member it denies `close`, and the writes judged under that denial"
)]
async fn a_group_naming_an_action_its_author_is_denied_is_refused() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Issues", 31).await;
    let workspace = created.workspace.clone();
    let member = test_host_holding(member_state.path(), &key, &cert, group_keys()).await;
    member
        .workspaces()
        .set_member_device(std::sync::Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: std::sync::Arc::new(key.clone()),
        }));
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    declare_issues(serving.workspaces());
    declare_issues(member.workspaces());
    super::super::fixtures::runs_app(serving.workspaces(), &workspace, APP)
        .await
        .expect("the workspace runs the app");
    let person = hex::encode(cert.user_public_key);
    let close = tilo_action_policy::TreePath::workspace(&workspace)
        .app(APP)
        .kind(KIND)
        .action("close");
    commit_member_change(
        serving.workspaces(),
        &workspace,
        tilo_action_policy::Change::Grant(tilo_action_policy::Grant::new(
            "no-closing",
            tilo_action_policy::Grantee::person(&person),
            close.clone(),
            tilo_action_types::KindSet::UNDOABLE,
            tilo_action_policy::Answer::Deny,
            tilo_action_policy::Grantee::role(tilo_action_policy::Role::Owner),
        )),
    )
    .await
    .expect("the owner denies the member `close`");
    let copies = member.workspaces().clone();
    let copy = workspace.clone();
    let device = cert.device_public_key;
    tilo_test_env::within(
        "the member's copy reads the app and `close` denied",
        async move {
            loop {
                let running = copies.app_versions(&copy).await.unwrap_or_default();
                let runs = running.iter().any(|installed| installed.release.app == APP);
                let denied = runs
                    && copies.state(&copy).await.is_some_and(|state| {
                        state
                            .permissions(device, tilo_clock::wall())
                            .is_ok_and(|access| {
                                !access.allows(
                                    &close,
                                    tilo_action_types::ActionKind::Undoable,
                                    tilo_clock::wall(),
                                )
                            })
                    });
                if denied {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    let write = |command| write_store(member.workspaces(), &workspace, APP, command);

    write(issue("a", &[("name", "Leak")], "rename", &[], &person))
        .await
        .expect("a rename the member holds is written");
    write(issue(
        "b",
        &[("name", "Drip")],
        "rename",
        &["rename"],
        &person,
    ))
    .await
    .expect("a group of actions the member holds is written");
    let closed = write(issue("a", &[("state", "closed")], "close", &[], &person)).await;
    assert!(closed.is_err(), "closing is refused: {closed:?}");
    let forged = write(issue(
        "a",
        &[("name", "Leak"), ("state", "closed")],
        "rename",
        &["rename", "close"],
        &person,
    ))
    .await;
    assert!(
        forged.is_err(),
        "a rename that says it was one step with a `close` closes nothing: {forged:?}"
    );
    // A history mark is every member's to make, and writes nothing: one that says it was one
    // step with a `close` is no way past the denial either.
    let marked = write(issue(
        "b",
        &[("state", "closed")],
        "describe",
        &["describe", "close"],
        &person,
    ))
    .await;
    assert!(
        marked.is_err(),
        "a mark that says it was one step with a `close` closes nothing: {marked:?}"
    );
    // No app declares a verb the platform writes under, which writes any field: a group that
    // names one is no group of an app's actions, and is refused as `close` is, in its words.
    let mut otherwise = Vec::new();
    for (verb, group) in [
        ("rename", ["rename", "$undo"]),
        ("describe", ["describe", "$invocation"]),
    ] {
        let forged = write(issue("a", &[("state", "closed")], verb, &group, &person)).await;
        if forged != closed {
            otherwise.push((group, forged));
        }
    }
    assert!(
        otherwise.is_empty(),
        "refused as closing is ({closed:?}), these were not: {otherwise:?}"
    );
    member.shutdown().await;
    serving.shutdown().await;
}
