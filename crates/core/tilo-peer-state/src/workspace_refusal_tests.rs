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
            crate::workspace::refusal_slices_kept(
                before.as_ref(),
                &after,
                Some(&a_cert.user_public_key),
                Some(&a_cert.device_public_key),
            ),
            "the verdict is the refuser's own slice"
        );
        assert!(
            !crate::workspace::refusal_slices_kept(
                before.as_ref(),
                &after,
                Some(&b_cert.user_public_key),
                Some(&b_cert.device_public_key),
            ),
            "a change from another device leaves the verdict alone"
        );
        assert!(
            !crate::workspace::refusal_slices_kept(
                before.as_ref(),
                &after,
                Some(&a_cert.user_public_key),
                None,
            ),
            "a sender that names no device files no verdict"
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
}
