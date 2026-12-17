//! A whole record sealed past what one op carries is decided by the writes it holds, never by
//! who signed it: a member cannot carry a write of a kept file inside one.
use super::sealed_compaction_tests::fixture_with;
use super::*;
use crate::state::document_capture::OpenedRefusal;
use collab_types::receipt::node_scope;
use collab_types::{ContentRetention, SealedCheckpoint};
use ed25519_dalek::SigningKey;
use tilo_action_policy::{Answer, Grant, Grantee};
use tilo_actions::ActionContext;

/// The fixture's workspace and the app whose records the workspace's folder is.
const APP: &str = tilo_app_id::apps::FILE_EXPLORER;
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

/// `len` bytes that do not compress, so a record holding them stays that large once saved.
fn padding(len: usize) -> Vec<u8> {
    let mut padding = vec![0; len];
    blake3::Hasher::new()
        .update(b"padding")
        .finalize_xof()
        .fill(&mut padding);
    padding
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
    doc.put(ROOT, "padding", padding(PADDING)).unwrap();
    let invoker = tilo_actions::ActionInvoker::person(person_of(110));
    let message = ActionContext::for_resource(CHUNK, collab_types::FILES_TREE_KIND, "Files")
        .with_app(APP, "Files")
        .with_invoker(invoker)
        .entry_in(&doc)
        .unwrap();
    doc.commit_with(automerge::transaction::CommitOptions::default().with_message(message));
    doc.save()
}

/// The editor's sealed write of the whole chunk `document`, and the record it carries.
fn sealed_whole(
    peer: &StatePeer,
    keys: &key_group::ContentKeys,
    editor: &SigningKey,
    document: Vec<u8>,
    now: SystemTime,
) -> (SignedOp, DocumentMutation) {
    let record = CHUNK;
    let artifact = collab_types::document_artifact_id(APP, WORKSPACE, record);
    let attestation = collab_types::document_attestation_id(APP, WORKSPACE, record);
    // Past one op the record travels as segments; the write decided is the record they carry.
    let mutation = DocumentMutation::Snapshot(document);
    let plaintext = mutation.encode_frames().unwrap().remove(0);
    let (metadata, ciphertext) = keys
        .seal_content(artifact, ContentRetention::Checkpoint, &plaintext)
        .unwrap();
    let floors = peer.core.documents[&Route {
        app: APP.into(),
        record: record.into(),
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
    (op, mutation)
}

/// A receiver that keeps the chunk and holds its keys, with the editor kept from `SECRET`.
fn holder() -> (StatePeer, key_group::ContentKeys, SigningKey, SystemTime) {
    let f = fixture_with(APP, &[(CHUNK, chunk_bytes())]);
    let keys = f.keys();
    let mut peer = f.replica.clone();
    let now = f.now;
    // The editor may write the tree's record; the one file it is kept from is the only thing it
    // may not touch, so a decision at the record alone would let it through.
    let grants = [
        Grant::new(
            "writes-the-tree",
            Grantee::person(person_of(110)),
            collab_types::receipt::tree_node_in(WORKSPACE),
            tilo_action_types::KindSet::UNDOABLE,
            Answer::Allow,
            Grantee::person(person_of(1)),
        ),
        Grant::new(
            "kept-from-secret",
            Grantee::person(person_of(110)),
            node_scope(WORKSPACE, SECRET),
            tilo_action_types::KindSet::READ_UNDOABLE,
            Answer::Deny,
            Grantee::person(person_of(1)),
        ),
    ];
    peer.governance_mut()
        .put_member_grants(&grants, &f.owner, now)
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

/// The tree's own record, where a branch writes the content it re-addressed.
const TREE: &str = "derived:files.tree@tab:0000000000000000";
/// A file's content as the source workspace sealed it, and as the branch sealed it again.
const SOURCE_HASH: &str = "aa";
const BRANCH_HASH: &str = "bb";

/// The tree's record as a branch copies it: the source's history, here one file its owner made,
/// and on top of it the framework's migration that answers the source's content hash with the
/// branch's.
fn branch_tree_bytes() -> Vec<u8> {
    use collab_types::CommitNamed as _;
    let source = SourceHash::new();
    let mut doc = AutoCommit::new();
    let nodes = doc
        .put_object(
            ROOT,
            collab_types::receipt::FILES_TREE_NODES,
            automerge::ObjType::Map,
        )
        .unwrap();
    let node = doc
        .put_object(&nodes, SECRET, automerge::ObjType::Map)
        .unwrap();
    doc.put(&node, "name", "report.md").unwrap();
    doc.put(&node, "parent", "trip").unwrap();
    doc.put(&node, "kind", "file").unwrap();
    doc.put(&node, "hash", source.before.as_str()).unwrap();
    let owner = SigningKey::from_bytes(&[1; 32]).verifying_key().to_bytes();
    doc.commit_edit("fixture", "nodes", &owner);
    let aliases = doc
        .put_object(
            ROOT,
            collab_types::receipt::FILES_TREE_ALIASES,
            automerge::ObjType::Map,
        )
        .unwrap();
    doc.put(&aliases, source.before.as_str(), source.after.as_str())
        .unwrap();
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Migrate.change_message()),
    );
    doc.save()
}

/// The content hashes a branch's import answers: the source's, and the branch's own.
struct SourceHash {
    before: String,
    after: String,
}

impl SourceHash {
    fn new() -> Self {
        Self {
            before: SOURCE_HASH.repeat(32),
            after: BRANCH_HASH.repeat(32),
        }
    }
}

/// The owner's sealed write of the branch's tree record whole, as it arrives at `device`.
fn sealed_import(
    device: &StatePeer,
    keys: &key_group::ContentKeys,
    owner: &SigningKey,
    record: &[u8],
    now: SystemTime,
) -> NeighbourMsg {
    let plaintext = DocumentMutation::Snapshot(record.to_vec())
        .encode()
        .unwrap();
    sealed_frame(device, keys, owner, &plaintext, now)
}

/// `owner`'s sealed write of the tree's record carrying `plaintext`, one frame of a write, as it
/// arrives at `device` after the writes it holds.
fn sealed_frame(
    device: &StatePeer,
    keys: &key_group::ContentKeys,
    owner: &SigningKey,
    plaintext: &[u8],
    now: SystemTime,
) -> NeighbourMsg {
    let artifact = collab_types::document_artifact_id(APP, WORKSPACE, TREE);
    let (metadata, payload) = keys
        .seal_content(artifact, ContentRetention::Delta, plaintext)
        .unwrap();
    let author = Ed25519PublicKey::from_bytes(owner.verifying_key().to_bytes());
    let seq = device.core.documents[&Route {
        app: APP.into(),
        record: TREE.into(),
    }]
        .channel
        .last_seq_per_author
        .get(&author)
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .unwrap();
    let mut op = SignedOp::new_unsigned(
        payload,
        artifact,
        author,
        collab_types::document_attestation_id(APP, WORKSPACE, TREE),
        OpKind::Change,
        now,
        seq,
    );
    op.encryption = Some(metadata);
    collab_types::sign_op(&mut op, owner).unwrap();
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(op.author.as_bytes()),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: TREE.into(),
        envelope: Box::new(op),
        readers: None,
    }
}

/// A branch's import arrives sealed and whole at a device that can read it and keeps the
/// branch's tree as founded, empty: its changes are decided one by one, the migration's aliases
/// among them, and the device reads the branch's files with their content re-addressed.
#[test]
fn a_branchs_import_reads_whole_where_it_is_opened() {
    let f = fixture_with(APP, &[(TREE, AutoCommit::new().save())]);
    let keys = f.keys();
    let mut device = f.replica.clone();
    let record = branch_tree_bytes();
    let message = sealed_import(&device, &keys, &f.owner, &record, f.now);
    let report = device
        .receive_from_report(crate::fixture::origin(&f.owner), message, f.now)
        .unwrap();
    assert!(
        matches!(report.primary(), crate::InputDisposition::Accepted(_)),
        "the branch's import was not taken in: {:?}",
        report.primary()
    );
    let opened = device
        .publication()
        .opened_document(APP, TREE, &mut |op: &SignedOp| {
            super::sealed_compaction_tests::open(&keys, op)
        })
        .unwrap()
        .expect("the device keeps the branch's tree");
    assert_eq!(
        opened.unmerged,
        Vec::new(),
        "the device left the branch's import out"
    );
    let read = AutoCommit::load(&opened.document).unwrap();
    let source = SourceHash::new();
    let (_, nodes) = read
        .get(ROOT, collab_types::receipt::FILES_TREE_NODES)
        .unwrap()
        .expect("the branch's files are read");
    let (_, node) = read.get(&nodes, SECRET).unwrap().unwrap();
    let (name, _) = read.get(&node, "name").unwrap().unwrap();
    assert_eq!(name, automerge::Value::from("report.md"));
    let (_, aliases) = read
        .get(ROOT, collab_types::receipt::FILES_TREE_ALIASES)
        .unwrap()
        .expect("the branch's content is re-addressed");
    let (after, _) = read.get(&aliases, source.before.as_str()).unwrap().unwrap();
    assert_eq!(after, automerge::Value::from(source.after.as_str()));
}

/// The tree's record as a member writes it whole: one change, stamped as the framework's
/// migration, answering the source's content hash with content of the member's own.
fn readdressed_by_a_member() -> Vec<u8> {
    let source = SourceHash::new();
    let mut doc = AutoCommit::new();
    let aliases = doc
        .put_object(
            ROOT,
            collab_types::receipt::FILES_TREE_ALIASES,
            automerge::ObjType::Map,
        )
        .unwrap();
    doc.put(&aliases, source.before.as_str(), "cc".repeat(32))
        .unwrap();
    doc.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Migrate.change_message()),
    );
    doc.save()
}

/// A member's sealed whole record, the first write with content in a branch's founded tree,
/// re-addresses nothing: the device that opens it leaves it out.
#[test]
fn a_members_sealed_whole_record_readdresses_nothing() {
    let f = fixture_with(APP, &[(TREE, AutoCommit::new().save())]);
    let keys = f.keys();
    let mut device = f.replica.clone();
    let message = sealed_import(&device, &keys, &f.editor, &readdressed_by_a_member(), f.now);
    device
        .receive_from_report(crate::fixture::origin(&f.editor), message, f.now)
        .unwrap();
    let opened = device
        .publication()
        .opened_document(APP, TREE, &mut |op: &SignedOp| {
            super::sealed_compaction_tests::open(&keys, op)
        })
        .unwrap()
        .expect("the device keeps the branch's tree");
    let read = AutoCommit::load(&opened.document).unwrap();
    assert!(
        read.get(ROOT, collab_types::receipt::FILES_TREE_ALIASES)
            .unwrap()
            .is_none(),
        "a member's sealed whole record re-addressed content"
    );
    assert_eq!(
        opened.unmerged.len(),
        1,
        "the member's write was not left out"
    );
}

/// A branch's import is never refused for its size: the owner's import, past what one op carries,
/// goes out as segments, each a sealed write of its own, and the device that opens them decides
/// the record they assemble into by its changes and reads it with its content re-addressed.
#[test]
fn a_branchs_import_far_past_one_op_is_taken_in() {
    let f = fixture_with(APP, &[(TREE, AutoCommit::new().save())]);
    let keys = f.keys();
    let mut device = f.replica.clone();
    let mut record = AutoCommit::load(&branch_tree_bytes()).unwrap();
    record.put(ROOT, "padding", padding(PADDING)).unwrap();
    record.commit_with(
        automerge::transaction::CommitOptions::default()
            .with_message(tilo_actions::FrameworkChange::Migrate.change_message()),
    );
    let mutation = DocumentMutation::Snapshot(record.save());
    assert!(mutation.encode().is_err(), "the import is past one op");
    for frame in mutation.encode_frames().unwrap() {
        let message = sealed_frame(&device, &keys, &f.owner, &frame, f.now);
        let report = device
            .receive_from_report(crate::fixture::origin(&f.owner), message, f.now)
            .unwrap();
        assert!(
            matches!(report.primary(), crate::InputDisposition::Accepted(_)),
            "a segment of the owner's import was not taken in: {:?}",
            report.primary()
        );
    }
    let opened = device
        .publication()
        .opened_document(APP, TREE, &mut |op: &SignedOp| {
            super::sealed_compaction_tests::open(&keys, op)
        })
        .unwrap()
        .expect("the device keeps the branch's tree");
    assert_eq!(
        opened.unmerged,
        Vec::new(),
        "the device left the owner's import past one op out"
    );
    let read = AutoCommit::load(&opened.document).unwrap();
    let source = SourceHash::new();
    let (_, aliases) = read
        .get(ROOT, collab_types::receipt::FILES_TREE_ALIASES)
        .unwrap()
        .expect("the branch's content is re-addressed");
    let (after, _) = read.get(&aliases, source.before.as_str()).unwrap().unwrap();
    assert_eq!(after, automerge::Value::from(source.after.as_str()));
}
