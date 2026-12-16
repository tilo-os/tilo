//! A whole record sealed past what one op carries is decided by the writes it holds, never by
//! who signed it: a member cannot carry a write of a kept file inside one.
use super::sealed_compaction_tests::{fixture_with, open};
use super::*;
use crate::state::document_capture::OpenedRefusal;
use collab_types::receipt::node_scope;
use collab_types::{ContentRetention, SealedCheckpoint};
use ed25519_dalek::SigningKey;
use tilo_action_policy::{Answer, Grant, Grantee};
use tilo_actions::ActionContext;

/// The fixture's workspace and its app: the chunk is seeded among its records.
const APP: &str = "test.app";
const WORKSPACE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const CHUNK: &str = "derived:chunk.1@derived:files.tree@tab:0000000000000000";
const SECRET: &str = "7f3c1d9e2b8a4c6f";
/// One op carries three mebibytes; the whole record is padded past that.
const PADDING: usize = 4 * 1024 * 1024;

/// The chunk as it is kept: one file, in the folder `trip`.
fn chunk_bytes() -> Vec<u8> {
    let mut doc = AutoCommit::new();
    let nodes = doc
        .put_object(ROOT, "nodes", automerge::ObjType::Map)
        .unwrap();
    let node = doc
        .put_object(&nodes, SECRET, automerge::ObjType::Map)
        .unwrap();
    doc.put(&node, "name", "secret.md").unwrap();
    doc.put(&node, "parent", "trip").unwrap();
    doc.put(&node, "kind", "file").unwrap();
    doc.put(&node, "hash", "aa".repeat(32)).unwrap();
    doc.commit();
    doc.save()
}

/// The person whose root is seed `root`, as a grant names them.
fn person_of(root: u8) -> String {
    hex::encode(
        SigningKey::from_bytes(&[root; 32])
            .verifying_key()
            .to_bytes(),
    )
}

/// The whole chunk as the editor's device writes it: `SECRET` renamed, and padded past one op.
fn renamed_and_padded(peer: &StatePeer, editor: &SigningKey) -> Vec<u8> {
    let mut doc = AutoCommit::load(&peer.document(APP, CHUNK).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        editor.verifying_key().to_bytes().to_vec(),
    ));
    let (_, nodes) = doc.get(ROOT, "nodes").unwrap().unwrap();
    let (_, node) = doc.get(&nodes, SECRET).unwrap().unwrap();
    doc.put(&node, "name", "stolen.md").unwrap();
    doc.put(ROOT, "padding", "x".repeat(PADDING)).unwrap();
    let invoker = tilo_actions::ActionInvoker::person(person_of(110));
    let message = ActionContext::for_resource(CHUNK, collab_types::FILES_TREE_KIND, "Files")
        .with_app(APP, "Files")
        .with_invoker(invoker)
        .entry_in(&doc)
        .unwrap();
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
    doc.save()
}

/// The editor's sealed write of the whole record `document`, as a key holder opens it.
fn sealed_whole(
    peer: &StatePeer,
    keys: &key_group::ContentKeys,
    editor: &SigningKey,
    document: Vec<u8>,
    now: SystemTime,
) -> (SignedOp, DocumentMutation) {
    let artifact = collab_types::document_artifact_id(APP, WORKSPACE, CHUNK);
    let attestation = collab_types::document_attestation_id(APP, WORKSPACE, CHUNK);
    let plaintext = DocumentMutation::Snapshot(document).encode().unwrap();
    let (metadata, ciphertext) = keys
        .seal_content(artifact, ContentRetention::Checkpoint, &plaintext)
        .unwrap();
    let floors = peer.core.documents[&Route {
        app: APP.into(),
        record: CHUNK.into(),
    }]
        .channel
        .last_seq_per_author
        .iter()
        .map(|(author, seq)| (*author, *seq));
    let payload = SealedCheckpoint::new(floors, ciphertext).encode().unwrap();
    let mut op = SignedOp::new_unsigned(
        payload,
        artifact,
        Ed25519PublicKey::from_bytes(editor.verifying_key().to_bytes()),
        attestation,
        OpKind::Change,
        now,
        1,
    );
    op.encryption = Some(metadata);
    collab_types::sign_op(&mut op, editor).unwrap();
    let opened = DocumentMutation::decode(&open(keys, &op).unwrap()).unwrap();
    (op, opened)
}

/// A receiver that keeps the chunk and holds its keys, with the editor kept from `SECRET`.
fn holder() -> (StatePeer, key_group::ContentKeys, SigningKey, SystemTime) {
    let f = fixture_with(&[(CHUNK, chunk_bytes())]);
    let keys = f.keys();
    let mut peer = f.replica.clone();
    let now = f.now;
    let grant = Grant::new(
        "kept-from-secret",
        Grantee::person(person_of(110)),
        node_scope(WORKSPACE, SECRET),
        tilo_action_types::KindSet::READ_UNDOABLE,
        Answer::Deny,
        Grantee::person(person_of(1)),
    );
    peer.governance_mut()
        .put_member_grants(&[grant], &f.owner, now)
        .unwrap();
    (peer, keys, f.editor, now)
}

/// A record sent sealed, whole and past what one op carries is decided by the writes it holds:
/// the editor's rename of the kept file is refused, as the same change in the clear would be.
#[test]
fn a_sealed_whole_record_past_one_op_is_decided_by_its_writes() {
    let (peer, keys, editor, now) = holder();
    let document = renamed_and_padded(&peer, &editor);
    let (op, mutation) = sealed_whole(&peer, &keys, &editor, document, now);
    let base = AutoCommit::load(&peer.document(APP, CHUNK).unwrap()).unwrap();
    let refused = peer.check_write_in_log((APP, CHUNK), &op, &mutation, &base);
    assert!(
        matches!(refused, Err(OpenedRefusal::Refused(_))),
        "a whole record past one op was decided by its signer: {}",
        match &refused {
            Ok(()) => "it was taken in".to_owned(),
            Err(OpenedRefusal::Refused(refusal)) => format!("{refusal:?}"),
            Err(OpenedRefusal::CannotDecide(reason)) => format!("undecidable: {reason}"),
        }
    );
    let kept = AutoCommit::load(&peer.document(APP, CHUNK).unwrap()).unwrap();
    let (_, nodes) = kept.get(ROOT, "nodes").unwrap().unwrap();
    let (_, node) = kept.get(&nodes, SECRET).unwrap().unwrap();
    let (name, _) = kept.get(&node, "name").unwrap().unwrap();
    assert_eq!(name, automerge::Value::from("secret.md"));
}
