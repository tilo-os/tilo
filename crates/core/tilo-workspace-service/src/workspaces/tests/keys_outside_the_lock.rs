//! A write waits for the group keys it needs with its workspace's lock let go: the key service
//! can take seconds to open a group, and every other user of the workspace (a read, a hand-over
//! catching the workspace up) would wait as long under the lock, and give up.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use collab_types::store::Resource;
use collab_types::store::wire::{Command, Reply};

use crate::workspaces::fixtures::{
    TestGroupKeys, declare_app, given, hosting_device, test_host_holding,
};

const APP: &str = "test.keyed";
const NOTE: &str = "tl.test.keyed.Note";
const PAGE: &str = "tl.test.keyed.Page";

/// The app's surface: notes and pages, each kept in documents of their own and written by the
/// app's one verb.
fn surface() -> Vec<u8> {
    let kind = |kind: &str, label: &str| {
        serde_json::json!({
            "kind": kind,
            "label": label,
            "version": 1,
            "fields": [{"path": "title", "type": "text"}],
            "verbs": [{"id": "write", "kind": "undoable"}],
        })
    };
    collab_types::surface::canonical(&serde_json::json!({
        "resources": [kind(NOTE, "Note"), kind(PAGE, "Page")],
    }))
    .into_bytes()
}

/// How long a test waits for what happens at once before it fails: far less than the key
/// service's wait for a group, so a lock kept across that wait fails it.
const AT_ONCE: Duration = Duration::from_secs(5);

/// A note written while this device holds none of the workspace's keys waits for the group to
/// let it in. While it waits, the workspace is free to whoever else takes it; once the keys are
/// here, the note is written as any.
#[tokio::test]
async fn a_write_waiting_for_its_keys_leaves_the_workspace_to_others() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let keys = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    declare_app(&server, APP, &surface());
    let workspace = workspaces.create("Notes").await.unwrap().workspace;
    crate::workspaces::fixtures::install_app(&workspaces, &workspace, APP)
        .await
        .unwrap();

    keys.hold_openings();
    let writing = tokio::spawn({
        let (workspaces, workspace) = (workspaces.clone(), workspace.clone());
        async move {
            let put = Command::Put {
                kind: NOTE.to_owned(),
                id: "kept".to_owned(),
                resource: Resource {
                    readers: collab_types::EVERY_MEMBER.to_owned(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([(
                        "title".to_owned(),
                        collab_types::store::Cell::One("Kept".into()),
                    )]),
                    read: None,
                },
                stamp: tilo_resource_store::Stamp {
                    verb: "write".to_owned(),
                    ..tilo_resource_store::Stamp::default()
                },
            };
            workspaces
                .own_resource_command(
                    &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                        ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                    ),
                    &workspace,
                    APP,
                    put,
                    Vec::new(),
                )
                .await
        }
    });
    let mut writing = writing;
    tokio::select! {
        () = keys.opening_waits() => {}
        written = &mut writing => panic!("the write waited for no keys: {written:?}"),
        () = tokio::time::sleep(AT_ONCE) => panic!("the write never asked for the group's keys"),
    }

    let locked = tokio::time::timeout(AT_ONCE, workspaces.hold_workspace(&workspace))
        .await
        .expect("the workspace is free while the write waits for its keys")
        .unwrap();
    drop(locked);
    assert!(!writing.is_finished(), "the write still waits for its keys");

    keys.let_openings_go();
    let written = tokio::time::timeout(AT_ONCE, writing)
        .await
        .expect("the write goes on once its keys are here")
        .unwrap();
    assert!(
        matches!(written, Ok(Reply::Written)),
        "the note is written: {written:?}"
    );
    let read = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            Command::Get {
                kind: NOTE.to_owned(),
                id: "kept".to_owned(),
            },
            Vec::new(),
        )
        .await
        .unwrap();
    assert!(
        matches!(read, Reply::Resource(Some(_))),
        "the note reads back: {read:?}"
    );
    server.shutdown().await;
}

/// A device's own write of an app's document, sealed where its workspace's documents are, waits
/// for the workspace's group as a resource write does: with the workspace left to others, and
/// written once the keys are here.
#[tokio::test]
async fn a_documents_write_waiting_for_its_keys_leaves_the_workspace_to_others() {
    use automerge::transaction::Transactable as _;
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT};

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let keys = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    let workspace = workspaces.create("Layout").await.unwrap().workspace;

    keys.hold_openings();
    let mut document = automerge::AutoCommit::new();
    document.put(automerge::ROOT, "front", "Main").unwrap();
    let mut writing = tokio::spawn({
        let (workspaces, workspace) = (workspaces.clone(), workspace.clone());
        async move {
            workspaces
                .own_write(
                    &workspace,
                    (DESKTOP_APP, DESKTOP_DOCUMENT),
                    None,
                    &document.save(),
                    true,
                    true,
                    None,
                )
                .await
                .map(drop)
        }
    });
    tokio::select! {
        () = keys.opening_waits() => {}
        written = &mut writing => panic!("the write waited for no keys: {written:?}"),
        () = tokio::time::sleep(AT_ONCE) => panic!("the write never asked for the group's keys"),
    }

    let locked = tokio::time::timeout(AT_ONCE, workspaces.hold_workspace(&workspace))
        .await
        .expect("the workspace is free while the write waits for its keys")
        .unwrap();
    drop(locked);
    assert!(!writing.is_finished(), "the write still waits for its keys");

    keys.let_openings_go();
    let written = tokio::time::timeout(AT_ONCE, writing)
        .await
        .expect("the write goes on once its keys are here")
        .unwrap();
    assert!(written.is_ok(), "the document is written: {written:?}");
    server.shutdown().await;
}

/// The `kind` record `id`, read by every member and titled `title`, as the app's one verb
/// writes it.
fn titled((kind, id): (&str, &str), title: &str) -> Command {
    Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: collab_types::EVERY_MEMBER.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(
                "title".to_owned(),
                collab_types::store::Cell::One(title.into()),
            )]),
            read: None,
        },
        stamp: tilo_resource_store::Stamp {
            verb: "write".to_owned(),
            ..tilo_resource_store::Stamp::default()
        },
    }
}

/// An action that writes a note and a page, each sealed to a group of its own, while this device
/// holds the keys of neither, is made again for each group's keys in turn: the note is drafted
/// anew each time. The workspace takes a device's writes to a record only one after another, so
/// the tries that were dropped hold back none of the note's later writes.
#[tokio::test]
async fn an_action_made_again_for_its_keys_holds_back_none_of_its_records_later_writes() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let keys = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    declare_app(&server, APP, &surface());
    let workspace = workspaces.create("Notes").await.unwrap().workspace;
    // The workspace judges the app's writes by the version it runs: it runs this one.
    crate::workspaces::fixtures::install_app(&workspaces, &workspace, APP)
        .await
        .unwrap();
    // Someone is kept from reading the workspace: each record is sealed to a group of its own,
    // which only those who read it hold.
    let someone_reads_nothing = tilo_action_policy::Grant::new(
        "someone-reads-nothing",
        tilo_action_policy::Grantee::person(hex::encode([7; 32])),
        tilo_action_policy::TreePath::workspace(&workspace),
        tilo_action_types::KindSet::READ,
        tilo_action_policy::Answer::Deny,
        tilo_action_policy::Grantee::person(hex::encode(cert.user_public_key)),
    );
    given(&workspaces, &workspace, &cert, [someone_reads_nothing]).await;
    let write = |command: Command| {
        let (workspaces, workspace) = (workspaces.clone(), workspace.clone());
        async move {
            tokio::time::timeout(
                AT_ONCE,
                workspaces.own_resource_command(
                    &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                        ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                    ),
                    &workspace,
                    APP,
                    command,
                    Vec::new(),
                ),
            )
            .await
            .expect("the write is answered")
        }
    };

    let (note, page) = ((NOTE, "note"), (PAGE, "page"));
    for record in [note, page] {
        let written = write(titled(record, "One")).await;
        assert!(matches!(written, Ok(Reply::Written)), "{written:?}");
    }
    // The device holds no group's keys now, as one whose key service started again.
    keys.hold_openings();
    keys.let_openings_go();
    let action = write(Command::Batch(vec![
        titled(note, "Two"),
        titled(page, "Two"),
    ]))
    .await;
    assert!(
        matches!(action, Ok(Reply::Written)),
        "the action is written once both groups' keys are here: {action:?}"
    );
    let next = write(titled(note, "Three")).await;
    assert!(
        matches!(next, Ok(Reply::Written)),
        "the note's next write lands: {next:?}"
    );

    for ((kind, id), title) in [(note, "Three"), (page, "Two")] {
        let read = workspaces
            .own_resource_command(
                &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                    ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                ),
                &workspace,
                APP,
                Command::Get {
                    kind: kind.to_owned(),
                    id: id.to_owned(),
                },
                Vec::new(),
            )
            .await
            .unwrap();
        let Reply::Resource(Some(read)) = read else {
            panic!("the {id} reads back: {read:?}");
        };
        assert_eq!(
            read.fields.get("title"),
            Some(&collab_types::store::Cell::One(title.into())),
            "the {id} reads as its last write left it"
        );
    }
    server.shutdown().await;
}

/// A write reads a record's keys twice: drafting it, and admitting it under the workspace's
/// lock. The key service can be in a pass of its own for the second read though it answered the
/// first, and a document's group can still be being founded: the keys that are not here yet are
/// waited for with the lock let go, and the write is made once they answer, never refused as
/// holding none. A new record sealed to its own readers' group is no exception.
#[tokio::test]
async fn a_write_whose_keys_are_in_a_pass_is_made_once_they_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let keys = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(dir.path(), &key, &cert, Arc::clone(&keys)).await;
    let workspaces = server.workspaces().clone();
    workspaces.set_member_device(Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    declare_app(&server, APP, &surface());
    let workspace = workspaces.create("Notes").await.unwrap().workspace;
    crate::workspaces::fixtures::install_app(&workspaces, &workspace, APP)
        .await
        .unwrap();
    // Someone is kept from reading the workspace: each record is sealed to a group of its own,
    // so the note's first write founds the group its keys come from.
    let someone_reads_nothing = tilo_action_policy::Grant::new(
        "someone-reads-nothing",
        tilo_action_policy::Grantee::person(hex::encode([7; 32])),
        tilo_action_policy::TreePath::workspace(&workspace),
        tilo_action_types::KindSet::READ,
        tilo_action_policy::Answer::Deny,
        tilo_action_policy::Grantee::person(hex::encode(cert.user_public_key)),
    );
    given(&workspaces, &workspace, &cert, [someone_reads_nothing]).await;

    // The key service is in a pass when the write's admission looks for the new record's keys,
    // as its pump holding the service makes a lookup that never waits answer.
    keys.key_service_in_a_pass(1);
    let note = (NOTE, "first");
    let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(
        ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
    );
    let written = tokio::time::timeout(
        AT_ONCE,
        workspaces.own_resource_command(
            &itself,
            &workspace,
            APP,
            titled(note, "Find the number"),
            Vec::new(),
        ),
    )
    .await
    .expect("the write is answered")
    .expect("the write is made once its keys answer");
    assert!(
        matches!(written, Reply::Written),
        "the new note is written: {written:?}"
    );
    let read = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            Command::Get {
                kind: NOTE.to_owned(),
                id: note.1.to_owned(),
            },
            Vec::new(),
        )
        .await
        .unwrap();
    assert!(
        matches!(read, Reply::Resource(Some(_))),
        "the note reads back: {read:?}"
    );
    server.shutdown().await;
}
