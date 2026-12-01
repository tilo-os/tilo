use super::*;
use crate::StatePeer;
use crate::TransportOrigin;
use crate::state::Durable;
use automerge::AutoCommit;
use automerge::ROOT;
use automerge::ReadDoc;
use automerge::transaction::Transactable;
use collab_types::CommitNamed as _;
use tilo_user_identity::RevocationList;
use web_time::SystemTime;

fn deferred() -> (StatePeer, NeighbourMsg, SystemTime) {
    let (mut source, _, member, cert, now) = crate::admission_tests::seeded();
    let mut receiver = source.clone();
    let mut doc = AutoCommit::load(&source.document("test.app", "tab:1").unwrap()).unwrap();
    let heads = doc.get_heads();
    doc.put(ROOT, "pending-predecessor", true).unwrap();
    doc.commit_edit("fixture", "pending-predecessor", &cert.user_public_key);
    let predecessor = source
        .publication_mut()
        .publish_incremental("test.app", "tab:1", doc.save_after(&heads), &member, now)
        .unwrap();
    let heads = doc.get_heads();
    doc.put(ROOT, "pending-descendant", true).unwrap();
    doc.commit_edit("fixture", "pending-descendant", &cert.user_public_key);
    let descendant = source
        .publication_mut()
        .publish_incremental("test.app", "tab:1", doc.save_after(&heads), &member, now)
        .unwrap();
    receiver
        .receive_from(
            TransportOrigin::ServerDelta(cert.device_public_key),
            descendant,
            now,
        )
        .unwrap();
    assert_eq!(receiver.pending_count(), 1);
    (receiver, predecessor, now)
}

tilo_test_env::scenario! {
    fn the_held_queue_counts_what_waits;

    phase bounded_pending_counts_actual_signed_deferred_message;
    {
        let (peer, predecessor, now) = deferred();
        let bytes = peer.durable().unwrap();
        let durable: Durable<'_> = postcard::from_bytes(&bytes).unwrap();
        validate(&durable.pending, durable.pending_bytes).unwrap();
        let mut restored = StatePeer::restore(
            &bytes,
            peer.workspace_id(),
            peer.owner_certificates()[0].clone(),
            peer.certificates(),
            RevocationList::new(),
            now,
        )
        .unwrap();
        assert_eq!(restored.pending_count(), 1);
        let source = match &predecessor {
            NeighbourMsg::AppDocument { envelope, .. } => *envelope.author.as_bytes(),
            _ => panic!("unexpected fixture shape"),
        };
        restored
            .receive_from(TransportOrigin::ServerDelta(source), predecessor, now)
            .unwrap();
        assert_eq!(restored.pending_count(), 0);
        let doc = AutoCommit::load(&restored.document("test.app", "tab:1").unwrap()).unwrap();
        assert!(doc.get(ROOT, "pending-descendant").unwrap().is_some());
    }

    phase a_restored_queue_is_refused_only_when_its_byte_accounting_is_wrong;
    {
        let (peer, _, now) = deferred();
        let bytes = peer.durable().unwrap();
        let mut durable: Durable<'_> = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(
            validate(&durable.pending, durable.pending_bytes + 1),
            Err(PendingError::Bytes)
        );
        // However many wait, a queue whose bytes are counted right is restored whole.
        let item = durable.pending.front().unwrap().clone();
        let size = durable.pending_bytes;
        durable.pending = std::iter::repeat_n(item, 200).collect();
        durable.pending_bytes = size * 200;
        assert_eq!(validate(&durable.pending, durable.pending_bytes), Ok(()));
        let bytes = postcard::to_allocvec(&durable).unwrap();
        let restored = StatePeer::restore(
            &bytes,
            peer.workspace_id(),
            peer.owner_certificates()[0].clone(),
            peer.certificates(),
            RevocationList::new(),
            now,
        )
        .unwrap();
        assert_eq!(restored.pending_count(), 200);
        let empty = VecDeque::new();
        assert_eq!(validate(&empty, 0), Ok(()));
        assert_eq!(validate(&empty, 1), Err(PendingError::Bytes));
    }
}
