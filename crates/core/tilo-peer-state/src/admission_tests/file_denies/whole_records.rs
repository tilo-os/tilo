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
