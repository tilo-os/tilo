//! How many writes of a sealed record's history a device opens again for each write it drafts.
//!
//! A record of a long history is opened once: each write after the first opens only what the
//! history took in since, never the whole history again.

use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
use ed25519_dalek::SigningKey;
use std::sync::atomic::{AtomicUsize, Ordering};
use tilo_peer_state::StatePeer;
use tilo_peer_state::fixture::{certify, found};
use tilo_peer_state::owner::{LocalWrite, draft_local_write};
use tilo_peer_state::sealed_records::{members_keys, sealed_changes, sealed_write};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList};
use web_time::SystemTime;

const WORKSPACE: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeee0032";
const APP: &str = "test.app";
const RECORD: &str = "tab:1";
const WRITES: usize = 1_000;

fn edited(document: &mut AutoCommit, cert: &DeviceCert, n: usize) -> Vec<u8> {
    let heads = document.get_heads();
    document.put(ROOT, "n", i64::try_from(n).unwrap()).unwrap();
    let message = tilo_actions::ActionContext::whole_edit_by(
        &tilo_actions::Acting::person(hex::encode(cert.user_public_key)),
        document,
    );
    document.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
    document.save_after(&heads)
}

struct Count(AtomicUsize, AtomicUsize);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Count {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _: &tracing::Id,
        _: tracing_subscriber::layer::Context<'_, S>,
    ) {
        match attrs.metadata().name() {
            "open.write" => self.0.fetch_add(1, Ordering::Relaxed),
            "open.own_write" => self.1.fetch_add(1, Ordering::Relaxed),
            _ => 0,
        };
    }
}

struct Counting(std::sync::Arc<Count>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Counting {
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::Id,
        context: tracing_subscriber::layer::Context<'_, S>,
    ) {
        self.0.on_new_span(attrs, id, context);
    }
}

/// What `body` answers, and how many writes it opened in all: one span per write it opens
/// (`open.write`) and one per own draft it takes as drafted (`open.own_write`).
fn opened<R>(body: impl FnOnce() -> R) -> (R, (usize, usize)) {
    use tracing_subscriber::layer::SubscriberExt as _;
    let count = std::sync::Arc::new(Count(AtomicUsize::new(0), AtomicUsize::new(0)));
    let subscriber = tracing_subscriber::registry().with(Counting(count.clone()));
    let value = tracing::subscriber::with_default(subscriber, body);
    (
        value,
        (
            count.0.load(Ordering::Relaxed),
            count.1.load(Ordering::Relaxed),
        ),
    )
}

#[test]
fn a_draft_opens_only_what_the_history_took_in_since() {
    let root = SigningKey::from_bytes(&[0x61; 32]);
    let (key, cert) = certify(&root, 0x62, DeviceCapabilities::member());
    let now = SystemTime::now();
    let mut peer = StatePeer::new(
        WORKSPACE,
        cert.clone(),
        vec![cert.clone()],
        RevocationList::new(),
        now,
    )
    .unwrap();
    peer.select_exact_admissions().unwrap();
    found(
        &mut peer,
        (&key, &cert),
        std::slice::from_ref(&cert),
        Vec::new(),
        now,
    );
    let keys = members_keys(WORKSPACE);

    sealed_write(&mut peer, &keys, &key, (APP, RECORD), |document| {
        document.put(ROOT, "n", 0_i64).unwrap();
    })
    .unwrap();
    let mut document = AutoCommit::load(
        &tilo_peer_state::sealed_records::opened(&peer, &keys, (APP, RECORD)).unwrap(),
    )
    .unwrap();
    for n in 1..WRITES {
        let changes = edited(&mut document, &cert, n);
        sealed_changes(&mut peer, &keys, &key, (APP, RECORD), changes).unwrap();
    }

    let draft = |peer: &mut StatePeer, document: &mut AutoCommit, n: usize| {
        let changes = edited(document, &cert, n);
        let ((envelopes, _), counted) = opened(|| {
            draft_local_write(
                &*peer,
                WORKSPACE,
                &cert.device_public_key,
                LocalWrite {
                    app: APP,
                    document: RECORD,
                    readers: None,
                    changes: &changes,
                    founding: false,
                    snapshot: false,
                    sealed: Some(&keys),
                    commit: None,
                    running_version: false,
                    now,
                },
            )
            .unwrap()
        });
        for mut envelope in envelopes {
            collab_types::sign_op(&mut envelope, &key).unwrap();
            peer.admit_new_local_document(APP, RECORD, envelope, now)
                .unwrap();
        }
        counted
    };

    let first = draft(&mut peer, &mut document, WRITES);
    eprintln!("the first write opens {first:?} writes");
    for n in 1..=3 {
        let next = draft(&mut peer, &mut document, WRITES + n);
        eprintln!("a write after it opens {next:?} writes");
        assert_eq!(
            next.0, 0,
            "a write after the first opens no write of the history again: {next:?}"
        );
    }
    assert_eq!(first.0, WRITES, "the first write opens the whole history");
}
