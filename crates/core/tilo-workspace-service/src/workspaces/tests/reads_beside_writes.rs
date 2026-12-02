//! An app's reads of what the store's index holds (a resource, a count) answer from the index as
//! the last write left it, without the store's lock: a read never waits behind a write, sees each
//! write whole or not at all, and a writer reads its own write the moment it is answered.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use collab_types::store::wire::{Command, Reply};
use collab_types::store::{Cell, Filter, Resource};

use crate::workspaces::fixtures::{TestGroupKeys, declare_app, hosting_device, test_host_holding};

const APP: &str = "test.reads";
const NOTE: &str = "tl.test.reads.Note";

/// The app's surface: notes with a title, written by the app's one verb.
fn surface() -> Vec<u8> {
    collab_types::surface::canonical(&serde_json::json!({
        "resources": [{
            "kind": NOTE,
            "label": "Note",
            "version": 1,
            "fields": [{"path": "title", "type": "text"}],
            "verbs": [{"id": "write", "kind": "undoable"}],
        }],
    }))
    .into_bytes()
}

/// The note `id`, read by every member and titled `title`.
fn titled(id: usize, title: &str) -> Command {
    Command::Put {
        kind: NOTE.to_owned(),
        id: format!("note-{id}"),
        resource: Resource {
            readers: collab_types::EVERY_MEMBER.to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(title.into()))]),
            read: None,
        },
        stamp: tilo_resource_store::Stamp {
            verb: "write".to_owned(),
            ..tilo_resource_store::Stamp::default()
        },
    }
}

/// How many notes are titled `title`.
fn titled_count(title: &str) -> Command {
    Command::Count {
        kind: NOTE.to_owned(),
        filters: vec![Filter::Is("title".to_owned(), title.into())],
    }
}

/// One writer moves the title `on` from each note to the next, both notes in one write, while
/// readers on other threads count the notes titled `on` as fast as they can: each counts one,
/// never none or two, so no read saw half a write. After each write is answered, the writer reads
/// the note it titled `on` and counts every note it wrote: its own write is there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reads_see_whole_writes_and_a_writer_its_own() {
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
    let person = hex::encode(cert.user_public_key);
    let first = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            titled(0, "on"),
            Vec::new(),
        )
        .await;
    assert!(matches!(first, Ok(Reply::Written)), "{first:?}");

    let writing = Arc::new(AtomicBool::new(true));
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let (workspaces, workspace, person, writing) = (
                workspaces.clone(),
                workspace.clone(),
                person.clone(),
                Arc::clone(&writing),
            );
            tokio::spawn(async move {
                let mut reads = 0_u32;
                while writing.load(Ordering::Relaxed) || reads < 10 {
                    let read = workspaces
                        .read_store_as(&workspace, &person, &titled_count("on"))
                        .await;
                    assert!(
                        matches!(read, Ok(Reply::Count(1))),
                        "one note is titled `on` after every whole write: {read:?}"
                    );
                    reads = reads.saturating_add(1);
                    tokio::task::yield_now().await;
                }
                reads
            })
        })
        .collect();

    for note in 1..=30_usize {
        let moved = Command::Batch(vec![
            titled(note, "on"),
            titled(note.saturating_sub(1), "off"),
        ]);
        let written = workspaces
            .own_resource_command(
                &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                    ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                ),
                &workspace,
                APP,
                moved,
                Vec::new(),
            )
            .await;
        assert!(matches!(written, Ok(Reply::Written)), "{written:?}");
        let read = workspaces
            .read_store_as(
                &workspace,
                &person,
                &Command::Get {
                    kind: NOTE.to_owned(),
                    id: format!("note-{note}"),
                },
            )
            .await
            .unwrap();
        let Reply::Resource(Some(held)) = read else {
            panic!("the note just written reads back: {read:?}");
        };
        assert_eq!(held.fields.get("title"), Some(&Cell::One("on".into())));
        let off = workspaces
            .read_store_as(&workspace, &person, &titled_count("off"))
            .await;
        assert!(
            matches!(off, Ok(Reply::Count(count)) if count == note),
            "every note before it reads as moved off: {off:?}"
        );
    }
    writing.store(false, Ordering::Relaxed);
    for reader in readers {
        assert!(reader.await.unwrap() >= 10);
    }
    server.shutdown().await;
}

/// While a write holds the store, a read of a note and a count of notes answer at once, from the
/// index the last write left: neither waits for the store.
#[tokio::test]
async fn an_index_read_answers_while_a_write_holds_the_store() {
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
    let written = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            titled(1, "on"),
            Vec::new(),
        )
        .await;
    assert!(matches!(written, Ok(Reply::Written)), "{written:?}");
    let person = hex::encode(cert.user_public_key);
    let reading = workspaces.inner.readings.held(&workspace).unwrap();
    let held = reading.store.lock();
    let (answers, answered) = std::sync::mpsc::channel();
    std::thread::spawn({
        let (workspaces, workspace) = (workspaces.clone(), workspace.clone());
        move || {
            let get = Command::Get {
                kind: NOTE.to_owned(),
                id: "note-1".to_owned(),
            };
            for command in [get, titled_count("on")] {
                let _ = answers.send(workspaces.read_record_now(&workspace, &person, &command));
            }
        }
    });
    let at_once = std::time::Duration::from_secs(5);
    let note = answered
        .recv_timeout(at_once)
        .expect("the note reads at once");
    assert!(
        matches!(note, Some(Ok(Reply::Resource(Some(_))))),
        "{note:?}"
    );
    let count = answered
        .recv_timeout(at_once)
        .expect("the count reads at once");
    assert!(matches!(count, Some(Ok(Reply::Count(1)))), "{count:?}");
    drop(held);
    server.shutdown().await;
}

/// A read that needs the store itself takes it on the asking thread, without leaving it, when no
/// one holds it: the read is answered the first time it is asked. On a thread that waits for no
/// store (the broker's), every such read is made off that thread, which goes on with other work:
/// one a write holds the store for is answered once the write lets go.
#[tokio::test]
async fn a_store_read_waits_for_a_write_off_the_asking_thread() {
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
    let written = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            titled(1, "on"),
            Vec::new(),
        )
        .await;
    assert!(matches!(written, Ok(Reply::Written)), "{written:?}");
    let reading = workspaces.inner.readings.held(&workspace).unwrap();
    let notes =
        |store: &mut crate::workspaces::shared_store::StoreGuard<'_>| store.ids_of(NOTE).count();

    let free = futures::FutureExt::now_or_never(workspaces.read_held_store(&reading.store, notes));
    assert_eq!(
        free,
        Some(1),
        "a free store is read at once, on the asking thread"
    );

    crate::workspaces::waits_for_no_store();
    // On a thread every app's commands wait on, a read is made elsewhere though no one holds the
    // store: reading takes seconds right after a start, and nothing waits behind it here.
    let asking = std::thread::current().id();
    let read_on = workspaces
        .read_held_store(&reading.store, |_| std::thread::current().id())
        .await;
    assert_ne!(
        read_on, asking,
        "a read asked on the broker's thread is made off it"
    );
    // The write holds the store here while this thread runs on: the read is asked on this thread
    // and made on the reads threads, where it waits for the write. Asking it once does not
    // answer it, and nothing else is polled until the hold lets go, so no task of the service
    // can reach the store on this thread behind the write.
    let held = reading.store.lock();
    let mut read = Box::pin(workspaces.read_held_store(&reading.store, notes));
    assert!(
        futures::poll!(read.as_mut()).is_pending(),
        "the read waits for the write that holds the store"
    );
    drop(held);
    let read = tokio::time::timeout(std::time::Duration::from_secs(10), read)
        .await
        .expect("the read is answered once the write lets go");
    assert_eq!(read, 1);
    server.shutdown().await;
}
