//! What a write of the Files tree costs the device that keeps it: the changes it carries, not the
//! size of the chunk they go into nor how many chunks the tree has. Cost is counted in the work
//! the write does — changes decoded, checked, applied and admitted by the store, resources the
//! store projects, index rows it adds, changes and bytes read back, notices sent — so a busy
//! machine can neither hide nor fake a cost that grows with the tree.
#![allow(
    clippy::arithmetic_side_effects,
    reason = "counts and ratios of a measurement are its own arithmetic"
)]

use std::collections::BTreeMap;

use fs_protocol::tree::{CHUNK_NODES, FILES_APP, TREE_KIND};
use tilo_fs::namespace::{MountAuthor, Namespace};

use crate::workspaces::fixtures::{
    DEVICE_WRITERS, decide_as_a_daemon, founding_apps_written, group_keys, hosting_device,
    install_app, invited, laptop, shared, test_host_holding,
};
use crate::workspaces::resources::write_work::{self, Work};

/// How many changes a measured write carries.
const CHANGES: [usize; 3] = [1, 16, 64];
/// How many more bytes than a change's own a change may cost from a later position in the tree:
/// the counters of a change's operations take a wider number the more the document holds, and no
/// document work fits in this.
const WIDER_COUNTERS_PER_CHANGE: usize = 16;

fn populated_tree(
    workspace: &str,
    person: String,
    chunks: usize,
    nodes: usize,
) -> (Namespace, usize) {
    let mut tree = Namespace::new(MountAuthor::person(
        workspace,
        "laptop",
        tilo_actions::MemberId::person(person),
    ))
    .unwrap();
    let total = (chunks - 1) * CHUNK_NODES + nodes;
    for n in 0..total {
        tree.create_file(tilo_fs::ROOT_INO, format!("f{n:06}"), None, 1, 1)
            .unwrap();
    }
    assert_eq!(
        tree.records().len(),
        chunks + 1,
        "the tree's own record and its chunks"
    );
    (tree, total)
}

async fn finish_setup(workspaces: &crate::workspaces::Workspaces, workspace: &str) {
    use tilo_lock::MutexRecover as _;
    let mut moved = workspaces.inner.replays_moved.subscribe();
    tilo_test_env::within("the setup replays finish", async {
        while workspaces
            .inner
            .replaying
            .lock_recover()
            .contains_key(workspace)
        {
            moved.changed().await.expect("the service runs");
        }
    })
    .await;
}

/// A tree of `chunks` records of nodes, the last holding `nodes` of them, kept by a workspace this
/// device hosts: what one write of `k` changes into that last chunk did, for each of
/// [`CHANGES`], as the work it did.
async fn costs(chunks: usize, nodes: usize) -> Vec<(usize, Work)> {
    let state = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let serving = test_host_holding(state.path(), &key, &cert, group_keys()).await;
    let (serving, _, created, _) = invited(serving, &cert, "Tree", 61, laptop(61)).await;
    let workspace = created.workspace.clone();
    let workspaces = serving.workspaces().clone();
    // Creation answers before the founding installs land. Wait before installing anything
    // else so the fixture cannot mistake a later install for the founding write.
    founding_apps_written(&workspaces, &workspace).await;
    for (app, _) in DEVICE_WRITERS {
        install_app(&workspaces, &workspace, app)
            .await
            .expect("the workspace runs the app");
    }
    let person = hex::encode(workspaces.signing_device().cert.user_public_key);
    let (mut tree, total) = populated_tree(&workspace, person, chunks, nodes);
    let last = *tree.records().last().unwrap();
    // The tree as the device sends it: the chunks, then the tree's own record that lists them.
    let mut sent: BTreeMap<_, _> = BTreeMap::new();
    let mut writes = tree.document_writes(&BTreeMap::new());
    writes.sort_by_key(|write| (write.chunk == 0, write.chunk));
    for write in writes {
        workspaces
            .own_record_write(
                &workspace,
                (
                    FILES_APP,
                    Some(TREE_KIND),
                    &tilo_fs::tree_sync::document_for(write.chunk),
                ),
                &write.changes,
                None,
            )
            .await
            .expect("the workspace takes the tree");
        sent.insert(write.chunk, write.heads);
    }
    // Installs ask the host to replay its store. Finish that setup before counting
    // process-wide work, including every receive caused by the measured writes.
    finish_setup(&workspaces, &workspace).await;
    let mut made = total;
    let mut measured = Vec::new();
    for k in CHANGES {
        // Each file its own change, as a mount that commits every close makes them.
        for _ in 0..k {
            tree.create_file(tilo_fs::ROOT_INO, format!("f{made:06}"), None, 1, 1)
                .unwrap();
            made += 1;
            let _ = tree.heads();
        }
        let write = tree
            .document_write(last, &sent[&last], usize::MAX)
            .expect("the chunk changed");
        write_work::reset();
        workspaces
            .own_record_write(
                &workspace,
                (
                    FILES_APP,
                    Some(TREE_KIND),
                    &tilo_fs::tree_sync::document_for(last),
                ),
                &write.changes,
                None,
            )
            .await
            .expect("the workspace takes the write");
        measured.push((k, write_work::snapshot()));
        sent.insert(last, write.heads);
    }
    drop(workspaces);
    serving.shutdown().await;
    let reopened = test_host_holding(state.path(), &key, &cert, group_keys()).await;
    for (chunk, heads) in sent {
        let bytes = reopened
            .workspaces()
            .stored_record(
                &workspace,
                FILES_APP,
                &tilo_fs::tree_sync::document_for(chunk),
            )
            .unwrap()
            .expect("the tree record persisted");
        assert_eq!(
            automerge::AutoCommit::load(&bytes).unwrap().get_heads(),
            heads,
            "reopened tree record {chunk}"
        );
    }
    reopened.shutdown().await;
    measured
}

/// A write of the tree costs its changes, and the store takes them without projecting the record:
/// the same changes decoded, checked, applied and admitted, the same resources projected for them,
/// index rows added, changes read back and follower notices sent in a chunk of 700 nodes as in one
/// of 64, and in a tree of four chunks as in a tree of one, with no whole document encoded or read
/// back. The counters are the process's, so the test runs in a process of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "one assertion for each step of the write it counts"
)]
async fn a_tree_write_costs_its_changes_not_the_tree() {
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_tree_write_costs_its_changes_not_the_tree",
    ) {
        return;
    }
    decide_as_a_daemon();
    let mut table = Vec::new();
    for (chunks, nodes) in [(1, 64), (1, 700), (4, 64), (4, 700)] {
        let costs = Box::pin(costs(chunks, nodes)).await;
        eprintln!("{chunks} chunks, {nodes} nodes in the written chunk: {costs:?}");
        table.push(((chunks, nodes), costs));
    }
    let of = |at: (usize, usize), k: usize| -> Work {
        *table
            .iter()
            .find(|(shape, _)| *shape == at)
            .and_then(|(_, costs)| costs.iter().find(|(changes, _)| *changes == k))
            .map(|(_, work)| work)
            .unwrap()
    };
    let (few, many) = (CHANGES[0], CHANGES[CHANGES.len() - 1]);
    let small = (1, 64);
    for shape in [(1, 700), (4, 64), (4, 700)] {
        for k in CHANGES {
            let (base, work) = (of(small, k), of(shape, k));
            assert_eq!(
                work.decoded, base.decoded,
                "a write of {k} changes into {shape:?} (chunks, nodes) decoded {} changes against \
                 {} in {small:?}",
                work.decoded, base.decoded
            );
            assert_eq!(
                work.checked, base.checked,
                "a write of {k} changes into {shape:?} (chunks, nodes) checked {} changes against \
                 {} in {small:?}",
                work.checked, base.checked
            );
            assert_eq!(
                work.applied, base.applied,
                "a write of {k} changes into {shape:?} (chunks, nodes) applied {} changes against \
                 {} in {small:?}",
                work.applied, base.applied
            );
            assert_eq!(
                work.admitted, base.admitted,
                "a write of {k} changes into {shape:?} (chunks, nodes) had {} changes admitted \
                 against {} in {small:?}",
                work.admitted, base.admitted
            );
            assert_eq!(
                work.projected_resources, base.projected_resources,
                "a write of {k} changes into {shape:?} (chunks, nodes) projected {} resources \
                 against {} in {small:?}",
                work.projected_resources, base.projected_resources
            );
            assert_eq!(
                work.taken_back_steps, base.taken_back_steps,
                "a write of {k} changes into {shape:?} (chunks, nodes) read the document for {} \
                 steps back against {} in {small:?}",
                work.taken_back_steps, base.taken_back_steps
            );
            assert_eq!(
                work.indexed_rows, base.indexed_rows,
                "a write of {k} changes into {shape:?} (chunks, nodes) added {} index rows \
                 against {} in {small:?}",
                work.indexed_rows, base.indexed_rows
            );
            assert_eq!(
                work.read_back, base.read_back,
                "a write of {k} changes into {shape:?} (chunks, nodes) read back {} changes \
                 against {} in {small:?}",
                work.read_back, base.read_back
            );
            assert_eq!(
                (work.holds_checks, work.apps_moved, work.notices),
                (base.holds_checks, base.apps_moved, base.notices),
                "a write of {k} changes into {shape:?} (chunks, nodes) asked {} times whether the \
                 document holds app records, moved the apps {} times and sent {} notices, against \
                 {} / {} / {} in {small:?}",
                work.holds_checks,
                work.apps_moved,
                work.notices,
                base.holds_checks,
                base.apps_moved,
                base.notices
            );
            assert_eq!(
                work.frames, base.frames,
                "a write of {k} changes into {shape:?} (chunks, nodes) took {} frames against {} \
                 in {small:?}",
                work.frames, base.frames
            );
            for (what, base_bytes, bytes) in [
                ("sealed", base.sealed_bytes, work.sealed_bytes),
                ("encoded", base.encoded_bytes, work.encoded_bytes),
                ("logged", base.log_bytes, work.log_bytes),
            ] {
                let bound = base_bytes + k * WIDER_COUNTERS_PER_CHANGE;
                assert!(
                    bytes <= bound,
                    "a write of {k} changes into {shape:?} (chunks, nodes) {what} {bytes} bytes \
                     against {base_bytes} in {small:?}, over the {bound} its own changes cost: it \
                     grows with the tree"
                );
            }
            assert_eq!(
                (work.whole_encodes, work.whole_bytes),
                (0, 0),
                "a write of {k} changes into {shape:?} (chunks, nodes) encoded the whole document"
            );
            assert_eq!(
                work.reloaded_changes, 0,
                "a write of {k} changes into {shape:?} (chunks, nodes) read the document whole"
            );
        }
    }
    for (shape, _) in &table {
        for k in CHANGES {
            let work = of(*shape, k);
            assert_eq!(
                work.applied, k,
                "a write of {k} changes into {shape:?} (chunks, nodes) applied every one of them"
            );
            assert_eq!(
                work.admitted, k,
                "a write of {k} changes into {shape:?} (chunks, nodes) had every one of them \
                 judged and admitted by the store"
            );
            assert_eq!(
                work.read_back, k,
                "a write of {k} changes into {shape:?} (chunks, nodes) read back every one of its \
                 changes, and nothing else"
            );
        }
    }
    // The write costs more with more changes: what its own changes take, never the tree.
    assert!(
        of(small, many).encoded_bytes > of(small, few).encoded_bytes,
        "a write of {many} changes costs more than one of {few}"
    );
    eprintln!(
        "per change: {} bytes, the write itself: {} bytes",
        (of(small, many).encoded_bytes - of(small, few).encoded_bytes) / (many - few),
        of(small, few).encoded_bytes
    );
}

/// The frames a kept write is also taken in as carry the changes it kept: a receive of changes
/// the document holds applies none, and is no work of the write.
#[tokio::test]
async fn a_change_the_document_holds_is_no_work_taken_in() {
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_change_the_document_holds_is_no_work_taken_in",
    ) {
        return;
    }
    decide_as_a_daemon();
    let dir = tempfile::tempdir().unwrap();
    let (serving, _, created, _) = shared(dir.path(), "Tree", 61).await;
    let workspace = created.workspace.clone();
    let workspaces = serving.workspaces().clone();
    for (app, _) in DEVICE_WRITERS {
        install_app(&workspaces, &workspace, app)
            .await
            .expect("the workspace runs the app");
    }
    let person = hex::encode(workspaces.signing_device().cert.user_public_key);
    let mut tree = Namespace::new(MountAuthor::person(
        workspace.clone(),
        "laptop",
        tilo_actions::MemberId::person(person),
    ))
    .unwrap();
    tree.create_file(tilo_fs::ROOT_INO, "f000000", None, 1, 1)
        .unwrap();
    let last = *tree.records().last().unwrap();
    let write = tree
        .document_write(last, &[], usize::MAX)
        .expect("the chunk changed");
    let document = tilo_fs::tree_sync::document_for(last);
    let content =
        tilo_resource_store::store::content_id(collab_types::EVERY_MEMBER, TREE_KIND, &document);
    workspaces
        .own_record_write(
            &workspace,
            (FILES_APP, Some(TREE_KIND), &document),
            &write.changes,
            None,
        )
        .await
        .expect("the workspace takes the write");
    // The same changes again, as the frames of the kept write are taken in: the document holds
    // them, so the receive applies none of them.
    let changes = tilo_automerge_isolate::parse_changes(&write.changes).unwrap();
    let state = workspaces.workspace(&workspace).await.unwrap();
    let mut hosted = state.lock().await;
    write_work::reset();
    let received: Vec<_> = changes
        .into_iter()
        .map(|change| tilo_resource_store::Received {
            change,
            author: [9; 32],
            claimed: None,
        })
        .collect();
    hosted
        .resources
        .receive(
            &content,
            collab_types::EVERY_MEMBER,
            (received, false),
            &|_: &tilo_resource_store::Proposal<'_>| true,
        )
        .unwrap();
    let work = write_work::snapshot();
    assert_eq!(
        (work.applied, work.holds_checks, work.admitted),
        (0, 0, 0),
        "a change the document holds is no work taken in"
    );
}
