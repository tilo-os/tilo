//! A member copy whose workspace ended while its device was away: the device lets it go only on
//! what whoever ended it signed, and keeps it, marked, on its host's word alone.
#![allow(
    clippy::large_futures,
    reason = "a fixture failing is its test failing, and each test keeps the serving device to the end"
)]

use ed25519_dalek::SigningKey;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::ended::WorkspaceDeletion;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use super::super::fixtures::{TestHost, commit_member_change, device_cert, member_service, shared};
use super::super::sync::Status;

/// The root of the person whose device serves every workspace [`shared`] makes: its owner.
const OWNER_ROOT: [u8; 32] = [1; 32];

/// A device that joined a workspace the serving device holds, stopped: the serving device, the
/// member's state and device, and the workspace.
struct Away {
    serving: TestHost,
    member_state: tempfile::TempDir,
    device: (SigningKey, DeviceCert),
    workspace: String,
    _serving_state: tempfile::TempDir,
}

/// A member's device that joined a workspace and stopped.
async fn away(name: &str, seed: u8) -> Away {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), name, seed).await;
    let member = member_service(member_state.path(), device.clone()).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let workspace_id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    member
        .workspaces()
        .wait_member_link(workspace_id)
        .await
        .expect("the member copy's link is up");
    member.shutdown().await;
    Away {
        serving,
        member_state,
        device,
        workspace: created.workspace,
        _serving_state: serving_state,
    }
}

/// A deletion of `workspace` signed by a new device of the person whose root is `root`.
fn deletion_by(root: [u8; 32], workspace: &str) -> WorkspaceDeletion {
    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&root),
        "phone",
        DeviceCapabilities::member(),
    );
    WorkspaceDeletion::signed(
        WorkspaceId::parse(workspace).expect("a workspace id"),
        tilo_clock::unix_now_ns(),
        cert,
        &key,
    )
    .expect("the deletion is signed")
}

/// The member's device back on: its copy dials the serving device again. Waits until the copy of
/// `workspace` stands as `status`.
async fn back(away: &Away, status: Status) -> TestHost {
    let member = member_service(away.member_state.path(), away.device.clone()).await;
    let mut standing = member.workspaces().member_standing();
    let workspace = away.workspace.clone();
    tilo_test_env::within(
        "the copy stands as the serving device's answer makes it",
        standing.wait_for(|standing| standing.get(&workspace) == Some(&status)),
    )
    .await
    .unwrap_or_else(|_| {
        panic!("the copies' standing closed before {workspace} stood as {status:?}")
    });
    member
}

/// Wait until `member` keeps nothing of `workspace`.
async fn let_go(member: &TestHost, workspace: &str) {
    let copies = member.workspaces().clone();
    let workspace = workspace.to_owned();
    tilo_test_env::within("the copy is let go", async move {
        while copies.state(&workspace).await.is_some() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Whether `member` still holds `workspace` and can read it: the name its governance records.
async fn still_readable(member: &TestHost, workspace: &str, name: &str) -> bool {
    member
        .workspaces()
        .state(workspace)
        .await
        .is_some_and(|state| state.governance().workspace_name().as_deref() == Some(name))
}

/// The owner deletes the workspace while a member's device is away: back, the device is refused
/// as admitted nowhere and told of the deletion the owner's device signed, checks it against the
/// owner its copy names, and lets the copy go as deleted by its owner.
#[tokio::test]
async fn an_away_device_lets_go_a_workspace_its_owner_deleted() {
    let away = away("Deleted", 41).await;
    let deletion = deletion_by(OWNER_ROOT, &away.workspace);
    away.serving
        .workspaces()
        .delete(&away.workspace, Some(deletion))
        .await
        .expect("the owner's deletion is kept");

    let member = back(&away, Status::Deleted).await;
    let_go(&member, &away.workspace).await;
}

/// A host hands on a deletion that a device of someone other than the owner signed: the device
/// refuses it and keeps its copy, readable, marked as one its host no longer admits it to.
#[tokio::test]
async fn a_deletion_the_owner_did_not_sign_keeps_the_copy() {
    let away = away("Forged", 42).await;
    let forged = deletion_by([9; 32], &away.workspace);
    away.serving
        .workspaces()
        .delete(&away.workspace, Some(forged))
        .await
        .expect("the host keeps what it was handed");

    let member = back(&away, Status::NotAdmitted).await;
    assert!(
        still_readable(&member, &away.workspace, "Forged").await,
        "the copy stays, and what it holds reads"
    );
}

/// The site deletes the workspace on its own call, with no deletion of its owner's: the device it
/// turns away hears a bare refusal, keeps its copy readable and marks it as one its host no
/// longer admits it to.
#[tokio::test]
async fn a_sites_own_deletion_keeps_the_copy_marked() {
    let away = away("Site's own", 43).await;
    away.serving
        .workspaces()
        .delete(&away.workspace, None)
        .await
        .expect("the site deletes the workspace");

    let member = back(&away, Status::NotAdmitted).await;
    assert!(
        still_readable(&member, &away.workspace, "Site's own").await,
        "the copy stays, and what it holds reads"
    );
}

/// The owner removes a member while their device is away: back, the device is refused as
/// admitted nowhere and handed the membership operation that removed its person, judges it by the
/// membership its copy holds, and lets the copy go as removed.
#[tokio::test]
async fn an_away_device_lets_go_a_workspace_that_removed_its_person() {
    let away = away("Removed", 44).await;
    let person = away.device.1.user_public_key;
    commit_member_change(
        away.serving.workspaces(),
        &away.workspace,
        tilo_action_policy::Change::RemoveMember {
            person: hex::encode(person),
        },
    )
    .await
    .expect("the owner removes the member");

    let member = back(&away, Status::Removed).await;
    let_go(&member, &away.workspace).await;
}
