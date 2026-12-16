//! A change's Automerge actor is chosen by whoever writes it. Before admission bound it, a member
//! could set the actor to another device's key, make a change, and sync it: nothing between the
//! frame and the document compared the actor with the device that signed it, and a workspace
//! rebase read that actor as authorship. These are the cases a signed change still takes: a
//! host's change is its host actor's, and a change of an older generation waits rather than being
//! refused.

use automerge::{ROOT, transaction::Transactable as _};
use tilo_peer_state::fixture::{Founding, WORKSPACE, at, device, now_ns, origin, sign_pending};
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
        &host_cert,
        &host_key,
        (heads(&ops(&host)), now_ns()),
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
        &owner_cert,
        &owner_key,
        (heads(&ops(&old)), now_ns()),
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
