//! What a record's sealed history costs the device that keeps it: about the bytes it stores of
//! it, once. A history of thousands of writes is held while a key holder has not compacted it,
//! and a workspace holds many such records: a history kept both decoded and as the bytes its
//! durable copy stores cost each write several times its size, and a copy of a folder of 100k
//! files took gigabytes.

use automerge::{AutoCommit, ROOT, transaction::Transactable as _};
use tilo_automerge::heap;
use tilo_peer_state::StatePeer;
use tilo_peer_state::fixture::{certify, found};
use tilo_peer_state::sealed_records::{members_keys, opened_heads, sealed_changes, sealed_write};
use tilo_user_identity::{DeviceCapabilities, RevocationList};
use web_time::SystemTime;

const WORKSPACE: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeee0032";
const APP: &str = "test.app";
const RECORD: &str = "tab:1";
/// Writes made before counting: the history's first chunks, and what a first write sets up.
const BEFORE: usize = 128;
/// Writes counted: several whole chunks of the history.
const COUNTED: usize = 512;

/// The history of a sealed record holds each write it settled as the bytes its durable copy
/// stores, and not a decoded copy beside them. Each write the history takes, and the durable
/// encoding made of it as a store makes one after every write, leaves the device holding its
/// stored bytes once, with what tells it apart and the evidence it was admitted: at most two and a
/// half times its stored size, where a decoded copy beside the bytes held nearly four times it.
/// Bytes held are counted, not time.
#[test]
fn a_sealed_history_holds_its_writes_once_as_their_stored_bytes() {
    let root = ed25519_dalek::SigningKey::from_bytes(&[0x71; 32]);
    let (key, cert) = certify(&root, 0x72, DeviceCapabilities::member());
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
    let person = tilo_actions::Acting::person(hex::encode(cert.user_public_key));
    // Each write sets a value of its own, as each file of a folder copied in names itself.
    let mut write = |peer: &mut StatePeer, n: usize| {
        let editor_before = heap::held();
        let heads = document.get_heads();
        document
            .put(ROOT, format!("file-{n}"), format!("a file named {n:08}"))
            .unwrap();
        let message = tilo_actions::ActionContext::whole_edit_by(&person, &document);
        document
            .commit_with(automerge::transaction::CommitOptions::default().with_message(message));
        let changes = document.save_after(&heads);
        drop(heads);
        // The input buffer belongs to the sender until handed to the peer. Keep a copy
        // across both readings so consuming it cannot subtract from the history's cost.
        let before = heap::held();
        sealed_changes(peer, &keys, &key, (APP, RECORD), changes.clone()).unwrap();
        drop(peer.durable_parts().unwrap());
        let held = heap::held() - before;
        drop(changes);
        (held, heap::held() - editor_before - held)
    };
    for n in 0..BEFORE {
        write(&mut peer, n);
    }
    let before = heap::held();
    let mut history_growth = 0;
    let mut editor_growth = 0;
    for n in BEFORE..BEFORE + COUNTED {
        let (history, editor) = write(&mut peer, n);
        history_growth += history;
        editor_growth += editor;
    }
    let grown = usize::try_from(heap::held() - before).unwrap_or(0);
    eprintln!(
        "growth in bytes for {COUNTED} writes: peer {history_growth}, editor {editor_growth}, total {grown}"
    );
    let history = peer.publication().sealed_history(APP, RECORD);
    assert_eq!(history.len(), 1 + BEFORE + COUNTED);
    let restored = StatePeer::restore(
        &peer.durable().unwrap(),
        WORKSPACE,
        cert.clone(),
        vec![cert.clone()],
        RevocationList::new(),
        SystemTime::now(),
    )
    .unwrap();
    assert_eq!(restored.publication().sealed_history(APP, RECORD), history);
    assert_eq!(
        opened_heads(&restored, &keys, (APP, RECORD)).unwrap(),
        document.get_heads()
    );
    let stored: usize = history
        .iter()
        .rev()
        .take(COUNTED)
        .map(|op| postcard::to_allocvec(op).unwrap().len())
        .sum();
    eprintln!(
        "a sealed history of {} writes: each write counted held {} bytes, its stored bytes {}",
        history.len(),
        grown / COUNTED,
        stored / COUNTED
    );
    assert!(
        grown <= stored * 5 / 2,
        "each sealed write leaves {} bytes held against {} stored",
        grown / COUNTED,
        stored / COUNTED
    );
}
