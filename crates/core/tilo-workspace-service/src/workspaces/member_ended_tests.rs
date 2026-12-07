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
    let (away, member) = joined(name, seed).await;
    member.shutdown().await;
    away
}

/// A member's device that joined a workspace, still on: what [`away`] is before it stops.
async fn joined(name: &str, seed: u8) -> (Away, TestHost) {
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
    let away = Away {
        serving,
        member_state,
        device,
        workspace: created.workspace,
        _serving_state: serving_state,
    };
    (away, member)
}

/// A new device of the person whose root is `root`.
fn phone(root: [u8; 32]) -> (SigningKey, DeviceCert) {
    device_cert(
        &SigningKey::from_bytes(&root),
        "phone",
        DeviceCapabilities::member(),
    )
}

/// A deletion of `workspace` that `device` signed as made at `at_ns`.
fn deletion_at(device: (SigningKey, DeviceCert), workspace: &str, at_ns: u64) -> WorkspaceDeletion {
    let (key, cert) = device;
    WorkspaceDeletion::signed(
        WorkspaceId::parse(workspace).expect("a workspace id"),
        at_ns,
        cert,
        &key,
    )
    .expect("the deletion is signed")
}

/// A deletion of `workspace` signed now by a new device of the person whose root is `root`.
fn deletion_by(root: [u8; 32], workspace: &str) -> WorkspaceDeletion {
    deletion_at(phone(root), workspace, tilo_clock::unix_now_ns())
}

/// The member's device back on: its copy dials the serving device again. Waits until the copy of
/// `workspace` stands as the serving device's answer makes it, which must be `status`.
async fn back(away: &Away, status: Status) -> TestHost {
    let member = member_service(away.member_state.path(), away.device.clone()).await;
    stands(&member, away, status).await;
    member
}

/// Wait until `member`'s copy of `away`'s workspace stands as the serving device's answer makes
/// it, which must be `status`.
async fn stands(member: &TestHost, away: &Away, status: Status) {
    let mut standing = member.workspaces().member_standing();
    let workspace = away.workspace.clone();
    let stood = *tilo_test_env::within(
        "the copy stands as the serving device's answer makes it",
        standing.wait_for(|standing| {
            standing.get(&workspace).is_some_and(|stood| {
                matches!(
                    stood,
                    Status::NotAdmitted | Status::Deleted | Status::Removed
                )
            })
        }),
    )
    .await
    .unwrap_or_else(|_| panic!("the copies' standing closed before {workspace} stood"))
    .get(&workspace)
    .expect("the copy stands");
    assert_eq!(
        stood, status,
        "the copy of {workspace} stands as its host's answer makes it"
    );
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
        .delete(
            &away.workspace,
            deletion.signer.user_public_key,
            Some(deletion),
        )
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
        .delete(
            &away.workspace,
            away.serving.workspaces().device_person(),
            Some(forged),
        )
        .await
        .expect("the host keeps what it was handed");

    let member = back(&away, Status::NotAdmitted).await;
    assert!(
        still_readable(&member, &away.workspace, "Forged").await,
        "the copy stays, and what it holds reads"
    );
}

/// A deletion signed with an agent's grant the owner certified, even one reaching all their
/// workspaces, acts for the owner and ends nothing: the device keeps its copy, readable, marked as
/// one its host no longer admits it to.
#[tokio::test]
async fn a_deletion_an_agents_grant_signed_keeps_the_copy() {
    let away = away("Asked", 49).await;
    let grant = device_cert(
        &SigningKey::from_bytes(&OWNER_ROOT),
        "agent",
        DeviceCapabilities::agent_grant(tilo_user_identity::AgentScope::AllWorkspaces),
    );
    let by_grant = deletion_at(grant, &away.workspace, tilo_clock::unix_now_ns());
    away.serving
        .workspaces()
        .delete(
            &away.workspace,
            by_grant.signer.user_public_key,
            Some(by_grant),
        )
        .await
        .expect("the host keeps what it was handed");

    let member = back(&away, Status::NotAdmitted).await;
    assert!(
        still_readable(&member, &away.workspace, "Asked").await,
        "the copy stays, and what it holds reads"
    );
}

/// A revocation of `phone`, the owner's device, signed by the owner's root now.
fn revoked(phone: &DeviceCert) -> tilo_user_identity::RevocationEntry {
    reported(phone, tilo_user_identity::RevocationReason::Stolen)
}

/// A revocation of `phone`, the owner's device, for `reason`, signed by the owner's root now.
fn reported(
    phone: &DeviceCert,
    reason: tilo_user_identity::RevocationReason,
) -> tilo_user_identity::RevocationEntry {
    let mut revocation = tilo_user_identity::RevocationEntry {
        user_public_key: phone.user_public_key,
        revoked_device_public_key: phone.device_public_key,
        revoked_at_ns: tilo_clock::unix_now_ns(),
        reason,
        signature: [0; 64],
    };
    tilo_user_identity::sign_revocation_entry(
        &mut revocation,
        &SigningKey::from_bytes(&OWNER_ROOT),
    )
    .expect("the owner's root signs the revocation");
    revocation
}

/// The owner revokes `phone` on the serving device, and the governance carries it to `member`'s
/// copy: waits until the copy holds it.
async fn revoke_synced(away: &Away, member: &TestHost, phone: &DeviceCert) {
    away.serving
        .workspaces()
        .take_revocations(vec![revoked(phone)])
        .await
        .expect("the owner's device takes the revocation in");
    let copies = member.workspaces().clone();
    let (workspace, phone) = (away.workspace.clone(), phone.clone());
    tilo_test_env::within("the copy's governance carries the revocation", async move {
        while !copies
            .state(&workspace)
            .await
            .is_some_and(|state| state.governance().signer_revoked(&phone))
        {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// The owner revokes a stolen phone, and the workspace's governance carries the revocation to a
/// member's copy just before the member's device stops. The phone then signs a deletion dated
/// before its revocation: the device back from disk refuses it, and keeps its copy, readable,
/// marked as one its host no longer admits it to.
#[tokio::test]
async fn a_deletion_a_revoked_device_backdated_keeps_the_copy() {
    let (away, member) = joined("Stolen", 45).await;
    let (key, cert) = phone(OWNER_ROOT);
    revoke_synced(&away, &member, &cert).await;
    member.shutdown().await;
    let backdated = deletion_at(
        (key, cert),
        &away.workspace,
        tilo_clock::unix_now_ns() - 3_600_000_000_000,
    );
    away.serving
        .workspaces()
        .delete(
            &away.workspace,
            backdated.signer.user_public_key,
            Some(backdated),
        )
        .await
        .expect("the host keeps what it was handed");

    let member = back(&away, Status::NotAdmitted).await;
    assert!(
        still_readable(&member, &away.workspace, "Stolen").await,
        "the copy stays, and what it holds reads"
    );
}

/// A revocation the copy's governance took in just before its device stopped is in force when the
/// device starts again, with no device left to sync it from: the copy kept it as it came.
#[tokio::test]
async fn a_revocation_synced_before_a_stop_holds_after_it() {
    let (away, member) = joined("Kept", 46).await;
    let (_, cert) = phone(OWNER_ROOT);
    revoke_synced(&away, &member, &cert).await;
    member.shutdown().await;
    let Away {
        serving,
        member_state,
        device,
        workspace,
        _serving_state,
    } = away;
    serving.shutdown().await;

    let member = member_service(member_state.path(), device).await;
    let state = member
        .workspaces()
        .state(&workspace)
        .await
        .expect("the copy opens again");
    assert!(
        state.governance().signer_revoked(&cert),
        "the revocation the copy synced is still in force"
    );
}

/// The owner retires a phone and later reports it stolen, both on the serving device. A member's
/// device that heard neither announcement learns both from the workspace's governance alone: its
/// copy refuses the phone from the retirement on, and reads it as stolen since the later report.
#[tokio::test]
async fn a_copy_that_missed_the_announcement_learns_a_later_stolen_report() {
    use tilo_user_identity::RevocationReason;

    let (away, member) = joined("Raised", 47).await;
    let (_, cert) = phone(OWNER_ROOT);
    let retired = reported(&cert, RevocationReason::Retired);
    let stolen = reported(&cert, RevocationReason::Stolen);
    for entry in [&retired, &stolen] {
        away.serving
            .workspaces()
            .take_revocations(vec![entry.clone()])
            .await
            .expect("the owner's device takes the revocation in");
    }
    let copies = member.workspaces().clone();
    let workspace = away.workspace.clone();
    let (root, device) = (cert.user_public_key, cert.device_public_key);
    let held = tilo_test_env::within("the copy's governance carries the stolen report", async {
        loop {
            let held = copies
                .state(&workspace)
                .await
                .map(|state| state.governance().revocations());
            if let Some(held) = held.filter(|held| {
                held.reported(&root, &device)
                    .is_some_and(|entry| entry.reason == RevocationReason::Stolen)
            }) {
                return held;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(held.reported(&root, &device), Some(&stolen));
    assert_eq!(
        held.revoked_at(&root, &device),
        Some(retired.revoked_at_ns),
        "the phone is refused from its retirement on"
    );
    assert!(
        member.workspaces().revocations().is_empty(),
        "the member's device heard no announcement"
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
        .delete(
            &away.workspace,
            away.serving.workspaces().device_person(),
            None,
        )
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
