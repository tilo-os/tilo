//! A workspace keeps a device's verdict on a write in that device's own slice
//! of the workspace document, hands it on with the workspace, and lets it go
//! when a write of the same author lands.
use super::*;

fn forbidden() -> crate::AdmissionError {
    crate::AdmissionError::forbidden("no permission")
}

/// The write `key`'s device publishes into the workspace's record, authored
/// by `author` as another device's peer sees it arrive.
fn write(author: &mut StatePeer, key: &SigningKey, now: SystemTime, name: &str) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&author.document("test.app", "tab:1").unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    doc.put(ROOT, name, name).unwrap();
    doc.commit_edit(
        "fixture",
        "fixture",
        &certificate(author, key).user_public_key,
    );
    author
        .publication_mut()
        .publish_incremental("test.app", "tab:1", doc.save_after(&heads), key, now)
        .unwrap()
}

/// The certificate of the device `key` in `peer`'s workspace.
fn certificate(peer: &StatePeer, key: &SigningKey) -> DeviceCert {
    let device = key.verifying_key().to_bytes();
    peer.owner_certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == device)
        .expect("the workspace holds the device's certificate")
}

tilo_test_env::scenario! {
    fn a_workspace_keeps_a_devices_verdict_on_a_write_until_it_lands;

    phase a_workspace_keeps_a_verdict_on_a_write_and_lets_it_go_when_the_write_lands;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let a_cert = certificate(&peer, &a_key);
        // Two writes of b's device, in the order its peer published them.
        let mut theirs = peer.clone();
        let first = write(&mut theirs, &b_key, now, "first");
        let second = write(&mut theirs, &b_key, now, "second");
        assert!(
            peer.workspace_mut()
                .refuse_write(&a_cert, &second, &forbidden(), &a_key, now)
                .unwrap(),
            "the workspace takes the device's verdict"
        );
        assert!(
            !peer
                .workspace_mut()
                .refuse_write(&a_cert, &second, &forbidden(), &a_key, now)
                .unwrap(),
            "one verdict per write"
        );
        let held = peer.workspace().write_refusals();
        assert_eq!(held.len(), 1, "{held:?}");
        let refusal = &held[0];
        assert_eq!(refusal.by, a_cert.device_public_key, "the refuser's own");
        assert_eq!(
            refusal.author,
            b_key.verifying_key().to_bytes(),
            "the write it refused is its author's"
        );
        assert_eq!(refusal.reason, crate::RefusalReason::Forbidden);
        assert_eq!(refusal.workspace, peer.workspace_id());
        assert!(
            !refusal.changes.is_empty(),
            "it names what the write carried"
        );
        // The verdict survives a restart: it is part of the workspace's document.
        let mut restored = StatePeer::restore(
            &peer.durable().unwrap(),
            peer.workspace_id(),
            certificate(&peer, &a_key),
            vec![certificate(&peer, &b_key)],
            RevocationList::new(),
            now,
        )
        .unwrap();
        assert_eq!(
            restored.workspace().write_refusals(),
            held,
            "the workspace keeps the verdict"
        );
        // A write before the refused one is not what landed.
        assert!(
            !restored
                .workspace_mut()
                .clear_landed_write(&a_cert, &first, &a_key, now)
                .unwrap(),
            "an earlier write leaves the verdict"
        );
        assert_eq!(restored.workspace().write_refusals().len(), 1);
        assert!(
            restored
                .workspace_mut()
                .clear_landed_write(&a_cert, &second, &a_key, now)
                .unwrap(),
            "the refused write landing lets the verdict go"
        );
        assert!(restored.workspace().write_refusals().is_empty());
    }

    phase a_verdict_keeps_the_class_admission_refused_with;
    {
        // The class is the refusal's own, never read back from its words:
        // "certified identity missing" names no missing write, and a full
        // history names no malformed one.
        for (refused, class) in [
            (
                crate::AdmissionError::from(crate::MembershipError::UnknownDevice),
                crate::RefusalReason::NotCertified,
            ),
            (crate::AdmissionError::HistoryFull, crate::RefusalReason::Full),
        ] {
            let (mut peer, a_key, b_key, _, now) = seeded();
            let a_cert = certificate(&peer, &a_key);
            let mut theirs = peer.clone();
            let message = write(&mut theirs, &b_key, now, "value");
            peer.workspace_mut()
                .refuse_write(&a_cert, &message, &refused, &a_key, now)
                .unwrap();
            let held = peer.workspace().write_refusals();
            assert_eq!(held.len(), 1, "{held:?}");
            assert_eq!(held[0].reason, class, "{refused}");
            assert_eq!(held[0].detail, refused.to_string(), "the words stay as they were");
        }
    }

    phase a_verdict_is_kept_only_in_the_slice_of_the_device_that_made_it;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let a_cert = certificate(&peer, &a_key);
        let b_cert = certificate(&peer, &b_key);
        let mut theirs = peer.clone();
        let message = write(&mut theirs, &b_key, now, "value");
        let before = peer.admitted_workspace().cloned();
        peer.workspace_mut()
            .refuse_write(&a_cert, &message, &forbidden(), &a_key, now)
            .unwrap();
        let after = peer.admitted_workspace().unwrap().clone();
        assert!(
            crate::workspace::refusal_slices_in(
                &crate::workspace::patches_of(before.as_ref(), &after),
                &after,
                before.as_ref(),
                Some(&a_cert.user_public_key),
                Some(&a_cert.device_public_key),
                None,
            ),
            "the verdict is the refuser's own slice"
        );
        assert!(
            !crate::workspace::refusal_slices_in(
                &crate::workspace::patches_of(before.as_ref(), &after),
                &after,
                before.as_ref(),
                Some(&b_cert.user_public_key),
                Some(&b_cert.device_public_key),
                None,
            ),
            "a change from another device leaves the verdict alone"
        );
        assert!(
            !crate::workspace::refusal_slices_in(
                &crate::workspace::patches_of(before.as_ref(), &after),
                &after,
                before.as_ref(),
                Some(&a_cert.user_public_key),
                None,
                None,
            ),
            "a sender that names no device files no verdict"
        );
        peer.workspace_mut().clear_landed_write(&a_cert, &message, &a_key, now).unwrap();
        let cleared = peer.admitted_workspace().unwrap();
        assert!(
            !crate::workspace::refusal_slices_in(
                &crate::workspace::patches_of(Some(&after), cleared),
                cleared,
                Some(&after),
                Some(&a_cert.user_public_key),
                Some(&b_cert.device_public_key),
                None,
            ),
            "another device cannot withdraw the recorder's verdict"
        );
    }

    phase files_write_refusal_says_what_a_landed_write_would_clear;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let a_cert = certificate(&peer, &a_key);
        let mut theirs = peer.clone();
        let first = write(&mut theirs, &b_key, now, "first");
        let second = write(&mut theirs, &b_key, now, "second");
        let third = write(&mut theirs, &b_key, now, "third");
        assert!(
            !peer.workspace().files_write_refusal(&a_cert, &second),
            "a write no verdict names has nothing a landing would clear"
        );
        peer.workspace_mut()
            .refuse_write(&a_cert, &second, &forbidden(), &a_key, now)
            .unwrap();
        assert!(
            peer.workspace().files_write_refusal(&a_cert, &second),
            "the refused write landing clears the verdict"
        );
        assert!(
            peer.workspace().files_write_refusal(&a_cert, &third),
            "a later write of the same author clears it too"
        );
        assert!(
            !peer.workspace().files_write_refusal(&a_cert, &first),
            "a write before the refused one clears nothing"
        );
        let a_made = write(&mut peer.clone(), &a_key, now, "a's own");
        assert!(
            !peer.workspace().files_write_refusal(&a_cert, &a_made),
            "no verdict filed on another author's write"
        );
    }

    phase a_write_refused_for_good_is_settled_and_one_that_may_land_is_not;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let a_cert = certificate(&peer, &a_key);
        let b_cert = certificate(&peer, &b_key);
        let mut theirs = peer.clone();
        let first = write(&mut theirs, &b_key, now, "first");
        let second = write(&mut theirs, &b_key, now, "second");
        let third = write(&mut theirs, &b_key, now, "third");
        assert!(
            !peer.workspace().refused_for_good(&a_cert, &second),
            "a write no verdict names is judged"
        );
        peer.workspace_mut()
            .refuse_write(&a_cert, &second, &forbidden(), &a_key, now)
            .unwrap();
        assert!(
            peer.workspace().refused_for_good(&a_cert, &second),
            "the write refused for good is settled"
        );
        assert!(
            peer.workspace().refused_for_good(&a_cert, &first),
            "and so is an earlier write of its author to the record"
        );
        assert!(
            !peer.workspace().refused_for_good(&a_cert, &third),
            "a later write is judged"
        );
        assert!(
            !peer.workspace().refused_for_good(&b_cert, &second),
            "another device's verdict settles nothing for this one"
        );
        // A write refused for a reason that passes is judged again: it may land then. So is one
        // whose writer was not certified here yet.
        for refused in [
            crate::AdmissionError::HistoryFull,
            crate::AdmissionError::from(crate::MembershipError::UnknownDevice),
        ] {
            let (mut peer, a_key, b_key, _, now) = seeded();
            let a_cert = certificate(&peer, &a_key);
            let message = write(&mut peer.clone(), &b_key, now, "value");
            peer.workspace_mut()
                .refuse_write(&a_cert, &message, &refused, &a_key, now)
                .unwrap();
            assert!(
                !peer.workspace().refused_for_good(&a_cert, &message),
                "{refused}"
            );
        }
    }
    phase a_verdict_is_encoded_as_before_whichever_judgement_filed_it;
    {
        // The fields a verdict always had: which of its verdicts a device's own rules made stays
        // on that device, so every peer reads a verdict, a row of them and a list of them as before.
        #[derive(serde::Serialize)]
        struct Before<'a>(&'a str, &'a str, &'a str, [u8; 32], u64, &'a str, &'a [[u8; 32]]);
        let before = |v: &neighbour_wire::WriteRefusal, signature: &[u8]| {
            let at = Before(&v.workspace, &v.app, &v.record, v.author, v.seq, &v.operation, &v.changes);
            let tail = (v.reason, v.detail.as_str(), v.by, v.at_ns, signature);
            postcard::to_stdvec(&(at, tail)).unwrap()
        };
        let (peer, a_key, b_key, _, now) = seeded();
        let a_cert = certificate(&peer, &a_key);
        let message = write(&mut peer.clone(), &b_key, now, "value");
        let NeighbourMsg::AppDocument { envelope, .. } = &message else { panic!("a record write") };
        let mut filed = Vec::new();
        for store in [true, false] {
            let mut peer = peer.clone();
            let workspace = peer.workspace_mut();
            let filed_here = if store {
                let at = ("test.app", "tab:1");
                workspace.refuse_changes(&a_cert, at, (envelope, vec![[7; 32]]), &forbidden(), &a_key, now)
            } else {
                workspace.refuse_write(&a_cert, &message, &forbidden(), &a_key, now)
            };
            assert_eq!(filed_here, Ok(true), "store {store}");
            let doc = peer.admitted_workspace().unwrap();
            let rows = doc.get(ROOT, tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY);
            let rows = rows.unwrap().unwrap().1;
            let row = doc.get(&rows, doc.keys(&rows).next().unwrap()).unwrap().unwrap().1;
            let value = doc.get(&row, doc.keys(&row).next().unwrap()).unwrap().unwrap().0;
            let bytes = value.as_bytes().unwrap().to_vec();
            let verdict: neighbour_wire::WriteRefusal = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(bytes, before(&verdict, &verdict.signature), "store {store}: its row");
            assert_eq!(verdict.signed_bytes().unwrap(), before(&verdict, &[]), "store {store}");
            filed.push(verdict);
        }
        let list = NeighbourMsg::WriteRefusals { refusals: filed.clone() };
        let list = postcard::to_stdvec(&list).unwrap();
        let mut held = postcard::to_stdvec(&filed.len()).unwrap();
        held.extend(filed.iter().flat_map(|verdict| before(verdict, &verdict.signature)));
        assert!(list.ends_with(&held), "a list of a store's and the rules' verdicts");
    }
    phase each_refused_write_of_a_store_document_keeps_its_own_verdict;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let (a_cert, mut theirs) = (certificate(&peer, &a_key), peer.clone());
        let store = ("test.app", "0123456789abcdef/note~1");
        // Three writes of b's device, as they reach the store's document.
        let [x, y, z] = ["x", "y", "z"].map(|name| {
            let mut message = write(&mut theirs, &b_key, now, name);
            let NeighbourMsg::AppDocument { document_id, .. } = &mut message else { panic!("a record write") };
            *document_id = store.1.to_owned();
            message
        });
        let envelope = |message: &NeighbourMsg| match message {
            NeighbourMsg::AppDocument { envelope, .. } => envelope.clone(),
            _ => panic!("a record write"),
        };
        let author = *envelope(&x).author.as_bytes();
        let held = |peer: &StatePeer| {
            let mut held = peer.workspace().own_write_refusals(&a_cert, store, author);
            held.sort_by_key(|verdict| verdict.seq);
            held.into_iter().map(|verdict| (verdict.seq, verdict.reason, verdict.changes)).collect::<Vec<_>>()
        };
        let malformed = crate::AdmissionError::malformed("a record of a kind it does not claim");
        // The store refuses two records of x as malformed and one of y as not permitted, and the
        // rules make z wait.
        peer.workspace_mut().refuse_changes(&a_cert, store, (&envelope(&x), vec![[1; 32], [2; 32]]), &malformed, &a_key, now).unwrap();
        peer.workspace_mut().refuse_changes(&a_cert, store, (&envelope(&y), vec![[3; 32]]), &forbidden(), &a_key, now).unwrap();
        peer.workspace_mut().refuse_signed_write(&a_cert, store, &envelope(&z), &crate::AdmissionError::HistoryFull, &a_key, now).unwrap();
        let waits = held(&peer).pop().expect("z's verdict").2;
        let (x_seq, y_seq, z_seq) = (envelope(&x).seq, envelope(&y).seq, envelope(&z).seq);
        use crate::RefusalReason::{Forbidden, Full, Malformed};
        assert_eq!(held(&peer), [
            (x_seq, Malformed, vec![[1; 32], [2; 32]]),
            (y_seq, Forbidden, vec![[3; 32]]),
            (z_seq, Full, waits),
        ], "each write its own verdict, under its own reason");
        assert_eq!(peer.workspace().write_refusals().len(), 3, "every member reads each");
        // The same verdict on the same write is filed once; one that waits leaves one for good.
        let again = peer.workspace_mut().refuse_changes(&a_cert, store, (&envelope(&y), vec![[3; 32]]), &forbidden(), &a_key, now);
        assert_eq!(again, Ok(false));
        peer.workspace_mut().refuse_signed_write(&a_cert, store, &envelope(&y), &crate::AdmissionError::HistoryFull, &a_key, now).unwrap();
        assert_eq!(held(&peer)[1], (y_seq, Forbidden, vec![[3; 32]]));
        // A replay takes z, and of what the verdicts name the store still lacks [2] and [3]: z's
        // verdict goes, x's names what it lacks, and y's stays as it was.
        assert!(peer.workspace_mut().narrow_landed_write(&a_cert, &z, &[[2; 32], [3; 32]], &a_key, now).unwrap());
        assert_eq!(held(&peer), [(x_seq, Malformed, vec![[2; 32]]), (y_seq, Forbidden, vec![[3; 32]])]);
        // x landing whole clears its own verdict, and no later one.
        assert!(peer.workspace_mut().clear_landed_write(&a_cert, &x, &a_key, now).unwrap());
        assert_eq!(held(&peer), [(y_seq, Forbidden, vec![[3; 32]])]);
    }
}

/// A copy can receive the same signed write before and after it learns
/// who wrote it. The first verdict must neither settle the write nor mask
/// the result of checking the writer's permissions.
#[test]
fn a_missing_certificate_does_not_hide_the_decision_on_replay() {
    let (mut peer, a_key, b_key, _, now) = seeded();
    let cert = certificate(&peer, &a_key);
    let message = write(&mut peer.clone(), &b_key, now, "value");
    let missing = crate::AdmissionError::from(crate::MembershipError::UnknownDevice);
    let file = |peer: &mut StatePeer, error: &crate::AdmissionError| {
        peer.workspace_mut()
            .refuse_write(&cert, &message, error, &a_key, now)
            .unwrap()
    };

    assert!(file(&mut peer, &missing));
    let waiting = peer.workspace().write_refusals();
    assert_eq!(waiting.len(), 1);
    assert!(!waiting[0].reason.permanent());
    assert!(!peer.workspace().refused_for_good(&cert, &message));

    let mut allowed = peer.clone();
    assert!(
        allowed
            .workspace_mut()
            .clear_landed_write(&cert, &message, &a_key, now)
            .unwrap()
    );
    assert!(allowed.workspace().write_refusals().is_empty());

    assert!(file(&mut peer, &forbidden()));
    assert!(
        !file(&mut peer, &missing),
        "a late copy cannot undo a denial"
    );
    let final_verdict = peer.workspace().write_refusals();
    assert_eq!(final_verdict.len(), 1);
    assert_eq!(final_verdict[0].seq, waiting[0].seq);
    assert_eq!(final_verdict[0].reason, crate::RefusalReason::Forbidden);
    assert!(peer.workspace().refused_for_good(&cert, &message));
}

/// Two devices of one person, each filing its first verdict without seeing the
/// other's, keep both after a merge: the verdicts sit in rows of the map the
/// workspace is founded with, not in a map the first of them made.
#[test]
fn two_devices_first_verdicts_both_survive_a_merge() {
    let (mut left, a_key, b_key, _, now) = seeded();
    let a_cert = certificate(&left, &a_key);
    let b_cert = certificate(&left, &b_key);
    let mut right = left.clone();
    let mut theirs = left.clone();
    // One write of each device, each refused by the other device.
    let from_b = write(&mut theirs, &b_key, now, "first");
    let from_a = write(&mut theirs, &a_key, now, "second");
    left.workspace_mut()
        .refuse_write(&a_cert, &from_b, &forbidden(), &a_key, now)
        .unwrap();
    right
        .workspace_mut()
        .refuse_write(&b_cert, &from_a, &forbidden(), &b_key, now)
        .unwrap();
    // What each device holds, merged into the other's as a sync would.
    let heads = left.workspace_heads().unwrap();
    let changes = right.workspace_changes_since(&heads);
    let workspace = left.workspace_id().to_owned();
    left.receive_from(
        crate::TransportOrigin::ServerDelta(b_cert.device_public_key),
        crate::NeighbourMsg::SyncResp { changes, workspace },
        now,
    )
    .unwrap();
    let held = left.workspace().write_refusals();
    assert_eq!(held.len(), 2, "both devices' first verdicts keep: {held:?}");
    assert!(
        held.iter()
            .any(|verdict| verdict.by == a_cert.device_public_key)
    );
    assert!(
        held.iter()
            .any(|verdict| verdict.by == b_cert.device_public_key)
    );

    // B now accepts A's write. The next sync must retire only B's verdict.
    let heads = right.workspace_heads().unwrap();
    assert!(
        right
            .workspace_mut()
            .clear_landed_write(&b_cert, &from_a, &b_key, now)
            .unwrap()
    );
    let changes = right.workspace_changes_since(&heads);
    let workspace = left.workspace_id().to_owned();
    left.receive_from(
        crate::TransportOrigin::ServerDelta(b_cert.device_public_key),
        crate::NeighbourMsg::SyncResp { changes, workspace },
        now,
    )
    .expect("the recorder can withdraw its own verdict");
    let remaining = left.workspace().write_refusals();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].by, a_cert.device_public_key);
}

/// A record id may hold ':', so the key of another record's verdict can begin with the key of
/// one author's verdicts on this record: it is still not one of theirs.
#[test]
fn a_verdict_on_a_record_whose_id_holds_another_key_is_not_read_as_its() {
    let (mut peer, a_key, b_key, _, now) = seeded();
    let a_cert = certificate(&peer, &a_key);
    let message = write(&mut peer.clone(), &b_key, now, "value");
    let NeighbourMsg::AppDocument { envelope, .. } = &message else {
        panic!("a record write")
    };
    let other = [0x11; 32];
    let record = format!("tab:1:{}:y", hex::encode(other));
    let changes = (&**envelope, vec![[7; 32]]);
    let filed = peer.workspace_mut().refuse_changes(
        &a_cert,
        ("test.app", &record),
        changes,
        &forbidden(),
        &a_key,
        now,
    );
    assert_eq!(filed, Ok(true));
    let theirs = *envelope.author.as_bytes();
    let filed = peer
        .workspace()
        .own_write_refusals(&a_cert, ("test.app", &record), theirs);
    assert_eq!(filed.len(), 1, "the verdict reads on its own record");
    let read = (peer.workspace()).own_write_refusals(&a_cert, ("test.app", "tab:1"), other);
    assert_eq!(
        read,
        [],
        "nothing of another record's verdict reads as this record's"
    );
}

tilo_test_env::scenario! {
    fn a_removal_and_a_leave_reach_every_receiver;

    phase a_receiver_admits_a_removal_that_clears_a_verdict_row;
    {
        let (mut peer, a_key, b_key, b_cert, now) = seeded();
        // The receiver holds the workspace as it stood before the verdict and the removal:
        // both arrive in one catch-up.
        let mut receiver = peer.clone();
        let message = write(&mut peer, &b_key, now, "value");
        assert!(
            peer.workspace_mut()
                .refuse_write(&b_cert, &message, &forbidden(), &b_key, now)
                .unwrap()
        );
        peer.governance_mut()
            .forget_device(b_cert.device_public_key, &a_key, now)
            .unwrap();
        let changes = peer.workspace_changes_since(&receiver.workspace_heads().unwrap());
        receiver
            .receive_from(
                crate::fixture::origin(&a_key),
                NeighbourMsg::SyncResp {
                    changes,
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .expect("a receiver takes in the verdict and the removal that clears it");
        assert!(
            receiver.workspace().write_refusals().is_empty(),
            "the removal cleared the removed device's verdict"
        );
    }

    phase a_receiver_admits_a_leave_that_takes_the_leavers_rows;
    {
        let (mut peer, a_key, b_key, _, now) = seeded();
        let (member_key, member_cert, member_person) =
            add_member_with(&mut peer, &a_key, now, 41, 42);
        let message = write(&mut peer, &b_key, now, "value");
        assert!(
            peer.workspace_mut()
                .refuse_write(&member_cert, &message, &forbidden(), &member_key, now)
                .unwrap()
        );
        let mut receiver = peer.clone();
        peer.governance_mut()
            .remove_member(member_person, &member_key, now)
            .unwrap();
        let changes = peer.workspace_changes_since(&receiver.workspace_heads().unwrap());
        receiver
            .receive_from(
                crate::fixture::origin(&member_key),
                NeighbourMsg::SyncResp {
                    changes,
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .expect("a receiver takes in the member leaving with their own rows");
        assert!(
            receiver.workspace().write_refusals().is_empty(),
            "the leave took the leaver's verdict with it"
        );
    }

    phase a_leave_that_clears_another_devices_verdict_row_is_refused;
    {
        use automerge::ReadDoc as _;
        use crate::members::op::put_op;
        use tilo_action_policy::Change;
        let (mut peer, a_key, b_key, b_cert, now) = seeded();
        let (member_key, member_cert, member_person) =
            add_member_with(&mut peer, &a_key, now, 41, 42);
        let message = write(&mut peer, &b_key, now, "value");
        assert!(
            peer.workspace_mut()
                .refuse_write(&b_cert, &message, &forbidden(), &b_key, now)
                .unwrap()
        );
        let mut receiver = peer.clone();
        // A change the member signs that leaves the workspace and also takes the other device's
        // verdict row with it: the row is not the leaver's to clear.
        let mut doc = peer.admitted_workspace().unwrap().clone();
        doc.set_actor(peer.workspace_actor_for(&member_cert.device_public_key));
        let heads = doc.get_heads();
        // The row goes before the operation, which signs every write before it.
        let rows = doc
            .get(
                automerge::ROOT,
                tilo_desktop_model::projection::WORKSPACE_WRITE_REFUSALS_KEY,
            )
            .unwrap()
            .unwrap()
            .1;
        let row = format!(
            "{}/{}",
            hex::encode(b_cert.user_public_key),
            hex::encode(b_cert.device_public_key)
        );
        doc.delete(&rows, row.as_str()).unwrap();
        let op = crate::members::SignedMembershipOp::signed_writing(
            peer.workspace_id(),
            &member_cert,
            &member_key,
            (
                crate::members::heads(&crate::members::ops(&doc, peer.workspace_id())),
                crate::fixture::ns(now),
            ),
            crate::members::MembershipOpCommand::Project {
                changes: vec![Change::RemoveMember {
                    person: hex::encode(member_person),
                }],
            },
            Some(crate::members::op::pending_writes(&doc).unwrap()),
        )
        .unwrap();
        put_op(&mut doc, &op).unwrap();
        crate::fixture::sign_pending(&mut doc, &member_key);
        let changes: Vec<Vec<u8>> = doc
            .get_changes(&heads)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect();
        let refused = receiver
            .receive_from(
                crate::fixture::origin(&member_key),
                NeighbourMsg::SyncResp {
                    changes,
                    workspace: receiver.workspace_id().to_owned(),
                },
                now,
            )
            .expect_err("a leaver clears no other device's verdict");
        assert!(
            refused.to_string().contains("not its recorder's own"),
            "{refused}"
        );
        assert_eq!(
            receiver.workspace().write_refusals().len(),
            1,
            "the other device's verdict stays"
        );
    }
}
