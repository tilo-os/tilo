//! What keeping a member's sealed write costs the host: flat as the record's history grows, and
//! the full admission for a write the workspace's link never admitted.
#![allow(
    clippy::arithmetic_side_effects,
    reason = "counts and ratios of a measurement are its own arithmetic"
)]

use super::*;
use std::sync::Arc;
use std::time::Duration;

use automerge::ReadDoc as _;

use crate::workspaces::fixtures::{
    TestGroupKeys, TestHost, declare_app, device_cert, hosting_device, member_device,
    names_content, runs_app, test_host_holding,
};

const APP: &str = "test.write-cost";
const RECORD: &str = "record";
const NOTE: &str = "test.write-cost.Note";
const TAG: &str = "test.write-cost.Tag";
/// Kinds a later version of the app declares, which the host's store does not yet.
const LATER: &str = "test.write-cost.Later";
const LAST: &str = "test.write-cost.Last";

/// The app's surface: two kinds whose text a member writes, as a package publishes it.
fn surface() -> Vec<u8> {
    let verbs =
        serde_json::json!([{"id": "type", "kind": "undoable"}, {"id": "keep", "kind": "undoable"}]);
    collab_types::surface::canonical(&serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": NOTE,
            "label": "Note",
            "version": 1,
            "fields": [{"path": "text", "type": "text"}],
            "verbs": verbs,
        }, {"kind": TAG, "label": "Tag", "version": 1, "fields": [], "verbs": verbs}],
    }))
    .into_bytes()
}

/// A host holding a workspace a member device of its person writes, and the keys the host handed
/// that device: the record's channel, which the host holds and the member seals under.
struct Fixture {
    _state: tempfile::TempDir,
    server: TestHost,
    workspaces: Workspaces,
    workspace: String,
    author: [u8; 32],
    /// Another member device of the host's person, certified here and not the writer of the
    /// frames the fixture makes: a sender that is not a write's author.
    stranger: [u8; 32],
    host_key: ed25519_dalek::SigningKey,
    host_cert: tilo_user_identity::DeviceCert,
    frames: Frames,
}

/// The sealed frames one member device writes, in order, on its own copy of the workspace. A
/// clone is another machine of the same device key: it drafts from the same state, so both
/// machines number their next change alike.
#[derive(Clone)]
struct Frames {
    peer: tilo_peer_state::StatePeer,
    doc: automerge::AutoCommit,
    key: ed25519_dalek::SigningKey,
    person: String,
    content: key_group::ContentKeys,
    workspace: String,
}

impl Frames {
    /// Write the next frame, its value `value`, sealed under the channel's keys: the record whole
    /// first (the founding checkpoint), a change of it from then on. Answers the message and its
    /// encoded body, as the workspace's link carries it.
    fn next(&mut self, value: &str) -> (neighbour_wire::NeighbourMsg, Vec<u8>) {
        use automerge::transaction::Transactable as _;
        let first = self.doc.get_heads().is_empty();
        self.doc.put(automerge::ROOT, "text", value).unwrap();
        let commit = if first {
            tilo_actions::FrameworkChange::Genesis.change_message()
        } else {
            tilo_actions::ActionContext::whole_edit_by(
                &tilo_actions::Acting::person(self.person.clone()),
                &self.doc,
            )
        };
        self.doc
            .commit_with(automerge::transaction::CommitOptions::default().with_message(commit));
        let artifact = collab_types::document_artifact_id(APP, &self.workspace, RECORD);
        let content = &self.content;
        let mut seal = |plaintext: &[u8]| {
            content
                .seal_content(
                    artifact,
                    collab_types::ContentRetention::of_frame(plaintext),
                    plaintext,
                )
                .map_err(|error| error.to_string())
        };
        let now = tilo_clock::wall();
        let message = if first {
            self.peer.publication_mut().publish_sealed_checkpoint(
                APP,
                RECORD,
                self.doc.save(),
                &mut seal,
                &self.key,
                now,
            )
        } else {
            let changes = self.doc.save_incremental();
            self.peer
                .publication_mut()
                .publish_sealed_incremental(APP, RECORD, changes, &mut seal, &self.key, now)
        }
        .expect("the member's write is published");
        let body = postcard::to_stdvec(&message).expect("a frame encodes");
        (message, body)
    }
}

async fn fixture() -> Fixture {
    let state = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let groups = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(state.path(), &key, &cert, Arc::clone(&groups)).await;
    let workspaces = server.workspaces().clone();
    let created = workspaces.create("Board").await.unwrap();
    let workspace = created.workspace.clone();
    declare_app(&server, APP, &surface());
    let (member_key, member_cert) = member_device(&workspaces, &workspace, &cert, 3).await;
    let (stranger_key, _stranger_cert) = member_device(&workspaces, &workspace, &cert, 4).await;
    let workspace_id = collab_types::WorkspaceId::parse(&workspace).unwrap();
    let content = key_group::KeyGroup::create(
        workspace_id,
        key_group::MemberKey::generate("member").unwrap(),
    )
    .unwrap()
    .content_keys()
    .unwrap();
    // The keys the host hands that device, as the channel's key holder: it opens what the member
    // seals.
    groups.hand(&workspace, content.clone());
    let author = member_key.verifying_key().to_bytes();
    let peer = {
        let held = workspaces.workspace(&workspace).await.unwrap();
        held.lock().await.peer().clone()
    };
    Fixture {
        _state: state,
        server,
        workspaces,
        workspace: workspace.clone(),
        author,
        stranger: stranger_key.verifying_key().to_bytes(),
        host_key: key.clone(),
        host_cert: cert.clone(),
        frames: Frames {
            peer,
            doc: automerge::AutoCommit::new(),
            key: member_key,
            person: hex::encode(member_cert.user_public_key),
            content,
            workspace,
        },
    }
}

impl Fixture {
    /// `count` sealed writes of the record, in order, as the member's device makes them.
    fn frames_of(&mut self, count: usize) -> Vec<(neighbour_wire::NeighbourMsg, Vec<u8>)> {
        (0..count)
            .map(|n| self.frames.next(&format!("w{n}")))
            .collect()
    }

    /// Fold the record's sealed history on the host's copy, as the host does at its bound: the
    /// fold covers every write the copy holds, so the exact index drops them.
    async fn fold(&self) {
        let held = self.workspaces.workspace(&self.workspace).await.unwrap();
        let hosted = held.lock().await;
        let artifact = collab_types::document_artifact_id(APP, &self.workspace, RECORD);
        let content = self.frames.content.clone();
        let mut open = |op: &collab_types::SignedOp| {
            let ciphertext =
                collab_types::sealed_ciphertext(op).map_err(|error| error.to_string())?;
            let metadata = op.encryption.ok_or("not sealed")?;
            content
                .open_content(op.artifact, &metadata, &ciphertext)
                .map(|bytes| bytes.to_vec())
                .map_err(|error| error.to_string())
        };
        let mut seal = |frame: &[u8]| {
            content
                .seal_content(
                    artifact,
                    collab_types::ContentRetention::of_frame(frame),
                    frame,
                )
                .map_err(|error| error.to_string())
        };
        let now = tilo_clock::wall();
        let mut peer = hosted.peer();
        let mut ops = peer
            .publication()
            .draft_sealed_compaction(
                (APP, RECORD),
                None,
                None,
                &mut open,
                &mut seal,
                self.host_cert.device_public_key,
                now,
            )
            .expect("the host drafts the record's compaction");
        for op in &mut ops {
            collab_types::sign_op(op, &self.host_key).expect("the host signs its compaction");
        }
        peer.publication_mut()
            .admit_sealed_compaction(APP, RECORD, None, ops, now)
            .expect("the host admits its compaction");
    }

    /// Carry `frames` to the host as its workspace's link does, and as the workspace's follower
    /// then reads them: what one member's write costs the host, in this thread's CPU time.
    async fn carry(&self, frames: &[(neighbour_wire::NeighbourMsg, Vec<u8>)]) -> Vec<Duration> {
        let workspace_id = collab_types::WorkspaceId::parse(&self.workspace).unwrap();
        let link = self
            .workspaces
            .direct()
            .link(workspace_id)
            .expect("the host serves the workspace");
        let mut costs = Vec::with_capacity(frames.len());
        for (message, body) in frames {
            let started = tilo_test_env::thread_cpu_time();
            let (_, kept) = link.admit_one(self.author, message.clone()).await;
            assert!(kept.is_some(), "the link keeps the member's write");
            self.workspaces
                .absorb_member_write(&self.workspace, self.author, body)
                .await
                .expect("the workspace follows the member's write");
            costs.push(tilo_test_env::thread_cpu_time().saturating_sub(started));
        }
        drop(link);
        costs
    }
}

fn median(costs: &[Duration]) -> Duration {
    let mut costs = costs.to_vec();
    costs.sort_unstable();
    costs[costs.len() / 2]
}

/// The host's own admission is what a member's write reaches it through: a write no link of its
/// workspace admitted is decided in full by the workspace's copy, never skipped as one it holds.
/// A write the link did admit is then its duplicate, and costs the record's history nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_the_link_never_admitted_is_admitted_in_full() {
    let mut fixture = fixture().await;
    let mut frames = Vec::new();
    for value in ["first", "second"] {
        let (_, body) = fixture.frames.next(value);
        frames.push(body);
    }
    for body in &frames {
        fixture
            .workspaces
            .absorb_member_write(&fixture.workspace, fixture.author, body)
            .await
            .expect("the workspace admits the write it never had");
    }
    let read = fixture
        .workspaces
        .resource_document(&fixture.workspace, APP, RECORD)
        .await
        .expect("the record reads")
        .expect("the workspace holds the record the absorbed writes founded");
    let document = automerge::AutoCommit::load(&read).expect("the record opens");
    assert_eq!(
        document
            .get(automerge::ROOT, "text")
            .unwrap()
            .map(|(value, _)| value),
        Some(automerge::Value::from("second".to_owned()).into_owned()),
        "both writes the link never admitted are in the copy"
    );
    fixture.server.shutdown().await;
}

/// The envelope one carried frame holds.
fn envelope(frame: &(neighbour_wire::NeighbourMsg, Vec<u8>)) -> collab_types::SignedOp {
    let neighbour_wire::NeighbourMsg::AppDocument { envelope, .. } = &frame.0 else {
        panic!("a member's write is a document frame")
    };
    (**envelope).clone()
}

/// The frame `base` carries, with `envelope` as its write.
fn with_envelope(
    base: &(neighbour_wire::NeighbourMsg, Vec<u8>),
    envelope: collab_types::SignedOp,
) -> neighbour_wire::NeighbourMsg {
    let neighbour_wire::NeighbourMsg::AppDocument {
        peer,
        app_id,
        cluster_id,
        document_id,
        readers,
        ..
    } = &base.0
    else {
        panic!("a member's write is a document frame")
    };
    neighbour_wire::NeighbourMsg::AppDocument {
        peer: *peer,
        app_id: app_id.clone(),
        cluster_id: cluster_id.clone(),
        document_id: document_id.clone(),
        readers: readers.clone(),
        envelope: Box::new(envelope),
    }
}

/// The same write with other bytes, signed by `key`: another sealed change at the same number.
fn other_bytes(
    envelope: &collab_types::SignedOp,
    key: &ed25519_dalek::SigningKey,
) -> collab_types::SignedOp {
    let mut copy = envelope.clone();
    if let Some(first) = copy.payload.first_mut() {
        *first ^= 0xff;
    }
    collab_types::sign_op(&mut copy, key).expect("the member signs another write");
    copy
}

/// The host's copy answers only for the very bytes its exact index holds. A number a fold
/// covered is no evidence: a frame at it is admitted in full. A forged one is refused, and the
/// host files its verdict; one with other bytes is decided again, never passed over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_frame_the_exact_index_holds_is_the_only_one_let_go() {
    let mut fixture = fixture().await;
    let frames = fixture.frames_of(3);
    let folded = envelope(&frames[1]);
    let link = fixture
        .workspaces
        .direct()
        .link(collab_types::WorkspaceId::parse(&fixture.workspace).unwrap())
        .expect("the host serves the workspace");
    for (message, body) in &frames {
        link.admit_one(fixture.author, message.clone()).await;
        fixture
            .workspaces
            .absorb_member_write(&fixture.workspace, fixture.author, body)
            .await
            .expect("the workspace follows the write");
    }
    drop(link);
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            hosted
                .peer()
                .holds_recorded_write(APP, RECORD, fixture.author, &folded),
            "the write the link admitted is the one let go"
        );
    }

    fixture.fold().await;
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            !hosted
                .peer()
                .holds_recorded_write(APP, RECORD, fixture.author, &folded),
            "a folded number is no evidence of the bytes it was written with"
        );
        let elsewhere = other_bytes(&folded, &fixture.frames.key);
        assert!(
            !hosted
                .peer()
                .holds_recorded_write(APP, RECORD, fixture.author, &elsewhere),
            "other bytes at a folded number reach the full admission"
        );
        assert!(
            !hosted
                .peer()
                .holds_recorded_write(APP, RECORD, [0x42; 32], &folded),
            "a sender that is not its author reaches the full admission"
        );
    }

    // A write the index holds exactly is let go, as the link admits it.
    let next = fixture.frames.next("after the fold");
    let next_envelope = envelope(&next);
    let link = fixture
        .workspaces
        .direct()
        .link(collab_types::WorkspaceId::parse(&fixture.workspace).unwrap())
        .expect("the host serves the workspace");
    link.admit_one(fixture.author, next.0.clone()).await;
    fixture
        .workspaces
        .absorb_member_write(&fixture.workspace, fixture.author, &next.1)
        .await
        .expect("the workspace follows the write");
    drop(link);
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            hosted
                .peer()
                .holds_recorded_write(APP, RECORD, fixture.author, &next_envelope),
            "the exact write the copy holds is let go"
        );
    }
    fixture.server.shutdown().await;
}

/// The exact index answers for the write's author, never for whose hands it came in: a sender
/// that is not the author of a frame the index holds is refused through the follow, and the host
/// files its verdict.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_strangers_frame_the_exact_index_holds_is_refused_and_filed() {
    let mut fixture = fixture().await;
    let frames = fixture.frames_of(3);
    let link = fixture
        .workspaces
        .direct()
        .link(collab_types::WorkspaceId::parse(&fixture.workspace).unwrap())
        .expect("the host serves the workspace");
    for (message, body) in &frames {
        link.admit_one(fixture.author, message.clone()).await;
        fixture
            .workspaces
            .absorb_member_write(&fixture.workspace, fixture.author, body)
            .await
            .expect("the workspace follows the write");
    }
    drop(link);
    let message = frames[2].0.clone();
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            hosted
                .peer()
                .holds_recorded_write(APP, RECORD, fixture.author, &envelope(&frames[2])),
            "the frame is the one the exact index holds"
        );
        assert!(
            hosted
                .follow(fixture.stranger, message.clone())
                .refused
                .is_some(),
            "a sender that is not the write's author is refused, not let go as a duplicate"
        );
    }
    fixture
        .workspaces
        .absorb_member_write(
            &fixture.workspace,
            fixture.stranger,
            &postcard::to_stdvec(&message).unwrap(),
        )
        .await
        .expect("the workspace files its verdict on the write");
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            hosted
                .peer()
                .workspace()
                .files_write_refusal(&fixture.host_cert, &message),
            "the host filed why the write is not there"
        );
    }
    fixture.server.shutdown().await;
}

/// A forged frame at a folded number is refused by the full admission, and the host files its
/// verdict where its author reads why it is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forged_frame_at_a_folded_number_is_refused_and_filed() {
    let mut fixture = fixture().await;
    let frames = fixture.frames_of(3);
    let folded = envelope(&frames[1]);
    let link = fixture
        .workspaces
        .direct()
        .link(collab_types::WorkspaceId::parse(&fixture.workspace).unwrap())
        .expect("the host serves the workspace");
    for (message, body) in &frames {
        link.admit_one(fixture.author, message.clone()).await;
        fixture
            .workspaces
            .absorb_member_write(&fixture.workspace, fixture.author, body)
            .await
            .expect("the workspace follows the write");
    }
    drop(link);
    fixture.fold().await;

    let mut forged = folded.clone();
    forged.signature.0[0] ^= 0xff;
    let message = with_envelope(&frames[1], forged);
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        let followed = hosted.follow(fixture.author, message.clone());
        assert!(
            followed.refused.is_some(),
            "a signature that is no author's is refused, not let go as a folded number"
        );
    }
    fixture
        .workspaces
        .absorb_member_write(
            &fixture.workspace,
            fixture.author,
            &postcard::to_stdvec(&message).unwrap(),
        )
        .await
        .expect("the workspace files its verdict on the write");
    {
        let held = fixture
            .workspaces
            .workspace(&fixture.workspace)
            .await
            .unwrap();
        let hosted = held.lock().await;
        assert!(
            hosted
                .peer()
                .workspace()
                .files_write_refusal(&fixture.host_cert, &message),
            "the host filed why the write is not there"
        );
        assert!(
            hosted
                .follow(fixture.stranger, with_envelope(&frames[1], folded.clone()))
                .refused
                .is_some(),
            "a certified sender that is not the write's author is refused"
        );
    }
    fixture.server.shutdown().await;
}

/// Hand `frame`, a member device's sealed write, to the host as the workspace's link does, and
/// wait until the host's copy followed it.
async fn carry_one(fixture: &Fixture, frame: &neighbour_wire::NeighbourMsg) {
    let link = fixture
        .workspaces
        .direct()
        .link(collab_types::WorkspaceId::parse(&fixture.workspace).unwrap())
        .expect("the host serves the workspace");
    let _admitted = link.admit_one(fixture.author, frame.clone()).await;
    fixture.workspaces.followed(&fixture.workspace).await;
    drop(link);
}

/// What the host reads typed into the record, as its person: `None` while it reads none.
async fn typed_text(workspaces: &Workspaces, workspace: &str) -> Option<automerge::Value<'static>> {
    let read = workspaces
        .resource_document(workspace, APP, RECORD)
        .await
        .expect("the record reads")?;
    let document = automerge::AutoCommit::load(&read).expect("the record opens");
    document
        .get(automerge::ROOT, "text")
        .expect("the record's text reads")
        .map(|(value, _)| value.into_owned())
}

/// Wait until no replay of the fixture's workspace runs here, so the next one measured is the
/// one the test asked for.
fn replays_ended(fixture: &Fixture) {
    use tilo_lock::MutexRecover as _;
    let workspaces = &fixture.workspaces;
    let workspace = fixture.workspace.as_str();
    tilo_test_env::wait_until("the host's replays to end", || {
        !workspaces
            .inner
            .replaying
            .lock_recover()
            .contains_key(workspace)
    });
}

/// How far the record's replay mark stands: the last sequence number of the record's line the
/// host's replays settled.
async fn record_cursor(fixture: &Fixture) -> u64 {
    let state = fixture
        .workspaces
        .workspace(&fixture.workspace)
        .await
        .expect("the workspace is hosted here");
    let hosted = state.lock().await;
    let lineage = tilo_peer_state::store::Lineage::of(APP, RECORD, fixture.author);
    hosted
        .replayed
        .iter()
        .find(|cursor| cursor.lineage == lineage)
        .map_or(0, |cursor| cursor.after_seq)
}

/// Replay what the host's store keeps for the fixture's workspace, and answer how many writes
/// that replay read: woken by each replay's start and end, never by a clock.
async fn replay_read(fixture: &Fixture) -> usize {
    use std::sync::atomic::Ordering;
    use tilo_lock::MutexRecover as _;
    let workspaces = &fixture.workspaces;
    let workspace = fixture.workspace.as_str();
    let mut moved = workspaces.inner.replays_moved.subscribe();
    let before = workspaces.inner.replays.load(Ordering::Relaxed);
    workspaces.replay_soon(fixture.workspace.clone());
    tilo_test_env::within("the replay ends", async {
        loop {
            let idle = !workspaces
                .inner
                .replaying
                .lock_recover()
                .contains_key(workspace);
            if idle && workspaces.inner.replays.load(Ordering::Relaxed) > before {
                return;
            }
            moved.changed().await.expect("the service runs");
        }
    })
    .await;
    *crate::workspaces::replays::of(workspace)
        .last()
        .expect("the replay was counted")
}

/// One device key signs two different changes under one sequence number, as two machines running
/// from one disk do: the host takes the first machine's write and refuses the key's writes as
/// running on two machines, the original machine's next write among them. That write stays in
/// the host's store, and a replay must judge it again rather than settle it: once the person
/// re-adds a machine with a certificate of theirs made after the clash, the next replay takes the
/// write in, and a replay after reads nothing of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_refused_because_its_device_is_copied_is_replayed_until_the_person_readds_a_machine()
 {
    let fixture = fixture().await;
    let workspaces = fixture.workspaces.clone();
    let workspace = fixture.workspace.clone();

    // Two machines of one device key, each drafting its own first change from the same state:
    // both take sequence number one, and no receiver can tell which machine wrote which.
    let mut original = fixture.frames.clone();
    let mut copy = fixture.frames.clone();
    let (first, _) = original.next("machine a");
    let (clash, _) = copy.next("machine b");
    // The original's next write builds on the first, past the clash's number.
    let (later, _) = original.next("later");

    carry_one(&fixture, &first).await;
    assert_eq!(
        typed_text(&workspaces, &workspace).await,
        Some(automerge::Value::from("machine a".to_owned()).into_owned()),
        "the host takes the first machine's write"
    );
    carry_one(&fixture, &clash).await;
    carry_one(&fixture, &later).await;
    assert_eq!(
        typed_text(&workspaces, &workspace).await,
        Some(automerge::Value::from("machine a".to_owned()).into_owned()),
        "the host reads neither the clash nor the write after it"
    );

    // The first replay settles the first machine's write and refuses the other two; while the key
    // is refused, every replay reads the later write again, and its line is never marked past it.
    replays_ended(&fixture);
    let _settling = replay_read(&fixture).await;
    let waiting = replay_read(&fixture).await;
    assert!(
        waiting > 0,
        "the write refused for now is replayed while its device is refused"
    );
    assert_eq!(
        replay_read(&fixture).await,
        waiting,
        "each replay while it waits reads it again"
    );
    assert_eq!(
        record_cursor(&fixture).await,
        1,
        "the write refused for now is not settled past the first machine's write"
    );

    // The person re-adds one machine with a ticket: a new device of theirs, certified after the
    // clash, which the workspace's entry takes in as every further device of a person is.
    let (readded_key, mut readded) = device_cert(
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
        "readded",
        DeviceCapabilities::member(),
    );
    readded.issued_at_ns = tilo_clock::unix_now_ns();
    sign_device_cert(
        &mut readded,
        &ed25519_dalek::SigningKey::from_bytes(&[1; 32]),
    )
    .unwrap();
    workspaces
        .enter(&workspace, (&readded, &readded_key))
        .await
        .expect("the person re-adds a machine");

    // The next replay judges the later write again and takes it in; a replay after reads none of
    // it.
    let taken = replay_read(&fixture).await;
    assert_eq!(
        taken, waiting,
        "the replay reads the write it refused, as the ones before it did"
    );
    assert_eq!(
        record_cursor(&fixture).await,
        2,
        "the replay settles the write it took"
    );
    assert_eq!(
        typed_text(&workspaces, &workspace).await,
        Some(automerge::Value::from("later".to_owned()).into_owned()),
        "the host reads the write it waited on"
    );
    let after = replay_read(&fixture).await;
    assert!(
        after < waiting,
        "a replay after it reads none of it: {after} against {waiting} while it waited"
    );
    assert_eq!(
        typed_text(&workspaces, &workspace).await,
        Some(automerge::Value::from("later".to_owned()).into_owned()),
        "the write stays taken"
    );
    fixture.server.shutdown().await;
}

/// A member's write costs the host the same in a record holding 4,000 sealed writes as in one
/// holding 500: the host finds the write it holds, which checkpoint leads the record and which
/// writes are still to be let go, without walking that history. Measured in CPU time, not wall
/// time, so a busy build node neither hides nor fakes a cost that grows with the record. Built
/// optimised, as a host runs: `t test member-write-cost`.
#[tokio::test(flavor = "current_thread")]
#[ignore = "measured in an optimised build, by the member-write-cost check"]
async fn a_member_write_costs_the_same_at_four_thousand_as_at_five_hundred() {
    let mut small = fixture().await;
    let frames = small.frames_of(500);
    let small_costs = small.carry(&frames).await;
    small.server.shutdown().await;

    // A record of 4,000 writes, the first 3,500 taking it there: those pay the one compaction
    // the record's bound makes, which neither size's steady state pays. The last 500 are what a
    // write costs with 4,000 behind it.
    let mut large = fixture().await;
    let frames = large.frames_of(4_000);
    let (warm, measured) = frames.split_at(3_500);
    let _ = large.carry(warm).await;
    let large_costs = large.carry(measured).await;
    large.server.shutdown().await;

    let start = median(&small_costs);
    let end = median(&large_costs);
    eprintln!("a member's write: median {start:?} at 500 writes, {end:?} at 4,000");
    // A ratio, never a bound in seconds: the third more allows this machine's noise, not a cost
    // that grows with the history.
    let bound = start.saturating_mul(13) / 10;
    assert!(
        end <= bound,
        "a write at 4,000 writes costs what one at 500 does: median {end:?} against {start:?}, \
         bound {bound:?}"
    );
}

/// The member's sealed write of the records `puts` names into the workspace's store, drafted
/// against the host's store as the member's own copy stands, each put its own change or,
/// `grouped`, all of them one. Each change claims it writes a `Note` but the change `misclaimed`
/// counts to, which claims a `Tag`: the workspace's rules, which read only the claims, take the
/// write; the store, which reads the records, refuses that change. Answers the frame's body, its
/// changes and the document it writes.
async fn store_write(
    fixture: &Fixture,
    puts: std::ops::Range<usize>,
    grouped: bool,
    misclaimed: Option<usize>,
) -> (Vec<u8>, Vec<automerge::Change>, String) {
    let person = &fixture.frames.person;
    let held = fixture
        .workspaces
        .workspace(&fixture.workspace)
        .await
        .unwrap();
    let mut hosted = held.lock().await;
    let puts = puts.map(|n| names_content(NOTE, &format!("t{n}"), "text", "", "*", person));
    let writes = tilo_resource_store::wire::draft(
        &mut fixture.workspaces.store_of(&mut hosted),
        collab_types::store::wire::Command::Batch(puts.collect()),
    )
    .expect("the puts draft");
    sealed_store_write(fixture, &hosted, writes, grouped, misclaimed)
}

/// The app's kinds as its later version declares them: [`surface`]'s, and `later`, a note by
/// another name.
fn later_kinds(later: &str) -> Vec<tilo_resource_store::Schema> {
    let surface = String::from_utf8(surface()).unwrap();
    let compiled = |surface: &str| {
        (collab_types::surface::SurfaceFile::compiled(surface.as_bytes()).unwrap()).resources
    };
    let renamed = compiled(&surface.replace(NOTE, later));
    (compiled(&surface).into_iter())
        .chain(renamed.into_iter().filter(|kind| kind.kind == later))
        .map(|kind| tilo_resource_store::Schema::of_app(APP, &kind))
        .collect()
}

/// The host's store comes to declare `later` ([`later_kinds`]), as it does once the workspace
/// runs the app's version that declares it.
async fn declare_later(fixture: &Fixture, later: &str) {
    let held = (fixture.workspaces.workspace(&fixture.workspace).await).unwrap();
    let mut hosted = held.lock().await;
    let mut store = fixture.workspaces.store_of(&mut hosted);
    let declared = later_kinds(later).into_iter().last().unwrap();
    store.declare(declared).expect("the store takes the kind");
}

/// [`store_write`] of notes but the last put, a record of `later`: a kind the member's app
/// declares at a later version than the one the host's store declares. It is drafted against
/// the member's own store, which declares that kind and holds the document as the host's store
/// does. The host's rules, which read only the claims, take the write; its store refuses that
/// record as of a kind it does not declare yet, and takes it once it does ([`declare_later`]).
async fn later_write(
    fixture: &Fixture,
    puts: std::ops::Range<usize>,
    later: &str,
    misclaimed: Option<usize>,
) -> (Vec<u8>, Vec<automerge::Change>, String) {
    use collab_types::store::wire::Command;
    let person = &fixture.frames.person;
    let held = (fixture.workspaces.workspace(&fixture.workspace).await).unwrap();
    let mut hosted = held.lock().await;
    let last = puts.end - 1;
    let puts: Vec<_> = puts
        .map(|n| {
            let kind = if n == last { later } else { NOTE };
            names_content(kind, &format!("t{n}"), "text", "", "*", person)
        })
        .collect();
    let member = |held: Option<(&str, Vec<u8>)>| {
        let mut store = tilo_resource_store::Store::new(fixture.workspace.clone());
        for kind in later_kinds(later) {
            store.declare(kind).unwrap();
        }
        if let Some((doc, bytes)) = held {
            store.load(doc, &bytes).unwrap();
        }
        store
    };
    let draft = |store: &mut tilo_resource_store::Store| {
        tilo_resource_store::wire::draft(store, Command::Batch(puts.clone()))
            .expect("the puts draft")
    };
    let doc = draft(&mut member(None))[0].doc.clone();
    let on_host = {
        let mut store = fixture.workspaces.store_of(&mut hosted);
        store.heads_of(&doc);
        store.document(&doc).map(automerge::Automerge::save)
    };
    let writes = draft(&mut member(on_host.map(|bytes| (doc.as_str(), bytes))));
    sealed_store_write(fixture, &hosted, writes, false, misclaimed)
}

/// The member's sealed write of `writes`, as [`store_write`] says.
fn sealed_store_write(
    fixture: &Fixture,
    hosted: &HostedWorkspace,
    writes: Vec<tilo_resource_store::Written>,
    grouped: bool,
    misclaimed: Option<usize>,
) -> (Vec<u8>, Vec<automerge::Change>, String) {
    let doc = writes[0].doc.clone();
    let mut changes: Vec<_> = writes.into_iter().map(|write| write.change).collect();
    if grouped {
        let mut all = automerge::AutoCommit::new();
        tilo_automerge::ApplyIncoming::apply_incoming(&mut all, changes.clone()).unwrap();
        let mut one = automerge::AutoCommit::new();
        tilo_resource::evolution::copy_into(&all, &mut one).unwrap();
        let stamp = changes[0].message().unwrap_or_default().to_owned();
        one.commit_with(automerge::transaction::CommitOptions::default().with_message(stamp));
        changes = vec![one.get_last_local_change().unwrap()];
    }
    let peer = hosted.peer().clone();
    let founding = !peer.holds_document(APP, &doc);
    let bytes: Vec<u8> = changes
        .iter()
        .flat_map(|change| change.raw_bytes().to_vec())
        .collect();
    let (mut envelopes, _) = tilo_peer_state::owner::draft_local_write(
        &peer,
        &fixture.workspace,
        &fixture.author,
        tilo_peer_state::owner::LocalWrite {
            app: APP,
            document: &doc,
            readers: None,
            changes: &bytes,
            founding,
            snapshot: founding,
            sealed: Some(&fixture.frames.content),
            commit: None,
            running_version: true,
            now: tilo_clock::wall(),
        },
    )
    .expect("the member drafts the write");
    let mut envelope = envelopes.remove(0);
    let t7 = misclaimed
        .and_then(|at| changes.get(at))
        .map(|change| change.hash().0);
    if let Some(claim) = envelope
        .claims
        .iter_mut()
        .find(|claim| Some(claim.change) == t7)
        && let collab_types::claim::ClaimedAction::Group(members) = &mut claim.action
    {
        for member in members {
            if let collab_types::claim::ClaimedAction::Edit { kind, .. } = member {
                TAG.clone_into(kind);
            }
        }
    }
    // The claims' units, as the member's device reads them for the kinds they now name.
    let named = std::collections::BTreeMap::default();
    peer.name_record_kinds((APP, &doc), &mut envelope, &named);
    collab_types::sign_op(&mut envelope, &fixture.frames.key).unwrap();
    let id = collab_types::WorkspaceId::parse(&fixture.workspace).unwrap();
    let message =
        Workspaces::local_document_message(id, fixture.author, APP, &doc, None, &envelope).unwrap();
    (postcard::to_stdvec(&message).unwrap(), changes, doc)
}

/// The workspace's rules decide a member's write whole, by what its claims say; the serving
/// device's store then judges each record it changes. What the store refuses of a write the
/// rules took is the serving device's verdict on that write, for good, so its author reads why
/// the record is not there. A later write of other records by the same author landing does not
/// clear it while the store still lacks what it refused, live or replayed, and a later refusal
/// is a verdict of its own. The write itself the rules took, so a replay takes the rest of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_record_the_holders_store_refuses_is_the_holders_verdict_on_the_write() {
    for grouped in [false, true] {
        let fixture = fixture().await;
        runs_app(&fixture.workspaces, &fixture.workspace, APP)
            .await
            .unwrap();
        let (workspaces, workspace) = (&fixture.workspaces, fixture.workspace.as_str());
        let absorb = async |body: Vec<u8>| {
            let absorbed = workspaces
                .absorb_member_write(workspace, fixture.author, &body)
                .await;
            absorbed.expect("the workspace's rules take the member's write");
        };
        let misclaimed = Some(if grouped { 0 } else { 7 });
        let (body, changes, doc) = store_write(&fixture, 0..10, grouped, misclaimed).await;
        absorb(body.clone()).await;
        // A later put's change is built on the refused one, and refused with it.
        let mut refused: BTreeSet<[u8; 32]> = (changes.iter().skip(if grouped { 0 } else { 7 }))
            .map(|change| change.hash().0)
            .collect();
        let mut written = changes;
        for step in ["refused", "a later write", "a later refusal", "replayed"] {
            let mut later = None;
            match step {
                "a later write" => absorb(store_write(&fixture, 10..11, false, None).await.0).await,
                "a later refusal" => {
                    let (body, changes, _) = store_write(&fixture, 11..13, false, Some(1)).await;
                    absorb(body).await;
                    refused.insert(changes[1].hash().0);
                    written.extend(changes);
                }
                "replayed" => later = Some(store_write(&fixture, 13..14, false, None).await.0),
                _ => {}
            }
            let held = (fixture.workspaces.workspace(&fixture.workspace).await).unwrap();
            let mut hosted = held.lock().await;
            if let Some(later) = later {
                let later = postcard::from_bytes(&later).unwrap();
                assert!(!fixture.workspaces.landed(&mut hosted, &later), "{step}");
            }
            let verdicts: Vec<_> = (hosted.peer().workspace().write_refusals().into_iter())
                .filter(|verdict| {
                    verdict.by == fixture.host_cert.device_public_key
                        && verdict.author == fixture.author
                        && verdict.record == doc
                })
                .collect();
            let writes = if matches!(step, "refused" | "a later write") {
                1
            } else {
                2
            };
            assert_eq!(
                verdicts.len(),
                writes,
                "grouped {grouped}, {step}: a verdict per write"
            );
            assert!(
                verdicts.iter().all(|verdict| verdict.reason.permanent()),
                "{verdicts:?}"
            );
            assert_eq!(
                (verdicts.into_iter())
                    .flat_map(|verdict| verdict.changes)
                    .collect::<BTreeSet<_>>(),
                refused,
                "grouped {grouped}, {step}"
            );
            let first = postcard::from_bytes(&body).unwrap();
            let settled = fixture.workspaces.rules_refused(&hosted, &first).is_some();
            assert!(
                !settled,
                "a store's verdict settles no write the rules took"
            );
            let mut store = fixture.workspaces.store_of(&mut hosted);
            for (at, change) in written.iter().enumerate() {
                let taken = !refused.contains(&change.hash().0);
                assert_eq!(store.has_change(&doc, &change.hash()), taken, "change {at}");
            }
        }
        fixture.server.shutdown().await;
    }
}

/// A verdict on a write of a store's document the copy never took in clears once a later write of
/// its author lands, as on any other document: the store never had that write to take, so what
/// it lacks of it says nothing. The workspace's rules refuse one write of a member whole, as the
/// host files a rules verdict, and a replay takes the member's next write.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_verdict_on_a_write_never_taken_in_clears_when_a_later_write_lands() {
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let (body, _, doc) = store_write(&fixture, 0..1, false, None).await;
    let refused: neighbour_wire::NeighbourMsg = postcard::from_bytes(&body).unwrap();
    let (later, _, _) = store_write(&fixture, 1..2, false, None).await;
    let later = postcard::from_bytes(&later).unwrap();
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let mut hosted = held.lock().await;
    let why = tilo_peer_state::AdmissionError::forbidden("may not write the record");
    let filed = hosted.change_sent(|peer| {
        let now = tilo_clock::wall();
        (peer.workspace_mut()).refuse_write(host, &refused, &why, &fixture.host_key, now)
    });
    assert_eq!(filed, Ok(true), "the host files its verdict");
    let verdicts = |hosted: &HostedWorkspace| {
        (hosted.peer().workspace()).own_write_refusals(host, (APP, &doc), fixture.author)
    };
    assert_eq!(verdicts(&hosted).len(), 1, "the rules' verdict");
    assert!(
        workspaces.landed(&mut hosted, &later),
        "the later write lands"
    );
    assert_eq!(verdicts(&hosted), [], "the later write cleared the verdict");
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A write the holder's copy holds and whose record its store could not place yet is taken by the
/// store on a replay once it can, and the verdict on what the store lacked clears.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_the_store_lost_is_taken_on_a_replay_and_its_verdict_clears() {
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let (body, changes, doc) = later_write(&fixture, 0..2, LATER, None).await;
    let absorbed = workspaces.absorb_member_write(&fixture.workspace, fixture.author, &body);
    absorbed.await.unwrap();
    declare_later(&fixture, LATER).await;
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let mut hosted = held.lock().await;
    let lacks = |hosted: &mut HostedWorkspace| {
        !(workspaces.store_of(hosted)).has_change(&doc, &changes[1].hash())
    };
    assert!(lacks(&mut hosted), "the store lacks the later record");
    let verdicts = |hosted: &HostedWorkspace| {
        (hosted.peer().workspace()).own_write_refusals(host, (APP, &doc), fixture.author)
    };
    assert_eq!(
        (verdicts(&hosted).iter())
            .map(|verdict| (verdict.reason, verdict.changes.clone()))
            .collect::<Vec<_>>(),
        [(
            neighbour_wire::RefusalReason::MissingDependency,
            vec![changes[1].hash().0]
        )],
        "the holder's verdict on what its store lacks"
    );
    let retained = crate::workspace_documents::RetainedBody {
        author: fixture.author,
        body,
    };
    let whole = crate::workspaces::follow::Replayed::Whole;
    workspaces
        .recall_retained(&mut hosted, vec![retained], whole)
        .await;
    assert_eq!(verdicts(&hosted), [], "the replay took what the store lost");
    assert!(!lacks(&mut hosted), "the store holds the later record");
    drop(hosted);
    fixture.server.shutdown().await;
}

/// Each write of one author to a store document keeps its own verdict on what the store refused
/// of it, under its own reason: a replay that takes one write clears that write's verdict alone,
/// and one that waits stands beside one for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_write_keeps_its_own_store_verdict_until_the_store_takes_it() {
    use crate::workspace_documents::RetainedBody;
    use neighbour_wire::RefusalReason::{Malformed, MissingDependency};
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let lost = async |puts: std::ops::Range<usize>, later: &str, misclaimed: Option<usize>| {
        let (body, changes, doc) = later_write(&fixture, puts, later, misclaimed).await;
        let absorbed = workspaces.absorb_member_write(&fixture.workspace, fixture.author, &body);
        absorbed.await.unwrap();
        let Ok(neighbour_wire::NeighbourMsg::AppDocument { envelope, .. }) =
            postcard::from_bytes(&body)
        else {
            panic!("a record write")
        };
        (body, (envelope.seq, changes[1].hash().0), doc)
    };
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let replay = async |body: Vec<u8>| {
        let retained = RetainedBody {
            author: fixture.author,
            body,
        };
        let whole = crate::workspaces::follow::Replayed::Whole;
        (workspaces.recall_retained(&mut *held.lock().await, vec![retained], whole)).await;
    };
    let verdicts = async |doc: &str| {
        let held = (held.lock().await.peer().workspace()).own_write_refusals(
            host,
            (APP, doc),
            fixture.author,
        );
        (held.into_iter())
            .map(|v| (v.seq, v.reason, v.changes))
            .collect::<BTreeSet<_>>()
    };
    // The first write's later record waits for its kind; the second's claims another kind than
    // it writes, which the store refuses for good on arrival, before it reads the kind.
    let (first, (one, x), doc) = lost(0..2, LATER, None).await;
    let (second, (two, y), _) = lost(2..4, LATER, Some(1)).await;
    let judged = [(one, MissingDependency, vec![x]), (two, Malformed, vec![y])];
    assert_eq!(
        verdicts(&doc).await,
        BTreeSet::from(judged.clone()),
        "a verdict per write, each under its reason"
    );
    // The store comes to declare the later kind: a replay of the second write refuses it as
    // before, and leaves the first write's verdict as it is.
    declare_later(&fixture, LATER).await;
    replay(second).await;
    assert_eq!(
        verdicts(&doc).await,
        BTreeSet::from(judged),
        "each under its reason"
    );
    replay(first).await;
    let taken = [(two, Malformed, vec![y])];
    assert_eq!(
        verdicts(&doc).await,
        BTreeSet::from(taken),
        "the store took the first write"
    );
    let (_, (three, z), _) = lost(4..6, LAST, None).await;
    let kept = [
        (two, Malformed, vec![y]),
        (three, MissingDependency, vec![z]),
    ];
    assert_eq!(
        verdicts(&doc).await,
        BTreeSet::from(kept),
        "for good beside waiting"
    );
    drop(held);
    fixture.server.shutdown().await;
}

/// That its rules refused a write for good the device keeps in its own store, and a start's
/// replay passes over the write by it. Without it (lost, or a store a release before kept) the
/// write is judged once more: refused again, its verdict as it was, and the record back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_the_rules_refused_is_judged_again_once_the_device_lost_that_it_did() {
    let mut fixture = fixture().await;
    let frames = fixture.frames_of(2);
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    let absorb = async |body: &[u8]| {
        (workspaces.absorb_member_write(&fixture.workspace, fixture.author, body)).await
    };
    absorb(&frames[0].1).await.expect("the first write lands");
    let mut forged = envelope(&frames[1]);
    forged.signature.0[0] ^= 0xff;
    let message = with_envelope(&frames[1], forged);
    let body = postcard::to_stdvec(&message).unwrap();
    absorb(&body).await.expect("the host files its verdict");
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let mut hosted = held.lock().await;
    let verdict =
        |hosted: &HostedWorkspace| hosted.peer().workspace().own_refusals_of(host, &message);
    let filed = verdict(&hosted);
    assert!(
        matches!(filed.as_slice(), [rules] if rules.reason.permanent()),
        "the rules' verdict: {filed:?}"
    );
    assert!(
        workspaces.rules_refused(&hosted, &message).is_some(),
        "kept with the verdict"
    );
    let (name, _) = Workspaces::refused_name(&hosted, &message).unwrap();
    workspaces.inner.store.forget_state(&name).unwrap();
    assert!(
        workspaces.rules_refused(&hosted, &message).is_none(),
        "lost"
    );
    let retained = crate::workspace_documents::RetainedBody {
        author: fixture.author,
        body,
    };
    let whole = crate::workspaces::follow::Replayed::Whole;
    (workspaces.recall_retained(&mut hosted, vec![retained], whole)).await;
    assert!(
        workspaces.rules_refused(&hosted, &message).is_some(),
        "judged again, and kept again"
    );
    assert_eq!(verdict(&hosted), filed, "the verdict as it was");
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A write the rules took is replayed at every start, though the rules refused the write after
/// it for good and a start filed that verdict again after a later write landed: the verdict says
/// nothing of the earlier write, so a store that comes to declare its kind takes its record.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_the_rules_took_is_replayed_though_a_start_filed_a_later_ones_verdict_again() {
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let absorb = async |body: &[u8]| {
        (workspaces.absorb_member_write(&fixture.workspace, fixture.author, body)).await
    };
    let (waits, changes, doc) = later_write(&fixture, 0..2, LATER, None).await;
    absorb(&waits).await.expect("the rules take the write");
    // The rules refuse the next write for good, its signature broken; the one after lands.
    let (body, _, _) = store_write(&fixture, 2..3, false, None).await;
    let frame = (postcard::from_bytes(&body).unwrap(), body);
    let mut broken = envelope(&frame);
    broken.signature.0[0] ^= 0xff;
    let seq = broken.seq;
    let refused = with_envelope(&frame, broken);
    let forged = postcard::to_stdvec(&refused).unwrap();
    absorb(&forged).await.expect_err("the rules refuse it");
    let (lands, _, _) = store_write(&fixture, 3..4, false, None).await;
    absorb(&lands).await.expect("the write after lands");
    let verdict = async || {
        let held = workspaces.workspace(&fixture.workspace).await.unwrap();
        let hosted = held.lock().await;
        let own = (hosted.peer().workspace()).own_refusals_of(host, &refused);
        own.into_iter().filter(|filed| filed.seq == seq).count()
    };
    assert_eq!(verdict().await, 0, "the write after clears the verdict");
    let retained: Vec<_> = [waits, forged, lands]
        .map(|body| crate::workspace_documents::RetainedBody {
            author: fixture.author,
            body,
        })
        .into();
    let (held, whole) = (
        workspaces.workspace(&fixture.workspace).await.unwrap(),
        crate::workspaces::follow::Replayed::Whole,
    );
    let mut hosted = held.lock().await;
    (workspaces.recall_retained(&mut hosted, retained.clone(), whole)).await;
    drop(hosted);
    assert_eq!(verdict().await, 1, "a start files the verdict again");
    declare_later(&fixture, LATER).await;
    let mut hosted = held.lock().await;
    (workspaces.recall_retained(&mut hosted, retained, whole)).await;
    assert!(
        workspaces
            .store_of(&mut hosted)
            .has_change(&doc, &changes[1].hash()),
        "the replay took the waiting record"
    );
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A write the rules took is replayed once the rules' verdict on a later write cleared, though
/// the store refused a write since: what the store refused says nothing of the earlier write, so
/// a store that comes to declare its kind takes its record.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_the_rules_took_is_replayed_after_their_verdict_on_a_later_one_cleared() {
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let absorb = async |body: &[u8]| {
        let absorbed = workspaces.absorb_member_write(&fixture.workspace, fixture.author, body);
        absorbed.await.expect("the rules take the write");
    };
    let (waits, changes, doc) = later_write(&fixture, 0..2, LATER, None).await;
    absorb(&waits).await;
    // The rules refuse the next write for good, as the host files their verdict; sent again
    // once they take it, it lands and clears the verdict. The store refuses a later write.
    let (again, _, _) = store_write(&fixture, 2..3, false, None).await;
    let refused = postcard::from_bytes(&again).unwrap();
    let why = tilo_peer_state::AdmissionError::forbidden("may not write the record");
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let mut hosted = held.lock().await;
    let filed = hosted.change_sent(|peer| {
        let now = tilo_clock::wall();
        (peer.workspace_mut()).refuse_write(host, &refused, &why, &fixture.host_key, now)
    });
    assert_eq!(filed, Ok(true), "the host files its verdict");
    workspaces.keep_rules_refused(&hosted, (fixture.author, &refused), &why);
    drop(hosted);
    absorb(&again).await;
    absorb(&store_write(&fixture, 3..5, false, Some(1)).await.0).await;
    declare_later(&fixture, LATER).await;
    let mut hosted = held.lock().await;
    let author = fixture.author;
    let retained = crate::workspace_documents::RetainedBody {
        author,
        body: waits,
    };
    let whole = crate::workspaces::follow::Replayed::Whole;
    (workspaces.recall_retained(&mut hosted, vec![retained], whole)).await;
    assert!(
        workspaces
            .store_of(&mut hosted)
            .has_change(&doc, &changes[1].hash()),
        "the replay took the waiting record"
    );
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A replay settles the store's verdicts on the writes it takes in the host's copy and keeps the
/// copy once, after them all, before anything goes out: no write of the workspace's file and
/// send per verdict, under the workspace's lock, at a start that takes hundreds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replay_keeps_its_store_verdicts_with_the_copy_once() {
    use crate::workspace_documents::RetainedBody;
    let fixture = fixture().await;
    let (workspaces, host) = (&fixture.workspaces, &fixture.host_cert);
    runs_app(workspaces, &fixture.workspace, APP).await.unwrap();
    let mut retained = Vec::new();
    let mut doc = String::new();
    for puts in [0..2, 2..4] {
        let (body, _, record) = later_write(&fixture, puts, LATER, None).await;
        let absorbed = workspaces.absorb_member_write(&fixture.workspace, fixture.author, &body);
        absorbed.await.unwrap();
        let author = fixture.author;
        retained.push(RetainedBody { author, body });
        doc = record;
    }
    let verdicts = |hosted: &HostedWorkspace| {
        (hosted.peer().workspace()).own_write_refusals(host, (APP, &doc), fixture.author)
    };
    let held = workspaces.workspace(&fixture.workspace).await.unwrap();
    let mut hosted = held.lock().await;
    let reasons: Vec<_> = verdicts(&hosted)
        .iter()
        .map(|verdict| verdict.reason)
        .collect();
    let waits = neighbour_wire::RefusalReason::MissingDependency;
    assert_eq!(
        reasons,
        [waits, waits],
        "the holder's verdict on each write"
    );
    // A copy that lost its verdicts while the store still lacks the records: the replay files
    // them again, and keeps the copy once with them.
    let (last, now) = (verdicts(&hosted)[1].seq, std::time::SystemTime::now());
    (hosted.change_sent(|peer| {
        let at = peer.workspace_mut();
        at.clear_own_write_refusal(
            host,
            APP,
            &doc,
            fixture.author,
            last,
            &fixture.host_key,
            now,
        )
    }))
    .unwrap();
    assert_eq!(verdicts(&hosted), [], "the verdicts lost");
    hosted.record_change = usize::MAX;
    let whole = crate::workspaces::follow::Replayed::Whole;
    (workspaces.recall_retained(&mut hosted, retained.clone(), whole)).await;
    assert_eq!(verdicts(&hosted).len(), 2, "the replay files both again");
    assert_eq!(hosted.record_change, usize::MAX, "no keep per verdict");
    drop(hosted);
    declare_later(&fixture, LATER).await;
    let mut hosted = held.lock().await;
    (workspaces.recall_retained(&mut hosted, retained, whole)).await;
    assert_eq!(verdicts(&hosted), [], "the replay took both writes");
    assert_eq!(
        hosted.record_change,
        usize::MAX,
        "no keep of its own per verdict"
    );
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A member an administrator's other device removed, through the workspace's action as its
/// session runs it, has a write made before reach the store's holder after: the rules refuse it
/// for the author's standing, so the copy never takes it, and the holder files its verdict for
/// the author to read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_whose_author_an_admin_removed_is_refused_and_its_author_told() {
    use crate::workspaces::collaboration::signed_through;
    use crate::workspaces::fixtures::{WorkspaceMembershipCommand, entry_join, guest_device};
    let mut fixture = fixture().await;
    let (workspaces, workspace) = (fixture.workspaces.clone(), fixture.workspace.clone());
    runs_app(&workspaces, &workspace, APP).await.unwrap();
    let host = fixture.host_cert.clone();
    let (member, (theirs_body, _, theirs_doc)) = (
        fixture.author,
        store_write(&fixture, 1..2, false, None).await,
    );
    let (key, guest) = guest_device();
    entry_join(&workspaces, &host, &workspace, (&key, &guest), 9).await;
    (fixture.author, fixture.frames.key) = (guest.device_public_key, key);
    fixture.frames.person = hex::encode(guest.user_public_key);
    let (body, _, doc) = store_write(&fixture, 0..1, false, None).await;
    let (admin_key, admin) = member_device(&workspaces, &workspace, &host, 5).await;
    let person = fixture.frames.person.clone();
    let command = tilo_action_policy::Change::RemoveMember { person };
    let command = WorkspaceMembershipCommand::from(command);
    let govern = |ask| workspaces.govern(&workspace, ask, &command);
    let removed = signed_through((&admin, &admin_key), [6; 32], govern).await;
    removed.expect("the administrator's device removes the member");
    let at = (APP, doc.as_str());
    // None of these is a removed member's own signed write of an app the workspace runs, and
    // none gets a verdict: the write signed again by a device the workspace never named, with its
    // signature broken, and carried for an app the workspace does not run.
    let frame = (postcard::from_bytes(&body).unwrap(), body.clone());
    let unnamed = ed25519_dalek::SigningKey::from_bytes(&[0x5a; 32]);
    let mut theirs = envelope(&frame);
    theirs.author = collab_types::Ed25519PublicKey::from_bytes(unnamed.verifying_key().to_bytes());
    collab_types::sign_op(&mut theirs, &unnamed).unwrap();
    let mut broken = envelope(&frame);
    broken.signature.0[0] ^= 0xff;
    let mut unrun = with_envelope(&frame, envelope(&frame));
    if let neighbour_wire::NeighbourMsg::AppDocument { app_id, .. } = &mut unrun {
        "test.not-run".clone_into(app_id);
    }
    let not_told = [
        (
            *theirs.author.as_bytes(),
            with_envelope(&frame, theirs),
            APP,
        ),
        (fixture.author, with_envelope(&frame, broken), APP),
        (fixture.author, unrun, "test.not-run"),
    ];
    for (sender, message, app) in not_told {
        let body = postcard::to_stdvec(&message).unwrap();
        let _ = workspaces
            .absorb_member_write(&workspace, sender, &body)
            .await;
        let held = workspaces.workspace(&workspace).await.unwrap();
        let verdicts =
            (held.lock().await.peer().workspace()).own_write_refusals(&host, (app, &doc), sender);
        assert_eq!(verdicts, [], "{app}: no verdict");
    }
    // Nor is another member's write that the removed member's device carries.
    let _ = workspaces
        .absorb_member_write(&workspace, fixture.author, &theirs_body)
        .await;
    let held = workspaces.workspace(&workspace).await.unwrap();
    let theirs = (held.lock().await.peer().workspace()).own_write_refusals(
        &host,
        (APP, &theirs_doc),
        member,
    );
    assert_eq!(theirs, [], "another member's write: no verdict");
    let absorbed = workspaces.absorb_member_write(&workspace, fixture.author, &body);
    absorbed.await.unwrap();
    let held = workspaces.workspace(&workspace).await.unwrap();
    let hosted = held.lock().await;
    let started = hosted.may_start(fixture.author, at, tilo_clock::wall());
    assert!(started.is_err(), "the rules refuse the write");
    let Ok(neighbour_wire::NeighbourMsg::AppDocument { envelope, .. }) =
        postcard::from_bytes(&body)
    else {
        panic!("a record write")
    };
    let copied = (hosted.peer().publication()).has_sealed_write(APP, &doc, &envelope);
    assert!(!copied, "the copy never takes it in");
    let verdicts = (hosted.peer().workspace()).own_write_refusals(&host, at, fixture.author);
    let [verdict] = verdicts.as_slice() else {
        panic!("its author is told it was refused, once: {verdicts:?}")
    };
    assert_eq!(verdict.reason, collab_types::RefusalReason::Forbidden);
    let changes: Vec<_> = envelope.claims.iter().map(|claim| claim.change).collect();
    assert_eq!(verdict.changes, changes);
    drop(hosted);
    // They are told once: another write their device signs, however many, files nothing more.
    let mut next = self::envelope(&frame);
    next.seq += 1;
    collab_types::sign_op(&mut next, &fixture.frames.key).unwrap();
    let next = postcard::to_stdvec(&with_envelope(&frame, next)).unwrap();
    let _ = workspaces
        .absorb_member_write(&workspace, fixture.author, &next)
        .await;
    let held = workspaces.workspace(&workspace).await.unwrap();
    let hosted = held.lock().await;
    let verdicts = (hosted.peer().workspace()).own_write_refusals(&host, at, fixture.author);
    assert_eq!(verdicts.len(), 1, "told once: {verdicts:?}");
    drop(hosted);
    fixture.server.shutdown().await;
}

/// A replay whose writes the store refused nothing of files no verdict, sends nothing and leaves
/// the workspace as it was: most writes a replay takes are refused nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replay_the_store_refused_nothing_of_changes_nothing() {
    let fixture = fixture().await;
    let held = fixture
        .workspaces
        .workspace(&fixture.workspace)
        .await
        .unwrap();
    let mut hosted = held.lock().await;
    let before = (hosted.peer().workspace_heads(), hosted.unsent.len());
    let host = (&fixture.host_cert, &fixture.host_key);
    assert!(!hosted.refuse_stored(host, Vec::new()), "nothing is filed");
    let after = (hosted.peer().workspace_heads(), hosted.unsent.len());
    assert_eq!(after, before, "nothing changes or is sent");
    drop(hosted);
    fixture.server.shutdown().await;
}
