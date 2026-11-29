//! The mark a device that keeps the person's root writes into a workspace's record of asked
//! calls reaches the device that asked: the record is how the answer travels, so a mark that
//! stays where it was written leaves the asker waiting for a root that already ran the call.

use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{
    RootIn, TestGroupKeys, device_cert, hosting_device, persons_root, test_host_holding,
    test_host_holding_as_member,
};

/// The device that asks keeps a call for the person's root, the root's device takes it and marks
/// it, and the asker reads that mark.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mark_the_root_writes_reaches_the_device_that_asked() {
    // The device that asks, hosting the workspace: its record of asked calls is kept here.
    let asking_state = tempfile::tempdir().unwrap();
    let (asking_key, asking_cert) = hosting_device();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    let workspace = asking.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    // The root's device is admitted here, so this host serves an address to reach it at.
    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    asking
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("the root's device is admitted to the workspace");
    let at = asking
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the root's device")
        .remove(0);
    // The root's device keeps a copy of the workspace and runs what waits for the root.
    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    let kept = root.workspaces().hold_as_members([(id, vec![at])]).await;
    assert!(
        kept.is_empty(),
        "the root's device keeps the workspace: {kept:?}"
    );
    root_keys.hand_every_member_of(&asking_keys, &workspace);
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");

    // The asker keeps a call for the root, and waits for a device that keeps the root to reach it.
    let request = tilo_actions::remote::InvokeRequest::plain(
        tilo_server_protocol::device_tickets::target("issue"),
        serde_json::Map::new(),
    );
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(60), Duration::from_secs(300)),
                )
                .await;
        })
    };
    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    waiting.abort();
    assert!(
        reached,
        "the mark the root wrote into the asked record reached the device that asked"
    );
}
