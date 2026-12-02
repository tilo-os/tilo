//! What a write of the Files tree costs the device that keeps it: the changes it carries, not the
//! size of the chunk they go into nor how many chunks the tree has.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss,
    reason = "counts and ratios of a measurement are its own arithmetic"
)]

use std::collections::BTreeMap;
use std::time::Duration;

use fs_protocol::tree::{CHUNK_NODES, FILES_APP, TREE_KIND};
use tilo_fs::namespace::{MountAuthor, Namespace};

use crate::workspaces::fixtures::{DEVICE_WRITERS, decide_as_a_daemon, install_app, shared};

/// How many changes a measured write carries.
const CHANGES: [usize; 3] = [1, 16, 64];
/// How many times each write is measured; the median counts.
const REPEATS: usize = 3;

/// A tree of `chunks` records of nodes, the last holding `nodes` of them, kept by a workspace this
/// device hosts: what one write of `k` changes into that last chunk costs, for each of
/// [`CHANGES`], in the process's CPU time.
async fn costs(chunks: usize, nodes: usize) -> Vec<(usize, Duration)> {
    let state = tempfile::tempdir().unwrap();
    let (serving, _, created, _) = shared(state.path(), "Tree", 61).await;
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
    let mut made = total;
    let mut measured = Vec::new();
    for k in CHANGES {
        let mut each = Vec::new();
        for _ in 0..REPEATS {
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
            let started = tilo_test_env::process_cpu_time();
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
            each.push(tilo_test_env::process_cpu_time().saturating_sub(started));
            sent.insert(last, write.heads);
        }
        each.sort_unstable();
        measured.push((k, each[each.len() / 2]));
    }
    drop(workspaces);
    serving.shutdown().await;
    measured
}

/// A write of the tree costs what its changes do: the same in a chunk of 700 nodes as in one of
/// 64, and the same in a tree of four chunks as in a tree of one. Measured in CPU time, so a busy
/// machine neither hides nor fakes a cost that grows with the tree.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    let of = |at: (usize, usize), k: usize| {
        table
            .iter()
            .find(|(shape, _)| *shape == at)
            .and_then(|(_, costs)| costs.iter().find(|(changes, _)| *changes == k))
            .map(|(_, cost)| cost.as_secs_f64())
            .unwrap()
    };
    let (few, many) = (CHANGES[0], CHANGES[CHANGES.len() - 1]);
    let small = (1, 64);
    for shape in [(1, 700), (4, 64), (4, 700)] {
        for k in [few, many] {
            let (base, cost) = (of(small, k), of(shape, k));
            assert!(
                cost <= base * 1.5 + 0.002,
                "a write of {k} changes into {shape:?} (chunks, nodes) costs {cost:.4} s against \
                 {base:.4} s in {small:?}: it grows with the tree"
            );
        }
    }
    eprintln!(
        "per change: {:.0} us, the write itself: {:.0} us",
        (of(small, many) - of(small, few)) / (many - few) as f64 * 1e6,
        of(small, few) * 1e6
    );
}
