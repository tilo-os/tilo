//! A record a workspace's server writes, sealed to a reader set naming one person, is read on
//! another device of that person.
//!
//! The document's id carries only the digest of the reader set (`store_document_readers`), so a
//! device that did not write the record learns who reads it from the write itself, which names
//! the set in the clear: it registers the set's group from there, asks the devices keeping that
//! group's keys for them, and reads.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "in a test these are the assertion, not a hazard"
)]

use std::collections::BTreeMap;
use std::time::Duration;

use collab_types::DocumentRoute;
use collab_types::Stamp;
use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource};
use tilo_session_client::{Cmd, Outbox as _};
use tilo_user_identity::{DeviceCapabilities, UserIdentity};

use crate::support::{enrol, enter, entry_grant, holder, record_of, start_workspace_host};

const APP: &str = "test.readset";
const NOTE: &str = "tl.test.readset.Note";
/// What the server writes, which only the note's readers ever see.
const WRITTEN: &str = "the standup notes are in the drive";
/// How long a device takes to read a record written for it: the keys arrive in a settle or two,
/// never on a timeout.
const WITHIN: Duration = Duration::from_secs(20);

/// The app's surface: one kind of note, written by its one verb.
fn surface() -> Vec<u8> {
    collab_types::surface::canonical(&serde_json::json!({
        "resources": [{
            "kind": NOTE,
            "label": "Note",
            "version": 1,
            "fields": [{"path": "title", "type": "text"}],
            "verbs": [{"id": "type", "kind": "undoable"}],
        }],
    }))
    .into_bytes()
}

/// Ada's server holds a workspace and her phone takes part in it; the server writes a note her
/// phone reads, sealed to the one person who reads it (her).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_device_reads_a_record_sealed_to_a_reader_set_that_names_them() {
    let (root, _) = UserIdentity::generate("Ada", 1);
    let person = root.verifying_key().to_bytes();
    let server = enrol(&root, "tilo.sh", DeviceCapabilities::member());
    let phone = enrol(&root, "ada-phone", DeviceCapabilities::member());
    let state = tempfile::tempdir().unwrap();
    let host = start_workspace_host(&root, &server, state.path(), false).await;
    let workspaces = host.server.workspaces().unwrap();
    workspaces.set_member_device(std::sync::Arc::new(
        tilo_workspace_service::workspaces::MemberDevice {
            cert: server.cert.clone(),
            signer: std::sync::Arc::new(server.key.clone()),
        },
    ));
    workspaces.declare_package_surface(APP, &surface());
    let workspace = workspaces.create("Work").await.unwrap();
    tilo_workspace_service::workspaces::fixtures::install_app(
        workspaces,
        &workspace.workspace,
        APP,
    )
    .await
    .unwrap_or_else(|error| panic!("the workspace installs {APP}: {error}"));

    // The phone takes part in the workspace through its entry: a session of its own, which is
    // handed no keys of the workspace's groups and asks for the ones its records need.
    let phone_session = enter(
        &host,
        entry_grant(&host, &root, &server, &workspace.workspace, person).await,
        &phone.cert,
        &phone.key,
        &server.cert,
        workspace.workspace_id,
    )
    .await;

    // The server writes the note during a turn on it, as the person who reads it: the write
    // names that reader set, which is the set a record whose type names its readers is placed
    // in.
    let readers = collab_types::Readers::people([person]).unwrap().text();
    workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace.workspace,
            APP,
            Command::Put {
                kind: NOTE.to_owned(),
                id: "standup".to_owned(),
                resource: Resource {
                    readers: readers.clone(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([(
                        "title".to_owned(),
                        Cell::One(collab_types::store::Value::Text(WRITTEN.to_owned())),
                    )]),
                    read: None,
                },
                stamp: Stamp {
                    verb: "type".to_owned(),
                    ..Stamp::default()
                },
            },
            Vec::new(),
        )
        .await
        .unwrap_or_else(|error| panic!("the server writes the note: {error}"));

    // The phone keeps the note's document, and reads it: the write named its readers, whose
    // group's keys the phone asks for and then keeps.
    let document = format!("{}/{}#0", collab_types::reader_set_name(&readers), NOTE);
    let route = DocumentRoute {
        app_id: APP.to_owned(),
        cluster_id: workspace.workspace.clone(),
        document,
    };
    phone_session.send(Cmd::OpenRoute(route.clone())).unwrap();
    let read = tokio::time::timeout(WITHIN, async {
        loop {
            if let Some(bytes) = record_of(&phone_session, &route) {
                return bytes;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        let sealed: Vec<(String, String)> = holder(&phone_session, &workspace.workspace)
            .map(|page| {
                page.replica()
                    .read(tilo_peer_state::StatePeer::sealed_routes)
            })
            .unwrap_or_default();
        panic!(
            "the phone reads the note the server wrote for its readers within {WITHIN:?}: it \
             keeps {sealed:?} sealed, and its keys say:\n{}",
            phone_session.status().key_state
        )
    });
    let said = String::from_utf8_lossy(&read);
    assert!(
        said.contains(WRITTEN),
        "the note the phone reads is the one the server wrote: {said}"
    );
}
