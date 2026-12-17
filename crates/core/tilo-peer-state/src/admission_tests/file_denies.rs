//! A member kept out of one file of the workspace's folder, writing the chunk of the tree that
//! holds the file's record as any device writes it: the change is decided at the file, and a
//! change of the file is refused in words that do not tell the file is there.

use super::*;
use automerge::transaction::CommitOptions;
use automerge::{ObjType, ScalarValue};
use tilo_action_policy::{Answer, Grant, Grantee, TreePath};
use tilo_actions::{ActionContext, ActionInvoker, ActionKey, Described, Did, VerbCall};

mod placements;
mod whole_records;

const WORKSPACE: &str = crate::fixture::WORKSPACE;
/// The app whose records the workspace's folder is.
const FILES: &str = tilo_app_id::apps::FILE_EXPLORER;
const TREE_KIND: &str = collab_types::FILES_TREE_KIND;
/// The node of the file the member is kept from, and of the one beside it.
const SECRET: &str = "7f3c1d9e2b8a4c6f";
const BESIDE: &str = "2a9e4b7c1d3f8e60";
/// A node no tree holds: the one the member makes.
const FRESH: &str = "c4e1a8f2d6b9037a";

/// The tree's own record: what every chunk is decided as.
fn tree_record() -> String {
    collab_types::person_document_id(TREE_KIND)
}

/// The tree's first chunk of nodes, as every device names it.
fn chunk() -> String {
    format!("derived:chunk.1@{}", tree_record())
}

/// The node a share of the tree's item `node` is given at, as Files grants one.
fn node_scope(node: &str) -> TreePath {
    TreePath::workspace(WORKSPACE)
        .app(FILES)
        .kind(TREE_KIND)
        .resource(collab_types::receipt::published_resource(&tree_record()))
        .item(node)
}

/// A chunk holding `secret.md` and `notes.md` side by side in the folder `Trip`.
fn chunk_bytes(owner: &DeviceCert) -> Vec<u8> {
    let mut doc = AutoCommit::new();
    let nodes = doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
    for (id, name) in [(SECRET, "secret.md"), (BESIDE, "notes.md")] {
        let node = doc.put_object(&nodes, id, ObjType::Map).unwrap();
        doc.put(&node, "name", name).unwrap();
        doc.put(&node, "parent", "trip").unwrap();
        doc.put(&node, "kind", "file").unwrap();
        doc.put(&node, "hash", "aa".repeat(32)).unwrap();
    }
    doc.commit_edit("fixture", "nodes", &owner.user_public_key);
    doc.save()
}

/// The owner's peer holding the tree's chunk and a member let into the folder: the owner's
/// device, and the member's device key and certificate.
fn member_of_the_folder() -> (
    StatePeer,
    (SigningKey, DeviceCert),
    SigningKey,
    DeviceCert,
    SystemTime,
) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![crate::fixture::document(
            FILES,
            &chunk(),
            TREE_KIND,
            chunk_bytes(&owner.1),
        )],
        now,
    );
    let (key, cert, _) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    (peer, owner, key, cert, now)
}

/// The owner keeps the member `cert` names from `secret.md` at `now`.
fn keep_from_secret(
    peer: &mut StatePeer,
    owner: &(SigningKey, DeviceCert),
    cert: &DeviceCert,
    now: SystemTime,
) {
    peer.governance_mut()
        .put_member_grants(
            &[Grant::new(
                "kept-from-secret",
                Grantee::person(hex::encode(cert.user_public_key)),
                node_scope(SECRET),
                tilo_action_types::KindSet::READ_UNDOABLE,
                Answer::Deny,
                Grantee::person(hex::encode(owner.1.user_public_key)),
            )],
            &owner.0,
            now,
        )
        .unwrap();
}

/// The owner's peer holding the tree's chunk, a member let into the folder and kept from
/// `secret.md` alone: the member's device key and certificate.
fn kept_from_secret() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let (mut peer, owner, key, cert, now) = member_of_the_folder();
    keep_from_secret(&mut peer, &owner, &cert, now);
    // The workspace keeps the member from the one file and lets them write the one beside it.
    let access = peer
        .governance()
        .access_of(&[cert.device_public_key], now)
        .unwrap()
        .remove(&cert.device_public_key)
        .unwrap();
    let cx = tilo_action_policy::Context::at_time(now);
    let answer = |node: &str| {
        access.answer(
            &node_scope(node).action("move"),
            tilo_action_types::ActionKind::Undoable,
            &cx,
        )
    };
    assert_eq!(answer(SECRET), Answer::Deny);
    assert_eq!(answer(BESIDE), Answer::Allow);
    (peer, key, cert, now)
}

/// The member's change of the tree's first chunk: the file action `verb`, naming the node
/// `named` (none when `None`), whose edit `edit` makes, as a device signs and sends it.
fn member_change(
    peer: &StatePeer,
    device: (&SigningKey, &DeviceCert),
    (verb, named): (&'static str, Option<&str>),
    edit: impl FnOnce(&mut AutoCommit, &automerge::ObjId),
    now: SystemTime,
) -> NeighbourMsg {
    member_change_in(peer, &chunk(), device, (verb, named), edit, now)
}

/// [`member_change`] as this device signs and sends the change of `record`.
fn member_change_in(
    peer: &StatePeer,
    record: &str,
    device: (&SigningKey, &DeviceCert),
    (verb, named): (&'static str, Option<&str>),
    edit: impl FnOnce(&mut AutoCommit, &automerge::ObjId),
    now: SystemTime,
) -> NeighbourMsg {
    let doing = Described::new(Did::Verb(VerbCall::new(
        ActionKey::new(FILES, TREE_KIND, verb),
        [],
    )));
    let doing = match named {
        Some(node) => doing.on(node, node),
        None => doing,
    };
    let whodid = ActionInvoker::person(hex::encode(device.1.user_public_key));
    let envelope = member_op(
        peer,
        record,
        device,
        |doc| {
            ActionContext::for_resource(record, TREE_KIND, "Files")
                .with_app(FILES, "Files")
                .with_described(doing)
                .with_invoker(whodid)
                .entry_in(doc)
                .unwrap()
        },
        edit,
        now,
    );
    sent(record, envelope)
}

/// The op this device signs founding `record`: `edit` makes its first change, in a document this
/// device starts, and `message` writes its history entry.
fn founding_op(
    record: &str,
    (key, _): (&SigningKey, &DeviceCert),
    message: impl FnOnce(&AutoCommit) -> String,
    edit: impl FnOnce(&mut AutoCommit),
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    edit(&mut doc);
    let message = message(&doc);
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Snapshot(doc.save())
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// The op this device signs, changing `record` with the history entry `message` writes, whose
/// `edit` makes the change, and sending the record whole as a snapshot rather than the change.
fn member_snapshot(
    peer: &StatePeer,
    record: &str,
    (key, _): (&SigningKey, &DeviceCert),
    message: impl FnOnce(&AutoCommit) -> String,
    edit: impl FnOnce(&mut AutoCommit, &automerge::ObjId),
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::load(&peer.document(FILES, record).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let message = message(&doc);
    let (_, nodes) = doc.get(ROOT, "nodes").unwrap().unwrap();
    edit(&mut doc, &nodes);
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Snapshot(doc.save())
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// `envelope`, a write of `record`, as this device sends it.
fn sent(record: &str, envelope: collab_types::SignedOp) -> NeighbourMsg {
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(envelope.author.as_bytes()),
        app_id: FILES.into(),
        cluster_id: WORKSPACE.into(),
        document_id: record.to_string(),
        envelope: Box::new(envelope),
        readers: None,
    }
}

/// The op this device signs, changing `record` with the history entry `message` writes for the
/// document read before the edit, whose `edit` makes the change.
fn member_op(
    peer: &StatePeer,
    record: &str,
    (key, _): (&SigningKey, &DeviceCert),
    message: impl FnOnce(&AutoCommit) -> String,
    edit: impl FnOnce(&mut AutoCommit, &automerge::ObjId),
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::load(&peer.document(FILES, record).unwrap()).unwrap();
    doc.set_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let heads = doc.get_heads();
    let message = message(&doc);
    let (_, nodes) = doc.get(ROOT, "nodes").unwrap().unwrap();
    edit(&mut doc, &nodes);
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Incremental(doc.save_after(&heads))
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// The member's device sends `message`, as a peer's change arrives: `Ok` taken in.
#[expect(
    clippy::result_large_err,
    clippy::panic_in_result_fn,
    reason = "a test helper: the refusal is the whole answer, and a wrong shape fails the test"
)]
fn take(
    peer: &mut StatePeer,
    message: NeighbourMsg,
    now: SystemTime,
) -> Result<(), crate::ChangeRefused> {
    let NeighbourMsg::AppDocument { envelope, .. } = &message else {
        panic!("a write");
    };
    let source = *envelope.author.as_bytes();
    peer.receive_from(TransportOrigin::ServerDelta(source), message, now)
        .map(|_| ())
        .map_err(|error| match error {
            crate::AdmissionError::ChangeRefused(refused) => *refused,
            other => panic!("the change is refused as a change: {other:?}"),
        })
}

/// The node `node` of the tree's first chunk as `peer` holds it: each field's text, `None` once
/// it is gone.
fn node_of(peer: &StatePeer, node: &str) -> Option<Vec<(String, String)>> {
    node_of_in(peer, &chunk(), node)
}

/// [`node_of`] in `record`.
fn node_of_in(peer: &StatePeer, record: &str, node: &str) -> Option<Vec<(String, String)>> {
    let doc = AutoCommit::load(&peer.document(FILES, record).unwrap()).unwrap();
    let (_, nodes) = doc.get(ROOT, "nodes").unwrap()?;
    let (_, at) = doc.get(&nodes, node).unwrap()?;
    Some(
        doc.keys(&at)
            .map(|key| {
                let (value, _) = doc.get(&at, &key).unwrap().unwrap();
                (key, value.to_string())
            })
            .collect(),
    )
}

/// The object of the node `node` in the chunk's map of nodes `nodes` of `doc`.
fn field_of(doc: &AutoCommit, nodes: &automerge::ObjId, node: &str) -> automerge::ObjId {
    doc.get(nodes, node).unwrap().unwrap().1
}

tilo_test_env::scenario! {
    fn a_member_kept_from_one_file_cannot_change_it_through_its_chunk;

    phase a_new_file_beside_the_kept_one_is_taken_in;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let message = member_change(
            &peer,
            (&key, &cert),
            ("new-file", Some(FRESH)),
            |doc, nodes| {
                let node = doc.put_object(nodes, FRESH, ObjType::Map).unwrap();
                doc.put(&node, "name", "plan.md").unwrap();
                doc.put(&node, "parent", "trip").unwrap();
                doc.put(&node, "kind", "file").unwrap();
            },
            now,
        );
        take(&mut peer, message, now).expect("the member writes the folder beside the kept file");
        assert!(node_of(&peer, FRESH).is_some(), "the new file is in the tree");
    }

    phase every_change_of_the_kept_file_is_refused_as_if_it_were_not_there;
    {
        type Edit = fn(&mut AutoCommit, &automerge::ObjId);
        let rename: Edit = |doc, nodes| {
            let node = field_of(doc, nodes, SECRET);
            doc.put(&node, "name", "stolen.md").unwrap();
        };
        let write: Edit = |doc, nodes| {
            let node = field_of(doc, nodes, SECRET);
            doc.put(&node, "hash", ScalarValue::Str("bb".repeat(32).into())).unwrap();
        };
        let mv: Edit = |doc, nodes| {
            let node = field_of(doc, nodes, SECRET);
            doc.put(&node, "parent", "elsewhere").unwrap();
        };
        let delete: Edit = |doc, nodes| doc.delete(nodes, SECRET).unwrap();
        // Each as the member's device names it: at the kept file, at the file beside it, or at
        // no file at all.
        let tries: [(&str, &'static str, Edit); 4] = [
            ("rename", "move", rename),
            ("write", "write", write),
            ("move", "move", mv),
            ("delete", "trash", delete),
        ];
        for (what, verb, edit) in tries {
            for named in [Some(SECRET), Some(BESIDE), None] {
                let (mut peer, key, cert, now) = kept_from_secret();
                let before = node_of(&peer, SECRET);
                let message = member_change(&peer, (&key, &cert), (verb, named), edit, now);
                let refused = take(&mut peer, message, now).err();
                assert_eq!(
                    node_of(&peer, SECRET),
                    before,
                    "a {what} of the kept file named at {named:?} was taken in"
                );
                let refused = refused.unwrap_or_else(|| {
                    panic!("a {what} of the kept file named at {named:?} was not refused")
                });
                let said = format!("{:?} {}", refused.refusal, refused.reason);
                for tell in [SECRET, "secret.md"] {
                    assert!(
                        !said.contains(tell),
                        "the refusal of a {what} names the kept file ({tell}): {said}"
                    );
                }
            }
        }
    }
}

tilo_test_env::scenario! {
    fn a_change_claiming_an_allowed_file_that_writes_the_kept_one_is_refused;

    phase the_kept_file_is_refused_though_the_change_names_the_one_beside_it;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let secret = node_of(&peer, SECRET);
        let beside = node_of(&peer, BESIDE);
        // The member's device names the file its share lets it move, and writes the one it is
        // kept from: the claim a peer reads is not what the change does.
        let message = member_change(
            &peer,
            (&key, &cert),
            ("move", Some(BESIDE)),
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "stolen.md").unwrap();
            },
            now,
        );
        let refused = take(&mut peer, message, now)
            .expect_err("the claim on the file beside the kept one covers the kept file");
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the kept file was renamed through a claim on the file beside it"
        );
        assert_eq!(
            node_of(&peer, BESIDE),
            beside,
            "the file the claim named was changed by the refused change"
        );
        let said = format!("{:?} {}", refused.refusal, refused.reason);
        for tell in [SECRET, "secret.md"] {
            assert!(
                !said.contains(tell),
                "the refusal names the kept file ({tell}): {said}"
            );
        }
    }
}

/// The record of the tree's second chunk, which holds no node yet.
fn second_chunk() -> String {
    format!("derived:chunk.2@{}", tree_record())
}

/// An empty chunk: its map of nodes, holding none.
fn empty_chunk_bytes(owner: &DeviceCert) -> Vec<u8> {
    let mut doc = AutoCommit::new();
    doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
    doc.commit_edit("fixture", "nodes", &owner.user_public_key);
    doc.save()
}

/// `kept_from_secret` with the tree's second chunk founded beside the first, holding no node: a
/// change of that chunk is a change of the tree's, and the node beside it is kept elsewhere.
fn kept_from_secret_beside_an_empty_chunk() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![
            crate::fixture::document(FILES, &chunk(), TREE_KIND, chunk_bytes(&owner.1)),
            crate::fixture::document(
                FILES,
                &second_chunk(),
                TREE_KIND,
                empty_chunk_bytes(&owner.1),
            ),
        ],
        now,
    );
    let (key, cert, person) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    peer.governance_mut()
        .put_member_grants(
            &[Grant::new(
                "kept-from-secret",
                Grantee::person(hex::encode(person)),
                node_scope(SECRET),
                tilo_action_types::KindSet::READ_UNDOABLE,
                Answer::Deny,
                Grantee::person(hex::encode(owner.1.user_public_key)),
            )],
            &owner.0,
            now,
        )
        .unwrap();
    (peer, key, cert, now)
}

tilo_test_env::scenario! {
    fn a_kept_file_cannot_be_written_through_another_chunk;

    phase the_kept_node_written_into_a_chunk_that_does_not_hold_it_is_refused;
    {
        let (mut peer, key, cert, now) = kept_from_secret_beside_an_empty_chunk();
        let secret = node_of(&peer, SECRET);
        // The member writes the kept node into the tree's second chunk, which holds no node, as
        // whoever reads the tree's chunks as one tree would take it: the chunk's record keeps no
        // node, and the tree's does.
        let message = member_change_in(
            &peer,
            &second_chunk(),
            (&key, &cert),
            ("write", None),
            |doc, nodes| {
                let node = doc.put_object(nodes, SECRET, ObjType::Map).unwrap();
                doc.put(&node, "name", "stolen.md").unwrap();
                doc.put(&node, "parent", "trip").unwrap();
                doc.put(&node, "kind", "file").unwrap();
            },
            now,
        );
        take(&mut peer, message, now)
            .expect_err("a chunk that does not hold the kept node was taken as making one");
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the kept file was renamed through the chunk beside its own"
        );
        assert!(
            node_of_in(&peer, &second_chunk(), SECRET).is_none(),
            "the kept node was written into the chunk beside its own"
        );
    }
}

tilo_test_env::scenario! {
    fn a_kept_file_cannot_be_wiped_by_replacing_the_map_of_nodes;

    phase replacing_the_map_of_nodes_is_not_the_change_to_make;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let secret = node_of(&peer, SECRET);
        let beside = node_of(&peer, BESIDE);
        // The member replaces the chunk's map of nodes with one naming only the file its share
        // covers: every node the map held is written by the change.
        let message = member_change(&peer, (&key, &cert), ("write", None), |doc, _| {
            let nodes = doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
            let node = doc.put_object(&nodes, BESIDE, ObjType::Map).unwrap();
            doc.put(&node, "name", "notes.md").unwrap();
            doc.put(&node, "parent", "trip").unwrap();
            doc.put(&node, "kind", "file").unwrap();
        }, now);
        take(&mut peer, message, now)
            .expect_err("replacing the map of nodes took the kept file with it");
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the kept file was wiped by replacing the map of nodes"
        );
        assert_eq!(
            node_of(&peer, BESIDE),
            beside,
            "the file the replacement kept was changed by the refused change"
        );
    }

    phase the_map_of_nodes_deleted_is_not_the_change_to_make;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let secret = node_of(&peer, SECRET);
        let message = member_change(&peer, (&key, &cert), ("trash", None), |doc, _| {
            doc.delete(ROOT, "nodes").unwrap();
        }, now);
        take(&mut peer, message, now)
            .expect_err("deleting the map of nodes took the kept file with it");
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the kept file was wiped by deleting the map of nodes"
        );
    }
}

/// The chunk as the workspace's store keeps it: the record id a device's mount writes, which names
/// the readers and the kind beside the record.
fn stored(record: &str) -> String {
    format!("*/{TREE_KIND}/{record}~0")
}

/// `kept_from_secret`, with the tree's chunk founded as the workspace's store keeps it: the record
/// id every device writes and receives.
fn kept_from_secret_as_the_store_keeps_it() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![crate::fixture::document(
            FILES,
            &stored(&chunk()),
            TREE_KIND,
            chunk_bytes(&owner.1),
        )],
        now,
    );
    let (key, cert, person) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    peer.governance_mut()
        .put_member_grants(
            &[Grant::new(
                "kept-from-secret",
                Grantee::person(hex::encode(person)),
                node_scope(SECRET),
                tilo_action_types::KindSet::READ_UNDOABLE,
                Answer::Deny,
                Grantee::person(hex::encode(owner.1.user_public_key)),
            )],
            &owner.0,
            now,
        )
        .unwrap();
    (peer, key, cert, now)
}

/// A peer of the workspace that keeps no copy of the chunk: the governance the Deny sits in, and
/// nothing of the tree's first chunk. What it receives of that chunk is new to it.
fn a_peer_keeping_no_chunk() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![],
        now,
    );
    let (key, cert, person) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    peer.governance_mut()
        .put_member_grants(
            &[Grant::new(
                "kept-from-secret",
                Grantee::person(hex::encode(person)),
                node_scope(SECRET),
                tilo_action_types::KindSet::READ_UNDOABLE,
                Answer::Deny,
                Grantee::person(hex::encode(owner.1.user_public_key)),
            )],
            &owner.0,
            now,
        )
        .unwrap();
    (peer, key, cert, now)
}

/// A chunk record no tree uses yet: where a member's forged chunk would go.
fn unused_chunk() -> String {
    format!("derived:chunk.9@{}", tree_record())
}

/// The empty genesis of `record`: a record founded, holding nothing.
fn empty_genesis(
    record: &str,
    (key, cert): (&SigningKey, &DeviceCert),
    now: SystemTime,
) -> collab_types::SignedOp {
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let _ = cert;
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Snapshot(Vec::new())
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// The op this device signs, an incremental change of `record` that `edit` makes and `message`
/// writes the entry of: one change, not the record whole.
fn incremental_op(
    (key, _): (&SigningKey, &DeviceCert),
    record: &str,
    message: impl FnOnce(&AutoCommit) -> String,
    edit: impl FnOnce(&mut AutoCommit),
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let message = message(&doc);
    let heads = doc.get_heads();
    edit(&mut doc);
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Incremental(doc.save_after(&heads))
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        2,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// A whole record this device starts: `edit` makes its one change, and `message` writes its entry.
fn forged_whole(
    record: &str,
    (key, _): (&SigningKey, &DeviceCert),
    message: impl FnOnce(&AutoCommit) -> String,
    edit: impl FnOnce(&mut AutoCommit),
    now: SystemTime,
) -> collab_types::SignedOp {
    let mut doc = AutoCommit::new().with_actor(automerge::ActorId::from(
        key.verifying_key().to_bytes().to_vec(),
    ));
    let message = message(&doc);
    edit(&mut doc);
    doc.commit_with(CommitOptions::default().with_message(message));
    let author = collab_types::Ed25519PublicKey::from_bytes(key.verifying_key().to_bytes());
    let mut envelope = collab_types::SignedOp::new_unsigned(
        collab_types::DocumentMutation::Snapshot(doc.save())
            .encode()
            .unwrap(),
        collab_types::document_artifact_id(FILES, WORKSPACE, record),
        author,
        collab_types::document_attestation_id(FILES, WORKSPACE, record),
        collab_types::OpKind::Change,
        now,
        1,
    );
    collab_types::sign_op(&mut envelope, key).unwrap();
    envelope
}

/// Assert `message` was refused by the tree, at the tree's record, naming no node.
#[track_caller]
fn refused_at_the_tree(message: NeighbourMsg, peer: &mut StatePeer, now: SystemTime) {
    let refused =
        take(peer, message, now).expect_err("the write was taken in, and the tree refused it not");
    let tilo_server_protocol::refusal::Refusal::NotGranted(at) = &refused.refusal else {
        panic!("the write was refused for something else: {refused:?}");
    };
    assert!(
        at.contains(&tree_record()),
        "the refusal is not at the tree's record: {at}"
    );
    let said = format!("{at} {}", refused.reason);
    for tell in [SECRET, "secret.md"] {
        assert!(
            !said.contains(tell),
            "the refusal names the kept file ({tell}): {said}"
        );
    }
}

tilo_test_env::scenario! {
    fn a_chunk_new_to_a_receiver_is_read_as_the_writes_it_carries;

    phase the_empty_genesis_of_an_unused_chunk_is_taken_in;
    {
        // A member may create tree records: an empty genesis founds the route, holding nothing.
        let (mut receiver, key, cert, now) = a_peer_keeping_no_chunk();
        let genesis = empty_genesis(&unused_chunk(), (&key, &cert), now);
        take(&mut receiver, sent(&unused_chunk(), genesis), now)
            .expect("the empty genesis of a chunk is taken in");
    }

    phase a_whole_copy_of_it_holding_a_kept_files_rename_is_refused;
    {
        let (mut receiver, key, cert, now) = a_peer_keeping_no_chunk();
        let record = unused_chunk();
        let genesis = empty_genesis(&record, (&key, &cert), now);
        take(&mut receiver, sent(&record, genesis), now)
            .expect("the empty genesis of a chunk is taken in");
        // A whole chunk record, made here, whose one change renames the kept file: its node is
        // new to this receiver, so it is a create, decided at that node.
        let forged = forged_whole(
            &record,
            (&key, &cert),
            |doc| {
                ActionContext::for_resource(&record, TREE_KIND, "Files")
                    .with_app(FILES, "Files")
                    .with_described(
                        Described::new(Did::Verb(VerbCall::new(
                            ActionKey::new(FILES, TREE_KIND, "move"),
                            [],
                        )))
                        .on(SECRET, SECRET),
                    )
                    .with_invoker(ActionInvoker::person(hex::encode(cert.user_public_key)))
                    .entry_in(doc)
                    .unwrap()
            },
            |doc| {
                let nodes = doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
                let node = doc.put_object(&nodes, SECRET, ObjType::Map).unwrap();
                doc.put(&node, "name", "stolen.md").unwrap();
                doc.put(&node, "parent", "trip").unwrap();
                doc.put(&node, "kind", "file").unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&record, forged), &mut receiver, now);
        assert!(
            node_of_in(&receiver, &record, SECRET).is_none(),
            "the forged chunk's node was taken in"
        );
    }

    phase an_alias_in_one_change_of_an_empty_route_is_refused;
    {
        // A route held empty is no whole record: an alias arriving in one change of it is
        // refused, whatever the stamp and whatever the route's heads say.
        let (mut receiver, key, cert, now) = a_peer_keeping_no_chunk();
        let record = unused_chunk();
        let genesis = empty_genesis(&record, (&key, &cert), now);
        take(&mut receiver, sent(&record, genesis), now)
            .expect("the empty genesis of a chunk is taken in");
        let content = "aa".repeat(32);
        let envelope = incremental_op(
            (&key, &cert),
            &record,
            |_| tilo_actions::FrameworkChange::Migrate.change_message(),
            |doc| {
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, content.as_str(), "bb".repeat(32)).unwrap();
            },
            now,
        );
        refused_at_the_tree(sent(&record, envelope), &mut receiver, now);
    }
}

tilo_test_env::scenario! {
    fn a_kept_file_is_refused_through_the_store_form_of_its_record;

    phase the_record_the_store_keeps_names_the_same_tree;
    {
        let (mut peer, key, cert, now) = kept_from_secret_as_the_store_keeps_it();
        let record = stored(&chunk());
        let secret = node_of_in(&peer, &record, SECRET);
        // The change names the kept file and writes it, in the record as the workspace's store
        // keeps it rather than as the route names it: the same tree, decided the same way.
        let message = member_change_in(
            &peer,
            &stored(&chunk()),
            (&key, &cert),
            ("move", Some(SECRET)),
            |doc, nodes| {
                let node = field_of(doc, nodes, SECRET);
                doc.put(&node, "name", "stolen.md").unwrap();
            },
            now,
        );
        let refused = take(&mut peer, message, now)
            .expect_err("the record the store keeps kept the file the tree's route does not name");
        assert_eq!(
            node_of_in(&peer, &record, SECRET),
            secret,
            "the kept file was renamed through the record the store keeps"
        );
        let said = format!("{:?} {}", refused.refusal, refused.reason);
        for tell in [SECRET, "secret.md"] {
            assert!(
                !said.contains(tell),
                "the refusal names the kept file ({tell}): {said}"
            );
        }
    }

    phase an_honest_rename_lands_through_it_too;
    {
        let (mut peer, key, cert, now) = kept_from_secret_as_the_store_keeps_it();
        let record = stored(&chunk());
        let message = member_change_in(
            &peer,
            &record,
            (&key, &cert),
            ("move", Some(BESIDE)),
            |doc, nodes| {
                let node = field_of(doc, nodes, BESIDE);
                doc.put(&node, "name", "diary.md").unwrap();
            },
            now,
        );
        take(&mut peer, message, now)
            .expect("the member renames the file they may write, through the record the store keeps");
        let renamed = node_of_in(&peer, &record, BESIDE).expect("the renamed file is in the tree");
        assert!(
            renamed.contains(&("name".to_owned(), "\"diary.md\"".to_owned())),
            "the rename did not land: {renamed:?}"
        );
    }
}

/// The tree's own record: its map of nodes, holding none, and the chunks it lists, each by its
/// number with the nodes it keeps.
fn index_bytes(owner: &DeviceCert, chunks: &[(u32, i64)]) -> Vec<u8> {
    let mut doc = AutoCommit::new();
    doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
    let listing = doc.put_object(ROOT, "chunks", ObjType::Map).unwrap();
    for (chunk, nodes) in chunks {
        doc.put(&listing, chunk.to_string(), *nodes).unwrap();
    }
    doc.commit_edit("fixture", "chunks", &owner.user_public_key);
    doc.save()
}

/// `kept_from_secret`, with the tree's own record beside the chunk, listing the chunk that holds
/// the kept file: where a chunk is listed and unlisted.
fn kept_from_a_listed_chunk() -> (StatePeer, SigningKey, DeviceCert, SystemTime) {
    let owner = crate::fixture::device(1, 2);
    let now = crate::fixture::at();
    let mut peer = crate::fixture::Founding::by(&owner).empty();
    crate::fixture::found(
        &mut peer,
        (&owner.0, &owner.1),
        std::slice::from_ref(&owner.1),
        vec![
            crate::fixture::document(
                FILES,
                &tree_record(),
                TREE_KIND,
                index_bytes(&owner.1, &[(1, 2)]),
            ),
            crate::fixture::document(FILES, &chunk(), TREE_KIND, chunk_bytes(&owner.1)),
        ],
        now,
    );
    let (key, cert, person) = add_member_with(&mut peer, &owner.0, now, 5, 6);
    peer.governance_mut()
        .put_member_grants(
            &[Grant::new(
                "kept-from-secret",
                Grantee::person(hex::encode(person)),
                node_scope(SECRET),
                tilo_action_types::KindSet::READ_UNDOABLE,
                Answer::Deny,
                Grantee::person(hex::encode(owner.1.user_public_key)),
            )],
            &owner.0,
            now,
        )
        .unwrap();
    (peer, key, cert, now)
}

/// The map of the content hashes `peer` holds for `record`, as `(hash, hash it stands for)`.
fn aliases_of(peer: &StatePeer, record: &str) -> Vec<(String, String)> {
    let doc = AutoCommit::load(&peer.document(FILES, record).unwrap()).unwrap();
    let Some((_, aliases)) = doc.get(ROOT, "file_version_aliases").unwrap() else {
        return Vec::new();
    };
    doc.keys(&aliases)
        .map(|hash| {
            let (value, _) = doc.get(&aliases, &hash).unwrap().unwrap();
            (hash, value.to_string())
        })
        .collect()
}

/// The chunks `peer` lists for the tree, by their number.
fn chunks_of(peer: &StatePeer) -> Vec<String> {
    let doc = AutoCommit::load(&peer.document(FILES, &tree_record()).unwrap()).unwrap();
    let Some((_, listing)) = doc.get(ROOT, "chunks").unwrap() else {
        return Vec::new();
    };
    doc.keys(&listing).collect()
}

tilo_test_env::scenario! {
    fn a_whole_copy_of_a_kept_record_is_taken_in_from_those_who_may_write_it;

    phase an_allowed_members_whole_copy_is_taken_in;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let envelope = member_snapshot(
            &peer,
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
                let node = field_of(doc, nodes, BESIDE);
                doc.put(&node, "name", "diary.md").unwrap();
            },
            now,
        );
        take(&mut peer, sent(&chunk(), envelope), now)
            .expect("the member's whole copy renames the file they may write");
        assert!(
            node_of(&peer, BESIDE)
                .unwrap_or_default()
                .contains(&("name".to_owned(), "\"diary.md\"".to_owned())),
            "the member's whole copy did not land"
        );
    }

    phase the_owners_whole_copy_is_taken_in;
    {
        let (mut peer, _, _, now) = kept_from_secret();
        let (owner, owner_cert) = crate::fixture::device(1, 2);
        let envelope = member_snapshot(
            &peer,
            &chunk(),
            (&owner, &owner_cert),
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
                    .with_invoker(ActionInvoker::person(hex::encode(owner_cert.user_public_key)))
                    .entry_in(doc)
                    .unwrap()
            },
            |doc, nodes| {
                let node = field_of(doc, nodes, BESIDE);
                doc.put(&node, "name", "diary.md").unwrap();
            },
            now,
        );
        take(&mut peer, sent(&chunk(), envelope), now)
            .expect("the owner's whole copy of the record is taken in");
    }
}

tilo_test_env::scenario! {
    fn a_kept_files_content_cannot_be_readdressed_through_an_alias;

    phase only_a_branchs_import_readdresses_content;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let content = "aa".repeat(32);
        // The member answers the kept file's content with its own, naming the file action it may
        // take: no branch's import re-addresses content, so the change is refused.
        let message = member_change(
            &peer,
            (&key, &cert),
            ("write", Some(SECRET)),
            |doc, _| {
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, content.as_str(), "bb".repeat(32)).unwrap();
            },
            now,
        );
        let refused = take(&mut peer, message, now)
            .expect_err("a file action re-addressed the kept file's content");
        assert!(
            aliases_of(&peer, &chunk()).is_empty(),
            "the kept file's content was re-addressed"
        );
        let said = format!("{:?} {}", refused.refusal, refused.reason);
        for tell in [SECRET, "secret.md"] {
            assert!(
                !said.contains(tell),
                "the refusal names the kept file ({tell}): {said}"
            );
        }
    }

    phase a_claimed_migration_cannot_swap_it_either;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let content = "aa".repeat(32);
        // The same write, claimed as the framework's own storage migration: refused, because the
        // only nodes showing that content are the kept file's and the one beside it.
        let envelope = member_op(
            &peer,
            &chunk(),
            (&key, &cert),
            |_| tilo_actions::FrameworkChange::Migrate.change_message(),
            |doc, _| {
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, content.as_str(), "bb".repeat(32)).unwrap();
            },
            now,
        );
        take(&mut peer, sent(&chunk(), envelope), now)
            .expect_err("a migration claim re-addressed the kept file's content");
        assert!(
            aliases_of(&peer, &chunk()).is_empty(),
            "the kept file's content was re-addressed under a migration claim"
        );
    }

    phase a_founding_decided_without_its_sender_carries_none;
    {
        let (peer, key, cert, now) = kept_from_secret();
        let content = "aa".repeat(32);
        // A branch's records arrive whole with what its import re-addressed, from the owner who
        // checkpoints the tree, and are decided where that sender is known. Decided by what
        // knows no sender, as the identity broker asks, a member's founding carrying aliases is
        // refused.
        let envelope = founding_op(
            &stored(&chunk()),
            (&key, &cert),
            |_| tilo_actions::FrameworkChange::Migrate.change_message(),
            |doc| {
                doc.put_object(ROOT, "nodes", ObjType::Map).unwrap();
                let aliases = doc
                    .put_object(ROOT, "file_version_aliases", ObjType::Map)
                    .unwrap();
                doc.put(&aliases, content.as_str(), "bb".repeat(32)).unwrap();
            },
            now,
        );
        assert!(
            decides_holding_nothing(&peer, &stored(&chunk()), &envelope, (&cert, now)),
            "a member's founding decided without its sender re-addressed content"
        );
    }
}

tilo_test_env::scenario! {
    fn a_chunk_cannot_be_unlisted_from_under_a_kept_file;

    phase the_chunk_holding_the_kept_file_cannot_be_taken_off_the_list;
    {
        let (mut peer, key, cert, now) = kept_from_a_listed_chunk();
        let listed = chunks_of(&peer);
        let message = member_change_in(
            &peer,
            &tree_record(),
            (&key, &cert),
            ("trash", None),
            |doc, _| {
                let (_, listing) = doc.get(ROOT, "chunks").unwrap().unwrap();
                doc.delete(&listing, "1").unwrap();
            },
            now,
        );
        take(&mut peer, message, now)
            .expect_err("a chunk that keeps the kept file was taken off the list");
        assert_eq!(
            chunks_of(&peer),
            listed,
            "the list of chunks was changed by the refused change"
        );
    }

    phase a_chunk_listed_beside_it_is_the_trees;
    {
        let (mut peer, key, cert, now) = kept_from_a_listed_chunk();
        let message = member_change_in(
            &peer,
            &tree_record(),
            (&key, &cert),
            ("write", None),
            |doc, _| {
                let (_, listing) = doc.get(ROOT, "chunks").unwrap().unwrap();
                doc.put(&listing, "2", 0_i64).unwrap();
            },
            now,
        );
        take(&mut peer, message, now).expect("the member lists a chunk of the tree");
        assert!(
            chunks_of(&peer).contains(&"2".to_owned()),
            "the chunk the member listed is not in the tree"
        );
    }
}

tilo_test_env::scenario! {
    fn a_kept_file_cannot_be_changed_by_sending_the_record_whole;

    phase a_snapshot_naming_the_kept_file_is_refused;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let secret = node_of(&peer, SECRET);
        // The member sends the record whole, its change inside: the change is the write it is,
        // not a checkpoint the receiver takes on its word.
        let envelope = member_snapshot(
            &peer,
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
                        .on(SECRET, SECRET),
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
        take(&mut peer, sent(&chunk(), envelope), now)
            .expect_err("a record sent whole took a write of the kept file with it");
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the kept file was renamed by a record sent whole"
        );
    }
}

tilo_test_env::scenario! {
    fn a_receiver_holding_nothing_decides_a_tree_change_at_the_node_its_claim_names;

    phase the_node_the_claim_names_is_where_it_is_decided;
    {
        let (peer, key, cert, now) = kept_from_secret();
        let record = chunk();
        let envelope = member_op(
            &peer,
            &record,
            (&key, &cert),
            |doc| {
                ActionContext::for_resource(&record, TREE_KIND, "Files")
                    .with_app(FILES, "Files")
                    .with_described(
                        Described::new(Did::Verb(VerbCall::new(
                            ActionKey::new(FILES, TREE_KIND, "write"),
                            [],
                        )))
                        .on(SECRET, SECRET),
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
        let refused = decides_holding_nothing(&peer, &record, &envelope, (&cert, now));
        assert!(
            refused,
            "a receiver holding nothing took a write of the kept node its claim names"
        );
    }

    phase a_change_naming_no_node_is_refused;
    {
        let (peer, key, cert, now) = kept_from_secret();
        let record = chunk();
        let envelope = member_op(
            &peer,
            &record,
            (&key, &cert),
            |doc| {
                ActionContext::for_resource(&record, TREE_KIND, "Files")
                    .with_app(FILES, "Files")
                    .with_described(Described::new(Did::Verb(VerbCall::new(
                        ActionKey::new(FILES, TREE_KIND, "write"),
                        [],
                    ))))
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
        assert!(
            decides_holding_nothing(&peer, &record, &envelope, (&cert, now)),
            "a receiver holding nothing took a write it could not place and whose claim named no node"
        );
    }
}

/// Whether a receiver holding nothing refuses `envelope`, a write of `record`: what the identity
/// broker asks before it lends a device its signature.
fn decides_holding_nothing(
    peer: &StatePeer,
    record: &str,
    envelope: &collab_types::SignedOp,
    (cert, now): (&DeviceCert, SystemTime),
) -> bool {
    let access = peer
        .governance()
        .access_of(&[cert.device_public_key], now)
        .unwrap()
        .remove(&cert.device_public_key)
        .unwrap();
    let cx = tilo_action_policy::Context::at_time(now);
    let allows = |_: Option<&tilo_member_types::Acting>,
                  node: &TreePath,
                  kind: tilo_action_types::ActionKind| {
        access.answer(node, kind, &cx) == Answer::Allow
    };
    let written = collab_types::WrittenDocument {
        workspace: WORKSPACE,
        app: FILES,
        document: record,
    };
    collab_admission::decide_op(
        envelope,
        &written,
        Some(TREE_KIND),
        None,
        &collab_types::Surfaces::default(),
        &allows,
    )
    .is_err()
}

tilo_test_env::scenario! {
    fn a_members_rename_of_a_file_the_workspace_shares_with_them_is_taken_in;

    phase the_rename_lands_in_the_tree;
    {
        let (mut peer, key, cert, now) = kept_from_secret();
        let secret = node_of(&peer, SECRET);
        let message = member_change(
            &peer,
            (&key, &cert),
            ("move", Some(BESIDE)),
            |doc, nodes| {
                let node = field_of(doc, nodes, BESIDE);
                doc.put(&node, "name", "diary.md").unwrap();
            },
            now,
        );
        take(&mut peer, message, now).expect("the member renames the file they may write");
        let renamed = node_of(&peer, BESIDE).expect("the renamed file is in the tree");
        assert!(
            renamed.contains(&("name".to_owned(), "\"diary.md\"".to_owned())),
            "the rename did not land: {renamed:?}"
        );
        assert_eq!(
            node_of(&peer, SECRET),
            secret,
            "the rename of one file changed the one beside it"
        );
    }
}
