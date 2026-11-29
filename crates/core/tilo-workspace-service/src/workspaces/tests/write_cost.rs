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
    TestGroupKeys, TestHost, declare_app, hosting_device, member_device, test_host_holding,
};

const APP: &str = "test.write-cost";
const RECORD: &str = "record";

/// The app's surface: one kind whose text a member writes, as a package publishes it.
fn surface() -> Vec<u8> {
    collab_types::surface::canonical(&serde_json::json!({
        "format": 2,
        "resources": [{
            "kind": "test.write-cost.Note",
            "label": "Note",
            "version": 1,
            "fields": [{"path": "text", "type": "any"}],
            "verbs": [{"id": "type", "kind": "undoable"}],
        }],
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

/// The sealed frames one member device writes, in order, on its own copy of the workspace.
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
