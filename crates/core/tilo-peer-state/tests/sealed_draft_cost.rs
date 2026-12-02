//! A device's write to a sealed record is decided over the record its history opens to. The
//! device keeps the record opened between its writes, so a write to a record of a long history
//! opens only what the history took in since the last one, not the whole history again.

use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
use ed25519_dalek::SigningKey;
use std::time::{Duration, Instant};
use tilo_peer_state::StatePeer;
use tilo_peer_state::fixture::{certify, found, restored};
use tilo_peer_state::owner::{LocalWrite, draft_local_write};
use tilo_peer_state::sealed_records::{members_keys, sealed_changes, sealed_write};
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList};
use web_time::SystemTime;

const WORKSPACE: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeee0031";
const APP: &str = "test.app";
const RECORD: &str = "tab:1";
const WRITES: usize = 1_000;

/// `document` with `n` set, committed as the edit of `cert`'s person.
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

/// Draft and admit `cert`'s next edit of the record on `peer`: how long the draft took.
fn write(
    peer: &mut StatePeer,
    (key, cert): (&SigningKey, &DeviceCert),
    keys: &key_group::ContentKeys,
    document: &mut AutoCommit,
    n: usize,
) -> Duration {
    let changes = edited(document, cert, n);
    let now = SystemTime::now();
    let started = Instant::now();
    let (envelopes, _) = draft_local_write(
        peer,
        WORKSPACE,
        &cert.device_public_key,
        LocalWrite {
            app: APP,
            document: RECORD,
            readers: None,
            changes: &changes,
            founding: false,
            snapshot: false,
            sealed: Some(keys),
            commit: None,
            running_version: false,
            now,
        },
    )
    .unwrap();
    let drafted = started.elapsed();
    for mut envelope in envelopes {
        collab_types::sign_op(&mut envelope, key).unwrap();
        peer.admit_new_local_document(APP, RECORD, envelope, now)
            .unwrap();
    }
    drafted
}

#[test]
fn a_write_to_a_long_sealed_record_opens_only_what_was_written_since() {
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

    // A record of a thousand sealed writes.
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

    // The device's first write opens the whole history; each one after opens what came since.
    let first = write(&mut peer, (&key, &cert), &keys, &mut document, WRITES);
    let mut next = Duration::ZERO;
    for n in 1..=10 {
        next += write(&mut peer, (&key, &cert), &keys, &mut document, WRITES + n);
    }
    let next = next / 10;
    // A device that starts again opens the whole history for its first write once more.
    let mut again = restored(&peer, SystemTime::now()).unwrap();
    let cold = write(&mut again, (&key, &cert), &keys, &mut document, WRITES + 11);
    eprintln!(
        "drafting into a record of {WRITES} sealed writes: the first {first:?}, after a start \
         {cold:?}, each later one {next:?}"
    );
    assert!(
        next.saturating_mul(4) < first.min(cold),
        "a later write opens only what came since: first {first:?}, again {cold:?}, later {next:?}"
    );
}
