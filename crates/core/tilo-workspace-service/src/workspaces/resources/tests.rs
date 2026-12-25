//! A workspace's store answers from the index its start read, without opening its documents.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a test failing is its assertion failing"
)]

use std::collections::BTreeMap;

use collab_types::store::{Cell, Resource, Value};
use tilo_resource_store::Stamp;

/// Parts of the chain [`hard_stopped`] keeps.
const PARTS: usize = 26;
/// Resources each part holds.
const EACH: usize = 1_000;

/// A workspace that keeps its chain as parts of its store, 26 documents of a thousand
/// resources each, in `dir`, then a hard stop: every write answered, as a write is once the
/// log is flushed, and the process killed, so nothing writes the store out. The workspace's
/// record and id.
fn hard_stopped(dir: &std::path::Path) -> (std::path::PathBuf, tilo_server_protocol::WorkspaceId) {
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.join("workspace.workspace");
    let mut resources = super::Resources::open(&file, id);
    let stamp = Stamp::default();
    for part in 0..PARTS {
        let kind = format!("issue{part}");
        let before = resources.heads(&kind);
        {
            let mut store = resources.store();
            for index in 0..EACH {
                let resource = Resource {
                    readers: "*".into(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([(
                        "title".to_owned(),
                        Cell::One(Value::Text(format!("Issue {part}-{index}"))),
                    )]),
                    read: None,
                };
                store
                    .put(&kind, &format!("i{part}-{index}"), resource, &stamp)
                    .unwrap();
            }
            drop(store);
        }
        let doc = format!("*/{kind}#0");
        resources.kept(&doc, &before, None).unwrap();
    }
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(resources);
    (file, id)
}

/// A workspace keeps its chain as parts of its store and is killed rather than stopped, so
/// nothing is kept as it goes ([`hard_stopped`]): a start reads each document whole once and
/// keeps its snapshot of the index, and a read is answered from that index without opening a
/// document.
#[test]
fn a_store_a_hard_stop_left_answers_from_its_index() {
    let dir = tempfile::tempdir().unwrap();
    let (file, id) = hard_stopped(dir.path());
    let reopened = super::Resources::open(&file, id);
    let store = reopened.store();
    assert_eq!(
        store.in_memory(),
        0,
        "a start reads the index's snapshots, not the store's documents"
    );
    assert_eq!(
        store.count("issue13", &[], &|_| true),
        EACH,
        "the index answers for a part of the chain"
    );
    assert!(
        store
            .get("issue13", "i13-7", &|_| true)
            .is_some_and(|held| held.scalar("title") == Value::Text("Issue 13-7".into())),
        "a resource of a part reads from the index"
    );
    assert_eq!(store.in_memory(), 0, "reading it opened no document");
    drop(store);
    drop(reopened);
    // The next start reads the snapshots the first one kept, and no document.
    let again = super::Resources::open(&file, id);
    assert_eq!(again.store().count("issue25", &[], &|_| true), EACH);
}

/// The start after a hard stop ([`hard_stopped`]) reads 26 documents of a thousand resources
/// whole and indexes them in under half a second, built optimised as a host runs it:
/// `t test workspace-write-cost`. A debug build measures the compiler's leftovers and the
/// node's other jobs, not the start.
#[test]
#[ignore = "measured in an optimised build, by the workspace-write-cost check"]
fn a_start_after_a_hard_stop_reads_its_chain_within_half_a_second() {
    let dir = tempfile::tempdir().unwrap();
    let (file, id) = hard_stopped(dir.path());
    let started = std::time::Instant::now();
    let reopened = super::Resources::open(&file, id);
    let opened = started.elapsed();
    assert_eq!(reopened.store().count("issue13", &[], &|_| true), EACH);
    println!("a start after a hard stop, {PARTS} documents of {EACH} resources: {opened:?}");
    assert!(
        opened < std::time::Duration::from_millis(500),
        "the start took {opened:?}"
    );
}

/// A batch of writes to one record keeps each write as it is taken and the record's snapshot
/// once, as the batch ends: a process killed inside the batch starts again with every write it
/// answered, read from the document, and one killed after it starts from the snapshot.
#[test]
fn a_batch_keeps_each_write_and_the_snapshot_once() {
    const WRITES: usize = 50;
    let dir = tempfile::tempdir().unwrap();
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let put = |resources: &mut super::Resources, index: usize| {
        let before = resources.heads(&doc);
        {
            let resource = Resource {
                readers: "*".into(),
                parent: None,
                order: None,
                fields: BTreeMap::from([(
                    "title".to_owned(),
                    Cell::One(Value::Text(format!("Task {index}"))),
                )]),
                read: None,
            };
            resources
                .store()
                .put(kind, &format!("t{index}"), resource, &Stamp::default())
                .unwrap();
        }
        resources.kept(&doc, &before, None).unwrap();
    };
    let count = |resources: &super::Resources| resources.store().count(kind, &[], &|_| true);

    let mut resources = super::Resources::open(&file, id);
    put(&mut resources, 0);
    resources.batch();
    for index in 1..WRITES {
        put(&mut resources, index);
    }
    // Killed inside the batch, with every write answered.
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(resources);
    let mut reopened = super::Resources::open(&file, id);
    assert_eq!(
        count(&reopened),
        WRITES,
        "every write taken is there after the start"
    );

    reopened.batch();
    put(&mut reopened, WRITES);
    reopened.batch_kept();
    let log = reopened.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(reopened);
    let reopened = super::Resources::open(&file, id);
    let (in_memory, kept) = {
        let store = reopened.store();
        (store.in_memory(), store.count(kind, &[], &|_| true))
    };
    assert_eq!(in_memory, 0, "the start read the snapshot the batch kept");
    assert_eq!(kept, WRITES + 1);
}

/// A write is kept once it is in the workspace's change log: a process killed before its
/// document's file or snapshot was written starts with every write it took all the same, read
/// from the log after the snapshots.
#[test]
fn a_write_in_the_change_log_is_there_after_a_start() {
    let dir = tempfile::tempdir().unwrap();
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let mut resources = super::Resources::open(&file, id);
    for index in 0..3 {
        let before = resources.heads(&doc);
        let resource = Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(
                "title".to_owned(),
                Cell::One(Value::Text(format!("Task {index}"))),
            )]),
            read: None,
        };
        resources
            .store()
            .put(kind, &format!("t{index}"), resource, &Stamp::default())
            .unwrap();
        resources.kept(&doc, &before, None).unwrap();
    }
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(resources);
    // Killed once every write was answered, before any document's file or snapshot was
    // written: a write writes neither.
    assert!(
        !dir.path().join(id.to_string()).join("store").exists(),
        "a write wrote a document's file"
    );

    let reopened = super::Resources::open(&file, id);
    let (count, last) = {
        let store = reopened.store();
        (
            store.count(kind, &[], &|_| true),
            store
                .get(kind, "t2", &|_| true)
                .is_some_and(|held| held.scalar("title") == Value::Text("Task 2".into())),
        )
    };
    assert_eq!(count, 3, "every write is there");
    assert!(last, "the last write reads as it was made");
}

fn declare_task(resources: &super::Resources, kind: &str) {
    resources
        .store()
        .declare(tilo_resource_store::Schema {
            types: vec![tilo_resource_store::Type {
                name: kind.to_owned(),
                fields: vec![tilo_resource_store::Field {
                    name: "title".to_owned(),
                    kind: tilo_resource_store::FieldKind::Scalar,
                    value: tilo_resource_store::Expected::Text,
                    optional: true,
                    merges: false,
                }],
                nested: Vec::new(),
                live: None,
                founding: Vec::new(),
                origin: None,
                version: 1,
            }],
            ..tilo_resource_store::Schema::default()
        })
        .unwrap();
}

fn new_task(id: &str) -> Resource {
    Resource {
        readers: "*".into(),
        parent: None,
        order: None,
        fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::from(id)))]),
        read: None,
    }
}

fn receive_task(
    resources: &mut super::Resources,
    source: &mut tilo_resource_store::Store,
    kind: &str,
    allowed: bool,
) {
    let doc = format!("*/{kind}#0");
    let before = resources.heads(&doc);
    let writes = source
        .put(kind, kind, new_task(kind), &Stamp::default())
        .unwrap();
    for write in &writes {
        assert!(resources.written_kinds(write).contains(kind));
    }
    let changes = source
        .document(&doc)
        .unwrap()
        .get_changes(&before)
        .into_iter()
        .map(|change| tilo_resource_store::Received {
            change,
            author: [1; 32],
            claimed: None,
        })
        .collect();
    let refused = resources
        .receive(
            &doc,
            "*",
            (changes, true),
            &|_: &tilo_resource_store::Proposal<'_>| allowed,
        )
        .unwrap();
    assert_eq!(refused.is_empty(), allowed);
}

#[tokio::test]
async fn cancelling_retention_publishes_the_documents_taken_so_far() {
    use crate::workspaces::fixtures::{hosted, hosting_device, test_host};

    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let server = test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let id = hosted(workspaces).await;
    let state = workspaces.workspace(&id).await.unwrap();
    let mut workspace = state.lock().await;
    declare_task(&workspace.resources, "task");
    let shared = workspace.resources.shared();
    let mut source = tilo_resource_store::Store::new(id);
    tokio::select! {
        biased;
        () = async {
            let keeping = super::Keeping::begin(&mut workspace);
            receive_task(&mut keeping.0.resources, &mut source, "task", true);
            assert!(shared.index().get("task", "task").is_none());
            std::future::pending::<()>().await;
        } => unreachable!(),
        () = std::future::ready(()) => {}
    }
    assert!(workspace.resources.batch.is_none());
    drop(workspace);
    assert!(shared.index().get("task", "task").is_some());
}

#[test]
fn a_batch_publishes_new_documents_before_return_and_keeps_other_writers() {
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("batch.workspace");
    let id = tilo_server_protocol::WorkspaceId::new();
    let mut resources = super::Resources::open(&file, id);
    let shared = resources.shared();
    let mut source = tilo_resource_store::Store::new(id.to_string());
    for kind in ["task", "note", "other", "denied"] {
        declare_task(&resources, kind);
    }
    let before = shared.index();
    resources.batch();
    for kind in ["task", "note"] {
        receive_task(&mut resources, &mut source, kind, true);
        assert!(Arc::ptr_eq(&before, &shared.index()));
        assert!(shared.lock().index().get(kind, kind).is_some());
        assert!(super::record_in(&mut shared.lock(), kind, kind).is_none());
        assert!(Arc::ptr_eq(&before, &shared.index()));
        let versions = shared
            .lock()
            .read_versions(kind, kind, None, &|_| true)
            .unwrap();
        assert!(!versions.is_empty());
        assert!(Arc::ptr_eq(&before, &shared.index()));
        assert_eq!(
            resources.known_readers(&format!("*/{kind}#0")).as_deref(),
            Some("*")
        );
    }
    resources.batch_kept();
    let published = shared.index();
    for kind in ["task", "note"] {
        assert!(published.get(kind, kind).is_some());
        assert!(before.get(kind, kind).is_none());
    }
    resources.batch();
    receive_task(&mut resources, &mut source, "other", true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut store = shared.lock();
            store
                .put("task", "second", new_task("second"), &Stamp::default())
                .unwrap();
            assert!(super::record_in(&mut store, "task", "second").is_none());
            drop(store);
            assert!(shared.index().get("task", "second").is_some());
        });
    });
    receive_task(&mut resources, &mut source, "denied", false);
    resources.batch_kept();
    assert!(shared.index().get("task", "second").is_some());
    assert!(shared.index().get("other", "other").is_some());
    assert!(shared.index().get("denied", "denied").is_none());
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    drop(resources);
    let reopened = super::Resources::open(&file, id);
    for kind in ["task", "note", "other"] {
        assert!(reopened.shared().index().get(kind, kind).is_some());
    }
    assert!(reopened.shared().index().get("denied", "denied").is_none());
}

/// A member's writes are kept in the change log as they arrived and read back after a start,
/// and one its holder refused is not among them.
#[test]
fn a_received_write_is_there_after_a_start_and_a_refused_one_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let source = super::Resources::open(
        &dir.path().join("source.workspace"),
        tilo_server_protocol::WorkspaceId::new(),
    );
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let mut resources = super::Resources::open(&file, id);
    declare_task(&resources, kind);
    // The last write's author may not make it.
    let refused = [3; 32];
    let admit = |proposal: &tilo_resource_store::Proposal<'_>| *proposal.author != refused;
    for index in 0..4u8 {
        let before = source.heads(&doc);
        let resource = Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(
                "title".to_owned(),
                Cell::One(Value::Text(format!("Task {index}"))),
            )]),
            read: None,
        };
        let changes = {
            let mut store = source.store();
            store
                .put(kind, &format!("t{index}"), resource, &Stamp::default())
                .unwrap();
            store.document(&doc).unwrap().get_changes(&before)
        };
        let received = changes
            .into_iter()
            .map(|change| tilo_resource_store::Received {
                change,
                author: [index; 32],
                claimed: None,
            })
            .collect();
        let refusals = resources
            .receive(&doc, "*", (received, false), &admit)
            .unwrap();
        assert_eq!(refusals.is_empty(), index != 3, "{refusals:?}");
    }
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(resources);

    let reopened = super::Resources::open(&file, id);
    let (count, last, refused) = {
        let store = reopened.store();
        (
            store.count(kind, &[], &|_| true),
            store
                .get(kind, "t2", &|_| true)
                .is_some_and(|held| held.scalar("title") == Value::Text("Task 2".into())),
            store.get(kind, "t3", &|_| true).is_some(),
        )
    };
    assert_eq!(count, 3, "every admitted write is there");
    assert!(last, "the last admitted write reads as it was made");
    assert!(!refused, "the refused write is not there");
}

/// A process stopped at any step of keeping a write or of writing the store's documents into
/// their files starts again with every write it answered, and with each write whole or not at
/// all; so does one whose disk failed that step and that ran on. Each step is stopped at in
/// turn, until a run reaches its end without one.
#[test]
fn a_stop_at_any_step_keeps_every_answered_write() {
    use super::super::change_log::stops;
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let task = |index: usize| Resource {
        readers: "*".into(),
        parent: None,
        order: None,
        fields: BTreeMap::from([(
            "title".to_owned(),
            Cell::One(Value::Text(format!("Task {index}"))),
        )]),
        read: None,
    };
    // One write of `ids`, answered once its record is flushed.
    let put = |resources: &mut super::Resources, ids: &[usize]| -> bool {
        let before = resources.heads(&doc);
        {
            let mut store = resources.store();
            for index in ids {
                store
                    .put(kind, &format!("t{index}"), task(*index), &Stamp::default())
                    .unwrap();
            }
            drop(store);
        }
        let log = resources.change_log();
        resources.kept(&doc, &before, None).is_ok() && log.sync(log.appended()).is_ok()
    };
    let compact = |resources: &mut super::Resources| {
        let compaction = resources.compaction();
        let written = compaction.write();
        resources.compacted(written);
    };
    for stop in 0.. {
        let mut stopped_any = false;
        for runs_on in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let id = tilo_server_protocol::WorkspaceId::new();
            let file = dir.path().join("workspace.workspace");
            let mut resources = super::Resources::open(&file, id);
            assert!(put(&mut resources, &[0]) && put(&mut resources, &[1]));
            compact(&mut resources);
            assert!(put(&mut resources, &[2]));

            stops::after(stop);
            let mut answered = vec![put(&mut resources, &[3, 4])];
            compact(&mut resources);
            answered.push(put(&mut resources, &[5]));
            compact(&mut resources);
            let stopped = stops::release();
            stopped_any |= stopped;
            if runs_on {
                // The disk failed a step, and the process ran on.
                answered.push(put(&mut resources, &[6]));
                compact(&mut resources);
            }
            std::mem::forget(resources);

            let reopened = super::Resources::open(&file, id);
            let named = format!("stopped at step {stop}, running on: {runs_on}");
            assert_eq!(
                partial_files(dir.path()),
                Vec::<std::path::PathBuf>::new(),
                "{named}: the start removed what a stopped compaction wrote beside its files"
            );
            let store = reopened.store();
            let holds = |index: usize| {
                store
                    .get(kind, &format!("t{index}"), &|_| true)
                    .is_some_and(|held| {
                        held.scalar("title") == Value::Text(format!("Task {index}"))
                    })
            };
            for index in 0..3 {
                assert!(holds(index), "{named}: the answered write {index} is there");
            }
            assert_eq!(
                holds(3),
                holds(4),
                "{named}: a write is there whole or not at all"
            );
            for (written, answered) in [3, 5, 6].into_iter().zip(answered) {
                assert!(
                    !answered || holds(written),
                    "{named}: the answered write {written} is there"
                );
            }
            if runs_on {
                assert!(
                    holds(6),
                    "{named}: the write after the failed step is there"
                );
            }
        }
        if !stopped_any {
            break;
        }
    }
}

/// A flush the disk failed loses the records it was to write, and its write is refused; a
/// document's next record does not follow what was lost, so the write after it is there after a
/// start, before any document's file holds it.
#[test]
fn a_write_after_a_failed_flush_is_there_after_a_start() {
    use super::super::change_log::stops;
    let dir = tempfile::tempdir().unwrap();
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let put = |resources: &mut super::Resources, index: usize| -> bool {
        let before = resources.heads(&doc);
        let resource = Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(
                "title".to_owned(),
                Cell::One(Value::Text(format!("Task {index}"))),
            )]),
            read: None,
        };
        resources
            .store()
            .put(kind, &format!("t{index}"), resource, &Stamp::default())
            .unwrap();
        let log = resources.change_log();
        let kept = resources.kept(&doc, &before, None);
        // The disk fails the flush of the write in the middle: its record was appended.
        if index == 1 {
            stops::after(1);
        }
        let flushed = log.sync(log.appended());
        if index == 1 {
            assert!(stops::release(), "the flush failed");
        }
        kept.is_ok() && flushed.is_ok()
    };
    let mut resources = super::Resources::open(&file, id);
    assert!(put(&mut resources, 0));
    assert!(
        !put(&mut resources, 1),
        "a write whose flush failed is refused"
    );
    assert!(put(&mut resources, 2));
    std::mem::forget(resources);

    let reopened = super::Resources::open(&file, id);
    let store = reopened.store();
    for index in [0, 2] {
        assert!(
            store
                .get(kind, &format!("t{index}"), &|_| true)
                .is_some_and(|held| held.scalar("title") == Value::Text(format!("Task {index}"))),
            "the answered write {index} is there"
        );
    }
    drop(store);
}

/// What a compaction a stop cut short wrote beside the files it was putting in place is
/// removed by the next start, of documents the log holds nothing more of too, and every
/// document reads as its files hold it.
#[test]
fn a_start_removes_what_a_stopped_compaction_left_beside_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let kind = "task";
    let doc = format!("*/{kind}#0");
    let mut resources = super::Resources::open(&file, id);
    let before = resources.heads(&doc);
    let resource = Resource {
        readers: "*".into(),
        parent: None,
        order: None,
        fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text("Task".into())))]),
        read: None,
    };
    resources
        .store()
        .put(kind, "t0", resource, &Stamp::default())
        .unwrap();
    resources.kept(&doc, &before, None).unwrap();
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    let compaction = resources.compaction();
    let written = compaction.write();
    resources.compacted(written);
    drop(resources);
    // A later compaction stopped once it had written its files beside theirs.
    let files = std::fs::read_dir(dir.path().join(id.to_string()).join("store"))
        .unwrap()
        .flatten()
        .flat_map(|held| std::fs::read_dir(held.path()).unwrap().flatten())
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    assert!(
        !files.is_empty(),
        "the compaction wrote the document's files"
    );
    for path in &files {
        let mut partial = path.clone().into_os_string();
        partial.push(".partial");
        std::fs::write(&partial, b"half").unwrap();
    }

    let reopened = super::Resources::open(&file, id);
    assert_eq!(
        partial_files(dir.path()),
        Vec::<std::path::PathBuf>::new(),
        "the start removed what the stopped compaction wrote"
    );
    let read = reopened
        .store()
        .get(kind, "t0", &|_| true)
        .is_some_and(|held| held.scalar("title") == Value::Text("Task".into()));
    assert!(read, "the document reads as its files hold it");
}

/// Every file below `dir` a compaction wrote beside the one it replaces.
fn partial_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(partial_files(&path));
        } else if path.to_string_lossy().ends_with(".partial") {
            found.push(path);
        }
    }
    found
}

/// A document whose id is longer than a file system names one file is kept, and read again by
/// the next start, as any other is.
#[test]
fn a_document_with_a_long_id_is_kept_across_a_start() {
    let dir = tempfile::tempdir().unwrap();
    let id = tilo_server_protocol::WorkspaceId::new();
    let file = dir.path().join("workspace.workspace");
    let kind = "so.tilo.example.a-kind-with-a-long-name.".repeat(8);
    let mut resources = super::Resources::open(&file, id);
    let doc = {
        let mut store = resources.store();
        let resource = Resource {
            readers: "*".into(),
            parent: None,
            order: None,
            fields: BTreeMap::from([(
                "title".to_owned(),
                Cell::One(Value::Text("Long named".into())),
            )]),
            read: None,
        };
        store.put(&kind, "p1", resource, &Stamp::default()).unwrap();
        store.index().get(&kind, "p1").unwrap().doc.clone()
    };
    assert!(
        hex::encode(&doc).len() > 255,
        "the id is longer than a name"
    );
    resources.kept(&doc, &[], None).unwrap();
    let log = resources.change_log();
    log.sync(log.appended()).unwrap();
    std::mem::forget(resources);

    let reopened = super::Resources::open(&file, id);
    let store = reopened.store();
    let read = store
        .get(&kind, "p1", &|_| true)
        .is_some_and(|held| held.scalar("title") == Value::Text("Long named".into()));
    drop(store);
    assert!(read, "the resource reads again after the start");
}

/// The person `person` as a stamp names its invoker.
fn as_person(person: [u8; 32]) -> tilo_member_types::Actor {
    tilo_member_types::Actor::Member(tilo_member_types::MemberId::person(hex::encode(person)))
}

/// A platform write's stamp: `verb`, naming `actor` as its invoker, or who it acted for.
fn platform_stamp(
    verb: &str,
    actor: Option<tilo_member_types::Actor>,
    acted_for: Option<[u8; 32]>,
) -> Stamp {
    Stamp {
        invoked: String::new(),
        verb: verb.to_owned(),
        invoker: actor.map(|actor| Stamp::by(&actor)).unwrap_or_default(),
        acted_for: acted_for.map(hex::encode),
        ..Stamp::default()
    }
}

/// A call the person `person`'s device `key` signed, as a host keeps it beside a change it
/// carried out for them.
fn signed_call(person: [u8; 32]) -> Box<tilo_actions::remote::SignedCall> {
    use ed25519_dalek::Signer as _;
    use tilo_actions::remote::signed_invocation::InvocationStatement;
    use tilo_actions::remote::{SignedCall, SignedInvocation};
    use tilo_user_identity::{DeviceCapabilities, DeviceCert};
    let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let statement = InvocationStatement {
        workspace: "w".to_owned(),
        invocation: tilo_actions::InvocationId::new(),
        target: tilo_actions::remote::RemoteActionTarget {
            provider: "test.provider".to_owned(),
            address: tilo_actions::ActionAddress::new("record", "action"),
        },
        arguments: [0; 32],
        on_behalf_of: None,
        issued_at_ns: 0,
        signer: key.verifying_key().to_bytes(),
    };
    let signature = key.sign(&statement.signing_message());
    let cert = DeviceCert {
        user_public_key: person,
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "test".to_owned(),
        capabilities: DeviceCapabilities::member(),
        issued_at_ns: 0,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    Box::new(SignedCall {
        signed: SignedInvocation::new(
            statement,
            signature.to_bytes(),
            postcard::to_allocvec(&cert).expect("a certificate writes"),
        ),
        argument: None,
        allowed: None,
        salt: None,
    })
}

/// A platform verb's wider write belongs to the device or person the invocation names: the
/// author's own person, or a signed call by the named person. Another member's device naming
/// them is refused, and a verb that is no platform verb belongs to whoever wrote it.
#[test]
fn a_platform_verb_belongs_to_the_person_the_invocation_names() {
    let person = [0xab; 32];
    let other = [0xcd; 32];
    for verb in tilo_resource_store::PLATFORM_VERBS {
        let own = platform_stamp(verb, Some(as_person(person)), None);
        assert!(
            super::platform_write_belongs(Some(&own), Some(person)),
            "{verb} from the person it names"
        );
        let foreign = platform_stamp(verb, Some(as_person(other)), None);
        assert!(
            !super::platform_write_belongs(Some(&foreign), Some(person)),
            "{verb} naming another member is no device of the author's"
        );
        let acted = platform_stamp(verb, None, Some(person));
        assert!(
            super::platform_write_belongs(Some(&acted), Some(person)),
            "{verb} made for the person it acted for"
        );
        // A host that carries the person's call writes as itself, and keeps their signature.
        let mut signed = platform_stamp(verb, Some(as_person(person)), None);
        signed.signed = Some(signed_call(person));
        assert!(
            super::platform_write_belongs(Some(&signed), Some(other)),
            "{verb} carried for the person by their signed call"
        );
        // A signature by someone other than the named person is no call of theirs.
        let mut forged = platform_stamp(verb, Some(as_person(person)), None);
        forged.signed = Some(signed_call(other));
        assert!(
            !super::platform_write_belongs(Some(&forged), Some(other)),
            "{verb} whose signature is not the named person's"
        );
    }
    // A verb the platform does not write under is the author's own, whatever it names.
    let own_verb = platform_stamp("type", Some(as_person(other)), None);
    assert!(super::platform_write_belongs(Some(&own_verb), Some(person)));
}

/// A write held for its app's surface names the surface it waits for, and whether this device
/// holds it.
#[test]
fn a_held_write_names_the_surface_it_waits_for() {
    let (one, two, three) = ([1; 32], [2; 32], [3; 32]);
    let holding = super::surface_standing("chat", [Some(one), Some(two), Some(three)], false);
    for hash in [one, two, three] {
        assert!(holding.contains(&hex::encode(hash)), "{holding}");
    }
    assert!(holding.contains("holds the named surface: no"), "{holding}");
    let none = super::surface_standing("chat", [None, None, None], true);
    assert!(none.contains("holds the named surface: yes"), "{none}");
}

#[test]
fn only_one_history_may_hold_the_whole_batches_parents() {
    use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
    let mut common = AutoCommit::new();
    common.put(ROOT, "title", "Plan").unwrap();
    let shared = common.get_heads();
    let mut first = common.fork();
    let mut second = common.fork();
    first.put(ROOT, "title", "Same").unwrap();
    second.put(ROOT, "title", "Same").unwrap();
    first.commit();
    let before = second.get_heads();
    let mut edit = second.fork();
    edit.put(ROOT, "title", "First edit").unwrap();
    edit.commit();
    edit.put(ROOT, "title", "Second edit").unwrap();
    let batch = edit.get_changes(&before);
    let shared_edit = second.get_changes(&shared);
    let founding = common.get_changes(&[]);
    let holds = |route: &str, parents: &[automerge::ChangeHash]| {
        let doc = match route {
            "one" => &first,
            "two" => &second,
            _ => return None,
        };
        Some(parents.iter().all(|parent| doc.has_change(parent)))
    };
    let choose = |routes: &[&str], changes: &[automerge::Change]| {
        super::unique_history(routes.iter().map(|name| (*name).to_owned()), changes, holds)
    };
    for routes in [["one", "two"], ["two", "one"]] {
        assert_eq!(choose(&routes, &batch).as_deref(), Some("two"));
        assert_eq!(choose(&routes, &shared_edit), None);
        assert_eq!(choose(&routes, &founding), None);
    }
    assert_eq!(choose(&["one"], &batch), None);
    assert_eq!(choose(&["two"], &batch).as_deref(), Some("two"));
    assert_eq!(choose(&["two", "unopened"], &batch), None);
    assert_eq!(choose(&[], &batch), None);
}
