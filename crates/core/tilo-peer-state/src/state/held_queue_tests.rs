//! The prerequisite queue holds an app message while what it waits for is
//! still in flight. It never refuses the input being admitted and never lets
//! a held message go to make room: however many wait, each is taken in once
//! what it waits for lands.
use super::*;
use crate::admission_tests::seeded;
use collab_types::CommitNamed as _;
use ed25519_dalek::SigningKey;

fn incremental(
    author: &mut StatePeer,
    key: &SigningKey,
    now: SystemTime,
    name: &str,
) -> NeighbourMsg {
    let mut doc = AutoCommit::load(&author.document("test.app", "tab:1").unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    doc.put(ROOT, name, name).unwrap();
    doc.commit_edit("fixture", "fixture", &person(author, key));
    author
        .publication_mut()
        .publish_incremental("test.app", "tab:1", doc.save_after(&heads), key, now)
        .unwrap()
}

use crate::fixture::person;

/// `message` as `key`'s write at `seq`: signed by a device the workspace never
/// certifies, so the certificate it waits for never comes.
fn as_author(message: &NeighbourMsg, key: &SigningKey, seq: u64) -> NeighbourMsg {
    let mut message = message.clone();
    if let NeighbourMsg::AppDocument { peer, envelope, .. } = &mut message {
        *peer = peer_handle(&key.verifying_key().to_bytes());
        envelope.author =
            collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
        envelope.seq = seq;
        collab_types::sign_op(envelope, key).unwrap();
    }
    message
}

fn value(peer: &StatePeer, name: &str) -> Option<String> {
    let doc = AutoCommit::load(&peer.document("test.app", "tab:1")?).ok()?;
    doc.get(ROOT, name)
        .ok()
        .flatten()
        .and_then(|(value, _)| value.into_string().ok())
}

tilo_test_env::scenario! {
    fn every_held_message_is_kept_until_it_applies;

    phase a_write_storm_waiting_for_the_change_it_builds_on_is_taken_in_whole_once_it_lands;
    {
        let (mut receiver, key, _, _, now) = seeded();
        receiver.select_exact_admissions().unwrap();
        let mut author = receiver.clone();
        let member = crate::fixture::origin(&key);
        let first = incremental(&mut author, &key, now, "first");
        // One writer's storm, every write on the one before it, all reaching this device
        // ahead of the change the first builds on: far more than one writer or the whole
        // queue was ever held for.
        let storm: Vec<NeighbourMsg> = (1..=150)
            .map(|n| incremental(&mut author, &key, now, &format!("storm {n}")))
            .collect();
        for write in &storm {
            let report = receiver.receive_from_report(member, write.clone(), now).unwrap();
            assert_eq!(
                report.primary(),
                &InputDisposition::RetryLater(MissingPrerequisite::CausalDependencies)
            );
            assert!(
                report.summary().dropped.is_empty(),
                "a held write is never let go: {:?}",
                report.summary().dropped
            );
        }
        assert_eq!(receiver.pending_count(), storm.len());
        assert!(
            receiver.holds_waiting_where(|record| record == "tab:1"),
            "a reader of the record is told its changes wait here"
        );
        assert!(
            !receiver.holds_waiting_where(|record| record == "tab:2"),
            "nothing of another record waits"
        );
        // A restart keeps every one of them.
        let mut receiver = StatePeer::restore(
            &receiver.durable().unwrap(),
            receiver.workspace_id(),
            receiver.owner_certificates()[0].clone(),
            receiver.certificates(),
            RevocationList::new(),
            now,
        )
        .unwrap();
        assert_eq!(receiver.pending_count(), storm.len());
        // What they build on lands: every write of the storm is taken in.
        let landed = receiver.receive_from_report(member, first, now).unwrap();
        assert!(matches!(landed.primary(), InputDisposition::Accepted(_)));
        assert!(landed.summary().dropped.is_empty());
        assert_eq!(receiver.pending_count(), 0, "nothing still waits");
        assert!(
            !receiver.holds_waiting_where(|record| record == "tab:1"),
            "once what they build on landed, nothing of the record waits"
        );
        assert_eq!(value(&receiver, "first").as_deref(), Some("first"));
        for n in 1..=storm.len() {
            let name = format!("storm {n}");
            assert_eq!(value(&receiver, &name).as_deref(), Some(name.as_str()), "{name}");
        }
    }

    phase a_device_the_workspace_never_named_has_every_write_held_and_none_pushes_out_another;
    {
        let (mut receiver, owner_key, member_key, member, now) = seeded();
        receiver.select_exact_admissions().unwrap();
        let mut author = receiver.clone();
        let filler = incremental(&mut receiver.clone(), &owner_key, now, "filler");
        // The member's certificate has not reached this replica yet.
        receiver.core.certificates.remove(&member.device_public_key);
        let write = incremental(&mut author, &member_key, now, "late");
        let held = receiver
            .receive_from_report(
                TransportOrigin::ServerDelta(member.device_public_key),
                write,
                now,
            )
            .unwrap();
        assert_eq!(
            held.primary(),
            &InputDisposition::RetryLater(MissingPrerequisite::Certificate)
        );
        // A stranger writes many times: every write is held, and none pushes out another's.
        let stranger = SigningKey::from_bytes(&[78; 32]);
        let origin = crate::fixture::origin(&stranger);
        for seq in 1..=100 {
            let report = receiver
                .receive_from_report(origin, as_author(&filler, &stranger, seq), now)
                .unwrap();
            assert!(report.summary().dropped.is_empty());
        }
        assert_eq!(receiver.pending_count(), 101);
        // The member's certificate arrives: its write held all along is taken in.
        receiver
            .receive_from(
                TransportOrigin::UntrustedPresence(member.device_public_key),
                NeighbourMsg::IdentityHello {
                    protocol: neighbour_wire::PEER_PROTOCOL_VERSION,
                    cert: Box::new(member),
                    revocations: vec![],
                },
                now,
            )
            .unwrap();
        assert_eq!(value(&receiver, "late").as_deref(), Some("late"));
        assert_eq!(receiver.pending_count(), 100, "the stranger's writes still wait");
        let admitted = receiver
            .receive_from_report(crate::fixture::origin(&owner_key), filler, now)
            .unwrap();
        assert!(matches!(admitted.primary(), InputDisposition::Accepted(_)));
    }

    phase a_write_waiting_for_its_authors_certificate_asks_for_the_state_that_names_it;
    {
        let (mut receiver, _, member_key, _, now) = seeded();
        receiver.select_exact_admissions().unwrap();
        // A further device of the person the workspace's member list names, whose certificate
        // this replica has not been sent.
        let (newcomer_key, newcomer_cert) = crate::fixture::device(1, 4);
        let mut author = receiver.clone();
        let write = incremental(&mut author, &member_key, now, "by the newcomer");
        let held = receiver
            .receive_from_report(
                TransportOrigin::ServerDelta(newcomer_cert.device_public_key),
                as_author(&write, &newcomer_key, 1),
                now,
            )
            .unwrap();
        assert_eq!(
            held.primary(),
            &InputDisposition::RetryLater(MissingPrerequisite::Certificate)
        );
        assert!(
            held.summary().replay_wanted,
            "the workspace's state, which names the device, is asked for while its write waits"
        );
        // Once per device: its next write asks for nothing, and neither does the same one again.
        let later = incremental(&mut author, &member_key, now, "by the newcomer again");
        let again = receiver
            .receive_from_report(
                TransportOrigin::ServerDelta(newcomer_cert.device_public_key),
                as_author(&later, &newcomer_key, 2),
                now,
            )
            .unwrap();
        assert!(!again.summary().replay_wanted);
    }
}
