//! The catalogue a rebuild gives, compared with the one a change kept.

use super::*;

pub(super) fn assert_indexes_match_rebuild(ns: &Namespace) {
    let mut rebuilt = ns.clone();
    rebuilt.rebuild_document_index();
    assert_eq!(ns.tree.placement, rebuilt.tree.placement, "placement");
    assert_eq!(ns.tree.children, rebuilt.tree.children, "children");
    assert_eq!(ns.tree.records, rebuilt.tree.records, "record bindings");
    assert_eq!(
        ns.tree.resource_of, rebuilt.tree.resource_of,
        "record owners"
    );
    assert_eq!(ns.document_index, rebuilt.document_index, "rows");
    assert_eq!(
        ns.document_index_digest, rebuilt.document_index_digest,
        "digest"
    );
    assert_eq!(
        ns.document_index_revision, rebuilt.document_index_revision,
        "revision"
    );
    assert_eq!(
        ns.document_index_ambiguous, rebuilt.document_index_ambiguous,
        "ambiguity"
    );
}

/// How many closes a copy leaves waiting for their records in [`tree_with_closes`].
const CLOSES_WAITING: usize = 512;

/// A tree of `nodes` files under a folder, and the closes a copy leaves waiting: their creates
/// are answered and kept for the journal, and reach their records only when one is read whole.
fn tree_with_closes(nodes: usize) -> (Namespace, u64) {
    let mut ns = Namespace::new("laptop").unwrap();
    ns.keep_intents(1);
    let folder = ns.create_dir(ROOT_INO, "copied", 1).unwrap();
    for index in 0..nodes {
        ns.create_file(folder, format!("file-{index}"), None, 0, 1)
            .unwrap();
    }
    for index in 0..CLOSES_WAITING {
        let (ino, _) = ns
            .create_file_with_mode(folder, format!("closed-{index}"), 0o644, 2)
            .unwrap();
        assert!(
            ns.set_content(ino, Some(&version(index.to_le_bytes()[0])), 5, 3),
            "the close of closed-{index} is answered"
        );
    }
    assert!(ns.holds_closed(), "the closes wait for a record to be read");
    (ns, folder)
}

/// The nodes a folder made now writes into the records, read back from them, and that the
/// closes still wait after it.
fn folder_made_writes(ns: &mut Namespace, folder: u64) -> Vec<String> {
    let before: std::collections::BTreeSet<String> =
        ns.node_ids_after(None, usize::MAX).into_iter().collect();
    let made = ns.create_dir(folder, "made", 4).unwrap();
    let written: Vec<String> = ns
        .node_ids_after(None, usize::MAX)
        .into_iter()
        .filter(|id| !before.contains(id))
        .collect();
    assert_eq!(
        written,
        [ns.id_for_ino(made).unwrap().to_owned()],
        "the folder writes the node it makes and none of the closes waiting"
    );
    assert!(
        ns.holds_closed(),
        "making the folder wrote the closes waiting"
    );
    written
}

fn version(byte: u8) -> iroh_blobs::Hash {
    iroh_blobs::Hash::from([byte; 32])
}

/// A folder made while a copy's closes wait writes the one node it makes, in a tree of twenty
/// thousand as in one of two thousand: what it costs is its own, never the tree's size or the
/// closes the copy has left for their records.
#[test]
fn a_folder_made_while_closes_wait_writes_only_itself() {
    let (mut small, small_folder) = tree_with_closes(2_000);
    let (mut large, large_folder) = tree_with_closes(20_000);
    let small_writes = folder_made_writes(&mut small, small_folder);
    let large_writes = folder_made_writes(&mut large, large_folder);
    assert_eq!(
        large_writes.len(),
        small_writes.len(),
        "a folder written in a tree of twenty thousand writes what one in two thousand does"
    );
}
