//! A file whose readers change after it is made moves, keeping its id, into a chunk sealed to its
//! new readers: the tree's own record places it there and lists who reads that chunk, and the
//! chunk it left keeps nothing of it. Only someone who may change who reads a file moves it, only
//! into a chunk whose readers are the file's, and the chunk it left takes no later change of it.

use super::*;

/// The map of the tree's own record placing each moved node in its chunk.
const FILES_TREE_PLACEMENTS: &str = "placements";

/// The chunk a moved file goes to.
const SEALED: u32 = 2;

/// The owner's peer with the tree's own record listing its first chunk, which holds `secret.md`
/// and `notes.md`; a member kept from `secret.md`, and a second member who reads every file. The
/// owner's device, the kept member's and the reading member's certificate, and the time.
fn kept_from_one_file() -> (
    StatePeer,
    (SigningKey, DeviceCert),
    (SigningKey, DeviceCert),
    DeviceCert,
    SystemTime,
) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![
            crate::fixture::document(
                FILES,
                &tree_record(),
                TREE_KIND,
                index_bytes(&owner.1, &[(1, 2)]),
            ),
            crate::fixture::document(FILES, &chunk(), TREE_KIND, chunk_bytes(&owner.1)),
        ],
        now,
    );
    let (key, cert, _) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    let (_, reader, _) = add_member_with(&mut peer, &owner.0, now, 7, 8);
    keep_from_secret(&mut peer, &owner, &cert, now);
    (peer, owner, (key, cert), reader, now)
}

/// Every member but `kept` reads it.
fn all_but(kept: &DeviceCert) -> String {
    collab_types::Readers::EveryoneBut([kept.user_public_key].into()).text()
}

/// `message`, signed again by `key` as that device's next write: a device whose founding writes
/// took the first numbers writes on after them.
fn next_of(message: NeighbourMsg, key: &SigningKey, now: SystemTime) -> NeighbourMsg {
    let NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        mut envelope,
        readers,
    } = message
    else {
        panic!("a write");
    };
    envelope.seq = collab_types::next_unordered_document_sequence(now);
    collab_types::sign_op(&mut envelope, key).unwrap();
    NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        envelope,
        readers,
    }
}

/// The change `device` sends of the tree's own record: `edit` writes its list of chunks and its
/// placements.
fn index_change(
    peer: &StatePeer,
    device: (&SigningKey, &DeviceCert),
    edit: impl FnOnce(&mut AutoCommit, &automerge::ObjId, &automerge::ObjId),
    now: SystemTime,
) -> NeighbourMsg {
    let message = member_change_in(
        peer,
        &tree_record(),
        device,
        ("list-chunk", None),
        |doc, _| {
            let (_, chunks) = doc.get(ROOT, "chunks").unwrap().unwrap();
            let placements = match doc.get(ROOT, FILES_TREE_PLACEMENTS).unwrap() {
                Some((_, placements)) => placements,
                None => doc
                    .put_object(ROOT, FILES_TREE_PLACEMENTS, ObjType::Map)
                    .unwrap(),
            };
            edit(doc, &chunks, &placements);
        },
        now,
    );
    next_of(message, device.0, now)
}

/// The owner lists chunk [`SEALED`] for `readers` and places `secret.md` there.
fn move_secret(
    peer: &StatePeer,
    owner: &(SigningKey, DeviceCert),
    readers: &str,
    now: SystemTime,
) -> NeighbourMsg {
    index_change(
        peer,
        (&owner.0, &owner.1),
        |doc, chunks, placements| {
            doc.put(chunks, SEALED.to_string(), readers).unwrap();
            doc.put(placements, SECRET, u64::from(SEALED)).unwrap();
        },
        now,
    )
}

/// Where the tree's own record `peer` holds places `node`.
fn placed(peer: &StatePeer, node: &str) -> Option<u32> {
    let doc = AutoCommit::load(&peer.document(FILES, &tree_record()).unwrap()).unwrap();
    let (_, placements) = doc.get(ROOT, FILES_TREE_PLACEMENTS).unwrap()?;
    match doc.get(&placements, node).unwrap()? {
        (automerge::Value::Scalar(chunk), _) => match chunk.as_ref() {
            ScalarValue::Uint(chunk) => u32::try_from(*chunk).ok(),
            _ => None,
        },
        _ => None,
    }
}

/// A rename of `secret.md` in the first chunk, as `device` writes it there.
fn rename_in_first_chunk(
    peer: &StatePeer,
    device: (&SigningKey, &DeviceCert),
    now: SystemTime,
) -> NeighbourMsg {
    let message = member_change(
        peer,
        device,
        ("move", Some(SECRET)),
        |doc, nodes| {
            let node = doc.put_object(nodes, SECRET, ObjType::Map).unwrap();
            doc.put(&node, "name", "renamed.md").unwrap();
            doc.put(&node, "parent", "trip").unwrap();
        },
        now,
    );
    next_of(message, device.0, now)
}

tilo_test_env::scenario! {
    fn a_narrowed_share_takes_the_file_from_the_member_it_leaves_out;

    phase the_owner_moves_the_file_to_a_chunk_of_its_readers;
    {
        let (mut peer, owner, (_, kept), reader, now) = kept_from_one_file();
        let readers = all_but(&kept);
        let message = move_secret(&peer, &owner, &readers, now);
        take(&mut peer, message, now)
            .expect("the owner moves the file to a chunk its readers read");
        assert_eq!(placed(&peer, SECRET), Some(SEALED));
        let tombstone = member_change(
            &peer,
            (&owner.0, &owner.1),
            ("move", Some(SECRET)),
            |doc, nodes| doc.delete(nodes, SECRET).unwrap(),
            now,
        );
        take(&mut peer, next_of(tombstone, &owner.0, now), now).expect("the chunk it left lets it go");
        assert_eq!(node_of(&peer, SECRET), None, "the chunk every member reads keeps none of it");
        assert!(node_of(&peer, BESIDE).is_some(), "the file beside it stays");

        // Who reads the chunk it moved to: every member but the one it leaves out, who holds none
        // of its keys and is sent none of its changes.
        let named = collab_types::Readers::parse(&readers).unwrap().named().unwrap();
        let holders = peer.governance().reader_key_holders(&named, now).unwrap();
        assert!(!holders.contains(&kept.device_public_key), "the member left out holds its keys");
        assert!(holders.contains(&reader.device_public_key));
        assert!(
            !peer.governance().reads_named(&named, &kept.user_public_key, now),
            "the member left out is sent the file's later changes"
        );
        assert!(peer.governance().reads_named(&named, &reader.user_public_key, now));
    }
}

tilo_test_env::scenario! {
    fn a_widened_share_brings_the_file_back_to_the_member;

    phase the_file_goes_back_to_a_chunk_every_member_reads_once_they_may_read_it;
    {
        let (mut peer, owner, (_, kept), _, now) = kept_from_one_file();
        let message = move_secret(&peer, &owner, &all_but(&kept), now);
        take(&mut peer, message, now)
            .expect("the owner moves the file away from the member");
        let back = |peer: &StatePeer, now| {
            index_change(
                peer,
                (&owner.0, &owner.1),
                |doc, _, placements| doc.put(placements, SECRET, 1_u64).unwrap(),
                now,
            )
        };
        assert!(
            { let message = back(&peer, now); take(&mut peer, message, now).is_err() },
            "the file goes back to every member while one is kept from it"
        );
        let later = now.checked_add(Duration::from_secs(1)).unwrap();
        peer.governance_mut()
            .remove_member_grants(
                &[tilo_action_policy::GrantId("kept-from-secret".to_owned())],
                &owner.0,
                later,
            )
            .unwrap();
        let message = back(&peer, later);
        take(&mut peer, message, later)
            .expect("the owner brings the file back to every member, the member among them");
        assert_eq!(placed(&peer, SECRET), Some(1));
    }
}

tilo_test_env::scenario! {
    fn a_placement_is_written_only_by_who_may_change_a_files_readers;

    phase a_member_who_may_write_the_file_may_not_move_it;
    {
        let (mut peer, owner, (_, kept), _, now) = kept_from_one_file();
        // The member who reads every file, and may write it, moves it out of the kept member's
        // sight, or back into it.
        let (writer_key, writer, _) = add_member_with(&mut peer, &owner.0, now, 9, 10);
        let forged = index_change(
            &peer,
            (&writer_key, &writer),
            |doc, chunks, placements| {
                doc.put(chunks, SEALED.to_string(), all_but(&kept).as_str())
                    .unwrap();
                doc.put(placements, BESIDE, u64::from(SEALED)).unwrap();
            },
            now,
        );
        refused_at_the_tree(forged, &mut peer, now);
        assert_eq!(placed(&peer, BESIDE), None);
    }
}

tilo_test_env::scenario! {
    fn a_placement_into_a_chunk_of_other_readers_is_refused;

    phase the_owner_cannot_move_a_file_where_its_readers_do_not_read;
    {
        let (mut peer, owner, (_, kept), reader, now) = kept_from_one_file();
        // The kept file into a chunk the kept member reads, and the file beside it into a chunk
        // a member who reads it does not.
        for (node, readers) in [
            (SECRET, all_but(&reader)),
            (BESIDE, all_but(&kept)),
            (SECRET, collab_types::Readers::EveryMember.text()),
        ] {
            let (mut peer, now) = (peer.clone(), now);
            let mismatched = index_change(
                &peer,
                (&owner.0, &owner.1),
                |doc, chunks, placements| {
                    doc.put(chunks, SEALED.to_string(), readers.as_str()).unwrap();
                    doc.put(placements, node, u64::from(SEALED)).unwrap();
                },
                now,
            );
            refused_at_the_tree(mismatched, &mut peer, now);
            assert_eq!(placed(&peer, node), None, "{node} moved under {readers}");
        }
        // A chunk listed for its readers keeps them: listing it again for others is refused.
        let message = move_secret(&peer, &owner, &all_but(&kept), now);
        take(&mut peer, message, now)
            .expect("the owner moves the file to a chunk its readers read");
        let relisted = index_change(
            &peer,
            (&owner.0, &owner.1),
            |doc, chunks, _| {
                doc.put(chunks, SEALED.to_string(), all_but(&reader).as_str())
                    .unwrap();
            },
            now,
        );
        refused_at_the_tree(relisted, &mut peer, now);
    }
}

tilo_test_env::scenario! {
    fn a_build_that_does_not_know_the_move_cannot_write_the_file_where_it_was;

    phase a_write_into_the_chunk_the_file_left_is_refused;
    {
        let (mut peer, owner, (_, kept), _, now) = kept_from_one_file();
        let message = move_secret(&peer, &owner, &all_but(&kept), now);
        take(&mut peer, message, now)
            .expect("the owner moves the file");
        // An older build of the owner's own, which places the file where its id says: its write
        // would reach every member, the one kept from it too.
        refused_at_the_tree(rename_in_first_chunk(&peer, (&owner.0, &owner.1), now), &mut peer, now);
        assert!(
            node_of(&peer, SECRET).is_some_and(|fields| !fields
                .iter()
                .any(|(_, value)| value.contains("renamed"))),
            "the chunk every member reads took the moved file's change"
        );
    }
}

tilo_test_env::scenario! {
    fn a_file_whose_readers_the_policy_changed_is_due_to_move;

    phase the_owners_device_is_told_where_the_file_goes_and_no_one_elses;
    {
        let (mut peer, owner, (_, kept), reader, now) = kept_from_one_file();
        let due = |peer: &StatePeer, person: &DeviceCert, now| {
            peer.tree_readers_due(FILES, &person.user_public_key, now)
        };
        assert_eq!(
            due(&peer, &owner.1, now),
            vec![(SECRET.to_owned(), Some(all_but(&kept)))],
            "the file kept from the member is due to move away from them"
        );
        assert!(due(&peer, &kept, now).is_empty(), "a member who may not grant moves nothing");
        assert!(due(&peer, &reader, now).is_empty());
        let message = move_secret(&peer, &owner, &all_but(&kept), now);
        take(&mut peer, message, now).expect("the owner moves the file");
        assert!(due(&peer, &owner.1, now).is_empty(), "a moved file is where it is due");
        let later = now.checked_add(Duration::from_secs(1)).unwrap();
        peer.governance_mut()
            .remove_member_grants(
                &[tilo_action_policy::GrantId("kept-from-secret".to_owned())],
                &owner.0,
                later,
            )
            .unwrap();
        assert_eq!(
            due(&peer, &owner.1, later),
            vec![(SECRET.to_owned(), None)],
            "a file every member reads again is due back where every member reads"
        );
    }
}
