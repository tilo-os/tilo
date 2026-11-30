//! A person's connection run for them by an app's program: the holder records it as they connect
//! it, every host lists it from the workspace's own copy, and it ends when they take it back, the
//! workspace revokes it, or they leave. Nobody records one for anyone else, and one person holds
//! an app's connection at a time.

use tilo_action_policy::roles::connection_id;
use tilo_peer_state::signed_actions::DELEGATE;
use tilo_peer_state::workspace_membership::WorkspaceMembershipCommand;
use tilo_user_identity::DeviceCert;

use super::tests::{hosting_device, test_host};
use super::*;

const DISCORD: &str = "so.tilo.discord";
const MAIL: &str = "so.tilo.mail";

/// `by`'s device signs the delegation of `holder`'s hold on `app`'s connection (`live`), as the
/// governance action asks for it.
async fn delegate(
    workspaces: &Workspaces,
    workspace: &str,
    by: &DeviceCert,
    holder: &DeviceCert,
    app: &str,
    live: bool,
) -> Result<GovernanceCompletion, CollaborationError> {
    let arguments = serde_json::json!({
        "person": hex::encode(holder.user_public_key),
        "app": app,
        "live": live,
    });
    let command = WorkspaceMembershipCommand::of_action(
        DELEGATE,
        arguments.as_object().expect("the arguments are an object"),
    )
    .expect("the arguments name what a delegation needs")
    .expect("a delegation is a change the asking device signs");
    super::fixtures::made_as(workspaces, workspace, by, command).await
}

/// The connections the workspace lists as kept for their holders, by holder and app, sorted.
async fn listed(workspaces: &Workspaces, workspace: &str) -> Vec<(String, String)> {
    let mut listed: Vec<_> = workspaces
        .policy_of(workspace)
        .await
        .expect("the workspace has a policy")
        .delegations()
        .map(|delegation| {
            assert_eq!(
                delegation.connection,
                connection_id(&delegation.app),
                "a delegation names its app's own connection"
            );
            (delegation.holder.clone(), delegation.app.clone())
        })
        .collect();
    listed.sort();
    listed
}

fn person(cert: &DeviceCert) -> String {
    hex::encode(cert.user_public_key)
}

fn held(cert: &DeviceCert, app: &str) -> (String, String) {
    (person(cert), app.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_is_delegated_by_its_holder_alone_and_ends_when_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let workspaces = host.workspaces();
    let workspace = workspaces.create("Shared").await.unwrap().workspace;
    let (_, member) = super::fixtures::admit_device(workspaces, &workspace, &owner, 7).await;
    assert_ne!(person(&member), person(&owner));

    // Connecting the account records the delegation, signed by the holder's own device.
    delegate(workspaces, &workspace, &member, &member, DISCORD, true)
        .await
        .expect("the holder hands their connection to the app");
    let policy = workspaces.policy_of(&workspace).await.unwrap();
    assert!(
        policy
            .delegation(&person(&member), DISCORD, &connection_id(DISCORD))
            .is_some(),
        "the workspace keeps the holder's delegation"
    );

    // Every connection the workspace's people handed over is listed, whoever holds it.
    delegate(workspaces, &workspace, &owner, &owner, MAIL, true)
        .await
        .unwrap();
    let mut both = vec![held(&member, DISCORD), held(&owner, MAIL)];
    both.sort();
    assert_eq!(
        listed(workspaces, &workspace).await,
        both,
        "both are listed"
    );

    // Nobody records a delegation of another's connection: not the workspace's owner, not a
    // member naming the owner.
    for (by, holder) in [(&owner, &member), (&member, &owner)] {
        let refused = delegate(workspaces, &workspace, by, holder, "so.tilo.chat", true).await;
        assert!(
            refused.is_err(),
            "only the holder delegates their connection: {refused:?}"
        );
    }
    // One person holds an app's connection: the owner does not take the member's over.
    let refused = delegate(workspaces, &workspace, &owner, &owner, DISCORD, true).await;
    assert!(refused.is_err(), "the connection is held: {refused:?}");
    assert_eq!(
        listed(workspaces, &workspace).await,
        both,
        "nothing changed"
    );

    // The holder takes theirs back: it is gone, and the other stays.
    delegate(workspaces, &workspace, &member, &member, DISCORD, false)
        .await
        .expect("the holder takes their delegation back");
    assert_eq!(
        listed(workspaces, &workspace).await,
        vec![held(&owner, MAIL)],
        "the delegation the holder took back is gone"
    );

    // A member who may not revoke in the workspace does not end another's delegation.
    let refused = delegate(workspaces, &workspace, &member, &owner, MAIL, false).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(
        listed(workspaces, &workspace).await,
        vec![held(&owner, MAIL)]
    );

    // The workspace's revoke ends one: the owner takes the member's delegation back.
    delegate(workspaces, &workspace, &member, &member, DISCORD, true)
        .await
        .unwrap();
    delegate(workspaces, &workspace, &owner, &member, DISCORD, false)
        .await
        .expect("whoever may revoke in the workspace ends a delegation");
    assert_eq!(
        listed(workspaces, &workspace).await,
        vec![held(&owner, MAIL)],
        "the revoked delegation is gone"
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegation_is_gone_with_its_holder_s_place_in_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let workspaces = host.workspaces();
    let workspace = workspaces.create("Shared").await.unwrap().workspace;
    let (_, member) = super::fixtures::admit_device(workspaces, &workspace, &owner, 7).await;
    delegate(workspaces, &workspace, &member, &member, DISCORD, true)
        .await
        .unwrap();
    assert_eq!(
        listed(workspaces, &workspace).await,
        vec![held(&member, DISCORD)]
    );

    // Removed from the workspace, the holder holds no connection there, and no program acts for
    // them.
    super::fixtures::made_as(
        workspaces,
        &workspace,
        &owner,
        WorkspaceMembershipCommand::Member {
            change: tilo_action_policy::Change::RemoveMember {
                person: person(&member),
            },
        },
    )
    .await
    .expect("the owner removes the member");
    assert!(
        listed(workspaces, &workspace).await.is_empty(),
        "their delegation went with them"
    );
    host.shutdown().await;
}

/// One device writes many delegations into one workspace at the same moment, as a daemon
/// recording the connections its person holds beside what else it writes there does. All land,
/// in an order: the device signs its changes one after the other, never two under one number.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn delegations_from_one_device_at_once_all_land() {
    const APPS: [&str; 8] = [
        MAIL,
        DISCORD,
        "so.tilo.calendar",
        "so.tilo.chat",
        "so.tilo.music",
        "so.tilo.notes",
        "so.tilo.tasks",
        "so.tilo.contacts",
    ];
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let workspaces = host.workspaces().clone();
    let workspace = workspaces.create("Shared").await.unwrap().workspace;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(APPS.len()));
    let announce = |app: &'static str| {
        let (workspaces, workspace, owner, barrier) = (
            workspaces.clone(),
            workspace.clone(),
            owner.clone(),
            barrier.clone(),
        );
        tokio::spawn(async move {
            barrier.wait().await;
            delegate(&workspaces, &workspace, &owner, &owner, app, true).await
        })
    };
    let mut written = Vec::new();
    for app in APPS {
        written.push(announce(app));
    }
    for (app, delegation) in APPS.into_iter().zip(written) {
        delegation
            .await
            .unwrap()
            .unwrap_or_else(|refused| panic!("the delegation of {app} lands: {refused}"));
    }
    let mut all: Vec<_> = APPS.map(|app| held(&owner, app)).into();
    all.sort();
    assert_eq!(
        listed(&workspaces, &workspace).await,
        all,
        "every delegation is kept"
    );
    host.shutdown().await;
}
