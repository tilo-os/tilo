//! A person's computer hands their own workspace to their new server, each device with its own
//! key service, and goes off before the server's link back to it is up. What either device seals
//! opens on the other once the computer is back, and neither asks for a write to be made again:
//! the workspace keeps one group across the hand-over.

use std::time::Duration;

use tilo_peer_state::CopyRole;
use tilo_resource::Id;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

use crate::workspaces::Workspaces;
use crate::workspaces::fixtures::{device_cert, test_host_keyed};
use crate::workspaces::person_workspace::devices::{DEVICES, Devices};
use crate::workspaces::person_workspace::{apply_on, found_named_by_the_fixture, read_on};

/// How long the server's write may wait for the computer to come back and let it in.
const LET_IN_WITHIN: Duration = Duration::from_secs(60);

/// How long a device takes to start or to stop.
const STARTS_WITHIN: Duration = Duration::from_secs(60);

/// How long a hand-over may take: past the two minutes its server has to answer it.
const HANDED_WITHIN: Duration = Duration::from_secs(150);

/// `step`, which fails naming `what` when it takes longer than `within`: a hang says where it is.
fn bounded<'a, T: 'a>(
    what: &'a str,
    within: Duration,
    step: impl std::future::Future<Output = T> + Send + 'a,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>> {
    Box::pin(async move {
        tokio::time::timeout(within, step)
            .await
            .unwrap_or_else(|_| panic!("{what} took longer than {within:?}"))
    })
}

/// The computer hands the person's own workspace to their server and goes off before the server's
/// link back to it is up. The server writes the record of the person's devices, sealed to their
/// devices alone, while the computer is off. Once the computer is on again, each opens what the
/// other sealed: the server joined the computer's group rather than founding one beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_handed_the_workspace_while_its_link_is_late_seals_under_the_one_group() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (desk_key, desk_cert) = device_cert(&root, "computer", DeviceCapabilities::member());
    let (server_key, server_cert) = device_cert(&root, "server", DeviceCapabilities::member());

    let (desk, desk_keys) = bounded(
        "the computer starting",
        STARTS_WITHIN,
        test_host_keyed(one.path(), &desk_key, &desk_cert),
    )
    .await;
    let own = found_named_by_the_fixture(desk.workspaces())
        .await
        .expect("the computer founds the person's own workspace");
    apply_on(
        desk.workspaces(),
        &own,
        DEVICES,
        Devices::keeping(&desk_cert).unwrap(),
    )
    .await
    .expect("the computer keeps itself among the person's devices");

    let (server, _server_keys) = bounded(
        "the server starting",
        STARTS_WITHIN,
        test_host_keyed(two.path(), &server_key, &server_cert),
    )
    .await;
    // Off the network for whoever dials it: the server's link back to the computer cannot come
    // up, and the computer goes off altogether once the hand-over answers.
    desk.away();
    bounded(
        "the computer handing the workspace to the server (attach_server)",
        HANDED_WITHIN,
        desk.workspaces().attach_server(
            &own,
            server_cert.device_public_key,
            server.node_addr(),
            CopyRole::KeyHolder,
        ),
    )
    .await
    .expect("the server takes the person's workspace");
    bounded("the computer stopping", STARTS_WITHIN, desk.shutdown()).await;
    drop(desk_keys);

    // The server writes while the computer is off: the write waits for the group's keys, or is
    // refused for now saying it waits for the person's other device, and is made again.
    let writing = tokio::spawn(keep_until_made(
        server.workspaces().clone(),
        own.clone(),
        server_cert.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (desk, _desk_keys) = bounded(
        "the computer starting again",
        STARTS_WITHIN,
        test_host_keyed(one.path(), &desk_key, &desk_cert),
    )
    .await;
    tokio::time::timeout(LET_IN_WITHIN, writing)
        .await
        .expect("the server's write is made once the computer is back")
        .expect("the server's write ends");

    for (device, what) in [
        (
            server.workspaces(),
            "the server opens what the computer sealed before it came",
        ),
        (
            desk.workspaces(),
            "the computer opens what the server sealed while it was off",
        ),
    ] {
        holds_devices(device, &own, what, &[&desk_cert, &server_cert]).await;
    }
    // Nothing either sealed was under a group the other's lost to: no write was asked to be made
    // again, as one sealed under a second genesis is.
    for (device, which) in [
        (server.workspaces(), "server"),
        (desk.workspaces(), "computer"),
    ] {
        assert_eq!(
            device.remakes(),
            (0, 0),
            "the {which} asked for no write again and made none again"
        );
    }
    bounded("the server stopping", STARTS_WITHIN, server.shutdown()).await;
    bounded(
        "the computer stopping at the end",
        STARTS_WITHIN,
        desk.shutdown(),
    )
    .await;
}

/// Write `cert` into the record of the person's devices in `workspace` on `workspaces`, again
/// while it is refused for keys the device waits for.
async fn keep_until_made(workspaces: Workspaces, workspace: String, cert: DeviceCert) {
    loop {
        match apply_on(
            &workspaces,
            &workspace,
            DEVICES,
            Devices::keeping(&cert).unwrap(),
        )
        .await
        {
            Ok(()) => return,
            Err(error) => {
                tracing::info!(%error, "the server's write waits for the group's keys");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

/// Wait until `reader`'s record of the person's devices in `workspace` keeps every one of `kept`.
async fn holds_devices(reader: &Workspaces, workspace: &str, what: &str, kept: &[&DeviceCert]) {
    let ids: Vec<Id> = kept
        .iter()
        .map(|cert| Id::from_raw(hex::encode(cert.device_public_key)))
        .collect();
    tilo_test_env::within(what, async {
        loop {
            if read_on::<Devices>(reader, workspace, DEVICES)
                .await
                .is_ok_and(|devices| ids.iter().all(|id| devices.devices.get(id).is_some()))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}
