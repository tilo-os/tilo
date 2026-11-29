//! A make answers with the workspace founded, and placing it at the person's server follows on
//! its own: a server that is away or refusing costs the person nothing of what they made, and a
//! placement that failed is a notice they read rather than a workspace that went nowhere.

use std::time::Duration;

use ed25519_dalek::SigningKey;
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{TestHost, device_cert, hosting_device_with, lists, test_host};
use crate::workspaces::person_workspace;
use crate::workspaces::person_workspace::devices::{DEVICES, Devices};

/// A device of the person's with their own workspace founded on it: the device that makes their
/// workspaces and writes their list.
async fn desk(state: &std::path::Path) -> TestHost {
    let (key, cert) = hosting_device_with(DeviceCapabilities::primary());
    let host = test_host(state, &key, &cert).await;
    person_workspace::found_named_by_the_fixture(host.workspaces())
        .await
        .expect("the person's own workspace is founded here");
    host
}

/// The person's server as a host that is up and answers: a second device of theirs.
async fn server(state: &std::path::Path) -> (TestHost, [u8; 32]) {
    let root = SigningKey::from_bytes(&[1; 32]);
    let (key, cert) = device_cert(&root, "attic", DeviceCapabilities::member());
    let host = test_host(state, &key, &cert).await;
    let signed = cert.device_public_key;
    (host, signed)
}

/// The make answers with the workspace the person now has, while the server it is for answers
/// nothing: the workspace is theirs on the device that made it at once, and placing it there is
/// the make's own business afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_workspace_is_the_persons_at_once_though_its_server_answers_nothing() {
    let desk_state = tempfile::tempdir().unwrap();
    let server_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let (server, signed) = server(server_state.path()).await;
    // Off the network: whoever dials it is answered nothing, as a server that is off is.
    server.away();
    let at = Some((signed, server.node_addr()));
    let answered = tokio::time::timeout(
        Duration::from_secs(5),
        desk.workspaces().found_at("Work", None, at),
    )
    .await;
    let summary = match answered {
        Ok(Ok((summary, _))) => summary,
        other => panic!("the make answered only once its server had the workspace: {other:?}"),
    };
    assert!(
        desk.workspaces().state(&summary.workspace).await.is_some(),
        "the device that made the workspace keeps it"
    );
    assert!(
        lists(desk.workspaces(), &summary.workspace).await,
        "the person's list names the workspace on the device that made it"
    );
}

/// A placement the server refuses is a notice the person reads, saying the workspace is here:
/// the make keeps its answer, and the workspace stays listed where it was made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_placement_that_fails_reaches_the_person_as_a_notice() {
    let desk_state = tempfile::tempdir().unwrap();
    let server_state = tempfile::tempdir().unwrap();
    let desk = desk(desk_state.path()).await;
    let (server, _) = server(server_state.path()).await;
    // The address is that server's, the device it is signed for is not: the hand-over is
    // refused as it starts, so the placement fails while the workspace stays the person's here.
    let at = Some(([9; 32], server.node_addr()));
    let (summary, _) = desk
        .workspaces()
        .found_at("Garden", None, at)
        .await
        .expect("the workspace is founded here");
    tilo_test_env::within(
        "the person reads that the workspace was not placed",
        async {
            loop {
                let noticed = person_workspace::read::<Devices>(desk.workspaces(), DEVICES)
                    .await
                    .is_ok_and(|record| {
                        record
                            .notices
                            .iter()
                            .any(|(_, notice)| notice.title.contains("Garden"))
                    });
                if noticed {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert!(
        lists(desk.workspaces(), &summary.workspace).await,
        "the workspace stays listed on the device that made it"
    );
}

/// The device that founds the person's workspace names them in it: their member row reads the
/// name they gave, which is what every surface of a workspace showing them reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn founding_the_persons_workspace_names_them_in_it() {
    let state = tempfile::tempdir().unwrap();
    let host = desk(state.path()).await;
    let workspaces = host.workspaces();
    let person = workspaces.device_cert().user_public_key;
    let workspace = tilo_action_policy::roles::person_workspace_id(&person);
    let rows = workspaces
        .members(&workspace)
        .await
        .expect("the workspace answers its members");
    let named = rows
        .iter()
        .find(|row| row["actor"]["member"]["person"] == hex::encode(person))
        .unwrap_or_else(|| panic!("the person has a row in their workspace: {rows:?}"));
    assert_eq!(
        named["name"], "Ada",
        "the person's row reads the name they go by: {rows:?}"
    );
}
