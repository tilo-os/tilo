//! A whole record of the tree after a member is kept from a file: the owner's checkpoint carries
//! the member's write from before the Deny and is taken in as the record it is, while a member's
//! whole copy is still decided change by change.

use super::*;

/// The member renamed `secret.md` while they could, at `now`; the owner then kept them from it a
/// second later and checkpointed the chunk a second after that. A device that was offline the
/// whole time holds the chunk from before the rename and has the governance from after the
/// checkpoint: that device, the owner's checkpoint as it arrives there, the member's device and
/// the time of the checkpoint.
fn offline_through_a_deny() -> (StatePeer, NeighbourMsg, SigningKey, DeviceCert, SystemTime) {
    let (mut owners, owner, key, cert, renamed_at) = member_of_the_folder();
    let mut offline = owners.clone();
    let rename = member_change(
        &owners,
        (&key, &cert),
        ("move", Some(SECRET)),
        |doc, nodes| {
            let node = field_of(doc, nodes, SECRET);
            doc.put(&node, "name", "renamed.md").unwrap();
        },
        renamed_at,
    );
    take(&mut owners, rename, renamed_at).expect("the member renames the file while they may");
    let denied_at = renamed_at.checked_add(Duration::from_secs(1)).unwrap();
    keep_from_secret(&mut owners, &owner, &cert, denied_at);
    let checkpointed_at = denied_at.checked_add(Duration::from_secs(1)).unwrap();
    let record = owners.document(FILES, &chunk()).unwrap();
    let checkpoint = owners
        .publication_mut()
        .publish_document(FILES, &chunk(), record, &owner.0, checkpointed_at)
        .unwrap();
    offline
        .receive_from(
            crate::fixture::origin(&owner.0),
            owners.workspace_message(),
            checkpointed_at,
        )
        .unwrap();
    (offline, checkpoint, key, cert, checkpointed_at)
}

/// The name the chunk `peer` holds gives `node`.
fn name_of(peer: &StatePeer, node: &str) -> Option<String> {
    node_of(peer, node)?
        .into_iter()
        .find_map(|(field, value)| (field == "name").then_some(value))
}

tilo_test_env::scenario! {
    fn a_whole_record_after_a_deny_is_decided_by_who_sends_it;

    phase the_owners_checkpoint_carries_a_write_made_before_the_deny;
    {
        let (mut offline, checkpoint, _, _, now) = offline_through_a_deny();
        assert_eq!(name_of(&offline, SECRET).as_deref(), Some("\"secret.md\""));
        take(&mut offline, checkpoint, now)
            .expect("the owner's checkpoint was refused for a write made before the Deny");
        assert_eq!(
            name_of(&offline, SECRET).as_deref(),
            Some("\"renamed.md\""),
            "the owner's checkpoint did not land"
        );
    }

    phase a_members_whole_copy_of_the_covered_record_is_decided_change_by_change;
    {
        let (mut offline, checkpoint, key, cert, now) = offline_through_a_deny();
        let NeighbourMsg::AppDocument { envelope: covering, .. } = &checkpoint else {
            panic!("a write");
        };
        // The member sends the record whole at the checkpoint's place in the log, the way the
        // owner's covering checkpoint arrives, with a rename of the file they are now kept from.
        let mut envelope = member_snapshot(
            &offline,
            &chunk(),
            (&key, &cert),
            |doc| {
                ActionContext::for_resource(chunk(), TREE_KIND, "Files")
                    .with_app(FILES, "Files")
                    .with_described(
                        Described::new(Did::Verb(VerbCall::new(
                            ActionKey::new(FILES, TREE_KIND, "move"),
                            [],
                        )))
                        .on(BESIDE, BESIDE),
                    )
                    .with_invoker(ActionInvoker::person(hex::encode(cert.user_public_key)))
                    .entry_in(doc)
                    .unwrap()
            },
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "stolen.md").unwrap();
            },
            now,
        );
        envelope.seq = covering.seq;
        collab_types::sign_op(&mut envelope, &key).unwrap();
        refused_at_the_tree(sent(&chunk(), envelope), &mut offline, now);
        assert_eq!(
            name_of(&offline, SECRET).as_deref(),
            Some("\"secret.md\""),
            "a member's whole copy renamed the file they are kept from"
        );
    }
}

/// The owner's peer holding the tree's chunk, with the member made an administrator and kept from
/// `secret.md`: the administrator's device key and certificate.
fn administrator_kept_from_secret() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let (mut peer, owner, key, cert, now) = member_of_the_folder();
    assert!(
        peer.governance_mut()
            .declare_member(
                cert.user_public_key,
                crate::join::Role::Editor,
                true,
                None,
                &owner.0,
                now,
            )
            .unwrap()
    );
    keep_from_secret(&mut peer, &owner, &cert, now);
    // An administrator's grant is at the workspace's governance actions, not at its files, so a
    // Deny at a file names an administrator as it names any member.
    assert!(peer.administers_history(&cert.user_public_key));
    let access = peer
        .governance()
        .access_of(&[cert.device_public_key], now)
        .unwrap()
        .remove(&cert.device_public_key)
        .unwrap();
    let cx = tilo_action_policy::Context::at_time(now);
    let answer = |node: &str| {
        access.answer(
            &node_scope(node).action("move"),
            tilo_action_types::ActionKind::Undoable,
            &cx,
        )
    };
    assert_eq!(answer(SECRET), Answer::Deny);
    assert_eq!(answer(BESIDE), Answer::Allow);
    (peer, key, cert, now)
}

/// The entry of a move the device `cert` names, at the node `node` of `record`.
fn move_entry(record: &str, cert: &DeviceCert, node: &str, doc: &AutoCommit) -> String {
    ActionContext::for_resource(record, TREE_KIND, "Files")
        .with_app(FILES, "Files")
        .with_described(
            Described::new(Did::Verb(VerbCall::new(
                ActionKey::new(FILES, TREE_KIND, "move"),
                [],
            )))
            .on(node, node),
        )
        .with_invoker(ActionInvoker::person(hex::encode(cert.user_public_key)))
        .entry_in(doc)
        .unwrap()
}

tilo_test_env::scenario! {
    fn an_administrator_kept_from_a_file_cannot_write_it_in_a_whole_record;

    phase a_whole_copy_renaming_it_is_refused;
    {
        let (mut peer, key, cert, now) = administrator_kept_from_secret();
        let envelope = member_snapshot(
            &peer,
            &chunk(),
            (&key, &cert),
            |doc| move_entry(&chunk(), &cert, SECRET, doc),
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "stolen.md").unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&chunk(), envelope), &mut peer, now);
        assert_eq!(name_of(&peer, SECRET).as_deref(), Some("\"secret.md\""));
    }

    phase a_new_chunk_holding_it_is_refused;
    {
        let (mut peer, key, cert, now) = administrator_kept_from_secret();
        let record = unused_chunk();
        let genesis = empty_genesis(&record, (&key, &cert), now);
        take(&mut peer, sent(&record, genesis), now)
            .expect("the empty genesis of a chunk is taken in");
        // The receiver keeps none of this chunk's nodes, so only what the policy says of the
        // administrator, not what the receiver holds, keeps the kept file out of it.
        let forged = forged_whole(
            &record,
            (&key, &cert),
            |doc| move_entry(&record, &cert, SECRET, doc),
            |doc| {
                let nodes = doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
                let node = doc.put_object(&nodes, SECRET, ObjType::Map).unwrap();
                doc.put(&node, "name", "stolen.md").unwrap();
                doc.put(&node, "parent", "trip").unwrap();
                doc.put(&node, "kind", "file").unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&record, forged), &mut peer, now);
        assert!(
            node_of_in(&peer, &record, SECRET).is_none(),
            "the administrator's new chunk carried the kept file in"
        );
    }

    phase an_administrator_kept_from_nothing_checkpoints_the_record_as_it_stands;
    {
        // The rule only narrows: an administrator no file is kept from still sends the record
        // as the checkpoint it is.
        let (mut peer, owner, key, cert, now) = member_of_the_folder();
        assert!(
            peer.governance_mut()
                .declare_member(
                    cert.user_public_key,
                    crate::join::Role::Editor,
                    true,
                    None,
                    &owner.0,
                    now,
                )
                .unwrap()
        );
        let envelope = member_snapshot(
            &peer,
            &chunk(),
            (&key, &cert),
            |doc| move_entry(&chunk(), &cert, SECRET, doc),
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "kept.md").unwrap();
            },
            now,
        );
        take(&mut peer, sent(&chunk(), envelope), now)
            .expect("an administrator's whole copy of the record is taken in");
        assert_eq!(name_of(&peer, SECRET).as_deref(), Some("\"kept.md\""));
    }
}

tilo_test_env::scenario! {
    fn a_member_cannot_readdress_content_with_a_whole_record;

    phase a_members_whole_record_after_an_empty_genesis_writes_no_alias;
    {
        // The member founds the tree's own record empty on a device that keeps none of it, then
        // sends it whole with one change stamped as the framework's migration, pointing the kept
        // file's content at their own. Only a branch's import re-addresses content, and only one
        // who checkpoints the tree imports it.
        let (mut receiver, key, cert, now) = a_peer_keeping_no_chunk();
        let record = tree_record();
        let genesis = empty_genesis(&record, (&key, &cert), now);
        take(&mut receiver, sent(&record, genesis), now)
            .expect("the empty genesis of the tree's record is taken in");
        let forged = forged_whole(
            &record,
            (&key, &cert),
            |_| tilo_actions::FrameworkChange::Migrate.change_message(),
            |doc| {
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, "aa".repeat(32).as_str(), "bb".repeat(32))
                    .unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&record, forged), &mut receiver, now);
        assert!(
            aliases_of(&receiver, &record).is_empty(),
            "the member's whole record re-addressed content"
        );
    }

    phase a_members_own_import_step_lets_their_whole_record_write_no_alias;
    {
        // An administrator records an import step saying the member's device imported their
        // history of the tree's record through every write it will ever make, then the member
        // sends the record whole stamped as that import. A step names whose writes the nameless
        // changes are; it makes no one a checkpointer of the tree.
        let (mut receiver, key, cert, now) = a_peer_keeping_no_chunk();
        let owner = crate::fixture::device(1, 2);
        let record = tree_record();
        let step = crate::ImportedHistory::signed(
            WORKSPACE,
            cert.user_public_key,
            vec![crate::Imported {
                device: cert.device_public_key,
                record: neighbour_wire::app_document_group(FILES, &record),
                seq: u64::MAX,
            }],
            &key,
        );
        assert!(
            receiver
                .governance_mut()
                .author_imported_history(&step, &owner.0, now)
                .unwrap(),
            "an administrator records the member's import step"
        );
        let genesis = empty_genesis(&record, (&key, &cert), now);
        take(&mut receiver, sent(&record, genesis), now)
            .expect("the empty genesis of the tree's record is taken in");
        let forged = forged_whole(
            &record,
            (&key, &cert),
            |_| tilo_actions::FrameworkChange::Migrate.change_message(),
            |doc| {
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, "aa".repeat(32).as_str(), "bb".repeat(32))
                    .unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&record, forged), &mut receiver, now);
        assert!(
            aliases_of(&receiver, &record).is_empty(),
            "the member's own import step let their whole record re-address content"
        );
    }
}

tilo_test_env::scenario! {
    fn an_administrator_asked_at_a_file_sends_no_checkpoint_of_it;

    phase a_whole_copy_renaming_a_file_they_must_ask_for_is_refused;
    {
        // A receiver takes only what is allowed: an Ask at the file refuses the administrator's
        // write of it in pieces, so it keeps their whole record from carrying it in too.
        let (mut peer, owner, key, cert, now) = member_of_the_folder();
        assert!(
            peer.governance_mut()
                .declare_member(
                    cert.user_public_key,
                    crate::join::Role::Editor,
                    true,
                    None,
                    &owner.0,
                    now,
                )
                .unwrap()
        );
        peer.governance_mut()
            .put_member_grants(
                &[Grant::new(
                    "asks-for-secret",
                    Grantee::person(hex::encode(cert.user_public_key)),
                    node_scope(SECRET),
                    tilo_action_types::KindSet::UNDOABLE,
                    Answer::Ask,
                    Grantee::person(hex::encode(owner.1.user_public_key)),
                )],
                &owner.0,
                now,
            )
            .unwrap();
        let envelope = member_snapshot(
            &peer,
            &chunk(),
            (&key, &cert),
            |doc| move_entry(&chunk(), &cert, SECRET, doc),
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "stolen.md").unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&chunk(), envelope), &mut peer, now);
        assert_eq!(name_of(&peer, SECRET).as_deref(), Some("\"secret.md\""));
    }
}
