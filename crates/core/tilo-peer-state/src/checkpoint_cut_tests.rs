//! A record the owner's device sends whole is the owner's checkpoint of it, taken as the owner's
//! write. A write that device took in before a Deny reached it, and that the Deny refuses, stays
//! out of that checkpoint: a device that refused the write does not take it in with the record.
use super::*;

/// An administrator of the workspace in `peer`: their device key and certificate.
fn administrator(peer: &mut StatePeer) -> (SigningKey, DeviceCert) {
    let (owner_key, _) = owner();
    let key = SigningKey::from_bytes(&[52; 32]);
    let cert = member_cert(&SigningKey::from_bytes(&[51; 32]), &key, "administrator");
    let signed = crate::fixture::invitation(peer, &owner_key, at(), |grant| {
        grant.role = Role::Editor;
        grant.nonce = [53; 16];
        grant.recipient_user_public_key = Some(cert.user_public_key);
    });
    let redemption = crate::fixture::redeem(&signed, (&key, &cert), 54, at());
    assert!(
        peer.governance_mut()
            .admit_invited_member(&redemption, &key, at())
            .unwrap()
    );
    assert!(
        peer.governance_mut()
            .declare_member(
                cert.user_public_key,
                Role::Editor,
                true,
                None,
                &owner_key,
                at()
            )
            .unwrap()
    );
    (key, cert)
}

/// `by` keeps `member` from changing the record `record`, as `by`'s device writes it on `peer`.
fn deny(
    peer: &mut StatePeer,
    (key, by): (&SigningKey, &DeviceCert),
    member: &DeviceCert,
    record: &str,
) {
    assert!(
        peer.governance_mut()
            .put_member_grants(
                &[tilo_action_policy::Grant::new(
                    format!("kept-from-{record}"),
                    tilo_action_policy::Grantee::person(hex::encode(member.user_public_key)),
                    tilo_action_policy::TreePath::workspace(WORKSPACE)
                        .app(APP)
                        .kind(KIND)
                        .resource(record),
                    tilo_action_types::KindSet::UNDOABLE,
                    tilo_action_policy::Answer::Deny,
                    tilo_action_policy::Grantee::person(hex::encode(by.user_public_key)),
                )],
                key,
                at(),
            )
            .unwrap()
    );
}

/// The owner's device took the guest's edit in while it was allowed; an administrator's device,
/// which never took it, then kept the guest from `kept_from` and wrote its cut. The owner's copy
/// once it took the administrator's governance in, a device that took that governance before the
/// edit reached it, the guest's device and the edit.
fn edit_crossing_a_deny(kept_from: &str) -> (StatePeer, StatePeer, DeviceCert, NeighbourMsg) {
    let (mut owner_copy, key, guest) = workspace_with(Role::Editor);
    let (admin_key, admin) = administrator(&mut owner_copy);
    let mut receiver = empty_copy(Arc::new(Source(true)));
    take_in(&mut receiver, &mut owner_copy, true);
    let mut admin_copy = owner_copy.clone();
    let edit = edit(&owner_copy, &key, "crossed", 1);
    sent(&mut owner_copy, &guest, edit.clone()).expect("the guest may edit before the Deny");
    deny(&mut admin_copy, (&admin_key, &admin), &guest, kept_from);
    handed(&mut receiver, &admin, admin_copy.workspace_message()).expect("the Deny");
    handed(&mut owner_copy, &admin, admin_copy.workspace_message()).expect("the Deny");
    (owner_copy, receiver, guest, edit)
}

/// The owner's checkpoint of the record as `owner_copy` holds it, arriving at `receiver` after
/// the governance that covers it: taken in, whether or not it changes the record there.
fn checkpoint_arrives(owner_copy: &mut StatePeer, receiver: &mut StatePeer) {
    let (owner_key, owner) = owner();
    let record = owner_copy.document(APP, RECORD).unwrap();
    let checkpoint = owner_copy
        .publication_mut()
        .publish_document(APP, RECORD, record, &owner_key, at())
        .unwrap();
    let from = TransportOrigin::RetainedServerDelta(owner.device_public_key);
    receiver
        .receive_from(from, owner_copy.workspace_message(), at())
        .unwrap();
    let report = receiver.receive_from(from, checkpoint, at()).unwrap();
    assert!(
        !report.deferred && report.rejected == 0 && report.dropped.is_empty(),
        "the owner's checkpoint was not taken in: {report:?}"
    );
}

tilo_test_env::scenario! {
    fn an_owners_checkpoint_carries_no_write_a_deny_refuses;

    phase a_write_the_receiver_refused_does_not_arrive_in_the_owners_checkpoint;
    {
        let (mut owner_copy, mut receiver, guest, edit) = edit_crossing_a_deny(RECORD);
        refused(&mut receiver, &guest, edit.clone());
        assert_eq!(value(&receiver), "seed");
        checkpoint_arrives(&mut owner_copy, &mut receiver);
        assert_eq!(
            value(&receiver),
            "seed",
            "the owner's checkpoint carried a write the Deny refuses"
        );
        refused(&mut receiver, &guest, edit);
    }

    phase a_write_allowed_when_made_stays_after_a_deny_of_another_record;
    {
        let (mut owner_copy, mut receiver, _, _) = edit_crossing_a_deny("tab:2");
        checkpoint_arrives(&mut owner_copy, &mut receiver);
        assert_eq!(
            value(&receiver),
            "crossed",
            "a Deny of another record took an allowed write out of the checkpoint"
        );
    }
}

/// A Deny of one member makes the owner's device decide again only that member's writes no
/// checkpoint covers, however many writes of others it holds: what keeping writes until a
/// checkpoint covers them costs when governance cuts someone.
#[test]
fn a_cut_decides_again_only_the_writes_of_whom_it_cuts() {
    const OTHERS: u64 = 1_000;
    const THEIRS: u64 = 3;
    let (mut owner_copy, key, guest) = workspace_with(Role::Editor);
    let (admin_key, admin) = administrator(&mut owner_copy);
    let mut doc = AutoCommit::load(&owner_copy.document(APP, RECORD).unwrap()).unwrap();
    let mut write = |peer: &mut StatePeer, (key, cert): (&SigningKey, &DeviceCert), seq: u64| {
        doc.set_actor(automerge::ActorId::from(
            key.verifying_key().to_bytes().to_vec(),
        ));
        let before = doc.get_heads();
        doc.put(ROOT, "value", format!("edit {seq}")).unwrap();
        step(&mut doc, edit_value(), None, cert.user_public_key);
        let message = under(
            signed_write_at(&mut doc, &before, key, seq),
            &heads(peer),
            key,
        );
        sent(peer, cert, message).expect("a member edits");
    };
    for seq in 1..=OTHERS {
        write(&mut owner_copy, (&admin_key, &admin), seq);
    }
    for seq in 1..=THEIRS {
        write(&mut owner_copy, (&key, &guest), seq);
    }
    let before = owner_copy.cuts_before().unwrap();
    let (owner_key, owner) = owner();
    deny(&mut owner_copy, (&owner_key, &owner), &guest, "tab:2");
    let again = owner_copy.decide_uncovered_again(before).unwrap();
    assert_eq!(
        (again.decided, again.taken_out),
        (usize::try_from(THEIRS).unwrap(), 0),
        "the cut decides again the writes of whom it cuts, and only theirs"
    );
}
