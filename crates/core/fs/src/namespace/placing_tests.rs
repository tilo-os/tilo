//! A file whose readers change after it is made moves to a chunk of its new readers, keeping
//! its id, name and content: the tree's own record lists the chunk for them and places the file
//! there, the chunk it left keeps none of it, and every later change of it is a change of the
//! chunk sealed to them, which a member they leave out never opens.

use std::collections::BTreeMap;

use iroh_blobs::Hash;

use super::*;

fn h(byte: u8) -> Hash {
    Hash::from([byte; 32])
}

/// Everyone but the person of root key `[7; 32]`.
fn all_but_seven() -> String {
    collab_types::Readers::EveryoneBut([[7; 32]].into()).text()
}

#[test]
fn a_narrowed_file_moves_to_its_readers_chunk_and_writes_there_from_then_on() {
    let mut ns = Namespace::new("ada").unwrap();
    let secret = ns
        .create_file(ROOT_INO, "secret.md", Some(&h(1)), 4, 1)
        .unwrap();
    let beside = ns
        .create_file(ROOT_INO, "notes.md", Some(&h(2)), 4, 1)
        .unwrap();
    let id = ns.id_for_ino(secret).unwrap().to_owned();
    let home = ns.document_id_for(secret).unwrap().chunk();
    let readers = all_but_seven();

    let moved = ns.place_readers(&id, Some(&readers)).unwrap().unwrap();
    assert_eq!(
        moved,
        collab_types::tree_placement::sealed_chunk(&readers, 0),
        "the file moved to the first chunk its readers' set numbers, which no one else can list"
    );
    let index = ns.doc.doc(0).unwrap();
    assert_eq!(
        collab_types::tree_placement::placed_chunk(&**index, &id),
        Some(moved)
    );
    assert_eq!(
        collab_types::tree_placement::chunk_readers(&**index, moved),
        collab_types::tree_placement::ChunkReaders::Set(readers.clone())
    );
    // It keeps its id, name and content, and the chunk it left keeps none of it.
    assert_eq!(ns.id_for_ino(secret), Some(id.as_str()));
    assert_eq!(ns.hash_for(secret), Some(h(1)));
    assert!(ns.lookup(ROOT_INO, "secret.md").is_some());
    let left = ns.doc.chunk(home).unwrap();
    assert!(left.doc.get(&left.nodes, id.as_str()).unwrap().is_none());

    // A later change of it is a change of the chunk sealed to its readers, which travels as
    // their set's record, and of no other.
    let before = ns.before_change();
    assert!(ns.set_content(secret, Some(&h(3)), 5, 2));
    let written: Vec<TreeChunk> = ns
        .document_writes(&before)
        .into_iter()
        .map(|write| write.chunk)
        .collect();
    assert_eq!(written, vec![moved]);
    assert_eq!(
        ns.record_of(moved),
        collab_types::tree_placement::chunk_record(moved, Some(&readers))
    );

    // The member it leaves out opens no chunk of it; every other member does.
    assert!(!ns.readable_chunks(Some(&[7; 32])).contains(&moved));
    assert!(ns.readable_chunks(Some(&[8; 32])).contains(&moved));
    assert!(ns.readable_chunks(Some(&[7; 32])).contains(&home));

    // A file made after it goes where every member reads, never into the sealed chunk.
    let later = ns.create_file(ROOT_INO, "later.md", None, 0, 3).unwrap();
    assert_eq!(ns.document_id_for(later).unwrap().chunk(), home);
    assert!(ns.document_id_for(beside).is_some());

    // Widened again, it goes back where every member reads, still itself.
    let back = ns.place_readers(&id, None).unwrap().unwrap();
    assert!(
        matches!(
            collab_types::tree_placement::chunk_readers(&**ns.doc.doc(0).unwrap(), back),
            collab_types::tree_placement::ChunkReaders::Every
        ),
        "the file is back in a chunk every member reads"
    );
    assert_eq!(ns.hash_for(secret), Some(h(3)));
    assert_eq!(ns.id_for_ino(secret), Some(id.as_str()));
}

#[test]
fn a_device_that_takes_the_move_reads_the_file_where_it_moved() {
    let mut owner = Namespace::new("ada").unwrap();
    let secret = owner
        .create_file(ROOT_INO, "secret.md", Some(&h(1)), 4, 1)
        .unwrap();
    let id = owner.id_for_ino(secret).unwrap().to_owned();
    let mut reader = Namespace::new("bo").unwrap();
    let all = owner.document_writes(&BTreeMap::new());
    reader
        .take_documents(all.into_iter().map(|w| (w.chunk, w.changes)).collect())
        .unwrap();
    let before = owner.before_change();
    owner.place_readers(&id, Some(&all_but_seven())).unwrap();
    owner.set_content(secret, Some(&h(4)), 5, 2);
    let moved = owner.document_writes(&before);
    reader
        .take_documents(moved.into_iter().map(|w| (w.chunk, w.changes)).collect())
        .unwrap();
    let file = u64::from(reader.lookup(ROOT_INO, "secret.md").unwrap().ino);
    assert_eq!(reader.id_for_ino(file), Some(id.as_str()));
    assert_eq!(
        reader.hash_for(file),
        Some(h(4)),
        "the reader follows the file where it moved"
    );
}
