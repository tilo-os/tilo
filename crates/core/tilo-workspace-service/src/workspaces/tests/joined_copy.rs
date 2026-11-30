//! A copy of a person's workspace that arrives by join, on another device of theirs: the device
//! that made the workspace founded the group their own records seal under, and the copy joins
//! that group rather than founding a second one, which would leave each device's private records
//! sealed where the other cannot open them.
#![allow(
    clippy::large_futures,
    reason = "a fixture failing is its test failing, and each test keeps both devices to the end"
)]

use std::collections::BTreeMap;
use std::sync::Arc;

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};

use super::*;
use crate::workspaces::fixtures::{
    TestGroupKeys, TestHost, declare_app, device_cert, runs_app, test_host_holding,
    test_host_holding_as_member,
};
use crate::workspaces::still_arriving::WaitingFor;

/// The app and type of the person's own notes the tests write.
const APP: &str = "test.own";
const NOTE: &str = "tl.test.own.Note";

/// The compiled surface of a note, whose writes name who reads it.
fn surface() -> Vec<u8> {
    let file = serde_json::json!({"resources": [{
        "kind": NOTE,
        "label": "Note",
        "version": 1,
        "fields": [{"path": "text", "type": "text"}],
        "verbs": [{"id": "type", "kind": "undoable"}],
    }]});
    collab_types::surface::canonical(&file).into_bytes()
}

/// The reader set of `workspaces`' person alone.
fn own_readers(workspaces: &Workspaces) -> String {
    collab_types::Readers::people([workspaces.signing_device().cert.user_public_key])
        .expect("a person")
        .text()
}

/// Write the note `id` saying `text`, read by its author alone, as `workspaces`' device: held
/// until the keys it seals under are here.
async fn write_note(workspaces: &Workspaces, workspace: &str, id: &str, text: &str) {
    let state = workspaces
        .workspace(workspace)
        .await
        .expect("the workspace");
    let command = Command::Put {
        kind: NOTE.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: own_readers(workspaces),
            parent: None,
            order: None,
            fields: BTreeMap::from([("text".to_owned(), Cell::One(Value::from(text)))]),
        },
        stamp: tilo_resource_store::Stamp {
            verb: "type".to_owned(),
            invoker: hex::encode(workspaces.signing_device().cert.user_public_key),
            ..tilo_resource_store::Stamp::default()
        },
    };
    let command = &command;
    crate::workspaces::wanted_keys::write_with_keys(&state, move |mut hosted| async move {
        let writes = tilo_resource_store::wire::draft(
            &mut workspaces.store_of(&mut hosted),
            command.clone(),
        )
        .map_err(|refused| refused.error.to_string())?;
        workspaces
            .keep_writes(hosted, workspaces.signing_device(), APP, writes, None)
            .await
            .map(|_| ())
    })
    .await
    .expect("the note is written");
}

/// Whether `workspaces` reads the note `id` as its person.
async fn reads_note(workspaces: &Workspaces, workspace: &str, id: &str) -> bool {
    let Ok(state) = workspaces.workspace(workspace).await else {
        return false;
    };
    let mut hosted = state.lock().await;
    let who = hex::encode(workspaces.signing_device().cert.user_public_key);
    let store = workspaces.store_of(&mut hosted);
    let get = Command::Get {
        kind: NOTE.to_owned(),
        id: id.to_owned(),
    };
    matches!(
        tilo_resource_store::wire::read(&store, &get, &tilo_resource_store::wire::reads_as(&who)),
        Some(collab_types::store::wire::Reply::Resource(Some(_)))
    )
}

/// Ada's home device, which made her workspace and wrote a note of her own there, and the
/// workspace.
async fn home(dir: &std::path::Path, keys: Arc<TestGroupKeys>) -> (TestHost, String) {
    let (key, cert) = hosting_device();
    let home = test_host_holding(dir, &key, &cert, keys).await;
    let created = home
        .workspaces()
        .create("Ada's")
        .await
        .expect("a workspace");
    declare_app(&home, APP, &surface());
    runs_app(home.workspaces(), &created.workspace, APP)
        .await
        .expect("the workspace runs the app");
    write_note(home.workspaces(), &created.workspace, "home", "from home").await;
    (home, created.workspace)
}

/// Ada's desk, another device of hers, holding `workspace` as a copy `home` serves, once that
/// copy runs the app.
async fn desk_joins(
    dir: &std::path::Path,
    home: &TestHost,
    workspace: &str,
    keys: Arc<TestGroupKeys>,
) -> TestHost {
    let (key, cert) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::member(),
    );
    let desk = test_host_holding_as_member(dir, &key, &cert, keys).await;
    declare_app(&desk, APP, &surface());
    let hint = {
        let state = home.workspaces().workspace(workspace).await.unwrap();
        let hosted = state.lock().await;
        home.workspaces()
            .transport_hint(&hosted)
            .expect("the home device's address")
    };
    desk.workspaces()
        .hold_as_member(WorkspaceId::parse(workspace).unwrap(), &hint)
        .await
        .expect("the desk holds the workspace");
    // The person writes in the app once the desk's copy runs it, as it shows it to them only then.
    tilo_test_env::within("the desk runs the app", async {
        while !desk
            .workspaces()
            .runs_app(workspace, APP)
            .await
            .unwrap_or(false)
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    desk
}

/// Ada's desk joins the workspace her home device made, which founded her own reader group as it
/// wrote her note. The desk asks to be let into that group and founds none; while it waits it says
/// it waits on the home device for keys, and a note it writes meanwhile is held. Once the group
/// lets it in, the held note lands where the home device reads it, the desk reads the home
/// device's note, and the group has one genesis.
#[tokio::test]
async fn a_joined_copy_founds_no_reader_group_and_its_held_write_lands_once_let_in() {
    let (home_dir, desk_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let home_keys = Arc::new(TestGroupKeys::of_reader_sets());
    let (home, workspace) = home(home_dir.path(), Arc::clone(&home_keys)).await;
    let readers = own_readers(home.workspaces());
    assert_eq!(home_keys.founded(&workspace, &readers), 1);

    let desk_keys = Arc::new(TestGroupKeys::of_reader_sets());
    desk_keys.hand_every_member_of(&home_keys, &workspace);
    let desk = desk_joins(desk_dir.path(), &home, &workspace, Arc::clone(&desk_keys)).await;
    let home_device = hex::encode(home.workspaces().signing_device().cert.device_public_key);
    tilo_test_env::within("the desk waits on the home device for its keys", async {
        loop {
            let waiting = desk.workspaces().still_arriving().waits.iter().any(|wait| {
                wait.workspace == workspace
                    && wait.device == home_device
                    && wait.what == WaitingFor::Keys
                    && wait.label == "home"
            });
            if desk_keys.joins(&workspace, &readers) && waiting {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;

    // A note the person writes on the desk right away is held for the keys, not founded under.
    let writing = {
        let (desk, workspace) = (desk.workspaces().clone(), workspace.clone());
        tokio::spawn(async move { write_note(&desk, &workspace, "desk", "from the desk").await })
    };
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(!writing.is_finished(), "the note waits for the keys");
    assert_eq!(desk_keys.founded(&workspace, &readers), 0);

    // The group lets the desk in.
    desk_keys.hand_group_of(&home_keys, &workspace, &readers);
    tilo_test_env::within("the held note is written", writing)
        .await
        .expect("the write's task");
    tilo_test_env::within("each device reads the other's note", async {
        loop {
            if reads_note(home.workspaces(), &workspace, "desk").await
                && reads_note(desk.workspaces(), &workspace, "home").await
                && desk.workspaces().still_arriving().waits.is_empty()
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert_eq!(
        home_keys.founded(&workspace, &readers) + desk_keys.founded(&workspace, &readers),
        1,
        "one genesis of the person's own reader group"
    );
    desk.shutdown().await;
    home.shutdown().await;
}
