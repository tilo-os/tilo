//! A change's Automerge actor is chosen by whoever writes it. Before admission bound it, a member
//! could set the actor to another device's key, make a change, and sync it: nothing between the
//! frame and the document compared the actor with the device that signed it, and a workspace
//! rebase read that actor as authorship. These are the sync and rebase cases: a member's change
//! is admitted by the device its operation names though another device relays it, an operation a
//! copy holds is not written again as its author's new change, a host's change is its host
//! actor's, and a change of an older generation waits rather than being refused.

use automerge::{ROOT, transaction::Transactable as _};
use tilo_peer_state::fixture::{
    Founding, WORKSPACE, add_member_with, at, device, now_ns, origin, sign_pending,
};
use tilo_peer_state::members::{
    MembershipOpCommand, SignedMembershipOp, heads, op::pending_writes, ops, put_op,
};
use tilo_peer_state::workspace::GovernanceRow;
use tilo_peer_state::workspace_host_actor_at;

/// The address `cert`'s device signs for itself as a host of this workspace.
fn host_address(
    (key, cert): (&ed25519_dalek::SigningKey, &tilo_user_identity::DeviceCert),
) -> tilo_workspace_join::TransportHint {
    let workspace = tilo_server_protocol::WorkspaceId::parse(WORKSPACE).unwrap();
    let hint = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1 {
        version: 1,
        holds_keys: true,
        runs_work: true,
        takes_members_work: false,
        label: String::new(),
        cloud: false,
        origin: None,
        workspace_id: workspace,
        endpoint_addr: iroh_base::EndpointAddr::new(
            iroh_base::EndpointId::from_bytes(&cert.device_public_key).unwrap(),
        ),
        user_public_key: cert.user_public_key,
        device_certificate: cert.clone(),
        packet_relay_url: "iroh:direct".into(),
    };
    tilo_workspace_join::sign_transport_hint(
        tilo_workspace_join::TRANSPORT_IROH_WORKSPACE_HOST_ENDPOINT_ADDR_V1,
        serde_json::to_string(&hint).unwrap(),
        cert.clone(),
        cert.device_public_key,
        key,
    )
    .unwrap()
}

/// A member's change is admitted by the device its operation names, whichever device relays it:
/// another person's device carries it to the owner, and the member's signed operation is the
/// author.
#[test]
fn a_relayed_members_change_is_admitted_by_its_operations_author() {
    let (owner_key, owner_cert) = device(1, 2);
    let mut owner = Founding::by(&(owner_key.clone(), owner_cert)).peer();
    let (relay_key, _relay_cert, _) = add_member_with(&mut owner, &owner_key, at(), 5, 6);
    let (member_key, member_cert, _) = add_member_with(&mut owner, &owner_key, at(), 2, 4);

    // The member's own change: the actor its device writes, and an operation signed by it.
    let mut written = owner.admitted_workspace().unwrap().clone();
    written.set_actor(owner.workspace_actor_in(&member_cert.device_public_key, 0));
    let signed = SignedMembershipOp::signed_writing(
        WORKSPACE,
        &member_cert,
        &member_key,
        (
            heads(&ops(&written, WORKSPACE)),
            u64::try_from(
                at().duration_since(web_time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            )
            .unwrap(),
        ),
        MembershipOpCommand::Project {
            changes: Vec::new(),
        },
        Some(pending_writes(&written).unwrap()),
    )
    .unwrap();
    put_op(&mut written, &signed).unwrap();
    sign_pending(&mut written, &member_key);
    let held = owner.workspace_heads().unwrap();
    let relays: Vec<Vec<u8>> = written
        .get_changes(&held)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    let hash = automerge::Change::try_from(relays[0].as_slice())
        .unwrap()
        .hash();

    // Another member's device hands it on, as a member relays what a peer wrote.
    owner
        .receive_from(
            origin(&relay_key),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes: relays,
                workspace: WORKSPACE.to_owned(),
            },
            at(),
        )
        .expect("the member's signed change is the member's, though the owner relayed it");
    assert!(owner.workspace_holds_change(&hash));
}

/// An operation a copy already holds is not written again: re-putting it makes no operation, so
/// no change can carry it a second time and be read as its author's new one. The change that
/// first carries an operation is the only one that can.
#[test]
fn an_operation_a_copy_holds_is_not_written_again_by_a_replay() {
    let (owner_key, owner_cert) = device(1, 2);
    let (relay_key, relay_cert) = device(1, 3);
    let mut owner = Founding::by(&(owner_key.clone(), owner_cert.clone()))
        .with([&relay_cert])
        .peer();

    // The owner's own operation, in a change of its own, taken in from its other device.
    let before_ops = ops(owner.admitted_workspace().unwrap(), WORKSPACE).len();
    let mut signed = owner.admitted_workspace().unwrap().clone();
    signed.set_actor(owner.workspace_actor_in(&owner_cert.device_public_key, 0));
    let op = SignedMembershipOp::signed_writing(
        WORKSPACE,
        &owner_cert,
        &owner_key,
        (heads(&ops(&signed, WORKSPACE)), now_ns()),
        MembershipOpCommand::Project {
            changes: Vec::new(),
        },
        Some(pending_writes(&signed).unwrap()),
    )
    .unwrap();
    put_op(&mut signed, &op).unwrap();
    sign_pending(&mut signed, &owner_key);
    let held = owner.workspace_heads().unwrap();
    let own: Vec<Vec<u8>> = signed
        .get_changes(&held)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    owner
        .receive_from(
            origin(&relay_key),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes: own,
                workspace: WORKSPACE.to_owned(),
            },
            at(),
        )
        .expect("the owner's own signed change is taken in");
    let operations = ops(owner.admitted_workspace().unwrap(), WORKSPACE).len();
    assert_eq!(
        operations,
        before_ops + 1,
        "the workspace holds the signed operation once"
    );

    // A member copies the workspace and re-puts that operation under the owner's actor.
    let mut replay = owner.admitted_workspace().unwrap().clone();
    replay.set_actor(owner.workspace_actor_in(&owner_cert.device_public_key, 0));
    put_op(&mut replay, &op).unwrap();
    assert!(
        replay.commit().is_none(),
        "re-putting an operation a copy holds writes no change"
    );
    assert!(
        replay
            .get_changes(&owner.workspace_heads().unwrap())
            .is_empty()
    );
    assert_eq!(
        ops(owner.admitted_workspace().unwrap(), WORKSPACE).len(),
        operations,
        "the copy holds the owner's operation once"
    );
}

/// A host's own change, written under its host actor, is admitted: a device's host copy writes as
/// that device, whichever copy of theirs it is.
#[test]
fn a_hosts_change_is_admitted_under_its_host_actor() {
    let (owner_key, owner_cert) = device(1, 2);
    let (host_key, host_cert) = device(1, 3);
    let mut owner = Founding::by(&(owner_key.clone(), owner_cert))
        .with([&host_cert])
        .peer();
    // The device keeps the workspace: the address it signed names it a host, as the owner's
    // governance records it.
    let address = host_address((&host_key, &host_cert));
    assert!(
        owner
            .governance_mut()
            .author_keeping_device(&address, &owner_key, at())
            .unwrap()
    );
    let mut host = owner.admitted_workspace().unwrap().clone();
    host.set_actor(workspace_host_actor_at(&host_cert.device_public_key, 0));
    host.put(ROOT, "scratch", "from-the-host").unwrap();
    let op = SignedMembershipOp::signed_writing(
        WORKSPACE,
        &host_cert,
        &host_key,
        (heads(&ops(&host, WORKSPACE)), now_ns()),
        MembershipOpCommand::Project {
            changes: Vec::new(),
        },
        Some(pending_writes(&host).unwrap()),
    )
    .unwrap();
    put_op(&mut host, &op).unwrap();
    sign_pending(&mut host, &host_key);
    let held = owner.workspace_heads().unwrap();
    let changes: Vec<Vec<u8>> = host
        .get_changes(&held)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();
    owner
        .receive_from(
            origin(&host_key),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes,
                workspace: WORKSPACE.to_owned(),
            },
            at(),
        )
        .expect("a host's own change under its host actor is admitted");
}

/// A change of the generation a base replaced, arriving after the receiver adopted the base,
/// waits: it is not judged at the new generation and refused as forbidden.
#[test]
fn a_change_of_an_older_generation_waits_rather_than_being_refused() {
    let (owner_key, owner_cert) = device(1, 2);
    let (admin_key, admin_cert) = device(1, 3);
    let mut owner = Founding::by(&(owner_key.clone(), owner_cert.clone()))
        .with([&admin_cert])
        .peer();
    let lagging = owner.admitted_workspace().unwrap().clone();
    assert!(
        owner
            .compact_workspace(&admin_cert, &admin_key, at())
            .unwrap()
    );

    let mut old = lagging;
    old.set_actor(owner.workspace_actor_in(&owner_cert.device_public_key, 0));
    let previous = old.get_heads();
    old.put(ROOT, "presets_v1", "from-before-the-base").unwrap();
    let op = SignedMembershipOp::signed_writing(
        WORKSPACE,
        &owner_cert,
        &owner_key,
        (heads(&ops(&old, WORKSPACE)), now_ns()),
        MembershipOpCommand::Governance {
            rows: vec![GovernanceRow::Settings],
        },
        Some(pending_writes(&old).unwrap()),
    )
    .unwrap();
    put_op(&mut old, &op).unwrap();
    sign_pending(&mut old, &owner_key);
    let changes: Vec<Vec<u8>> = old
        .get_changes(&previous)
        .iter()
        .map(|change| change.raw_bytes().to_vec())
        .collect();

    owner
        .receive_from(
            origin(&admin_key),
            neighbour_wire::NeighbourMsg::SyncResp {
                changes,
                workspace: WORKSPACE.to_owned(),
            },
            at(),
        )
        .expect("a change of an older generation waits, never refused as forbidden");
}
