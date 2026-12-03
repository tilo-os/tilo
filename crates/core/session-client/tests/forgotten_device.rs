//! A host that forgets a guest: a host whose state was reset (its identity
//! and address kept) no longer has the workspace the guest is in, so it turns
//! the guest away there. The page reads `not-admitted` on that workspace, for
//! the person to join again, and its session holds nothing else back for it.

#![allow(
    clippy::significant_drop_tightening,
    reason = "the test holds its host for the length of a step"
)]

use tilo_session_client::Outbox as _;
use tilo_user_identity::{DeviceCapabilities, UserIdentity};

use crate::support::{
    HostSettings, arrive_under, enrol, restart_host, start_host_serving, wait_for,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reset_host_refuses_its_forgotten_guest() {
    let (root, _) = UserIdentity::generate("Ada", 1);
    let host_device = enrol(&root, "home-server", DeviceCapabilities::member());
    let (guest_root, _) = UserIdentity::generate("Guest", 1);
    let state = tempfile::tempdir().unwrap();
    let host = start_host_serving(
        &root,
        &host_device,
        state.path(),
        "127.0.0.1:0".parse().unwrap(),
        HostSettings {
            guests: &[guest_root.verifying_key().to_bytes()],
            ..HostSettings::default()
        },
    )
    .await;
    // The guest is in a workspace of the host's: its entry is open, and the guest's page
    // enters through it and joins.
    let workspaces = host.server.workspaces().unwrap();
    let club = workspaces.create("Club").await.unwrap();
    workspaces
        .found_entry(&club.workspace, &host_device.cert, |entry| {
            entry.listing = Some(tilo_action_policy::ListingPolicy {
                description: "The club".into(),
                default_role: tilo_server_protocol::workspaces::Role::Editor,
            });
        })
        .await
        .unwrap();
    let peer = arrive_under(
        host.iroh(),
        &guest_root,
        &host_device.cert,
        &club.workspace,
        "Guest",
    )
    .await;
    peer.send(tilo_session_client::Cmd::Join(club.workspace_id))
        .unwrap();
    crate::support::admitted_to(&peer, club.workspace_id).await;

    // The host's state is reset: the same identity and web certificate, its
    // ports the kernel's to pick again, and nothing of the guest or its workspace.
    drop(host.web);
    host.server.shutdown().await;
    let reset = tempfile::tempdir().unwrap();
    std::fs::copy(
        state.path().join("web-certificate"),
        reset.path().join("web-certificate"),
    )
    .unwrap();
    let host = restart_host(&root, &host_device, reset.path()).await;
    // The refusal is the workspace's own: the club reads not admitted and the page says why,
    // while the session stays connected for whatever else it takes part in.
    let refused = wait_for("the reset host to refuse the guest", || {
        let snapshot = peer.snapshot();
        let admitted = peer.status().workspaces.get(&club.workspace_id).copied();
        async move {
            (snapshot.error_code == Some("not-admitted") && admitted == Some(false))
                .then_some(snapshot)
        }
    })
    .await;
    assert!(
        refused.error.is_some(),
        "the page says why the club turned it away"
    );
    // One workspace's refusal stops nothing beside its own link: the session is not failed, and
    // the club waits on its governance rather than reading as taken part in.
    assert_eq!(refused.phase, "admitting");
    // Nothing was carried for the guest: the reset host keeps no workspace for it.
    assert!(
        host.server.workspaces().unwrap().ids().await.is_empty(),
        "the reset host keeps nothing for the guest it refused"
    );
    peer.close();
    host.server.shutdown().await;
}
