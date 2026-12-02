//! What a namespace replica holds after remote deltas, compared with a full save.

use tilo_automerge::heap::{self, ThreadCounting};
use tilo_fs::{Namespace, ROOT_INO};

#[global_allocator]
static HEAP: ThreadCounting = ThreadCounting;

const ROUNDS: usize = 20;
const FILES_PER_ROUND: usize = 100;

#[test]
fn a_namespace_replica_holds_what_its_saved_namespace_holds() {
    let mut remote = Namespace::new("remote").unwrap();
    let mut receiver = Namespace::from_bytes("receiver", &remote.save()).unwrap();
    let _ = receiver.save_incremental();
    let _ = remote.save_incremental();

    let mut grown = 0isize;
    for round in 0..ROUNDS {
        for file in 0..FILES_PER_ROUND {
            remote
                .create_file(ROOT_INO, format!("r{round}-f{file}"), None, 0, 0)
                .unwrap();
        }
        let delta = remote.save_incremental();
        let before = heap::held();
        receiver.apply_remote_and_resolve(&delta).unwrap();
        grown += heap::held() - before;
    }

    let saved = receiver.save();
    let loaded = heap::held_by(|| Namespace::from_bytes("receiver", &saved).unwrap());
    eprintln!("namespace replica: grown {grown} bytes, loaded {loaded} bytes");
    assert!(
        grown < loaded + loaded / 2,
        "a replica fed {} remote files holds {grown} bytes against {loaded} for the same namespace loaded",
        ROUNDS * FILES_PER_ROUND
    );
}

/// Files written one after another into a tree, each journaled as the mount journals the change
/// that made it.
const WINDOW: usize = 256;

/// A file written into a large tree costs what one written into a small tree does: creating it
/// and journaling its change allocate the same with one of the tree's documents full as with
/// several, so copying a folder in costs the files copied and not the tree they land in. A
/// write that read every document of the tree, or the whole of the one it changed, would
/// allocate more with each document the tree gains: reading the heads of every document on each
/// journal cost about 190 bytes a document, 3% more here. Bytes allocated are counted, not
/// time, so a loaded machine reads the same figure.
///
/// Each window starts a new document ([`fs_protocol::tree::CHUNK_NODES`] nodes each), so both
/// write the same nodes into the same place of a document of their own.
#[test]
fn a_file_written_into_a_large_tree_costs_what_one_into_a_small_tree_does() {
    use tilo_fs::kept_documents::KeptDocuments;

    let dir = tempfile::tempdir().unwrap();
    let (kept, documents) = KeptDocuments::open(dir.path()).unwrap();
    assert!(documents.is_empty(), "a new directory keeps no tree");
    let mut namespace = Namespace::new("writer").unwrap();
    kept.opened(&mut namespace, std::collections::BTreeMap::new())
        .unwrap();
    let mut made = 0_usize;
    let mut write = |namespace: &mut Namespace, files: usize| {
        for _ in 0..files {
            namespace
                .create_file(ROOT_INO, format!("f{made:07}"), None, 1, 1)
                .unwrap();
            kept.journal_locked(namespace).unwrap();
            made += 1;
        }
    };
    let per_document = fs_protocol::tree::CHUNK_NODES;
    write(&mut namespace, per_document);
    let small = heap::allocated_by(|| write(&mut namespace, WINDOW));
    write(&mut namespace, per_document * 6 - per_document - WINDOW);
    let large = heap::allocated_by(|| write(&mut namespace, WINDOW));
    let documents = namespace.records().len();
    eprintln!(
        "a file into a tree of 2 documents: {} bytes; into one of {documents}: {} bytes",
        small / WINDOW,
        large / WINDOW
    );
    assert!(documents >= 7, "the tree grew to {documents} documents");
    assert!(
        large <= small + small / 100,
        "a file written into a tree of {documents} documents allocated {} bytes, against {} \
         into a tree of 2",
        large / WINDOW,
        small / WINDOW
    );
}

/// Files created in one window, after the tree already holds as many.
const CREATED: isize = 4_000;

/// The most a created file may leave its namespace holding.
const HELD_PER_FILE: isize = 5_300;

/// What a file created in a tree leaves its namespace holding: its node in the tree's document,
/// and its place in the indexes that find it by inode, by parent and name, and by record. Those
/// indexes name the node by one shared id rather than a copy each, so a tree of 100k files holds
/// each name once: about 4,950 bytes a file, most of it the document, against 5,670 when each
/// index held its own copy. Bytes held are counted, not time.
#[test]
fn a_file_created_in_a_tree_holds_its_node_once() {
    let mut namespace = Namespace::new("writer").unwrap();
    let create = |namespace: &mut Namespace, from: isize| {
        for file in from..from + CREATED {
            namespace
                .create_file(ROOT_INO, format!("file-{file:07}"), None, 1, 1)
                .unwrap();
        }
    };
    create(&mut namespace, 0);
    let before = heap::held();
    create(&mut namespace, CREATED);
    let per_file = (heap::held() - before) / CREATED;
    eprintln!("a file created in a tree holds {per_file} bytes");
    assert!(
        per_file <= HELD_PER_FILE,
        "a file created in a tree holds {per_file} bytes, past {HELD_PER_FILE}"
    );
}
