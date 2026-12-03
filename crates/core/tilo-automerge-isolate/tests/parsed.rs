//! A write's changes are read once however many checks read them.

use automerge::transaction::Transactable as _;
use automerge::{AutoCommit, ROOT};
use tilo_automerge_isolate::{changes_read, parse_changes};

fn write(doc: &mut AutoCommit, key: &str) -> Vec<u8> {
    doc.put(ROOT, key, "a value of some length").unwrap();
    doc.commit();
    doc.get_last_local_change().unwrap().raw_bytes().to_vec()
}

#[test]
fn the_checks_that_read_one_write_read_it_once() {
    let mut doc = AutoCommit::new();
    let first = write(&mut doc, "one");
    let second = write(&mut doc, "two");
    let mut both = first.clone();
    both.extend_from_slice(&second);

    let before = changes_read();
    let read = parse_changes(&both).unwrap();
    let hashes: Vec<_> = read.iter().map(automerge::Change::hash).collect();
    assert_eq!(
        hashes,
        [
            automerge::Change::try_from(first.as_slice())
                .unwrap()
                .hash(),
            automerge::Change::try_from(second.as_slice())
                .unwrap()
                .hash(),
        ]
    );
    for _ in 0..8 {
        let again = parse_changes(&both).unwrap();
        assert_eq!(
            again
                .iter()
                .map(automerge::Change::hash)
                .collect::<Vec<_>>(),
            hashes
        );
        assert_eq!(again[1].raw_bytes(), second.as_slice());
    }
    assert_eq!(
        changes_read().saturating_sub(before),
        1,
        "nine readers of one write read it once"
    );

    // Other bytes are read for themselves, and a refusal is never kept.
    assert_eq!(parse_changes(&first).unwrap()[0].hash(), hashes[0]);
    let mut torn = second.clone();
    torn.truncate(second.len().saturating_sub(3));
    assert!(parse_changes(&torn).is_err());
    assert!(parse_changes(&torn).is_err());
    assert_eq!(changes_read().saturating_sub(before), 4);
}

/// Bytes a weak key (their length, their ends) would take for a write already
/// read are read and checked for themselves.
#[test]
fn bytes_that_only_look_like_a_read_write_are_read_and_checked() {
    let write = |value: &str| {
        let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from([7_u8; 16]));
        doc.put(ROOT, "key", value).unwrap();
        doc.commit_with(automerge::transaction::CommitOptions::default().with_time(0));
        doc.get_last_local_change().unwrap().raw_bytes().to_vec()
    };
    let read = write("a value of one length");
    let other = write("a value of two length");
    assert_eq!(read.len(), other.len());
    assert_ne!(read, other);
    let hash = parse_changes(&read).unwrap()[0].hash();

    let before = changes_read();
    let theirs = parse_changes(&other).unwrap();
    assert_ne!(theirs[0].hash(), hash, "the other write's own change");
    assert_eq!(theirs[0].raw_bytes(), other.as_slice());

    // One byte changed in the middle: the same length and the same ends as a
    // write already read, and a change whose hash no longer matches.
    let mut forged = read.clone();
    let middle = forged.len() / 2;
    forged[middle] ^= 1;
    assert!(
        parse_changes(&forged).is_err(),
        "a forged change is refused"
    );
    assert_eq!(changes_read().saturating_sub(before), 2);
    assert_eq!(parse_changes(&read).unwrap()[0].hash(), hash);
}
