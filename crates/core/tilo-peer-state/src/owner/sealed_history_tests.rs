//! A device keeps the sealed histories of its records within their bound
//! wherever it writes: alone, offline or linked, so a change is never refused
//! for how long its record's history grew.
use super::*;
use crate::owner::SealedHistoryKeys;
use crate::owner::testing::member_key;
use automerge::{ActorId, ChangeHash};
use collab_types::{ContentRetention, EncryptionMetadata};
use key_group::ContentKeys;
use std::collections::BTreeSet;
use std::sync::Arc;

/// The chat document's keys, as a member holding them compacts with.
pub(super) struct Held(pub(super) ContentKeys);

impl SealedHistoryKeys for Held {
    fn open(&self, _: WorkspaceId, write: &collab_types::SignedOp) -> Result<Vec<u8>, String> {
        open(&self.0, write)
    }

    fn seal_checkpoint(
        &self,
        _: WorkspaceId,
        app: &str,
        record: &str,
        _named: Option<&str>,
        snapshot: &[u8],
    ) -> Result<(EncryptionMetadata, Vec<u8>), String> {
        self.0
            .seal_content(
                collab_types::document_artifact_id(app, WORKSPACE, record),
                ContentRetention::of_frame(snapshot),
                snapshot,
            )
            .map_err(|error| error.to_string())
    }
}

fn open(keys: &ContentKeys, write: &collab_types::SignedOp) -> Result<Vec<u8>, String> {
    let ciphertext = collab_types::sealed_ciphertext(write).map_err(|error| error.to_string())?;
    keys.open_content(
        write.artifact,
        &write.encryption.ok_or("not sealed")?,
        &ciphertext,
    )
    .map(|bytes| bytes.to_vec())
    .map_err(|error| error.to_string())
}

/// Someone typing into the chat record: one change per key, each after the
/// last, made by `person`, the person the writing device acts as.
struct Typist(AutoCommit, [u8; 32]);

impl Typist {
    fn over(base: &[u8], actor: u8, person: [u8; 32]) -> Self {
        let mut document = AutoCommit::load(base).unwrap();
        document.set_actor(ActorId::from([actor; 16]));
        Self(document, person)
    }

    fn change(&mut self, key: &str) -> Vec<u8> {
        self.put(key, key)
    }

    fn put(&mut self, key: &str, value: &str) -> Vec<u8> {
        let before: Vec<ChangeHash> = self.0.get_heads();
        self.0.put(ROOT, key, value).unwrap();
        self.0.commit_edit("fixture", "topic", &self.1);
        self.0.save_after(&before)
    }
}

fn base(owner: &DeviceWorkspaces, workspace: WorkspaceId) -> Vec<u8> {
    owner
        .with_current(workspace, |view| {
            view.peer()
                .document(APP, "")
                .ok_or_else(|| "no chat".into())
        })
        .unwrap()
}

/// Write `changes` sealed under `keys` as this device does: drafted, sealed and
/// signed in one turn, and compacted when the history is due.
async fn write(
    owner: &DeviceWorkspaces,
    workspace: WorkspaceId,
    keys: &ContentKeys,
    changes: Vec<u8>,
    now: SystemTime,
) -> Result<(), WriteRefusal> {
    owner
        .write_local(
            workspace,
            member_key().verifying_key().to_bytes(),
            Arc::new(member_key()) as Arc<dyn collab_types::signer::DeviceSigner>,
            crate::owner::LocalWrite {
                app: APP,
                document: "",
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
        .await
        .map(drop)
}

fn history(peer: &crate::StatePeer, keys: &ContentKeys) -> Vec<(u64, bool)> {
    let opened = peer
        .publication()
        .opened_history(APP, "", &mut |write| open(keys, write))
        .unwrap();
    opened
        .writes
        .iter()
        .map(|write| (write.seq, write.mutation.is_ok()))
        .collect()
}

fn typed(document: &AutoCommit) -> BTreeSet<String> {
    document
        .keys(ROOT)
        .filter(|key| key.starts_with('k') || key.starts_with('b'))
        .collect()
}

fn keys_typed(prefix: char, count: usize) -> impl Iterator<Item = String> {
    (0..count).map(move |key| format!("{prefix}{key}"))
}

/// Changes a device alone writes: past this crate's bound of sealed writes per
/// record.
const ALONE: usize = 300;

#[tokio::test]
async fn a_device_alone_takes_every_change_to_one_sealed_record_past_its_bound() {
    let joined = enrolled();
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let (_, keys) = rotated_channel();
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    let invoker = owner
        .with_current(workspace, |view| {
            Ok(crate::owner::testing::person_of(
                view.peer(),
                member_key().verifying_key().to_bytes(),
            ))
        })
        .unwrap();
    let mut typist = Typist::over(&base(owner, workspace), 1, invoker);
    for key in keys_typed('k', ALONE) {
        let changes = typist.change(&key);
        write(owner, workspace, &keys, changes, now)
            .await
            .unwrap_or_else(|refusal| panic!("{key} is taken: {refusal}"));
    }
    let held = owner
        .with_current(workspace, |view| Ok(history(view.peer(), &keys)))
        .unwrap();
    assert!(
        held.len() < 256,
        "the history stays within its bound: {}",
        held.len()
    );
    let kinds: Vec<collab_types::OpKind> = owner
        .frames(workspace)
        .iter()
        .filter_map(|frame| match NeighbourMsg::decode(frame) {
            Ok(NeighbourMsg::AppDocument { envelope, .. }) => Some(envelope.kind),
            _ => None,
        })
        .collect();
    assert!(
        kinds.contains(&collab_types::OpKind::Compaction),
        "the device compacted its own history: {kinds:?}"
    );
    let path = joined.path.clone();
    drop(joined.owner);
    let reopened = open_file(&path).unwrap();
    let document = reopened
        .with_current(workspace, |view| {
            let mut opener = |write: &collab_types::SignedOp| open(&keys, write);
            let record = view
                .peer()
                .publication()
                .opened_document(APP, "", &mut opener)
                .unwrap()
                .expect("the chat is held");
            assert!(record.unmerged.is_empty(), "every write merges");
            Ok(AutoCommit::load(&record.document).unwrap())
        })
        .unwrap();
    assert_eq!(
        typed(&document),
        keys_typed('k', ALONE).collect(),
        "every change reads after a restart"
    );
}

/// A write costs the device that makes it the same with a long sealed history behind it as with
/// a short one: the writes a compaction keeps as its originals are encoded once as they join,
/// never the whole run again, and the journal's delta of them costs what was added. Measured in
/// CPU time, not wall time. The last write is still there after a restart. Built optimised, as a
/// device runs: `t test client-write-cost`.
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
#[ignore = "measured in an optimised build, by the client-write-cost check"]
async fn a_clients_write_costs_the_same_at_a_long_history_as_at_a_short() {
    let joined = enrolled();
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let (_, keys) = rotated_channel();
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    let invoker = owner
        .with_current(workspace, |view| {
            Ok(crate::owner::testing::person_of(
                view.peer(),
                member_key().verifying_key().to_bytes(),
            ))
        })
        .unwrap();
    let mut typist = Typist::over(&base(owner, workspace), 1, invoker);
    let mut costs = Vec::new();
    for key in keys_typed('k', 800) {
        let changes = typist.change(&key);
        let started = tilo_test_env::thread_cpu_time();
        write(owner, workspace, &keys, changes, now)
            .await
            .unwrap_or_else(|refusal| panic!("{key} is taken: {refusal}"));
        costs.push(tilo_test_env::thread_cpu_time().saturating_sub(started));
    }
    let start = median(&costs[..150]);
    let end = median(&costs[650..]);
    // The last write is kept: a device that reports it written keeps it across a restart.
    let path = joined.path.clone();
    drop(joined.owner);
    let reopened = open_file(&path).unwrap();
    let document = reopened
        .with_current(workspace, |view| {
            let mut opener = |write: &collab_types::SignedOp| open(&keys, write);
            let record = view
                .peer()
                .publication()
                .opened_document(APP, "", &mut opener)
                .unwrap()
                .expect("the chat is held");
            Ok(AutoCommit::load(&record.document).unwrap())
        })
        .unwrap();
    assert!(
        typed(&document).contains("k799"),
        "the last write survives a restart"
    );
    eprintln!("a client's write: median {start:?} at 150 writes, {end:?} at 800");
    // A ratio, never a bound in seconds: the half again allows a busy node's cache state and the
    // one fold between the windows, where a write that re-encodes the history costs several
    // times the short one.
    let bound = start.saturating_mul(3) / 2;
    assert!(
        end <= bound,
        "a write at 800 costs what one at 150 does: median {end:?} against {start:?}, bound {bound:?}"
    );
}

/// The median of `costs`.
fn median(costs: &[std::time::Duration]) -> std::time::Duration {
    let mut costs = costs.to_vec();
    costs.sort_unstable();
    costs[costs.len() / 2]
}

/// A device given no keys to compact with does not rewrite a full history: its
/// writes wait, and say so; given the keys, its history is compacted and the
/// write past its bound lands and reads after a restart.
#[tokio::test]
async fn without_compaction_keys_a_full_sealed_history_waits() {
    let joined = enrolled();
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let (_, keys) = rotated_channel();
    let invoker = owner
        .with_current(workspace, |view| {
            Ok(crate::owner::testing::person_of(
                view.peer(),
                member_key().verifying_key().to_bytes(),
            ))
        })
        .unwrap();
    let mut typist = Typist::over(&base(owner, workspace), 1, invoker);
    let mut refused = None;
    for key in keys_typed('k', 300) {
        let changes = typist.change(&key);
        match write(owner, workspace, &keys, changes.clone(), now).await {
            Ok(()) => {}
            Err(WriteRefusal::HistoryFull { .. }) => {
                refused = Some((key, changes));
                break;
            }
            Err(error) => panic!("{key}: {error}"),
        }
    }
    let (refused_key, refused_changes) =
        refused.expect("a device that cannot compact waits for its key holder");
    // The keys are here now: the history is compacted and the write it held back lands.
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    write(owner, workspace, &keys, refused_changes, now)
        .await
        .expect("a write past the bound lands once its history compacts");
    write(owner, workspace, &keys, typist.change("k-after"), now)
        .await
        .expect("the device goes on writing after the compaction");
    let path = joined.path.clone();
    let held = owner
        .with_current(workspace, |view| Ok(history(view.peer(), &keys)))
        .unwrap();
    assert!(
        held.len() < 256,
        "the history is compacted within its bound: {}",
        held.len()
    );
    drop(joined.owner);
    let reopened = open_file(&path).unwrap();
    let document = reopened
        .with_current(workspace, |view| {
            let mut opener = |write: &collab_types::SignedOp| open(&keys, write);
            let record = view
                .peer()
                .publication()
                .opened_document(APP, "", &mut opener)
                .unwrap()
                .expect("the chat is held");
            Ok(AutoCommit::load(&record.document).unwrap())
        })
        .unwrap();
    let typed_keys = typed(&document);
    assert!(typed_keys.contains(&refused_key), "the held write landed");
    assert!(typed_keys.contains("k-after"), "the next one landed");
}

/// The frame a write is kept as carries the record's signed write, sealed.
#[tokio::test]
async fn a_write_is_kept_as_the_frame_a_link_carries() {
    let joined = enrolled();
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let (_, keys) = rotated_channel();
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    let invoker = owner
        .with_current(workspace, |view| {
            Ok(crate::owner::testing::person_of(
                view.peer(),
                member_key().verifying_key().to_bytes(),
            ))
        })
        .unwrap();
    let mut typist = Typist::over(&base(owner, workspace), 1, invoker);
    let changes = typist.change("k0");
    write(owner, workspace, &keys, changes.clone(), now)
        .await
        .unwrap();
    let frames = owner.frames(workspace);
    assert_eq!(frames.len(), 1);
    let NeighbourMsg::AppDocument { envelope, .. } = NeighbourMsg::decode(&frames[0]).unwrap()
    else {
        panic!("a write is a document write")
    };
    assert!(envelope.encryption.is_some(), "the frame is sealed");
    let frame = collab_types::DocumentMutation::Incremental(changes)
        .encode()
        .unwrap();
    assert_eq!(open(&keys, &envelope).unwrap(), frame);
}

/// `forged`, changes of the chat record, sealed under `keys` and signed by `signer` in an envelope
/// whose claims are the ones a device without the key decides it by: what a device that skips its
/// own check of a change it makes for a caller sends. Every envelope check passes on it.
fn sealed_forgery(
    host: &crate::StatePeer,
    keys: &ContentKeys,
    (signer, person): (&ed25519_dalek::SigningKey, [u8; 32]),
    (record, forged): (&str, Vec<u8>),
    now: SystemTime,
) -> NeighbourMsg {
    use collab_types::DocumentMutation;
    let author = signer.verifying_key().to_bytes();
    let mut seal = |plaintext: &[u8]| {
        keys.seal_content(
            collab_types::document_artifact_id(APP, WORKSPACE, record),
            ContentRetention::Delta,
            plaintext,
        )
        .map_err(|error| error.to_string())
    };
    // An envelope as the signer drafts one, for a change the workspace takes...
    let mut honest = Typist::over(&base_of(host), 3, person);
    let frame = DocumentMutation::Incremental(honest.change("honest"))
        .encode()
        .unwrap();
    let mut op = host
        .draft_write((APP, record), None, &frame, Some(&mut seal), author, 0, now)
        .unwrap();
    // ...carrying the forged changes, claimed as they say themselves.
    let forged = DocumentMutation::Incremental(forged);
    let (metadata, sealed) = seal(&forged.encode().unwrap()).unwrap();
    op.payload = sealed;
    op.encryption = Some(metadata);
    op.claims = host.sealed_claims((APP, record), &forged);
    collab_types::sign_op(&mut op, signer).unwrap();
    NeighbourMsg::AppDocument {
        peer: crate::peer_handle(&author),
        app_id: APP.into(),
        cluster_id: WORKSPACE.into(),
        document_id: record.to_owned(),
        readers: None,
        envelope: Box::new(op),
    }
}

fn base_of(peer: &crate::StatePeer) -> Vec<u8> {
    peer.document(APP, "").expect("the chat is here")
}

/// A device holding a sealed record's keys opens a change it receives and decides its contents by
/// the check every reader of the record runs. It keeps the change, as every device without the
/// keys does, and keeps its verdict: the change's author is told, and the record reads without
/// the change. No device's admission decides the record's history for the others: the server
/// holding the workspace keeps it as every member's device does.
#[tokio::test]
async fn a_device_with_the_keys_decides_a_sealed_change_it_receives_by_what_it_opens_to() {
    let (fixture, host, writer_key) = crate::owner::testing::hosted_fixture_at(tilo_clock::wall());
    let joined = enrolled_with(fixture);
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let writer = writer_key.verifying_key().to_bytes();
    let (_, keys) = rotated_channel();
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    // The writing device writes for its own person, as though that person had asked on it,
    // and keeps no invocation it signed: a device without the key takes the claim as it is.
    let person = host
        .certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == writer)
        .expect("the writing device's certificate")
        .user_public_key;
    let forged = super::refused_change::forged_for_caller(&base_of(&host), person, writer);
    let forged_change = collab_admission::parse_changes(&forged).unwrap()[0]
        .hash()
        .0;
    let message = sealed_forgery(&host, &keys, (&writer_key, person), ("", forged), now);
    let envelope = match &message {
        NeighbourMsg::AppDocument { envelope, .. } => (**envelope).clone(),
        other => panic!("the forgery is a document write, not {other:?}"),
    };

    // Kept, and its verdict kept beside it.
    let heard = owner.receive(
        workspace,
        TransportOrigin::ServerDelta(writer),
        message.clone(),
        now,
    );
    assert!(heard.is_ok(), "a device keeps the change: {heard:?}");
    owner
        .keep_verdicts(workspace, &[(&message, &heard)], &member_key(), now)
        .await
        .unwrap();
    let verdicts = owner.write_refusals(workspace);
    assert_eq!(verdicts.len(), 1, "{verdicts:?}");
    assert_eq!(
        verdicts[0].author, writer,
        "the verdict is about the change"
    );
    assert_eq!(
        verdicts[0].by,
        member_key().verifying_key().to_bytes(),
        "the verdict is this device's own"
    );
    assert!(verdicts[0].changes.contains(&forged_change));
    let (kept, read) = owner
        .with_current(workspace, |view| {
            let peer = view.peer();
            let read = peer
                .publication()
                .opened_document(APP, "", &mut |write| open(&keys, write))
                .unwrap()
                .expect("the chat is here");
            Ok((peer.publication().holds_sealed(APP, "", &envelope), read))
        })
        .unwrap();
    assert!(kept, "the sealed write is kept");
    assert!(
        matches!(
            read.unmerged.as_slice(),
            [crate::UnmergedWrite { author, reason: crate::UnmergedReason::Refused { .. }, .. }]
                if *author == writer
        ),
        "the record reads without the refused change, and names it: {:?}",
        read.unmerged
    );
    assert_ne!(
        AutoCommit::load(&read.document)
            .unwrap()
            .get(ROOT, "topic")
            .unwrap()
            .and_then(|(value, _)| value.as_str().map(str::to_owned)),
        Some("forged".to_owned()),
        "nothing of the refused change reads"
    );
}

/// A device linked to the writer of a sealed change it refuses sends its verdict on that link as
/// it keeps it: the writer's copy reads the verdict with nothing else of the workspace changed
/// after it to carry it there.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_kept_on_a_linked_devices_write_reaches_that_device_with_nothing_after_it() {
    use crate::direct::{DirectSync, Replica};

    let (fixture, host, writer_key) = crate::owner::testing::hosted_fixture_at(tilo_clock::wall());
    let joined = enrolled_with(fixture);
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let writer = writer_key.verifying_key().to_bytes();
    let (_, keys) = rotated_channel();
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    let person = host
        .certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == writer)
        .expect("the writing device's certificate")
        .user_public_key;
    let forged = super::refused_change::forged_for_caller(&base_of(&host), person, writer);
    let message = sealed_forgery(&host, &keys, (&writer_key, person), ("", forged), now);

    let device = DirectSync::over(owner.replica(workspace).unwrap(), member_key())
        .owning(owner.clone(), workspace)
        .unwrap();
    let writers = DirectSync::over(Replica::new(host), writer_key.clone());
    let mut caught_up = device.caught_up();
    let paired = tokio::spawn(DirectSync::pairing(&device, &writers).sync());
    tilo_test_env::within("the two devices to link", async {
        caught_up.wait_for(|up| *up).await.unwrap();
    })
    .await;

    device.admit_one(writer, message).await;
    let by = member_key().verifying_key().to_bytes();
    assert!(
        owner
            .write_refusals(workspace)
            .iter()
            .any(|refusal| refusal.by == by && refusal.author == writer),
        "the device keeps its verdict on the change"
    );
    tilo_test_env::within("the writer's copy to read the device's verdict", async {
        loop {
            let read = writers.read(|peer| {
                peer.workspace()
                    .write_refusals()
                    .iter()
                    .any(|refusal| refusal.by == by && refusal.author == writer)
            });
            if read {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    paired.abort();
}

/// A device that kept a linked device's sealed change before it could open it, and refuses it once
/// its keys arrive, sends that verdict on the link as it keeps it: the writer's copy reads it with
/// nothing else of the workspace changed after it to carry it there.
#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_kept_once_the_keys_arrive_reaches_the_writer_with_nothing_after_it() {
    use crate::direct::{DirectSync, Replica};

    let (fixture, host, writer_key) = crate::owner::testing::hosted_fixture_at(tilo_clock::wall());
    let joined = enrolled_with(fixture);
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let writer = writer_key.verifying_key().to_bytes();
    let (_, keys) = rotated_channel();
    let person = host
        .certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == writer)
        .expect("the writing device's certificate")
        .user_public_key;
    let forged = super::refused_change::forged_for_caller(&base_of(&host), person, writer);
    let message = sealed_forgery(&host, &keys, (&writer_key, person), ("", forged), now);

    let device = DirectSync::over(owner.replica(workspace).unwrap(), member_key())
        .owning(owner.clone(), workspace)
        .unwrap();
    let writers = DirectSync::over(Replica::new(host), writer_key.clone());
    let mut caught_up = device.caught_up();
    let paired = tokio::spawn(DirectSync::pairing(&device, &writers).sync());
    tilo_test_env::within("the two devices to link", async {
        caught_up.wait_for(|up| *up).await.unwrap();
    })
    .await;

    // Without the record's keys the device keeps the change and says nothing of it.
    device.admit_one(writer, message).await;
    let by = member_key().verifying_key().to_bytes();
    let verdict = |refusals: &[neighbour_wire::WriteRefusal]| {
        refusals
            .iter()
            .any(|refusal| refusal.by == by && refusal.author == writer)
    };
    assert!(
        !verdict(&owner.write_refusals(workspace)),
        "a change the device cannot open has no verdict yet"
    );
    // Its keys arrive: the change it opens now is refused.
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    device
        .keep_opened_verdicts(now)
        .await
        .expect("the device keeps its verdicts on what it opens");
    assert!(
        verdict(&owner.write_refusals(workspace)),
        "the device keeps its verdict on the change"
    );
    tilo_test_env::within("the writer's copy to read the device's verdict", async {
        loop {
            if writers.read(|peer| verdict(&peer.workspace().write_refusals())) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    paired.abort();
}

/// On a store's document a device keeps a verdict per refused write. One that only waits, filed
/// on a write before the device could open it, gives way to the verdict for good the device
/// files once it opens the write and its rules refuse it: its author is told what is missing. On
/// any other document, where the device keeps one verdict per author, one that waits on a later
/// write gives way to it too.
#[tokio::test]
async fn a_verdict_for_good_on_an_opened_write_replaces_one_that_waited() {
    for (record, later) in [("*/note~1", 0), ("", 1)] {
        a_verdict_for_good_on_an_opened_write_replaces_one_that_waited_on(record, later).await;
    }
}

async fn a_verdict_for_good_on_an_opened_write_replaces_one_that_waited_on(
    record: &str,
    later: u64,
) {
    use neighbour_wire::RefusalReason;
    let (fixture, mut host, writer_key) =
        crate::owner::testing::hosted_fixture_at(tilo_clock::wall());
    let joined = enrolled_with(fixture);
    let (owner, workspace, now) = (&joined.owner, joined.workspace, joined.now);
    let writer = writer_key.verifying_key().to_bytes();
    let (_, keys) = rotated_channel();
    let person = host
        .certificates()
        .into_iter()
        .find(|cert| cert.device_public_key == writer)
        .expect("the writing device's certificate")
        .user_public_key;
    // The writer founds a store's document with the chat's content (the chat, the other
    // document, is here already), and then writes a change into it for a caller who never
    // signed.
    let mut seal = |plaintext: &[u8]| {
        let artifact = collab_types::document_artifact_id(APP, WORKSPACE, record);
        keys.seal_content(artifact, ContentRetention::of_frame(plaintext), plaintext)
            .map_err(|error| error.to_string())
    };
    let base = base_of(&host);
    let founding = (!record.is_empty()).then(|| {
        (host.publication_mut())
            .publish_sealed_checkpoint(APP, record, base.clone(), &mut seal, &writer_key, now)
            .expect("the writer founds the document")
    });
    let forged = super::refused_change::forged_for_caller(&base, person, writer);
    let message = sealed_forgery(&host, &keys, (&writer_key, person), (record, forged), now);
    let origin = TransportOrigin::ServerDelta(writer);
    for message in founding.into_iter().chain([message.clone()]) {
        let heard = owner.receive(workspace, origin, message, now);
        assert!(heard.is_ok(), "the device keeps the write: {heard:?}");
    }
    // Before the device can open the write, it refuses it, or the writer's next one, for what
    // it waits for.
    let mut waiting = message.clone();
    if let NeighbourMsg::AppDocument { envelope, .. } = &mut waiting {
        envelope.seq = envelope.seq.saturating_add(later);
    }
    let waits: Result<crate::AdmissionReport, _> = Err(crate::AdmissionError::rejected(
        RefusalReason::MissingDependency,
        "the surface it names is not here yet",
    ));
    (owner.keep_verdicts(workspace, &[(&waiting, &waits)], &member_key(), now))
        .await
        .unwrap();
    let by = member_key().verifying_key().to_bytes();
    let reasons = || {
        (owner.write_refusals(workspace).into_iter())
            .filter(|refusal| refusal.by == by && refusal.author == writer)
            .map(|refusal| refusal.reason)
            .collect::<Vec<_>>()
    };
    assert_eq!(reasons(), [RefusalReason::MissingDependency]);
    owner.keep_sealed_histories(Arc::new(Held(keys.clone())));
    (owner.keep_opened_verdicts(workspace, &member_key(), now))
        .await
        .unwrap();
    let reasons = reasons();
    assert!(
        matches!(reasons.as_slice(), [reason] if reason.permanent()),
        "the verdict for good stands in its place: {reasons:?}"
    );
}
