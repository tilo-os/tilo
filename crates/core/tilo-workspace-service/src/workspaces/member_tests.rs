//! Member copies: entering a workspace another device serves, what the
//! workspace's member list does to the copy, and how it is kept across a
//! restart.
#![allow(
    clippy::large_futures,
    clippy::significant_drop_tightening,
    reason = "a fixture failing is its test failing, and each test keeps the serving device to the end"
)]

use std::sync::Arc;

use super::super::PreAdmitRequest;
use super::super::WorkspaceContent;
use super::super::fixtures::{
    TestHost, commit_member_change, declare_naming_kind, device_cert, group_keys, hosting_device,
    invited, laptop, member_service, names_content, runs_app, shared, signed_pre_admission,
    test_host, test_host_holding, write_store,
};
use super::MemberDevice;
use ed25519_dalek::SigningKey;
use neighbour_wire::NeighbourMsg;
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCapabilities;

/// A device that joins names its person as they asked, among the workspace's people: the serving
/// device that let it in writes the name, its member list shows it, and the joiner's lists them.
#[tokio::test]
async fn a_device_that_joins_names_its_person_in_the_workspace() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Named", 12).await;
    let person = hex::encode(device.1.user_public_key);
    let member = member_service(member_state.path(), device).await;
    member
        .workspaces()
        .join_member_as(&invitation, Some("Ada Lovelace"))
        .await
        .expect("the invitation is redeemed");
    let named = serving
        .workspaces()
        .members(&created.workspace)
        .await
        .unwrap()
        .iter()
        .any(|member| member["name"] == "Ada Lovelace");
    assert!(named, "the serving device names the person who joined");
    let offer = super::super::OwnWorkspaceOffer::free("tilo.test");
    member.workspaces().offer_own_workspaces(offer).unwrap();
    let mine = member
        .workspaces()
        .members(&created.workspace)
        .await
        .unwrap();
    assert!(
        mine.iter()
            .any(|row| row["actor"]["member"]["person"] == person),
        "{mine:?}"
    );
}

#[tokio::test]
async fn a_device_joins_a_workspace_its_invitation_names_and_holds_its_governance() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (_serving, device, created, invitation) = shared(serving_state.path(), "Shared", 11).await;
    let person = device.1.user_public_key;
    let member = member_service(member_state.path(), device).await;
    let entered = member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    assert_eq!(entered.to_string(), created.workspace);
    assert!(
        member
            .workspaces()
            .is_member(&created.workspace)
            .await
            .unwrap()
    );
    let state = member
        .workspaces()
        .state(&created.workspace)
        .await
        .expect("the member copy is held");
    assert_eq!(
        state.governance().workspace_name().as_deref(),
        Some("Shared")
    );
    // The surface this device's runtime reads its member copies by.
    let held = member.workspaces();
    assert!(held.member_ids().await.contains(&entered));
    let (name, copy) = held
        .member_copy(entered)
        .await
        .expect("the member copy is listed");
    assert_eq!(name, "Shared");
    assert_eq!(
        copy.governance().workspace_name().as_deref(),
        Some("Shared")
    );
    assert_eq!(held.member_actor(entered).await, Some(hex::encode(person)));
}

#[tokio::test]
async fn an_invitation_for_another_person_is_never_redeemed_here() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, _) = shared(serving_state.path(), "Elsewhere", 12).await;
    // The serving device invites somebody else, and this device presents that
    // invitation.
    let serving_cert = serving.host().device_cert().clone();
    let stranger = device_cert(
        &SigningKey::from_bytes(&[9; 32]),
        "phone",
        DeviceCapabilities::member(),
    );
    let issued = serving
        .workspaces()
        .pre_admit(
            &serving_cert,
            PreAdmitRequest {
                request_id: [13; 32],
                grant: signed_pre_admission(&created.workspace, b"stranger"),
                recipient_user_public_key: Some(stranger.1.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .expect("the serving device issues an invitation");
    let invitation = tilo_workspace_join::encode_invitation_text(&issued.signed_invitation);
    let member = member_service(member_state.path(), device).await;
    assert!(
        member.workspaces().join_member(&invitation).await.is_err(),
        "an invitation for another person is refused"
    );
    assert!(
        !member
            .workspaces()
            .is_member(&created.workspace)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_member_copy_reads_the_governance_the_serving_device_publishes() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Before", 14).await;
    let member = member_service(member_state.path(), device).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    serving
        .workspaces()
        .rename(&created.workspace, "After")
        .await
        .expect("the serving device renames its workspace");
    let workspaces = member.workspaces().clone();
    let workspace = created.workspace.clone();
    tilo_test_env::within("the member reads the workspace's new name", async move {
        loop {
            let renamed = workspaces.state(&workspace).await.is_some_and(|state| {
                state.governance().workspace_name().as_deref() == Some("After")
            });
            if renamed {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
}

/// A group's commit the serving device publishes reaches the member copy while something holds
/// the copy: the commit that lets this device into the group never waits behind whatever holds
/// it, which may itself be waiting for the keys the commit brings.
#[tokio::test]
async fn a_copy_takes_its_group_frames_while_it_is_held() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Held", 41).await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let workspace = created.workspace.clone();
    let state = copies
        .workspace(&workspace)
        .await
        .expect("the member holds its copy");
    let held = state.lock().await;
    let mut moved = copies.governance_changes();
    // Signed by a device of the group other than the member, which is sent what others sign.
    let signer = SigningKey::from_bytes(&[42; 32]);
    let frame = collab_types::MlsGovernanceFrame::signed(
        collab_types::WorkspaceId::parse(&workspace).expect("a workspace id"),
        [0; 32],
        1,
        collab_types::MlsGovernanceAction::Genesis,
        &signer,
    )
    .expect("a governance frame is signed");
    serving
        .workspaces()
        .publish_governance(
            &workspace,
            vec![NeighbourMsg::MlsGovernance {
                workspace: workspace.clone(),
                frame: Box::new(frame),
                delivery: 0,
            }],
        )
        .await
        .expect("the serving device publishes the commit");
    let told = workspace.clone();
    tilo_test_env::within("the held copy takes the group's commit", async move {
        loop {
            match moved.recv().await {
                Ok(moved) if moved == told => return,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    panic!("the member's workspaces stopped")
                }
            }
        }
    })
    .await;
    drop(held);
}

/// A governance frame the device serving a workspace sends its member copy is that copy's
/// governance moving: its followers are told, so the reading every surface draws from — the
/// member list, whose each device is, what its calls allow — is read again rather than standing
/// as it did when the copy was taken in.
#[tokio::test]
async fn a_device_keeping_a_workspace_tells_its_followers_when_its_members_move() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (_serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Told later", 33).await;
    let member = member_service(member_state.path(), (key.clone(), cert.clone())).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let workspace = created.workspace.clone();
    let workspaces = member.workspaces().clone();
    let mut moved = workspaces.governance_changes();
    let frame = collab_types::MlsGovernanceFrame::signed(
        collab_types::WorkspaceId::parse(&workspace).expect("a workspace id"),
        [0; 32],
        1,
        collab_types::MlsGovernanceAction::Genesis,
        &key,
    )
    .expect("a governance frame is signed");
    let message = NeighbourMsg::MlsGovernance {
        workspace: workspace.clone(),
        frame: Box::new(frame),
        delivery: 0,
    };
    let body = postcard::to_allocvec(&message).expect("a governance frame encodes");
    workspaces
        .keep_member_write(
            &workspace,
            key.verifying_key().to_bytes(),
            &message,
            &body,
            false,
            false,
        )
        .await
        .expect("the member copy keeps the governance frame");
    // Its followers are told the workspace moved, so the reading is read again.
    let told = workspace.clone();
    tilo_test_env::within("the member's followers are told", async move {
        loop {
            match moved.recv().await {
                Ok(moved) if moved == told => return,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    panic!("the member's workspaces stopped")
                }
            }
        }
    })
    .await;
    // What the reading is made of names this device in the call gate: the part every surface
    // draws a member's face from reads the copy's governance as it now stands.
    let state = workspaces
        .workspace(&workspace)
        .await
        .expect("the member holds its copy");
    let peer = state.lock().await.peer().clone();
    let (_, persons) = peer
        .governance()
        .call_gate(tilo_clock::wall())
        .expect("the copy reads its governance");
    assert!(
        persons.contains_key(&cert.device_public_key),
        "the call gate names the member copy's device: {persons:?}"
    );
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one member copy, the answer it gives its host and the push it keeps"
)]
async fn a_device_holding_a_workspace_answers_content_as_the_device_it_joined_as() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Content", 21).await;
    // The workspace's records name the picture, as an app's typed write leaves it: what decides
    // who reads it by its address, on every copy of the workspace.
    let picture = b"a picture the member keeps".to_vec();
    let kind = declare_naming_kind(serving.workspaces(), "test.content");
    let writer = hex::encode(serving.workspaces().device_cert().user_public_key);
    write_store(
        serving.workspaces(),
        &created.workspace,
        "test.content",
        names_content(
            &kind,
            "picture",
            "blob",
            blake3::hash(&picture).to_hex().as_str(),
            collab_types::EVERY_MEMBER,
            &writer,
        ),
    )
    .await
    .expect("the record names the picture");

    // The member's own service as production opens a device's: it signs as the device, whose
    // key its endpoint is bound with and whose link its member copy answers on.
    let member = test_host_holding(member_state.path(), &key, &cert, group_keys()).await;
    // The member's service declares the app its workspace's records name content in, as running
    // the app does: a kind no app here declares names nothing anyone reads.
    declare_naming_kind(member.workspaces(), "test.content");
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key.clone()),
        }));
    assert_eq!(
        member.workspaces().device_cert().device_public_key,
        cert.device_public_key,
        "the service signs as the one device it is"
    );
    let member_keeps = Kept(picture);
    member
        .workspaces()
        .serve_content(Arc::new(member_keeps.clone()));

    let workspace = created.workspace.clone();
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;

    // The serving device asks for the picture, naming itself as every ask does.
    let serving_device = serving.workspaces().device_cert().device_public_key;
    let ask = postcard::to_allocvec(&NeighbourMsg::DocumentContentWants {
        requester: tilo_peer_state::peer_handle(&serving_device),
        cluster_id: workspace.clone(),
        wants: vec![neighbour_wire::content::Wanted {
            app_id: "so.tilo.photos".to_owned(),
            hash: member_keeps.address(),
            have: Vec::new(),
        }],
    })
    .unwrap();
    // What the member answers names the device its link proved: the one key it signs its
    // records and answers its content with.
    let answered = copies.content_answer(&workspace, &serving_device, &ask);
    assert!(!answered.is_empty(), "the member answers what it keeps");
    for frame in answered {
        let NeighbourMsg::DocumentContentPieces {
            responder, pieces, ..
        } = postcard::from_bytes(&frame).unwrap()
        else {
            panic!("the member answers with pieces of what it keeps");
        };
        assert!(!pieces.is_empty(), "an answer carries the pieces");
        assert_eq!(
            responder,
            tilo_peer_state::peer_handle(&cert.device_public_key),
            "the answer is addressed from the device key"
        );
    }
    // What the member pushes to the serving device names the same device, and goes until the
    // serving device says it keeps it.
    let (pushed, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(Heard(pushed));
    serving.workspaces().keep_content(&keeper);
    copies.push_content(&workspace, "so.tilo.photos", &member_keeps.address());
    assert_eq!(
        copies.content_going(&workspace),
        1,
        "the picture is on the member alone until the serving device keeps it"
    );
    let (from, responder) =
        tilo_test_env::within("the member's push reaches the serving device", heard.recv())
            .await
            .expect("the keeper hears the push");
    assert_eq!(
        (from, responder),
        (
            cert.device_public_key,
            tilo_peer_state::peer_handle(&cert.device_public_key)
        ),
        "the push names the device key the member signs its link as, not its service's"
    );
    serving
        .workspaces()
        .tell_members(
            workspace_id,
            NeighbourMsg::DocumentContentKept {
                responder: tilo_peer_state::peer_handle(&serving_device),
                requester: responder,
                app_id: "so.tilo.photos".to_owned(),
                cluster_id: workspace.clone(),
                hash: member_keeps.address(),
            },
        )
        .await
        .expect("the serving device says it keeps the picture");
    assert_eq!(
        copies
            .content_delivered(&workspace, std::time::Duration::from_secs(10))
            .await,
        0,
        "the member's push goes no more once the serving device keeps it"
    );

    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// An app's own code a member pushes reaches its host while the member's content store never
/// answers: the code is read from its own path, never from behind a store that waits.
#[tokio::test(flavor = "multi_thread")]
async fn an_apps_code_is_pushed_while_the_members_content_store_never_answers() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Code", 23).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let (answers, never) = std::sync::mpsc::channel::<()>();
    copies.serve_content(Arc::new(NeverAnswers(std::sync::Mutex::new(never))));
    let code = copies
        .keep_app_file(
            &workspace,
            b"the package file of an app the member installed",
        )
        .expect("the member keeps the app's package file");

    let (pushed, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(Heard(pushed));
    serving.workspaces().keep_content(&keeper);
    copies.push_content(&workspace, "test.code", &code);
    tilo_test_env::within(
        "the app's code reaches the host while the member's content store never answers",
        heard.recv(),
    )
    .await
    .expect("the host hears the push");

    drop(answers);
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// What a member pushes while its last push is reading joins that push between reads, with no
/// window to wait out: a copy of many small files fills the frames of the push it was written
/// into whenever each file came. Nothing decides it on a clock: the files go because the push
/// found them queued when it looked.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_pushed_while_a_push_is_read_shares_its_frames() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Frames", 24).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let files: Vec<Kept> = (0..12_u8).map(|n| Kept(vec![n; 4096])).collect();
    let (opens, gate) = std::sync::mpsc::channel::<()>();
    copies.serve_content(Arc::new(Gated {
        first: files[0].address(),
        gate: std::sync::Mutex::new(gate),
        files: files.clone(),
    }));
    let (pushed, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(Pieces(pushed));
    serving.workspaces().keep_content(&keeper);

    // The first file's push is read while the rest are written, one push each: they join it.
    for file in &files {
        copies.push_content(&workspace, "so.tilo.files", &file.address());
    }
    opens.send(()).expect("the first read waits for the gate");
    let mut frames = Vec::new();
    while frames.iter().sum::<usize>() < files.len() {
        frames.push(
            tilo_test_env::within("the member's pushes reach the serving device", heard.recv())
                .await
                .expect("the keeper hears each frame"),
        );
    }
    assert_eq!(
        frames,
        [files.len()],
        "twelve small files, the first read while the others were pushed, go as one frame of the \
         push that read them"
    );

    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A push that reads past the link's window hands the rest on: every piece of it reaches the
/// serving device exactly once, and every content is read from the member's store exactly once.
/// The bytes the push read ahead and did not use are the next push's, not read again.
#[tokio::test(flavor = "multi_thread")]
async fn a_push_past_its_window_hands_the_rest_on_unread_again() {
    use neighbour_wire::content::{ANSWER_BYTES, PIECE_BYTES};
    // More bytes than a push reads before it goes ([`CONTENT_WINDOW_BYTES`]), in contents of eight
    // pieces each, five of which fill a frame: the window ends in the middle of a frame and of a
    // batch of reads ahead, whose contents past the window the next push reads with.
    const BYTES: usize = 8 * PIECE_BYTES;
    let window = tilo_peer_state::direct::CONTENT_WINDOW_BYTES;
    let first = window.div_ceil(BYTES);
    assert_ne!(
        first % 16,
        0,
        "the window ends in the middle of a batch of reads ahead"
    );
    let contents = first.saturating_add(9);
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Past", 27).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;

    let reads = Arc::new(MadeOnRead::new(contents, BYTES));
    let hashes = reads.hashes();
    copies.serve_content(Arc::clone(&reads) as Arc<dyn WorkspaceContent>);
    let (frames, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let pieces = Arc::new(EveryPiece::new(frames));
    serving
        .workspaces()
        .keep_content(&(Arc::clone(&pieces) as Arc<dyn super::super::ContentKeeper>));

    // Every content is pushed together: the window fills, and the rest wait for the push after.
    copies.push_contents(&workspace, "so.tilo.files", &hashes);
    let per_content = BYTES / PIECE_BYTES;
    let expected = contents.saturating_mul(per_content);
    // Each frame is taken as it arrives, so the loop ends on the frame that completes the pieces:
    // the keeper counts a frame before it sends it, and a count alone can end the loop a frame
    // early.
    let mut frames = Vec::new();
    let mut arrived = 0_usize;
    while arrived < expected {
        let frame =
            tilo_test_env::within("the member's pushes reach the serving device", heard.recv())
                .await
                .expect("the keeper hears each frame");
        arrived = arrived.saturating_add(frame);
        frames.push(frame);
    }
    assert_eq!(
        arrived, expected,
        "every piece of every content reaches the serving device"
    );
    // A push fills every frame it makes but its last, so the frames each push makes are fixed by
    // how many contents it read. The pushes' frames interleave on the link — the push after reads
    // its rest while the one before it is still written — so they are held as the set both make,
    // which is the split the window leaves: the first push takes the contents it takes to fill it,
    // and the rest go after.
    let full = ANSWER_BYTES / PIECE_BYTES;
    let packs = |contents: usize| {
        let pieces = contents.saturating_mul(per_content);
        let mut frames = vec![full; pieces / full];
        frames.extend(Some(pieces % full).filter(|rest| *rest > 0));
        frames
    };
    let mut packed = frames.clone();
    packed.sort_unstable();
    let mut split: Vec<usize> = (0..contents)
        .step_by(first)
        .flat_map(|start| packs((contents - start).min(first)))
        .collect();
    split.sort_unstable();
    // The pushes pack apart from one push of everything, so the assertion after can tell the
    // window's split from a push that read it all.
    assert_ne!(split, packs(contents), "pushes pack apart from one");
    assert_eq!(
        packed, split,
        "each push stops at the window and the rest goes as the pushes after it"
    );
    assert_eq!(
        pieces.received(),
        expected,
        "every piece of every content reaches the serving device once"
    );
    assert_eq!(
        pieces.repeated(),
        Vec::<(String, u64)>::new(),
        "no piece reaches the serving device twice"
    );
    assert_eq!(
        reads.counts(),
        hashes
            .iter()
            .map(|hash| (hash.clone(), 1))
            .collect::<std::collections::BTreeMap<_, _>>(),
        "each content is read from the member's store exactly once"
    );

    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A link that ends under a push lets the pushes go on: what the serving device never kept of
/// what the ended link carried is pushed again on the next link, until every piece of every
/// content reaches it.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_ends_under_a_push_has_it_go_again_on_the_next() {
    // A little more, in frames of a megabyte each, than the link's stream sends unread.
    const BYTES: usize = 1024 * 1024;
    const CONTENTS: usize = 16;
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Ends", 29).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;

    let reads = Arc::new(MadeOnRead::new(CONTENTS, BYTES));
    let hashes = reads.hashes();
    copies.serve_content(Arc::clone(&reads) as Arc<dyn WorkspaceContent>);
    // The serving device keeps nothing it is handed until the gate opens: what the ended link
    // carried goes again.
    let (frames, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let pieces = Arc::new(EveryPiece::new(frames));
    let opened = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(KeptOnceOpened {
        opened: Arc::clone(&opened),
        pieces: Arc::clone(&pieces),
    });
    serving.workspaces().keep_content(&keeper);

    copies.push_contents(&workspace, "so.tilo.files", &hashes);
    // The push has read everything and handed its frames to the link.
    tilo_test_env::within(
        "the push reads every content",
        reads.read.subscribe().wait_for(|read| *read >= CONTENTS),
    )
    .await
    .expect("the reads are counted");
    let link = copies.member_link(workspace_id).expect("the member's link");
    let host = copies
        .member_material(workspace_id)
        .expect("the member's copy")
        .hint
        .host
        .device_public_key;
    let mut up = copies.member_up(workspace_id).expect("the member's link");
    link.end_link(host, tilo_server_protocol::refusal::Refusal::Listed);
    tilo_test_env::within("the member's link ends", up.wait_for(|up| !*up))
        .await
        .expect("the link is watched");
    link.reopen_link(host);
    opened.store(true, std::sync::atomic::Ordering::Release);

    let expected = CONTENTS.saturating_mul(BYTES.div_ceil(neighbour_wire::content::PIECE_BYTES));
    while pieces.distinct() < expected {
        tilo_test_env::within(
            "what the ended link held reaches the serving device on the next",
            heard.recv(),
        )
        .await
        .expect("the keeper hears each frame");
    }

    drop(keeper);
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A keeper that keeps nothing it is handed until it is opened, and then hands each frame to
/// `pieces`.
struct KeptOnceOpened {
    opened: Arc<std::sync::atomic::AtomicBool>,
    pieces: Arc<EveryPiece>,
}

impl super::super::ContentKeeper for KeptOnceOpened {
    fn take(
        &self,
        workspace: &str,
        from: [u8; 32],
        message: NeighbourMsg,
    ) -> Result<(), Box<NeighbourMsg>> {
        if !self.opened.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(());
        }
        self.pieces.take(workspace, from, message)
    }
}

/// A piece pushed with nothing in flight goes at once: there is no window to wait out and no clock
/// decides it. Each push is heard before the next is made, so neither waited for anything but the
/// link. A push that stayed in flight after its frame would take the piece pushed after it, and
/// the two would come as one frame. How soon the lone piece goes is latency alone, which no test
/// without a clock can see: a push that went after a short fixed wait passes here too.
#[tokio::test(flavor = "multi_thread")]
async fn a_piece_pushed_with_nothing_in_flight_goes_at_once() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Alone", 26).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let first = Kept(vec![0x5a; 4096]);
    let second = Kept(vec![0xa5; 4096]);
    copies.serve_content(Arc::new(first.clone()));
    copies.serve_content(Arc::new(second.clone()));
    let (pushed, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(Pieces(pushed));
    serving.workspaces().keep_content(&keeper);

    copies.push_content(&workspace, "so.tilo.files", &first.address());
    assert_eq!(
        tilo_test_env::within("the version reaches the serving device", heard.recv())
            .await
            .expect("the keeper hears the push"),
        1,
        "a lone version goes in a frame of its own, with no window to wait out"
    );
    copies.push_content(&workspace, "so.tilo.files", &second.address());
    assert_eq!(
        tilo_test_env::within("the next version reaches the serving device", heard.recv())
            .await
            .expect("the keeper hears the push"),
        1,
        "the next lone version goes at once too, not into the first's frame"
    );

    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// Versions written one after another while a push is reading are drained into that same push
/// between reads: a folder copied in goes in a few pushes, not one for each read that happened to
/// finish before the next file was written. Nothing waits on a clock here: the versions are held
/// at the first read and handed over when it is let go, and the push takes them because it found
/// them queued when it looked.
#[cfg(feature = "files")]
#[tokio::test(flavor = "multi_thread")]
async fn versions_written_while_a_push_is_in_flight_go_out_in_a_few_pushes() {
    use crate::files::WrittenPushes;

    // Each version is one small file: its manifest and the one chunk that holds its bytes, which
    // are what its push hands to the workspace.
    const VERSIONS: u32 = 120;
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Burst", 25).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;

    let mut served = std::collections::BTreeMap::new();
    let mut manifests = std::collections::BTreeMap::new();
    let mut order = Vec::new();
    for n in 0..VERSIONS {
        let tag = n.to_le_bytes()[0];
        let bytes: Vec<u8> = (0..4096_u16).map(|at| tag ^ at.to_le_bytes()[0]).collect();
        let (manifest, _) = tilo_fs::content::build(&bytes, None);
        let version = iroh_blobs::Hash::from_bytes(manifest.id());
        served.insert(hex::encode(manifest.id()), manifest.encode());
        served.insert(hex::encode(manifest.chunks()[0].hash), bytes);
        manifests.insert(version, manifest.encode());
        order.push(version);
    }
    let (reading, read_began) = std::sync::mpsc::channel::<()>();
    let (opens, gate) = std::sync::mpsc::channel::<()>();
    copies.serve_content(Arc::new(ServedWhenOpened {
        served,
        begin: std::sync::Mutex::new(Some(reading)),
        gate: std::sync::Mutex::new(gate),
    }));
    let (pushed, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let keeper: Arc<dyn super::super::ContentKeeper> = Arc::new(Pieces(pushed));
    serving.workspaces().keep_content(&keeper);

    let manifests = Arc::new(manifests);
    let written = WrittenPushes::start(
        copies.clone(),
        workspace_id,
        Arc::new(move |version| manifests.get(&version).cloned()),
    );
    // The first version's push is held at its first read, so every later version is written while
    // it is in flight.
    written.wrote(0, order[0]);
    tokio::task::spawn_blocking(move || {
        read_began.recv_timeout(std::time::Duration::from_secs(30))
    })
    .await
    .unwrap()
    .expect("the first version is read to push");
    for (file, version) in order.iter().enumerate().skip(1) {
        written.wrote(file as u64, *version);
    }
    // Every version written waits in the pushes: each is its manifest and the chunk it names, and
    // the folder has handed every one over.
    let waiting = usize::try_from(VERSIONS)
        .unwrap_or(usize::MAX)
        .saturating_mul(2);
    while copies.going_counts(&workspace) != (waiting, 0) {
        let moved = copies.content_moved();
        if copies.going_counts(&workspace) == (waiting, 0) {
            break;
        }
        tilo_test_env::within("the versions written are handed to the pushes", moved).await;
    }
    opens.send(()).expect("the first read is let go");
    // The push reading first takes every version that waited for it, between its reads: they go
    // in the frame of that push, not one push for each version. A push that did not take what
    // waited would go with the first version's pieces alone, and the rest after it.
    let mut frames = Vec::new();
    while frames.iter().sum::<usize>() < waiting {
        frames.push(
            tilo_test_env::within("the member's pushes reach the serving device", heard.recv())
                .await
                .expect("the keeper hears each frame"),
        );
    }
    assert_eq!(
        frames,
        [waiting],
        "{VERSIONS} versions written while a push was in flight went in {frames:?} pieces, not \
         the one frame of the push that read them"
    );

    drop(written);
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// The files a member keeps, the first read saying it began and then waiting until the gate
/// opens.
#[cfg(feature = "files")]
struct ServedWhenOpened {
    served: std::collections::BTreeMap<String, Vec<u8>>,
    begin: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    gate: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
}

#[cfg(feature = "files")]
impl WorkspaceContent for ServedWhenOpened {
    fn read(&self, _workspace: &str, _app: &str, hash: &str) -> Option<Vec<u8>> {
        if let Some(began) = self.begin.lock().ok().and_then(|mut begin| begin.take()) {
            let _ = began.send(());
            let _ = self.gate.lock().map(|gate| gate.recv());
        }
        self.served.get(hash).cloned()
    }
}

/// The files a member keeps, the read of `first` waiting until the gate opens.
struct Gated {
    first: String,
    gate: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    files: Vec<Kept>,
}

impl WorkspaceContent for Gated {
    fn read(&self, workspace: &str, app: &str, hash: &str) -> Option<Vec<u8>> {
        if hash == self.first {
            let _ = self.gate.lock().map(|gate| gate.recv());
        }
        self.files
            .iter()
            .find_map(|file| file.read(workspace, app, hash))
    }
}

/// A keeper that tells how many pieces each frame it is handed carries.
struct Pieces(tokio::sync::mpsc::UnboundedSender<usize>);

impl super::super::ContentKeeper for Pieces {
    fn take(
        &self,
        _workspace: &str,
        _from: [u8; 32],
        message: NeighbourMsg,
    ) -> Result<(), Box<NeighbourMsg>> {
        let NeighbourMsg::DocumentContentPieces { pieces, .. } = &message else {
            return Err(Box::new(message));
        };
        self.0
            .send(pieces.len())
            .expect("the test hears every frame");
        Ok(())
    }
}

/// Contents a member keeps that are made when read, `BYTES` each of one byte of their own: a push
/// can be held to reading past the link's window without the test holding the bytes it sends.
/// How many times each was read.
struct MadeOnRead {
    hashes: Vec<String>,
    bytes: usize,
    reads: std::sync::Mutex<std::collections::BTreeMap<String, usize>>,
    /// How many reads there were, for whoever waits on them.
    read: tokio::sync::watch::Sender<usize>,
}

impl MadeOnRead {
    fn new(contents: usize, bytes: usize) -> Self {
        Self {
            hashes: (0..contents)
                .map(|content| format!("{content:064x}"))
                .collect(),
            bytes,
            reads: std::sync::Mutex::default(),
            read: tokio::sync::watch::Sender::new(0),
        }
    }

    fn hashes(&self) -> Vec<String> {
        self.hashes.clone()
    }

    /// How many times each hash was read.
    fn counts(&self) -> std::collections::BTreeMap<String, usize> {
        self.reads.lock().expect("the test's reads").clone()
    }
}

impl WorkspaceContent for MadeOnRead {
    fn read(&self, _workspace: &str, _app: &str, hash: &str) -> Option<Vec<u8>> {
        let at = self.hashes.iter().position(|named| named == hash)?;
        // A byte of its own: pieces are told apart by their content's hash and offset, so two
        // contents may share one.
        let tag = u8::try_from(at & 0xff).expect("a byte is a position's low byte");
        let mut reads = self.reads.lock().expect("the test's reads");
        let seen = reads.entry(hash.to_owned()).or_default();
        *seen = seen.saturating_add(1);
        self.read.send_modify(|read| *read = read.saturating_add(1));
        Some(vec![tag; self.bytes])
    }
}

/// A keeper of every piece a push hands over: each by content and offset, telling each frame, so
/// a push past its target is seen to hand every piece over exactly once.
struct EveryPiece {
    seen: std::sync::Mutex<std::collections::BTreeSet<(String, u64)>>,
    repeated: std::sync::Mutex<Vec<(String, u64)>>,
    received: std::sync::atomic::AtomicUsize,
    frames: tokio::sync::mpsc::UnboundedSender<usize>,
}

impl EveryPiece {
    fn new(frames: tokio::sync::mpsc::UnboundedSender<usize>) -> Self {
        Self {
            seen: std::sync::Mutex::default(),
            repeated: std::sync::Mutex::default(),
            received: std::sync::atomic::AtomicUsize::default(),
            frames,
        }
    }

    /// How many pieces it was handed.
    fn received(&self) -> usize {
        self.received.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many pieces it was handed, each counted once.
    fn distinct(&self) -> usize {
        self.seen.lock().expect("the test's pieces").len()
    }

    /// The pieces it was handed more than once.
    fn repeated(&self) -> Vec<(String, u64)> {
        self.repeated.lock().expect("the test's doubles").clone()
    }
}

impl super::super::ContentKeeper for EveryPiece {
    fn take(
        &self,
        _workspace: &str,
        _from: [u8; 32],
        message: NeighbourMsg,
    ) -> Result<(), Box<NeighbourMsg>> {
        let NeighbourMsg::DocumentContentPieces { pieces, .. } = &message else {
            return Err(Box::new(message));
        };
        {
            let mut seen = self.seen.lock().expect("the test's pieces");
            let mut repeated = self.repeated.lock().expect("the test's doubles");
            for piece in pieces {
                if !seen.insert((piece.hash.clone(), piece.offset)) {
                    repeated.push((piece.hash.clone(), piece.offset));
                }
            }
        }
        self.received
            .fetch_add(pieces.len(), std::sync::atomic::Ordering::SeqCst);
        self.frames
            .send(pieces.len())
            .expect("the test hears every frame");
        Ok(())
    }
}

/// A members' content store that never answers a read, until it is dropped.
struct NeverAnswers(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl WorkspaceContent for NeverAnswers {
    fn read(&self, _workspace: &str, _app: &str, _hash: &str) -> Option<Vec<u8>> {
        let _ = self.0.lock().map(|never| never.recv());
        None
    }
}

/// A keeper that tells each push it is handed: the device that sent it, and the
/// device its pieces say they come from.
struct Heard(tokio::sync::mpsc::UnboundedSender<([u8; 32], neighbour_wire::PeerId)>);

impl super::super::ContentKeeper for Heard {
    fn take(
        &self,
        _workspace: &str,
        from: [u8; 32],
        message: NeighbourMsg,
    ) -> Result<(), Box<NeighbourMsg>> {
        let NeighbourMsg::DocumentContentPieces { responder, .. } = &message else {
            return Err(Box::new(message));
        };
        self.0
            .send((from, *responder))
            .expect("the test hears every push");
        Ok(())
    }
}

/// The bytes a member keeps, named by their address.
#[derive(Clone)]
struct Kept(Vec<u8>);

impl Kept {
    fn address(&self) -> String {
        blake3::hash(&self.0).to_hex().to_string()
    }
}

impl WorkspaceContent for Kept {
    fn read(&self, _workspace: &str, _app: &str, hash: &str) -> Option<Vec<u8>> {
        (hash == self.address()).then(|| self.0.clone())
    }
}

#[tokio::test]
async fn a_member_copy_is_held_as_one_when_the_service_opens_again() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (_serving, device, created, invitation) = shared(serving_state.path(), "Kept", 15).await;
    {
        let member = member_service(member_state.path(), device.clone()).await;
        member
            .workspaces()
            .join_member(&invitation)
            .await
            .expect("the invitation is redeemed");
        member.shutdown().await;
    }
    let reopened = member_service(member_state.path(), device).await;
    assert!(
        reopened
            .workspaces()
            .is_member(&created.workspace)
            .await
            .unwrap(),
        "the service keeps the workspace as a member copy"
    );
}

#[tokio::test]
async fn a_member_copy_held_again_with_its_link_up_keeps_that_link() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Held", 17).await;
    let workspace = created.workspace.clone();
    let workspace_id =
        tilo_server_protocol::WorkspaceId::parse(&workspace).expect("a workspace id");
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    copies
        .wait_member_link(workspace_id)
        .await
        .expect("the member copy's link is up");
    let linked = copies
        .member_syncing(workspace_id)
        .expect("the copy is synced");
    let hint = copies
        .member_hint(workspace_id)
        .await
        .expect("the copy names the device serving it");

    // The serving device renames the workspace, and this copy is held again by the same device
    // before it takes the name in: holding a copy again never drops the link it has.
    serving
        .workspaces()
        .rename(&workspace, "Held still")
        .await
        .expect("the serving device renames its workspace");
    copies
        .hold_as_member(workspace_id, &hint)
        .await
        .expect("the copy is held again");
    assert_eq!(
        copies
            .member_syncing(workspace_id)
            .expect("the copy is synced"),
        linked,
        "the copy kept the link it had to the device serving it"
    );

    // What the serving device changed in between still reaches the copy.
    let workspaces = copies.clone();
    let renamed = workspace.clone();
    tilo_test_env::within("the copy reads the name sent in between", async move {
        loop {
            let renamed = workspaces.state(&renamed).await.is_some_and(|state| {
                state.governance().workspace_name().as_deref() == Some("Held still")
            });
            if renamed {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A further device of a member, taken in while another member's copy is linked, reaches that
/// copy: its own row came to the serving device with its membership proof, over no link, and the
/// serving device carries it on to the copies linked before, whose key groups then take the
/// device in.
#[tokio::test]
async fn a_further_device_of_a_member_reaches_the_copies_linked_before_it() {
    let serving_state = tempfile::tempdir().unwrap();
    let first_state = tempfile::tempdir().unwrap();
    let second_state = tempfile::tempdir().unwrap();
    let (serving, first, created, invitation) =
        shared(serving_state.path(), "Two devices", 31).await;
    let workspace_id = WorkspaceId::parse(&created.workspace).expect("a workspace id");
    let first = member_service(first_state.path(), first).await;
    first
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    first
        .workspaces()
        .wait_member_link(workspace_id)
        .await
        .expect("the first copy's link is up");
    let hint = first
        .workspaces()
        .member_hint(workspace_id)
        .await
        .expect("the copy names the device serving it");

    // The same person's desk, which no invitation brings: a device of someone the workspace has.
    let desk = device_cert(
        &SigningKey::from_bytes(&[31; 32]),
        "desk",
        DeviceCapabilities::member(),
    );
    let desk_device = desk.1.device_public_key;
    let desk = member_service(second_state.path(), desk).await;
    desk.workspaces()
        .hold_as_member(workspace_id, &hint)
        .await
        .expect("the person's further device is taken in");

    let copies = first.workspaces().clone();
    let workspace = created.workspace.clone();
    tilo_test_env::within(
        "the first copy lists the person's further device",
        async move {
            loop {
                let listed = copies.state(&workspace).await.is_some_and(|state| {
                    state
                        .governance()
                        .key_holders(web_time::SystemTime::now())
                        .is_ok_and(|holders| holders.contains(&desk_device))
                });
                if listed {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    drop(serving);
}

#[tokio::test]
async fn a_members_write_reaches_the_device_serving_the_workspace() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Working", 16).await;
    let member_key = device.1.device_public_key;
    let member = member_service(member_state.path(), device).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let write = member
        .workspaces()
        .member_membership_write(
            &created.workspace,
            tilo_peer_state::workspace_membership::WorkspaceMembershipCommand::Lease {
                id: "machine".into(),
                ttl_ms: 60_000,
                rank: tilo_peer_state::unranked(),
            },
        )
        .await
        .expect("the lease is written");
    member
        .workspaces()
        .commit_member_document(&created.workspace, write)
        .await
        .expect("the write is kept");
    let workspaces = serving.workspaces().clone();
    let workspace = created.workspace.clone();
    tilo_test_env::within("the serving device reads the member's write", async move {
        loop {
            let holder = workspaces.state(&workspace).await.and_then(|state| {
                state
                    .workspace()
                    .lease("machine", tilo_clock::wall())
                    .holder
            });
            if holder.is_some_and(|claim| claim.device == member_key) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await;
}

/// A role the owner takes back between two of a member's writes: the write that follows it is
/// refused on the member's own next write, and the permission is read from the workspace's
/// governance as it stands rather than kept from the write before it.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one workspace, the app it runs, two writes and the change the member's copy reads between them"
)]
async fn a_role_taken_back_between_two_writes_refuses_the_members_next() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Yard", 24).await;
    let workspace = created.workspace.clone();
    let member = test_host_holding(member_state.path(), &key, &cert, group_keys()).await;
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key.clone()),
        }));
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let kind = declare_naming_kind(member.workspaces(), "test.content");
    declare_naming_kind(serving.workspaces(), "test.content");
    // The workspace runs the app, and the member's copy reads that it does: a store admits a
    // write of a surface the workspace runs, and one it does not sees every write refused.
    runs_app(serving.workspaces(), &workspace, "test.content")
        .await
        .expect("the workspace runs the app");
    let copies = member.workspaces().clone();
    let copy = workspace.clone();
    tilo_test_env::within(
        "the member's copy reads the app the workspace runs",
        async move {
            loop {
                let running = copies.app_versions(&copy).await.unwrap_or_default();
                if running
                    .iter()
                    .any(|installed| installed.release.app == "test.content")
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    let writer = hex::encode(cert.user_public_key);
    let blob = blake3::hash(b"kept").to_hex();
    let write = |record: &str| {
        names_content(
            &kind,
            record,
            "blob",
            blob.as_str(),
            collab_types::EVERY_MEMBER,
            &writer,
        )
    };
    write_store(
        member.workspaces(),
        &workspace,
        "test.content",
        write("first"),
    )
    .await
    .expect("the member writes while they are an editor");
    // A permission taken back between the two writes: the owner keeps the member as a viewer.
    commit_member_change(
        serving.workspaces(),
        &workspace,
        tilo_action_policy::Change::SetRole {
            person: writer.clone(),
            role: tilo_action_policy::Role::Viewer,
        },
    )
    .await
    .expect("the owner takes the member's writing back");
    // The member's copy takes the change in, as it takes any change of the workspace.
    let copies = member.workspaces().clone();
    let copy = workspace.clone();
    let waited = cert.clone();
    let person = writer.clone();
    tilo_test_env::within("the member's copy reads the role taken back", async move {
        loop {
            let seen = copies.state(&copy).await.is_some_and(|state| {
                state
                    .permissions(waited.device_public_key, tilo_clock::wall())
                    .is_ok_and(|access| {
                        access.policy.role_of(&person) == Some(tilo_action_policy::Role::Viewer)
                    })
            });
            if seen {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let refused = write_store(
        member.workspaces(),
        &workspace,
        "test.content",
        write("second"),
    )
    .await;
    assert!(
        refused.is_err(),
        "the member's next write is refused: {refused:?}"
    );
    drop(serving);
}

/// A write the member made while its link was down, which the serving device refuses by the
/// workspace's rules once the link is back: the serving device's verdict reaches the member's copy
/// as it is filed, carried by nothing else the workspace changes after it.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one workspace, the app it runs, a write made away, the role taken back meanwhile and the verdict"
)]
async fn a_verdict_the_serving_device_files_reaches_the_writer_with_nothing_after_it() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Verdict", 25).await;
    let workspace = created.workspace.clone();
    let member = test_host_holding(member_state.path(), &key, &cert, group_keys()).await;
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key.clone()),
        }));
    let workspace_id = member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let kind = declare_naming_kind(member.workspaces(), "test.content");
    declare_naming_kind(serving.workspaces(), "test.content");
    runs_app(serving.workspaces(), &workspace, "test.content")
        .await
        .expect("the workspace runs the app");
    let copies = member.workspaces().clone();
    tilo_test_env::within(
        "the member's copy reads the app the workspace runs",
        async {
            loop {
                let running = copies.app_versions(&workspace).await.unwrap_or_default();
                if running
                    .iter()
                    .any(|installed| installed.release.app == "test.content")
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    // The member writes while its link is down: its copy still reads it as an editor.
    let link = copies
        .take_member_link(workspace_id)
        .expect("the copy has a link to take out");
    let writer = hex::encode(cert.user_public_key);
    let blob = blake3::hash(b"kept").to_hex();
    write_store(
        &copies,
        &workspace,
        "test.content",
        names_content(
            &kind,
            "away",
            "blob",
            blob.as_str(),
            collab_types::EVERY_MEMBER,
            &writer,
        ),
    )
    .await
    .expect("the member writes while its copy reads it as an editor");
    // Meanwhile the owner keeps the member as a viewer: the serving device refuses the write by
    // the workspace's rules once the link brings it.
    commit_member_change(
        serving.workspaces(),
        &workspace,
        tilo_action_policy::Change::SetRole {
            person: writer.clone(),
            role: tilo_action_policy::Role::Viewer,
        },
    )
    .await
    .expect("the owner takes the member's writing back");
    copies.give_member_link(workspace_id, link);
    let holder = serving.workspaces().signing_device().cert.device_public_key;
    let author = cert.device_public_key;
    let verdict = |refusals: Vec<neighbour_wire::WriteRefusal>| {
        refusals
            .iter()
            .any(|refusal| refusal.by == holder && refusal.author == author)
    };
    let serving_workspaces = serving.workspaces().clone();
    tilo_test_env::within("the serving device files its verdict", async {
        loop {
            let filed = serving_workspaces
                .state(&workspace)
                .await
                .is_some_and(|state| verdict(state.workspace().write_refusals()));
            if filed {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // Nothing else is committed from here: the verdict's own change is what reaches the member.
    let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
    loop {
        let read = copies
            .state(&workspace)
            .await
            .is_some_and(|state| verdict(state.workspace().write_refusals()));
        if read {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the serving device filed its verdict on the member's write, and the member's copy \
             never read it"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A write the serving device's store keeps and its copy has not taken in yet, which a replay
/// refuses while the member's link is up (a replay runs as an app surface or keys arrive): the
/// verdict reaches the member's copy as the replay files it, carried by nothing else the workspace
/// changes after it.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one workspace, the app it runs, a write kept untaken, the role taken back and the verdict"
)]
async fn a_verdict_a_replay_files_reaches_the_writer_with_nothing_after_it() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, (key, cert), created, invitation) =
        shared(serving_state.path(), "Replayed", 26).await;
    let workspace = created.workspace.clone();
    let member = test_host_holding(member_state.path(), &key, &cert, group_keys()).await;
    member
        .workspaces()
        .set_member_device(Arc::new(MemberDevice {
            cert: cert.clone(),
            signer: Arc::new(key.clone()),
        }));
    let workspace_id = member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let kind = declare_naming_kind(member.workspaces(), "test.content");
    declare_naming_kind(serving.workspaces(), "test.content");
    runs_app(serving.workspaces(), &workspace, "test.content")
        .await
        .expect("the workspace runs the app");
    let copies = member.workspaces().clone();
    tilo_test_env::within(
        "the member's copy reads the app the workspace runs",
        async {
            loop {
                let running = copies.app_versions(&workspace).await.unwrap_or_default();
                if running
                    .iter()
                    .any(|installed| installed.release.app == "test.content")
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    // The member writes while its link is down, and the write reaches the serving device's store
    // alone: the store keeps it as it keeps a write its copy cannot take in yet.
    let link = copies
        .take_member_link(workspace_id)
        .expect("the copy has a link to take out");
    let writer = hex::encode(cert.user_public_key);
    let blob = blake3::hash(b"kept").to_hex();
    write_store(
        &copies,
        &workspace,
        "test.content",
        names_content(
            &kind,
            "kept",
            "blob",
            blob.as_str(),
            collab_types::EVERY_MEMBER,
            &writer,
        ),
    )
    .await
    .expect("the member writes while its copy reads it as an editor");
    let away = copies
        .inner
        .member
        .away
        .lock()
        .unwrap()
        .remove(&workspace_id)
        .expect("the write waits for the link");
    let author = cert.device_public_key;
    for message in &away {
        serving
            .workspace_documents()
            .carry(
                WorkspaceId::parse(&workspace).unwrap(),
                author,
                &crate::workspace_documents::HostCommit {
                    body: postcard::to_stdvec(message).unwrap(),
                },
            )
            .expect("the serving device's store keeps the write");
    }
    commit_member_change(
        serving.workspaces(),
        &workspace,
        tilo_action_policy::Change::SetRole {
            person: writer.clone(),
            role: tilo_action_policy::Role::Viewer,
        },
    )
    .await
    .expect("the owner takes the member's writing back");
    // The link is back and has brought the member's copy up to date: a verdict that reaches it
    // from here on is sent as it is filed.
    copies.give_member_link(workspace_id, link);
    tilo_test_env::within("the member's copy reads the role taken back", async {
        loop {
            let seen = copies.state(&workspace).await.is_some_and(|state| {
                state
                    .permissions(author, tilo_clock::wall())
                    .is_ok_and(|access| {
                        access.policy.role_of(&writer) == Some(tilo_action_policy::Role::Viewer)
                    })
            });
            if seen {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    let holder = serving.workspaces().signing_device().cert.device_public_key;
    let verdict = |refusals: Vec<neighbour_wire::WriteRefusal>| {
        refusals
            .iter()
            .any(|refusal| refusal.by == holder && refusal.author == author)
    };
    let serving_workspaces = serving.workspaces().clone();
    let before = serving_workspaces.state(&workspace).await.unwrap();
    assert!(
        !verdict(before.workspace().write_refusals()),
        "nothing judged the write before the replay, so the link had no verdict to bring"
    );
    serving.workspaces().replay_soon(workspace.clone());
    tilo_test_env::within("the replay files the serving device's verdict", async {
        loop {
            let filed = serving_workspaces
                .state(&workspace)
                .await
                .is_some_and(|state| verdict(state.workspace().write_refusals()));
            if filed {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    // Nothing else is committed from here: the verdict's own change is what reaches the member.
    let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
    loop {
        let read = copies
            .state(&workspace)
            .await
            .is_some_and(|state| verdict(state.workspace().write_refusals()));
        if read {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "a replay filed the serving device's verdict on the member's write, and the member's \
             copy never read it"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A document holding `value` under `key`.
fn snapshot(key: &str, value: &str) -> Vec<u8> {
    use automerge::transaction::Transactable as _;

    let mut document = automerge::AutoCommit::new();
    document
        .put(automerge::ROOT, key, value)
        .expect("the record's field");
    document.save()
}

/// The device serving `workspace` founds `(app, document)` holding `value` under `key`.
async fn serving_writes(
    serving: &TestHost,
    workspace: &str,
    (app, document): (&str, &str),
    (key, value): (&str, &str),
) {
    serving
        .workspaces()
        .own_write(
            workspace,
            (app, document),
            None,
            &snapshot(key, value),
            true,
            true,
            None,
        )
        .await
        .expect("the serving device writes its record");
}

/// `workspace`'s member copy caught up with the history its serving device keeps: what it did not
/// hold before it arrived, it holds now.
pub(super) async fn catching_up(copies: &super::Workspaces, workspace: WorkspaceId) {
    let mut caught_up = copies
        .member_caught_up(workspace)
        .expect("the copy is linked to the device serving it");
    tilo_test_env::within(
        "the member copy catches up with its serving device",
        async {
            caught_up
                .wait_for(|caught_up| *caught_up)
                .await
                .expect("the copy's link stays open");
        },
    )
    .await;
}

/// A change of `workspace`'s member copy to `(app, document)`: `value` under `key`, on what the
/// copy reads of it now.
async fn change_of(
    copies: &super::Workspaces,
    workspace: &str,
    (app, document): (&str, &str),
    (key, value): (&str, &str),
    person: [u8; 32],
) -> Vec<u8> {
    use automerge::transaction::Transactable as _;
    use collab_types::claim::CommitNamed as _;
    use tilo_peer_state::workspace_documents::DocumentRead;

    let read = copies
        .own_read(workspace, (app, document), &[], 64 * 1024 * 1024)
        .await
        .expect("the record reads");
    let DocumentRead::Whole { bytes, .. } = read else {
        panic!("a record the copy holds reads whole, not {read:?}");
    };
    let mut opened = automerge::AutoCommit::load(&bytes).expect("the record opens");
    let heads = opened.get_heads();
    opened
        .put(automerge::ROOT, key, value)
        .expect("the record's field");
    // A change names the action it makes: the debug build refuses to sign one that does not.
    opened.commit_edit(app, key, &person);
    opened.save_after(&heads)
}

/// The device serving `workspace` writes `(app, record)` holding `value` under `key`, in the
/// workspace's store, its kind declared first.
async fn serving_writes_record(
    serving: &TestHost,
    workspace: &str,
    (app, record): (&str, &str),
    (key, value): (&str, &str),
) {
    super::super::fixtures::write_record(serving.workspaces(), workspace, (app, record), |doc| {
        use automerge::transaction::Transactable as _;
        doc.put(automerge::ROOT, key, value)
            .map(drop)
            .map_err(|error| error.to_string())
    })
    .await
    .expect("the serving device writes its record");
}

/// The change setting `key` to `value` in `copies`' copy of `(app, record)` of `workspace`, as
/// this device makes it: its own write, as every change the device makes in its own name.
async fn record_change_of(
    copies: &super::Workspaces,
    workspace: &str,
    (app, record): (&str, &str),
    (key, value): (&str, &str),
) -> Vec<u8> {
    use automerge::transaction::Transactable as _;
    use collab_types::claim::CommitNamed as _;

    // The serving device's record reaches the copy by sync, after the workspace's history. Its
    // write is watched for before the record is read, as a reader of a record that is still
    // arriving does, so a write landing between the read and the wait wakes this rather than
    // leaving it to read again.
    let mut writes = copies.document_writes();
    let document = record_document(app, record);
    let bytes = tilo_test_env::within("the copy holds the record", async {
        loop {
            match copies.resource_document(workspace, app, record).await {
                Ok(Some(bytes)) => break bytes,
                Ok(None) => {}
                Err(error) if error.to_string().contains("still arriving") => {}
                Err(error) => panic!("the record reads: {error}"),
            }
            while let Ok(write) = writes.recv().await {
                if write.workspace == workspace
                    && write.app == app
                    && (write.record == document || write.record == record)
                {
                    break;
                }
            }
        }
    })
    .await;
    let person = copies.signing_device().cert.user_public_key;
    let mut opened = automerge::AutoCommit::load(&bytes).expect("the record opens");
    let heads = opened.get_heads();
    opened
        .put(automerge::ROOT, key, value)
        .expect("the record's field");
    // A change names who made it: the store refuses one that names nobody.
    opened.commit_edit(app, key, &person);
    opened.save_after(&heads)
}

/// The store's document holding the content of `app`'s record `record`, as `served` names it.
fn record_document(app: &str, record: &str) -> String {
    tilo_resource_store::content_id(
        collab_types::EVERY_MEMBER,
        &super::super::fixtures::record_kind(app),
        record,
    )
}

/// What the serving device's copy of a record holds under `key`.
async fn served_value(
    workspaces: &super::Workspaces,
    workspace: &str,
    (app, document): (&str, &str),
    key: &str,
) -> Option<String> {
    use automerge::ReadDoc as _;

    let bytes = workspaces
        .resource_document(workspace, app, document)
        .await
        .ok()
        .flatten()?;
    let opened = automerge::AutoCommit::load(&bytes).expect("the record opens");
    match opened
        .get(automerge::ROOT, key)
        .expect("the record's field")
    {
        Some((automerge::Value::Scalar(value), _)) => value.as_str().map(str::to_owned),
        _ => None,
    }
}

/// Wait until the serving device's copy of a record holds `expected` under `key`: the answer it
/// gives keeps the write, and its copy takes it in from the link's reader beside that answer.
async fn served_value_became(
    workspaces: &super::Workspaces,
    workspace: &str,
    (app, document): (&str, &str),
    key: &str,
    expected: &str,
) {
    tilo_test_env::within("the serving device's copy holds the write", async {
        loop {
            if served_value(workspaces, workspace, (app, document), key)
                .await
                .as_deref()
                == Some(expected)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A member copy writes a record the serving device founds; `served` answers only once that
/// device holds the write, and reading its copy of the record shows the change there. The write
/// is sealed under a key the founding device does not hold yet: it is taken in once that arrives.
#[tokio::test]
async fn served_answers_once_the_serving_device_holds_the_write() {
    served_before_keys(false).await;
}

/// A busy lookup says nothing about whether the device has the keys. The device must
/// still keep and acknowledge the sealed write before it can open it.
#[tokio::test]
async fn a_busy_lookup_does_not_block_delivery_until_the_keys_arrive() {
    served_before_keys(true).await;
}

async fn served_before_keys(busy: bool) {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let founding = Arc::new(super::super::fixtures::TestGroupKeys::default());
    let serving = test_host_holding(serving_state.path(), &key, &cert, Arc::clone(&founding)).await;
    let (serving, device, created, invitation) =
        invited(serving, &cert, "Answered", 41, laptop(41)).await;
    let workspace = created.workspace.clone();
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    group_keys().hand_every_member_of(&founding, &workspace);
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    let document = record_document("test.app", "record");
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let mut arriving = serving.workspaces().admitted_writes();
    if busy {
        founding.hold_openings();
        founding.key_service_in_a_pass(1);
    } else {
        founding.hold_nothing();
    }
    copies
        .own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &record_change_of(
                &copies,
                &workspace,
                ("test.app", "record"),
                ("value", "written"),
            )
            .await,
            None,
        )
        .await
        .expect("the write is taken here");
    tilo_test_env::within("the serving device answers the write", async {
        copies
            .served(&workspace, &[("test.app", &document)])
            .expect("a member copy is answered by the device serving it")
            .await
            .expect("the serving device answers the write");
    })
    .await;
    // The acknowledgement is for storage. Wait separately for the link to finish taking
    // the frame in: it must not wait for a group to open on that same link.
    tilo_test_env::within("the serving device takes in the sealed write", async {
        tokio::select! {
            _ = next_write_of(&mut arriving, &document) => {}
            () = founding.opening_waits() => panic!("receiving a sealed write opened a group"),
        }
        assert!(!founding.in_a_pass());
    })
    .await;
    let mut told = serving.workspaces().document_writes();
    // A window opened after the frame landed still reads the old value until the keys arrive.
    let mut window = serving.workspaces().admitted_writes();
    founding.hand_every_member_of(&group_keys(), &workspace);
    founding.let_openings_go();
    served_value_became(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        "value",
        "written",
    )
    .await;
    // Whoever follows the record there is told of it, as of a write taken in as it came.
    tilo_test_env::within("the serving device tells its followers", async {
        while told.recv().await.expect("the service runs").app != "test.app" {}
    })
    .await;
    let restored = tilo_test_env::within(
        "the open window hears the newly readable record",
        next_write_of(&mut window, &document),
    )
    .await;
    assert!(restored.history, "the restored write is not a new message");
    drop(copies);
    member.shutdown().await;
}

/// The serving device refuses a write; `served` answers with the refusal rather than waiting.
#[tokio::test]
async fn served_answers_with_the_refusal_of_a_write_the_workspace_refused() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Refused", 42).await;
    let workspace = created.workspace.clone();
    serving_writes(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    let person = device.1.user_public_key;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let change = change_of(
        &copies,
        &workspace,
        ("test.app", "record"),
        ("value", "a-change"),
        person,
    )
    .await;
    let write = copies
        .own_write(
            &workspace,
            ("test.app", "record"),
            None,
            &change,
            false,
            false,
            None,
        )
        .await
        .expect("the change is taken here");
    copies
        .served(&workspace, &[("test.app", "record")])
        .expect("a member copy is answered by the device serving it")
        .await
        .expect("the change is kept");
    // The same signed change sent as another document's: the device serving the workspace refuses
    // it, since its op names the record it may not stand for.
    let elsewhere = neighbour_wire::NeighbourMsg::AppDocument {
        peer: write.peer,
        app_id: write.app_id.clone(),
        cluster_id: write.cluster_id.clone(),
        document_id: "elsewhere".into(),
        envelope: Box::new(write.envelope.clone()),
        readers: None,
    };
    copies
        .commit_member_document(
            &workspace,
            crate::workspace_documents::HostCommit {
                body: postcard::to_stdvec(&elsewhere).expect("the write encodes"),
            },
        )
        .await
        .expect("the write is taken here");
    let refused = tilo_test_env::within("the serving device refuses the write", async {
        copies
            .served(&workspace, &[("test.app", "elsewhere")])
            .expect("a member copy is answered by the device serving it")
            .await
    })
    .await;
    assert!(
        refused.is_err(),
        "the workspace refused the write, so served says so: {refused:?}"
    );
    drop(copies);
    member.shutdown().await;
}

/// An answer lost with the link it was written on leaves the write waiting; the copy asks for it
/// again once a link caught up, and `served` answers then.
#[tokio::test]
async fn served_answers_a_write_whose_answer_was_lost_once_it_is_asked_again() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Lost", 43).await;
    let workspace = created.workspace.clone();
    serving_writes(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    let person = device.1.user_public_key;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    // The serving device keeps the write; its answer is lost on the way back.
    copies.lose_member_answers(workspace_id, 1);
    copies
        .own_write(
            &workspace,
            ("test.app", "record"),
            None,
            &change_of(
                &copies,
                &workspace,
                ("test.app", "record"),
                ("value", "written"),
                person,
            )
            .await,
            false,
            false,
            None,
        )
        .await
        .expect("the write is taken here");
    let unasked = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        copies
            .served(&workspace, &[("test.app", "record")])
            .expect("a member copy is answered by the device serving it"),
    )
    .await;
    assert!(
        unasked.is_err(),
        "a write whose answer was lost waits: {unasked:?}"
    );
    // What a link that caught up does with a write still waiting.
    copies.reask_member_writes(workspace_id);
    tilo_test_env::within("the write is answered once it is asked again", async {
        copies
            .served(&workspace, &[("test.app", "record")])
            .expect("a member copy is answered by the device serving it")
            .await
            .expect("the write is answered once it is asked again");
    })
    .await;
    drop(copies);
    member.shutdown().await;
}

/// A device's write to a workspace another device serves is kept here while that device cannot be
/// reached, never refused: the person is told nothing, and the write reaches the serving device
/// once the link is back.
#[tokio::test]
async fn a_write_made_while_the_serving_device_is_away_is_kept_and_reaches_it_later() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Away", 47).await;
    let workspace = created.workspace.clone();
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    let document = record_document("test.app", "record");
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let change = record_change_of(
        &copies,
        &workspace,
        ("test.app", "record"),
        ("value", "written-while-away"),
    )
    .await;
    // A dial started before the host changed can finish after the new link was
    // installed. Only the new host can make this copy ready to publish again.
    let previous = copies.member_connection(workspace_id).unwrap();
    let replacement = copies.install_member_link(workspace_id, &previous.direct);
    let ready = copies.member_up(workspace_id).unwrap();

    let written = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        copies.own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &change,
            None,
        ),
    )
    .await
    .expect("a write does not wait for the serving device");
    assert!(
        written.is_ok(),
        "a write made while the serving device is away is kept, not refused: {:?}",
        written.err()
    );
    assert_eq!(
        served_value(&copies, &workspace, ("test.app", "record"), "value")
            .await
            .as_deref(),
        Some("written-while-away"),
        "the write reads back here at once"
    );

    copies.member_link_reached(workspace_id, &previous.up);
    assert!(
        !*ready.borrow(),
        "the previous dial cannot open the new link"
    );
    copies.member_link_reached(workspace_id, &replacement);
    tilo_test_env::within(
        "the write reaches the serving device once the link is back",
        async {
            copies
                .served(&workspace, &[("test.app", &document)])
                .expect("the copy waits on its serving device")
                .await
                .expect("the serving device keeps the write");
        },
    )
    .await;
    served_value_became(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        "value",
        "written-while-away",
    )
    .await;
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A member's own change of the workspace, saved before its link to the device serving the
/// workspace is made, is kept rather than dropped: the serving device holds it once the link is
/// there, as it holds one written while that device was away.
#[tokio::test]
async fn a_change_saved_before_the_link_is_made_reaches_the_serving_device() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Linked", 49).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;

    // The link this copy writes over is not made yet, as it is not while the copy is still
    // taking the workspace in.
    let link = copies
        .take_member_link(workspace_id)
        .expect("the copy has a link to take out");
    let shortcut = crate::workspaces::fixtures::on_issue_change();
    let id = shortcut.id.clone();
    copies
        .change_own_shortcuts(
            &workspace,
            tilo_automation::ShortcutChange::Save(Box::new(shortcut)),
        )
        .await
        .expect("the person saves their shortcut while no link is made");
    assert!(
        !serving_shortcuts(&serving, &workspace).await.contains(&id),
        "the serving device holds a shortcut this copy has not sent"
    );

    copies.give_member_link(workspace_id, link);
    let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
    while !serving_shortcuts(&serving, &workspace).await.contains(&id) {
        assert!(
            std::time::Instant::now() < deadline,
            "the serving device never took the shortcut this copy saved before its link was made"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// The ids of the shortcuts `host` holds of `workspace`.
async fn serving_shortcuts(host: &TestHost, workspace: &str) -> Vec<String> {
    host.workspaces()
        .described()
        .await
        .iter()
        .filter(|held| held.id().to_string() == workspace)
        .flat_map(|held| held.shortcuts.iter().map(|saved| saved.id().to_owned()))
        .collect()
}

/// A change saved before this device restarted, with no link made yet, reaches the device
/// serving the workspace once the reopened copy makes its link: the frame waits in the device
/// store, not only in the queue a process keeps.
#[tokio::test]
async fn a_change_saved_before_a_restart_reaches_the_serving_device() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) =
        shared(serving_state.path(), "Restarted", 50).await;
    let workspace = created.workspace.clone();
    let held = device.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let _link = copies
        .take_member_link(workspace_id)
        .expect("the copy has a link to take out");
    let shortcut = crate::workspaces::fixtures::on_issue_change();
    let id = shortcut.id.clone();
    copies
        .change_own_shortcuts(
            &workspace,
            tilo_automation::ShortcutChange::Save(Box::new(shortcut)),
        )
        .await
        .expect("the person saves their shortcut while no link is made");
    assert!(
        !serving_shortcuts(&serving, &workspace).await.contains(&id),
        "the serving device holds a shortcut this copy has not sent"
    );
    drop(copies);
    member.shutdown().await;

    // The device starts again on what it kept, without the link it had taken out.
    let member = member_service(member_state.path(), held).await;
    let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
    while !serving_shortcuts(&serving, &workspace).await.contains(&id) {
        assert!(
            std::time::Instant::now() < deadline,
            "the serving device never took the shortcut this copy saved before it restarted"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    member.shutdown().await;
    serving.shutdown().await;
}

/// A record write this device made before it stopped reaches the device serving the workspace
/// once the reopened copy makes its link: the store keeps it pending, not only the queue a run
/// keeps, so a copy that stops before its link carried it sends it when it starts again.
#[tokio::test]
async fn a_record_write_saved_before_a_restart_reaches_the_serving_device() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) =
        shared(serving_state.path(), "Restarted", 52).await;
    let workspace = created.workspace.clone();
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    let held = device.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    // The link is not made yet: what this device writes is kept here alone.
    let _link = copies
        .take_member_link(workspace_id)
        .expect("the copy has a link to take out");
    let change = record_change_of(
        &copies,
        &workspace,
        ("test.app", "record"),
        ("value", "written-before-the-restart"),
    )
    .await;
    copies
        .own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &change,
            None,
        )
        .await
        .expect("the write is kept while no link is made");
    drop(copies);
    member.shutdown().await;

    // The device starts again on what it kept, without the queue the run held: the write it
    // made reaches the serving device from the store once the reopened copy makes its link.
    let member = member_service(member_state.path(), held).await;
    served_value_became(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        "value",
        "written-before-the-restart",
    )
    .await;
    member.shutdown().await;
    serving.shutdown().await;
}

/// The device's own change, sent to the device serving the workspace, is still this copy's after
/// the device stops at once and starts again: its next change follows it in the device's history
/// rather than taking its place, so the serving device takes that one too. A copy that came back
/// without it wrote its next change under the same number, and the serving device refused every
/// change of this device from then on.
#[tokio::test]
async fn a_change_sent_just_before_a_restart_is_followed_by_the_next() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) =
        shared(serving_state.path(), "Restarted", 51).await;
    let workspace = created.workspace.clone();
    let held = device.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let save = |id: &str| {
        let mut shortcut = crate::workspaces::fixtures::on_issue_change();
        shortcut.id = id.into();
        tilo_automation::ShortcutChange::Save(Box::new(shortcut))
    };
    let reaches = |id: &'static str| {
        let serving = &serving;
        let workspace = &workspace;
        async move {
            tilo_test_env::within("the serving device takes the device's change", async {
                while !serving_shortcuts(serving, workspace)
                    .await
                    .iter()
                    .any(|held| held == id)
                {
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
            })
            .await;
        }
    };
    copies
        .change_own_shortcuts(&workspace, save("tidy"))
        .await
        .expect("the person saves a shortcut");
    reaches("tidy").await;
    // The device stops the moment the serving device holds the change.
    drop(copies);
    member.shutdown().await;

    let member = member_service(member_state.path(), held).await;
    let copies = member.workspaces().clone();
    copies
        .change_own_shortcuts(&workspace, save("sweep"))
        .await
        .expect("the person saves another shortcut");
    reaches("sweep").await;
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A write made while this device is still taking a workspace in (it joins, or opens the
/// workspace as it starts) waits rather than being refused: the person hears nothing, and the same
/// write, made again once the device holds the workspace, is kept and reaches its serving device.
#[tokio::test]
async fn a_write_before_the_workspace_is_held_here_waits_and_lands_once_it_is() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Joining", 48).await;
    let workspace = created.workspace.clone();
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "by-the-serving-device"),
    )
    .await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    let document = record_document("test.app", "record");

    let early = copies
        .own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &snapshot("value", "written-while-joining"),
            None,
        )
        .await;
    assert_eq!(
        early.err(),
        Some(tilo_peer_state::owner::WriteRefusal::Waiting(
            tilo_peer_state::MissingPrerequisite::Workspace
        )),
        "a write before the workspace is held here waits for it, not refused"
    );

    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let change = record_change_of(
        &copies,
        &workspace,
        ("test.app", "record"),
        ("value", "written-while-joining"),
    )
    .await;
    copies
        .own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &change,
            None,
        )
        .await
        .expect("the write is kept once the workspace is held here");
    tilo_test_env::within("the write reaches the serving device", async {
        copies
            .served(&workspace, &[("test.app", &document)])
            .expect("the copy waits on its serving device")
            .await
            .expect("the serving device keeps the write");
    })
    .await;
    served_value_became(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        "value",
        "written-while-joining",
    )
    .await;
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A member copy says when the history of the device serving it is in hand, and a workspace this
/// device hosts has no such link to wait on.
#[tokio::test]
async fn a_member_copy_says_when_it_caught_up_with_its_serving_device() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Caught", 44).await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let caught_up = copies
        .member_caught_up(workspace_id)
        .expect("the copy is linked to the device serving it");
    assert!(*caught_up.borrow());
    let hosted = WorkspaceId::parse(&created.workspace).expect("the serving device's workspace id");
    assert!(
        serving.workspaces().member_caught_up(hosted).is_none(),
        "a workspace this device hosts answers through no serving device"
    );
    drop(copies);
    member.shutdown().await;
}

/// A folder whose workspace this device does not hold says it waits for it, and starts by
/// itself once the workspace arrives: no timer, the arrival wakes it. Until then its writes name
/// no one, not the person this device's service runs for; once the workspace is here they name
/// the person the workspace knows this device as.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_folder_waits_for_a_workspace_this_device_does_not_hold_yet() {
    use tilo_lock::MutexRecover as _;
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Waiting", 46).await;
    let (member_key, member_cert) = device;
    let workspace_id =
        WorkspaceId::parse(&created.workspace).expect("the serving device's workspace id");
    let member = member_service(member_state.path(), (member_key, member_cert.clone())).await;
    let copies = member.workspaces().clone();
    let kept = tempfile::tempdir().unwrap();
    let store = Arc::new(
        tilo_fs::ContentStore::open(kept.path().join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let folder = crate::files::start(
        &copies,
        workspace_id,
        &kept.path().join("tree"),
        member_cert.device_public_key,
        Some(store),
        Some(crate::content::fixtures::hosts(false, false).a),
    )
    .await
    .expect("the folder opens");
    tilo_test_env::within(
        "the folder says it waits for a workspace this device does not hold",
        async {
            while !folder.status().waiting_for_workspace {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    assert_eq!(
        folder.namespace.lock_recover().mount().named_person(),
        None,
        "a folder waiting for its workspace names no one"
    );
    let joined = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    assert_eq!(joined, workspace_id);
    catching_up(&copies, workspace_id).await;
    tilo_test_env::within(
        "the folder stops waiting when the workspace arrives",
        async {
            while folder.status().waiting_for_workspace {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    let known_as = copies
        .read_now(&workspace_id.to_string(), |peer| {
            peer.person_of_device(&member_cert.device_public_key)
        })
        .and_then(|(_, person)| person)
        .expect("the workspace knows the device as its member");
    let named = tilo_actions::MemberId::person(tilo_actions::PersonId::from_root(known_as));
    tilo_test_env::within(
        "the folder names the person the workspace knows the device as",
        async {
            while folder.namespace.lock_recover().mount().named_person() != Some(&named) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    // The first change made in the folder is taken: the root's identity waited for the
    // workspace, so the tree founds on the founding every copy derives and names the person
    // the workspace knows the device as.
    let made = folder
        .change(None, |tree| {
            tree.create_dir(
                tilo_fs::namespace::ROOT_INO,
                "Probe",
                tilo_clock::unix_now_ms(),
            )
            .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    assert!(made.is_ok(), "the folder takes the change: {made:?}");
    drop(folder);
    drop(copies);
    drop(serving);
    member.shutdown().await;
}

/// A person's own workspace is founded on their computer at their first call, after the files
/// daemon already opened its folder: the folder waits for it, and stops waiting once this
/// device founded and hosts it, with no member copy to catch up with.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_folder_opened_before_its_workspace_is_founded_here_stops_waiting_once_it_is() {
    let state = tempfile::tempdir().unwrap();
    let (key, cert) = hosting_device();
    let host = test_host_holding(state.path(), &key, &cert, group_keys()).await;
    let copies = host.workspaces().clone();
    let own = WorkspaceId::parse(&crate::workspaces::person_workspace::workspace_id(&copies))
        .expect("the person's own workspace id");
    let kept = tempfile::tempdir().unwrap();
    let store = Arc::new(
        tilo_fs::ContentStore::open(kept.path().join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let folder = crate::files::start(
        &copies,
        own,
        &kept.path().join("tree"),
        cert.device_public_key,
        Some(store),
        Some(crate::content::fixtures::hosts(false, false).a),
    )
    .await
    .expect("the folder opens");
    tilo_test_env::within(
        "the folder waits for the person's workspace, not founded yet",
        async {
            while !folder.status().waiting_for_workspace {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    crate::workspaces::person_workspace::found_named_by_the_fixture(&copies)
        .await
        .expect("this device founds its person's workspace");
    tilo_test_env::within(
        "the folder stops waiting once this device hosts the workspace",
        async {
            while folder.status().waiting_for_workspace {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    // The first change made there is taken: its root identity waited for the workspace, and the
    // person the workspace knows this device as names it now.
    let made = folder
        .change(None, |tree| {
            tree.create_dir(
                tilo_fs::namespace::ROOT_INO,
                "Probe",
                tilo_clock::unix_now_ms(),
            )
            .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    assert!(made.is_ok(), "the folder takes the change: {made:?}");
    drop(folder);
    drop(copies);
    host.shutdown().await;
}

/// A write the device serving a member copy makes is told to whoever follows the copy's
/// records, naming its app and document: what a folder's sync wakes on instead of reading every
/// record again to notice the serving device's edits.
#[tokio::test]
async fn a_serving_devices_write_reaches_a_member_copys_followers() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Followed", 45).await;
    let workspace = created.workspace.clone();
    // The record is one the copy joins with, so the serving device's later change of it is a
    // write the copy takes in as it comes.
    serving_writes(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "as-the-copy-joined"),
    )
    .await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let mut writes = copies.document_writes();
    let change = change_of(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        ("value", "from-the-serving-device"),
        serving.workspaces().device_cert().user_public_key,
    )
    .await;
    serving
        .workspaces()
        .own_write(
            &workspace,
            ("test.app", "record"),
            None,
            &change,
            false,
            false,
            None,
        )
        .await
        .expect("the serving device changes the record");
    let told = tilo_test_env::within(
        "the serving device's write is told to the copy's followers",
        async {
            loop {
                match writes.recv().await {
                    Ok(write) => {
                        if write.workspace == workspace
                            && write.app == "test.app"
                            && write.record == "record"
                        {
                            return write;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                        panic!("the copy's followers fell {missed} writes behind");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        panic!("the copy stopped telling its followers");
                    }
                }
            }
        },
    )
    .await;
    assert_eq!(told.app, "test.app");
    assert_eq!(told.record, "record");
    // The copy took the serving device's write into its own record, which reads it back.
    assert_eq!(
        served_value(&copies, &workspace, ("test.app", "record"), "value")
            .await
            .as_deref(),
        Some("from-the-serving-device"),
        "the copy's replica holds the serving device's write"
    );
    // The serving device's own copy is the workspace's first member, and the copy's link to it
    // is up.
    assert!(
        serving.workspaces().state(&workspace).await.is_some(),
        "the serving device holds the workspace"
    );
    assert!(
        serving
            .host()
            .is_subscribed(
                workspace_id,
                &member.workspaces().device_cert().device_public_key
            )
            .await,
        "the copy's link to the serving device is up"
    );
    drop(copies);
    member.shutdown().await;
}

/// Each write of a record reaches the apps following it on a device once, and only where they do
/// not hold it yet. A member's write is told once on the device serving the workspace, though the
/// store's projection and the workspace's copy both take it in. On the member it is told never:
/// its apps wrote it, and it coming back from the serving device changes nothing they show. A
/// repeat of it is told nowhere, and the serving device's own write is told on the member once.
/// A write told twice has every window on the record read it again while someone types.
#[tokio::test]
async fn a_write_reaches_each_devices_apps_once_and_a_repeat_never() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Once", 54).await;
    let workspace = created.workspace.clone();
    // The serving device founds the record its store keeps.
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "founded"),
    )
    .await;
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let serving_key = serving.workspaces().device_cert().device_public_key;
    // What each device hands its apps of the record's writes, from now on.
    let document = record_document("test.app", "record");
    let mut on_serving = serving.workspaces().admitted_writes();
    let mut on_member = copies.admitted_writes();
    let change = record_change_of(
        &copies,
        &workspace,
        ("test.app", "record"),
        ("value", "from-the-copy"),
    )
    .await;
    copies
        .own_record_write(
            &workspace,
            ("test.app", Some(kind.as_str()), "record"),
            &change,
            None,
        )
        .await
        .expect("the copy writes the record");
    served_value_became(
        serving.workspaces(),
        &workspace,
        ("test.app", "record"),
        "value",
        "from-the-copy",
    )
    .await;
    // The serving device's apps hear the member's write.
    let told = tilo_test_env::within(
        "the serving device's apps to hear the member's write",
        next_write_of(&mut on_serving, &document),
    )
    .await;
    assert_ne!(told.author, serving_key, "the write told is the member's");
    // The serving device takes the member's write in again, byte for byte, as a link that
    // reconnects sends it again.
    let repeat = postcard::to_allocvec(told.message.as_ref()).expect("the write encodes");
    serving
        .workspaces()
        .absorb(&workspace, told.author, &repeat)
        .await
        .expect("a repeat is taken as the nothing it is");
    // The serving device writes the record after the member's write came back to the member:
    // the member hears its own write back first, on the one link.
    serving_writes_record(
        &serving,
        &workspace,
        ("test.app", "record"),
        ("value", "from-the-serving-device"),
    )
    .await;
    let told_member = tilo_test_env::within(
        "the member's apps to hear the serving device's write",
        async {
            let mut told = Vec::new();
            while told.last() != Some(&serving_key) {
                told.push(next_write_of(&mut on_member, &document).await.author);
            }
            told
        },
    )
    .await;
    assert_eq!(
        told_member,
        vec![serving_key],
        "the member's apps hear the serving device's write once and their own write never"
    );
    // The serving device's own write is told there too, as every write its daemon makes, for
    // the apps that did not make it.
    let told_again = std::iter::from_fn(|| on_serving.try_recv().ok())
        .filter(|write| write.author == told.author)
        .filter(|write| {
            matches!(write.message.as_ref(),
                NeighbourMsg::AppDocument { document_id, .. } if document_id == &document)
        })
        .count();
    assert_eq!(
        told_again, 0,
        "the serving device's apps hear the member's write once and its repeat never"
    );
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// A member's own write the serving device sends back reaches its apps only when this device's
/// copy lacked it: never after a restart on its disk, which kept the write, and once after a
/// restart on an empty disk, whose copy takes it in as anyone's.
#[tokio::test]
async fn a_members_own_write_sent_back_reaches_its_apps_only_when_its_copy_lacked_it() {
    let dir = || tempfile::tempdir().unwrap();
    let (serving_state, kept, empty) = (dir(), dir(), dir());
    let (serving, device, created, invitation) = shared(serving_state.path(), "Back", 57).await;
    let (workspace, record) = (created.workspace.clone(), ("test.app", "record"));
    let id = WorkspaceId::parse(&workspace).expect("a workspace id");
    serving_writes_record(&serving, &workspace, record, ("value", "founded")).await;
    let member = member_service(kept.path(), device.clone()).await;
    let copies = member.workspaces().clone();
    let kind = super::super::fixtures::declare_record_kind(&copies, "test.app");
    copies.join_member(&invitation).await.expect("joins");
    catching_up(&copies, id).await;
    let own = copies.member_device_key().expect("the copy's device");
    let change = record_change_of(&copies, &workspace, record, ("value", "own")).await;
    let kinded = ("test.app", Some(kind.as_str()), "record");
    copies
        .own_record_write(&workspace, kinded, &change, None)
        .await
        .expect("writes");
    served_value_became(serving.workspaces(), &workspace, record, "value", "own").await;
    drop(copies);
    member.shutdown().await;
    let cert = serving.workspaces().device_cert().clone();
    let again =
        super::super::fixtures::invitation(&serving, &cert, &workspace, 58, &device.1).await;
    // How often a restarted member's apps hear of its own write, until the serving device's next
    // live write, which follows the history the serving device sends back.
    let told = async |state: &std::path::Path, value: &str, join: Option<&str>| {
        let member = member_service(state, device.clone()).await;
        let mut writes = member.workspaces().admitted_writes();
        if let Some(invitation) = join {
            member
                .workspaces()
                .join_member(invitation)
                .await
                .expect("joins again");
        }
        catching_up(member.workspaces(), id).await;
        serving_writes_record(&serving, &workspace, record, ("value", value)).await;
        let mut times = 0_usize;
        tilo_test_env::within("the serving device's next write", async {
            loop {
                let write =
                    next_write_of(&mut writes, &record_document("test.app", "record")).await;
                if write.author == own {
                    times = times.saturating_add(1);
                } else if !write.history {
                    break;
                }
            }
        })
        .await;
        member.shutdown().await;
        times
    };
    assert_eq!(
        told(kept.path(), "after-a-restart", None).await,
        0,
        "this device's copy kept it"
    );
    assert_eq!(
        told(empty.path(), "after-an-empty-disk", Some(&again)).await,
        1,
        "taken in once"
    );
    serving.shutdown().await;
}

/// The next write of `document` a device hands its apps through `writes`.
async fn next_write_of(
    writes: &mut tokio::sync::broadcast::Receiver<super::AdmittedWrite>,
    document: &str,
) -> super::AdmittedWrite {
    loop {
        match writes.recv().await {
            Ok(write) => {
                if matches!(write.message.as_ref(), NeighbourMsg::AppDocument { document_id, .. }
                    if document_id == document)
                {
                    return write;
                }
            }
            Err(error) => panic!("the device stopped telling its apps: {error}"),
        }
    }
}

/// When a device's keys arrive, its copy takes in again every write it kept, and on a large
/// workspace that is minutes of work on the thread that also runs the device's endpoint. The
/// device's other work runs between two kept writes, not after the last: a follower hears of
/// the first while the rest are still being taken in. Otherwise the device answers nothing
/// meanwhile, and its own dials of its server time out as if the server were gone.
#[tokio::test]
async fn a_copy_taking_in_its_kept_writes_lets_the_devices_other_work_run_meanwhile() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    // The serving device seals what it writes, as a device taking part in the workspace's key
    // groups does: a sealed write is what a copy keeps until its keys open it.
    let (serving_key, serving_cert) = hosting_device();
    let serving =
        super::super::fixtures::test_host(serving_state.path(), &serving_key, &serving_cert).await;
    let (serving, device, created, invitation) =
        invited(serving, &serving_cert, "Kept", 46, laptop(46)).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let records = ["first", "second", "third"];
    for record in records {
        let route = collab_types::DocumentRoute {
            app_id: "test.app".into(),
            cluster_id: workspace.clone(),
            document: record.into(),
        };
        let sealed = serving
            .workspaces()
            .own_route_keys(&route, true)
            .await
            .expect("the serving device's key service answers")
            .expect("the group opens");
        serving
            .workspaces()
            .own_write(
                &workspace,
                ("test.app", record),
                None,
                &snapshot("value", record),
                true,
                true,
                Some(&sealed),
            )
            .await
            .expect("the serving device writes its record");
    }
    tilo_test_env::within("the copy keeps the serving device's writes", async {
        loop {
            let kept = copies
                .inner
                .records
                .retained(workspace_id).await
                .expect("the copy's kept writes read")
                .iter()
                .filter(|frame| {
                    matches!(
                        neighbour_wire::NeighbourMsg::decode(&frame.body),
                        Ok(neighbour_wire::NeighbourMsg::AppDocument { app_id, .. }) if app_id == "test.app"
                    )
                })
                .count();
            if kept >= records.len() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;

    let mut writes = copies.document_writes();
    let taken_in = Arc::new(AtomicBool::new(false));
    let follower = {
        let taken_in = Arc::clone(&taken_in);
        let workspace = workspace.clone();
        tokio::spawn(async move {
            loop {
                match writes.recv().await {
                    Ok(write) if write.workspace == workspace && write.app == "test.app" => {
                        return taken_in.load(Ordering::SeqCst);
                    }
                    Ok(_) => {}
                    Err(error) => panic!("the copy stopped telling its followers: {error}"),
                }
            }
        })
    };
    copies.take_in_what_keys_open(&workspace).await;
    taken_in.store(true, Ordering::SeqCst);
    let heard_after_the_last = follower.await.expect("the follower runs");
    assert!(
        !heard_after_the_last,
        "a follower on the device's runtime heard of a kept write only once all of them were in"
    );
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// The front `workspace`'s layout stands on, as its member copy reads it now.
#[cfg(feature = "apps")]
async fn front(copies: &super::Workspaces, workspace: &str) -> Option<String> {
    use automerge::ReadDoc as _;
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT};
    use tilo_peer_state::workspace_documents::DocumentRead;

    let read = copies
        .own_read(
            workspace,
            (DESKTOP_APP, DESKTOP_DOCUMENT),
            &[],
            64 * 1024 * 1024,
        )
        .await
        .expect("the layout reads");
    let DocumentRead::Whole { bytes, .. } = read else {
        return None;
    };
    let document = automerge::AutoCommit::load(&bytes).expect("the layout opens");
    match document
        .get(automerge::ROOT, "front")
        .expect("the layout's front")
    {
        Some((automerge::Value::Scalar(value), _)) => value.as_str().map(str::to_owned),
        _ => None,
    }
}

/// Wait until the member copy reads `want` as its layout's front: the write comes back to the copy
/// from the serving device, as a member's own write does.
#[cfg(feature = "apps")]
async fn waiting_front(copies: &super::Workspaces, workspace: &str, want: &str) {
    tilo_test_env::within("the member copy reads the layout it wrote", async {
        loop {
            if front(copies, workspace).await.as_deref() == Some(want) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// A member copy's own layout write reaches the workspace and reads back at once, a later change
/// builds on it, and the copy keeps both across a restart of this device's service: what a joined
/// workspace's window positions go through once the session holds it as a member copy.
#[cfg(feature = "apps")]
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one join, the founding write, a change of it and the restart that reads it back"
)]
async fn a_member_copies_layout_write_is_read_back_and_survives_a_restart() {
    use automerge::transaction::Transactable as _;
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT};

    use super::super::fixtures::{TestGroupKeys, test_host_holding};

    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (serving_key, serving_cert) = hosting_device();
    let serving = test_host_holding(
        serving_state.path(),
        &serving_key,
        &serving_cert,
        Arc::clone(&keys),
    )
    .await;
    let created = serving
        .workspaces()
        .create("Layout")
        .await
        .expect("a workspace is created");
    let workspace = created.workspace.clone();
    let (key, cert) = device_cert(
        &SigningKey::from_bytes(&[21; 32]),
        "laptop",
        DeviceCapabilities::member(),
    );
    let issued = serving
        .workspaces()
        .pre_admit(
            &serving_cert,
            PreAdmitRequest {
                request_id: [21; 32],
                grant: signed_pre_admission(&workspace, &[21; 8]),
                recipient_user_public_key: Some(cert.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .expect("the serving device issues an invitation");
    let invitation = tilo_workspace_join::encode_invitation_text(&issued.signed_invitation);

    // This device's service acts as this device, as a desktop's does, and takes part in the
    // workspace's groups with the keys its key service hands it.
    let member = test_host_holding(member_state.path(), &key, &cert, Arc::clone(&keys)).await;
    let copies = member.workspaces().clone();
    copies.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    assert_eq!(
        copies
            .join_member(&invitation)
            .await
            .expect("the invitation is redeemed")
            .to_string(),
        workspace
    );
    let route = collab_types::DocumentRoute {
        app_id: DESKTOP_APP.into(),
        cluster_id: workspace.clone(),
        document: DESKTOP_DOCUMENT.into(),
    };
    let sealed = copies
        .own_route_keys(&route, true)
        .await
        .expect("the device's key service answers")
        .expect("the group opens");

    let mut told = copies.document_writes();
    let mut layout = automerge::AutoCommit::new();
    layout
        .put(automerge::ROOT, "front", "Main")
        .expect("the layout's front");
    copies
        .own_write(
            &workspace,
            (DESKTOP_APP, DESKTOP_DOCUMENT),
            None,
            &layout.save(),
            true,
            true,
            Some(&sealed),
        )
        .await
        .expect("the layout is written");
    let told = loop {
        let write = told
            .try_recv()
            .expect("the copy tells its followers its own write");
        if write.app == DESKTOP_APP && write.record == DESKTOP_DOCUMENT {
            break write;
        }
    };
    assert_eq!(told.workspace, workspace);
    waiting_front(&copies, &workspace, "Main").await;
    let heads = layout.get_heads();
    layout
        .put(automerge::ROOT, "front", "Moved")
        .expect("the layout's front moves");
    // Committed as the device's own edit, naming the person it is for: a change that names no
    // one is refused.
    layout.commit_with(
        automerge::transaction::CommitOptions::default().with_message(
            crate::workspaces::authored::own_edit(&copies.signing_device().cert, &layout),
        ),
    );
    copies
        .own_write(
            &workspace,
            (DESKTOP_APP, DESKTOP_DOCUMENT),
            None,
            &layout.save_after(&heads),
            false,
            false,
            Some(&sealed),
        )
        .await
        .expect("the change is written");
    waiting_front(&copies, &workspace, "Moved").await;

    // The service after a restart reads the copy back.
    drop(copies);
    member.shutdown().await;
    let member = test_host_holding(member_state.path(), &key, &cert, keys).await;
    let copies = member.workspaces().clone();
    copies.set_member_device(Arc::new(MemberDevice {
        cert,
        signer: Arc::new(key),
    }));
    waiting_front(&copies, &workspace, "Moved").await;
    drop(copies);
    member.shutdown().await;
}

/// Copy the tree at `from` to `to`, as a machine's disk is copied while it is off.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A machine copied from the disk of the device serving a workspace keeps the workspace's files
/// and comes up as a device of its own. It keeps answering the workspace from its copy while its
/// source serves it, and takes the workspace in as a member copy of the source once the source
/// admits its device, so what it reads and writes reaches the workspace.
#[tokio::test]
async fn a_copied_disk_holds_its_workspace_as_a_member_copy_once_the_source_admits_it() {
    let source_state = tempfile::tempdir().unwrap();
    let copy_state = tempfile::tempdir().unwrap();
    let (serving_key, serving_cert) = hosting_device();
    let source = test_host(source_state.path(), &serving_key, &serving_cert).await;
    let created = source
        .workspaces()
        .create("Shared")
        .await
        .expect("a workspace is created");
    let branch = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop branch",
        DeviceCapabilities::member(),
    );
    let issued = source
        .workspaces()
        .pre_admit(
            &serving_cert,
            PreAdmitRequest {
                request_id: [31; 32],
                grant: signed_pre_admission(&created.workspace, &[31; 8]),
                recipient_user_public_key: Some(branch.1.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .expect("the source issues an invitation");
    let invitation = tilo_workspace_join::encode_invitation_text(&issued.signed_invitation);
    copy_dir(source_state.path(), copy_state.path());

    // The copy comes up as a device of its own, as a branched machine does.
    let copy = test_host(copy_state.path(), &branch.0, &branch.1).await;
    let branch_device = branch.1.device_public_key;
    copy.workspaces().set_member_device(Arc::new(MemberDevice {
        cert: branch.1,
        signer: Arc::new(branch.0),
    }));
    assert!(
        copy.workspaces().state(&created.workspace).await.is_some(),
        "the copy answers the workspace from its copy while its source serves it"
    );
    assert!(
        !copy
            .workspaces()
            .is_member(&created.workspace)
            .await
            .unwrap(),
        "and holds it as no member copy until its source admits its device"
    );

    copy.workspaces()
        .join_member(&invitation)
        .await
        .expect("the source takes the copy's device in");
    assert!(
        copy.workspaces()
            .is_member(&created.workspace)
            .await
            .unwrap(),
        "the copy holds the workspace as a member copy of its source from then on"
    );
    let state = copy
        .workspaces()
        .state(&created.workspace)
        .await
        .expect("the member copy is held");
    assert_eq!(
        state.governance().workspace_name().as_deref(),
        Some("Shared")
    );
    // Before any restart, what the copy writes goes under its own device's actor, which the
    // workspace reads as that device's: never as a host the workspace does not list.
    let generation =
        tilo_peer_state::workspace::base::generation(state.admitted_workspace().unwrap());
    assert_eq!(
        state.workspace_actor_for(&branch_device),
        tilo_peer_state::workspace_device_actor_at(&branch_device, generation),
        "the member copy writes as its device"
    );
}

/// The device's own writes of `workspace`'s records, each as the role that keeps it writes it:
/// the Files tree's record as the mount writes it (its derived founding and the mount's edit,
/// then the whole record again with the next edit), the shared desktop as the layout writes it
/// (the whole record each time, a view asked for in it), and the vault as Passwords keeps an
/// entry and then another. None of the tree's or the layout's changes is a store's stamp.
#[cfg(feature = "files")]
async fn write_as_the_devices_roles(owners: &super::super::Workspaces, workspace: &str) {
    use automerge::transaction::CommitOptions;
    use tilo_automerge::ApplyIncoming as _;
    use tilo_desktop_model::ownership::{DESKTOP_APP, DESKTOP_DOCUMENT, DESKTOP_KIND};

    let person = hex::encode(owners.signing_device().cert.user_public_key);
    let member = tilo_actions::MemberId::person(person.clone());
    let (app, kind) = (fs_protocol::tree::FILES_APP, fs_protocol::tree::TREE_KIND);
    let record = fs_protocol::tree::chunk_document_id(0);
    let mut tree = automerge::AutoCommit::new();
    tree.apply_incoming([fs_protocol::tree::founding(workspace, &record).unwrap()])
        .unwrap();
    for (chunk, kind) in [(1, Some(kind)), (2, None)] {
        fs_protocol::tree::list_chunk(&mut tree, chunk).unwrap();
        tree.commit_with(CommitOptions::default().with_message(
            tilo_actions::ActionContext::whole_edit_by(
                &tilo_actions::Acting::member(member.clone()),
                &tree,
            ),
        ));
        owners
            .own_record_write(workspace, (app, kind, &record), &tree.save_after(&[]), None)
            .await
            .expect("the workspace takes the tree's write");
    }

    let mut layout = tilo_desktop_model::record::founded(workspace).unwrap();
    for (asked, kind) in [("files", Some(DESKTOP_KIND)), ("notes", None)] {
        let view = tilo_desktop_model::asked::AskedView {
            app_id: format!("so.tilo.{asked}"),
            title: asked.to_owned(),
            document: String::new(),
            person: person.clone(),
            opened_by: None,
        };
        tilo_desktop_model::asked::ask(&mut layout, &format!("{person}:{asked}:"), &view).unwrap();
        layout.commit_with(CommitOptions::default().with_message(
            tilo_desktop_model::shared_resource::housekeeping_message(&person, &layout),
        ));
        owners
            .own_record_write(
                workspace,
                (DESKTOP_APP, kind, DESKTOP_DOCUMENT),
                &layout.save(),
                None,
            )
            .await
            .expect("the workspace takes the layout's write");
    }

    for (title, password) in [("Example", "correct horse"), ("Other", "battery staple")] {
        let vault = owners.open_vault(workspace).await.unwrap();
        owners
            .write_vault(
                &vault,
                vec![accounts::vault_items::VaultChange::Keep(
                    accounts::SecretItem::login(title, "ada", password),
                )],
                None,
                None,
            )
            .await
            .expect("the workspace takes the vault's write");
    }
}

/// The device serving a workspace that runs Files, Passwords and the desktop from their packages
/// writes their records as its own roles do, sealed: the Files tree, the shared desktop and the
/// vault. The workspace takes every write, and a member device opens them and reads what they
/// hold.
#[cfg(feature = "files")]
#[tokio::test]
async fn the_records_a_devices_roles_write_are_taken_and_opened_by_a_member() {
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "the_records_a_devices_roles_write_are_taken_and_opened_by_a_member",
    ) {
        return;
    }
    super::super::fixtures::decide_as_a_daemon();
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Roles", 49).await;
    let workspace = created.workspace.clone();
    for (app, _) in super::super::fixtures::DEVICE_WRITERS {
        super::super::fixtures::install_app(serving.workspaces(), &workspace, app)
            .await
            .expect("the workspace runs the app");
    }
    write_as_the_devices_roles(serving.workspaces(), &workspace).await;

    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let workspace_id = copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let read = |app: &'static str, record: String| {
        let (copies, workspace) = (copies.clone(), workspace.clone());
        async move {
            copies
                .resource_document(&workspace, app, &record)
                .await
                .expect("the record reads")
                .map(|bytes| automerge::AutoCommit::load(&bytes).expect("the record opens"))
        }
    };
    tilo_test_env::within("the member opens every write", async {
        loop {
            let tree = read(
                fs_protocol::tree::FILES_APP,
                fs_protocol::tree::chunk_document_id(0),
            )
            .await;
            let layout = read(
                tilo_desktop_model::ownership::DESKTOP_APP,
                tilo_desktop_model::ownership::DESKTOP_DOCUMENT.to_owned(),
            )
            .await;
            let vault = copies.open_vault(&workspace).await;
            if tree.is_some_and(|tree| fs_protocol::tree::listed_chunks(&tree) == [1, 2])
                && layout.is_some_and(|layout| tilo_desktop_model::asked::asked(&layout).len() == 2)
                && vault.is_ok_and(|vault| vault.entries().len() == 2)
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    drop(copies);
    member.shutdown().await;
    serving.shutdown().await;
}

/// Waits until `workspaces`' copy of `workspace` admits by the apps its own store holds, which
/// run `version` of the notes app (`None`: none) and say it ran.
async fn reads_its_stores_apps(
    workspaces: &super::Workspaces,
    workspace: &str,
    version: Option<&str>,
) {
    tilo_test_env::within("the copy admits by the apps its store holds", async {
        loop {
            let (read, held) = {
                let state = workspaces.workspace(workspace).await.unwrap();
                let hosted = state.lock().await;
                (hosted.peer().apps(), hosted.apps_in_store())
            };
            let running = read
                .running()
                .get(NOTES_APP)
                .map(|installed| installed.release.version.clone());
            // The app ran, installed now or not: a change of its records is set aside, never
            // refused.
            if held.as_ref() == Some(&*read)
                && running.as_deref() == version
                && !read.ran(NOTES_APP).is_empty()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
}

const NOTES_APP: &str = "so.tilo.notes";

/// The apps a workspace runs are records of its store. Installing, uninstalling and undoing the
/// uninstall each leave both devices, running in this one process, admitting by the apps their
/// own store holds, and so does the member's copy opening again.
#[tokio::test]
async fn every_copy_admits_by_the_apps_its_own_store_holds() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Apps", 61).await;
    let workspace = created.workspace.clone();
    let workspace_id = WorkspaceId::parse(&workspace).expect("a workspace id");
    let member = member_service(member_state.path(), device.clone()).await;
    let copies = member.workspaces().clone();
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let host = serving.workspaces();
    let installed = tilo_peer_state::InstalledApp {
        release: tilo_peer_state::workspace_membership::AppRelease {
            app: NOTES_APP.into(),
            version: "1.0.0".into(),
            surface: hex::encode([5; 32]),
            package: "00".repeat(32),
            publisher: "00".repeat(32),
            payload: tilo_peer_state::workspace_membership::AppPayload::Tapp,
            ..tilo_peer_state::workspace_membership::AppRelease::default()
        },
        installed_by: hex::encode(host.signing_device().cert.user_public_key),
        installed_at_ns: 1,
    };

    host.write_app_records(&workspace, vec![(NOTES_APP.into(), Some(installed))], false)
        .await
        .expect("the owner installs the app");
    reads_its_stores_apps(host, &workspace, Some("1.0.0")).await;
    reads_its_stores_apps(&copies, &workspace, Some("1.0.0")).await;

    let uninstall = host
        .write_app_records(&workspace, vec![(NOTES_APP.into(), None)], false)
        .await
        .expect("the owner uninstalls it");
    reads_its_stores_apps(host, &workspace, None).await;
    reads_its_stores_apps(&copies, &workspace, None).await;

    host.undo_apps_change(&workspace, &uninstall)
        .await
        .expect("the uninstall is taken back");
    reads_its_stores_apps(host, &workspace, Some("1.0.0")).await;
    reads_its_stores_apps(&copies, &workspace, Some("1.0.0")).await;

    drop(copies);
    member.shutdown().await;
    let reopened = member_service(member_state.path(), device).await;
    reads_its_stores_apps(reopened.workspaces(), &workspace, Some("1.0.0")).await;
    reopened.shutdown().await;
    serving.shutdown().await;
}

/// A hint to keep in a member copy's file: what is read back is what was kept, whether or not it
/// reaches a device.
fn kept_hint() -> tilo_workspace_join::TransportHint {
    let (_, cert) = super::super::fixtures::device_cert(
        &SigningKey::from_bytes(&[3; 32]),
        "home",
        DeviceCapabilities::member(),
    );
    tilo_workspace_join::TransportHint {
        kind: "iroh".to_owned(),
        opaque_json: "{}".to_owned(),
        host: cert,
        service_public_key: [4; 32],
        host_signature: [5; 64],
    }
}

// A member copy's file keeps whether the copy caught up once, and one written before it kept
// that ends after whether it is still to be listed: it reads as a copy that has not caught up,
// and keeps its listing when it is kept caught up.
#[test]
fn a_member_file_keeps_that_its_copy_caught_up_and_an_older_one_reads_as_not() {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("workspace");
    let hint = kept_hint();
    let older = postcard::to_stdvec(&(hint.clone(), true)).unwrap();
    std::fs::write(path.with_extension(super::MEMBER), older).unwrap();
    let read = super::member_file(&path)
        .unwrap()
        .expect("the older file reads");
    assert_eq!(read.hint, hint);
    assert!(read.listing_due, "the older file keeps its listing");
    assert!(
        !read.caught_up,
        "the older file says its copy has not caught up"
    );
    super::keep_caught_up(&path).unwrap();
    let read = super::member_file(&path).unwrap().expect("the file reads");
    assert!(read.caught_up, "the copy caught up");
    assert!(
        read.listing_due,
        "keeping that it caught up keeps its listing"
    );
    super::mark_listing(&path, &hint, false).unwrap();
    let read = super::member_file(&path).unwrap().expect("the file reads");
    assert!(read.caught_up, "listing it keeps that it caught up");
    assert!(!read.listing_due);
}

// A member copy's file that does not decode says nothing of which device the copy syncs with:
// the copy does not open, with the file and why, and the file stays for a person to look at. It
// is never taken for this device's own copy.
#[test]
fn a_member_file_that_does_not_decode_fails_with_the_file_and_why() {
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("workspace");
    let file = path.with_extension(super::MEMBER);
    std::fs::write(&file, [0xff_u8; 3]).unwrap();
    let error = super::member_of(&path).expect_err("the copy does not open");
    assert!(
        error.contains(&file.display().to_string()) && error.contains("does not decode"),
        "{error}"
    );
    assert!(file.exists(), "the file stays");
    assert!(
        super::listing_due(&path).is_err(),
        "nothing is read of the file"
    );
}

/// A retire this device's store carries out behind the app's ask is admitted as the write it is:
/// one it may not sign as this device is refused, and the app's next ask hears why — the app is
/// never left waiting on a field that will not be dropped.
#[cfg(feature = "apps")]
#[tokio::test]
async fn a_retire_refused_behind_the_apps_ask_is_told_to_the_next() {
    const APP: &str = "test.retiring";
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Retiring", 43).await;
    let workspace = created.workspace.clone();
    let member = member_service(member_state.path(), device.clone()).await;
    let copies = member.workspaces().clone();
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    declare_naming_kind(serving.workspaces(), APP);
    declare_naming_kind(member.workspaces(), APP);
    runs_app(serving.workspaces(), &workspace, APP)
        .await
        .expect("the workspace runs the app");
    // The copy reads the version the workspace runs, so the ask goes to the store rather than
    // waiting for the build.
    let surface = collab_types::app_surface::hash_of(APP).expect("the app has a surface");
    let reading = copies.clone();
    let id = WorkspaceId::parse(&workspace).unwrap();
    tilo_test_env::within(
        "the member copy reads the app the workspace runs",
        async move {
            loop {
                if reading
                    .copy_now(id)
                    .is_some_and(|copy| copy.peer.running_surface(APP) == Some(surface))
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        },
    )
    .await;
    // A caller that is another device: the store signs its writes as the device it is, and
    // refuses one naming somebody else.
    let (_, other) = device_cert(
        &SigningKey::from_bytes(&[7; 32]),
        "phone",
        DeviceCapabilities::member(),
    );
    let caller =
        tilo_actions::remote::Caller::authenticated(other.user_public_key, other.device_public_key)
            .in_workspace(&workspace);
    let context =
        tilo_broker_core::services::ResourceRequestContext::authenticated(APP, &workspace, caller)
            .of_app_process();
    let command = collab_types::store::wire::Command::Retire {
        app: APP.to_owned(),
        active_ids: Vec::new(),
        active_names: Vec::new(),
        retired: vec![("Kept.name".to_owned(), "f0002".to_owned())],
        surface: Some(surface),
        invoker: hex::encode(other.user_public_key),
    };
    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        member.workspaces().resource_command(
            tilo_broker_core::services::Decided::by_the_test_device(
                context.clone(),
                command.clone(),
            ),
        ),
    )
    .await
    .expect("the ask is answered while the app waits")
    .expect("the ask is taken");
    assert!(
        matches!(
            answered,
            collab_types::store::wire::Reply::Retire { waiting: true, .. }
        ),
        "the fields are not dropped yet: {answered:?}"
    );
    let told = tilo_test_env::within("the refusal reaches the app's next ask", async {
        loop {
            if let Err(refusal) = member
                .workspaces()
                .resource_command(tilo_broker_core::services::Decided::by_the_test_device(
                    context.clone(),
                    command.clone(),
                ))
                .await
            {
                return refusal;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        told.contains("certified caller"),
        "the app hears why the retire could not be made: {told}"
    );
    drop(serving);
}

/// A short link names its invitation at the host that keeps it, with the routes to ask it at:
/// the device fetches the bytes the link names and joins with them exactly as with the
/// invitation's own text.
#[tokio::test]
async fn a_device_joins_through_the_short_link_its_host_keeps() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (_serving, device, created, invitation) = shared(serving_state.path(), "Short", 13).await;
    let signed =
        tilo_workspace_join::invitation_bytes(&invitation).expect("the invitation's bytes read");
    let now = tilo_clock::unix_now_ns();
    let short = tilo_peer_state::join_transport::retained_invitation_link(&signed, now)
        .expect("the host makes its short link");
    let member = member_service(member_state.path(), device).await;
    let entered = member
        .workspaces()
        .join_member(&short)
        .await
        .expect("the short link is redeemed at its host");
    assert_eq!(entered.to_string(), created.workspace);
}

/// A short link whose host answers nowhere is answered in words on the joining side, never as
/// a dial timeout: the person reads what stands in the way of the link.
#[tokio::test]
async fn a_short_link_whose_host_is_unreachable_is_answered_in_words() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (_serving, device, _created, invitation) = shared(serving_state.path(), "Lonely", 14).await;
    let signed =
        tilo_workspace_join::invitation_bytes(&invitation).expect("the invitation's bytes read");
    let now = tilo_clock::unix_now_ns();
    let short = tilo_peer_state::join_transport::retained_invitation_link(&signed, now)
        .expect("the host makes its short link");
    let mut locator =
        tilo_workspace_join::native::InvitationLink::parse(&short).expect("the short link reads");
    locator.service = [0xAB; 32];
    let nowhere = locator.to_link().expect("the link is still a link");
    let member = member_service(member_state.path(), device).await;
    let refused = member
        .workspaces()
        .join_member(&nowhere)
        .await
        .expect_err("no host answers");
    assert!(
        refused.starts_with("the invitation's host could not be reached"),
        "the refusal is in words: {refused}"
    );
}

/// A page link is read without the network: the invitation's own text under its `invite=`
/// parameter is redeemed as it stands, and the site's secret alone is answered in words, since
/// only the site hands that invitation over.
#[test]
fn a_page_link_is_read_as_the_invitation_it_carries() {
    let signed = b"an invitation's own bytes";
    let text = tilo_workspace_join::encode_invitation_text(signed);
    let page = format!("https://tilo.example/#/w/abc?invite={text}");
    match super::invitation_source(&page) {
        Ok(super::InvitationSource::PageSecret(secret)) => assert_eq!(secret, text),
        other => panic!("the page link carries the invitation's text: {other:?}"),
    }
    let bearer = tilo_workspace_join::native::bearer_text(signed);
    let site = format!("https://tilo.example/#/w/abc?invite={bearer}");
    assert!(
        matches!(super::invitation_source(&site), Err(words) if words == super::SITE_ONLY_LINK),
        "a site's secret is answered in words"
    );
    let own = tilo_workspace_join::native_invitation_link(signed);
    assert!(
        matches!(
            super::invitation_source(&own),
            Ok(super::InvitationSource::Text)
        ),
        "the invitation's own link is its text"
    );
}

/// Both devices read the other person in the members resource an app reads: the host names the
/// joiner and the joiner names the host, each through the one `workspace/members` read a window's
/// store answers.
#[tokio::test]
async fn both_devices_read_each_other_in_the_workspace_members_resource() {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Both", 15).await;
    let owner = hex::encode(serving.host().device_cert().user_public_key);
    let joiner = hex::encode(device.1.user_public_key);
    let member = member_service(member_state.path(), device).await;
    member
        .workspaces()
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    for (side, workspaces, reader) in [
        ("host", serving.workspaces(), owner.clone()),
        ("member", member.workspaces(), joiner.clone()),
    ] {
        let command = collab_types::store::wire::Command::Content {
            kind: tilo_resource_store::WORKSPACE_MEMBERS_KIND.to_owned(),
            id: tilo_resource_store::WORKSPACE_MEMBERS_ID.to_owned(),
        };
        let reply = workspaces
            .resource_read(&created.workspace, &reader, &command)
            .await
            .expect("the members resource reads");
        let collab_types::store::wire::Reply::Content(Some(content)) = reply else {
            panic!("{side} read {reply:?}");
        };
        let people = content
            .get("people")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let people: Vec<String> = people
            .iter()
            .map(|row| serde_json::to_string(row).unwrap_or_default())
            .collect();
        let named = |person: &str| people.iter().any(|row| row.contains(person));
        assert!(named(&owner), "{side} names the owner: {people:?}");
        assert!(named(&joiner), "{side} names the joiner: {people:?}");
    }
}

/// Probe: a member's first folder change, in a workspace whose serving device made no folder
/// change yet. `before_join` opens the folder before the invitation is redeemed (the fixture's
/// order); otherwise it opens once the copy caught up (a daemon starting a folder for a
/// workspace it already holds).
#[cfg(feature = "files")]
async fn probe_member_first_folder_change(before_join: bool, seed: u8) {
    let serving_state = tempfile::tempdir().unwrap();
    let member_state = tempfile::tempdir().unwrap();
    let (serving, device, created, invitation) = shared(serving_state.path(), "Probe", seed).await;
    let (member_key, member_cert) = device;
    let workspace_id =
        WorkspaceId::parse(&created.workspace).expect("the serving device's workspace id");
    let member = member_service(member_state.path(), (member_key, member_cert.clone())).await;
    let copies = member.workspaces().clone();
    let kept = tempfile::tempdir().unwrap();
    let store = Arc::new(
        tilo_fs::ContentStore::open(kept.path().join("content"))
            .await
            .expect("a content store for the folder"),
    );
    let open = || async {
        crate::files::start(
            &copies,
            workspace_id,
            &kept.path().join("tree"),
            member_cert.device_public_key,
            Some(Arc::clone(&store)),
            Some(crate::content::fixtures::hosts(false, false).a),
        )
        .await
        .expect("the folder opens")
    };
    let early = if before_join {
        Some(open().await)
    } else {
        None
    };
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    catching_up(&copies, workspace_id).await;
    let folder = match early {
        Some(folder) => folder,
        None => open().await,
    };
    let made = folder
        .change(None, |tree| {
            tree.create_dir(
                tilo_fs::namespace::ROOT_INO,
                "Probe",
                tilo_clock::unix_now_ms(),
            )
            .ok_or_else(|| "the folder could not be made".to_owned())
        })
        .await;
    assert!(
        made.is_ok(),
        "the member's first folder change is taken: {made:?}"
    );
    assert!(
        !folder
            .status()
            .stuck
            .iter()
            .any(|waiting| matches!(waiting, tilo_fs::tree_sync::Waiting::Refused(_))),
        "the workspace refused nothing: {:?}",
        folder.status().stuck
    );
    drop(folder);
    drop(copies);
    drop(serving);
    member.shutdown().await;
}

#[cfg(feature = "files")]
#[tokio::test]
async fn probe_member_first_folder_change_folder_opened_before_join() {
    probe_member_first_folder_change(true, 61).await;
}

#[cfg(feature = "files")]
#[tokio::test]
async fn probe_member_first_folder_change_folder_opened_after_join() {
    probe_member_first_folder_change(false, 62).await;
}

/// A member's folder opened before its workspace arrived reads the tree the serving device
/// wrote, with nothing asking for it again on a clock: each record reaches the copy as a
/// checkpoint whose frames land in turn, and the answer that says the workspace holds it is the
/// word that reads it here.
#[cfg(feature = "files")]
#[tokio::test]
async fn a_folder_reads_the_tree_its_workspace_arrives_with() {
    use tilo_fs::tree_sync::TreeSync;
    use tilo_lock::MutexRecover as _;
    async fn folder(on: &super::Workspaces, at: &std::path::Path, ws: &str) -> TreeSync {
        let workspace = WorkspaceId::parse(ws).expect("the workspace's id");
        let device = on.device_cert().device_public_key;
        crate::files::start(on, workspace, at, device, None, None)
            .await
            .expect("it opens")
    }
    let (serving_state, member_state) =
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (serving, device, created, invitation) = shared(serving_state.path(), "Arriving", 47).await;
    let ws = created.workspace.as_str();
    let there = serving_state.path().join("there");
    let there = folder(serving.workspaces(), &there, ws).await;
    let put =
        |tree: &mut tilo_fs::Namespace| tree.create_file(tilo_fs::ROOT_INO, "a.md", None, 1, 1);
    there
        .change(None, |tree| put(tree).ok_or_else(String::new))
        .await
        .expect("put");
    there
        .wait_sent(std::time::Duration::from_secs(30))
        .await
        .expect("the file goes out");
    let member = member_service(member_state.path(), device).await;
    let copies = member.workspaces().clone();
    let here = folder(&copies, &member_state.path().join("here"), ws).await;
    copies
        .join_member(&invitation)
        .await
        .expect("the invitation is redeemed");
    let mut status = here.status_changes();
    let read = tilo_test_env::within("the member's folder reads", status.wait_for(|s| s.opened));
    read.await.expect("it reads");
    assert!(here.namespace.lock_recover().entry_at("a.md").is_some());
    drop((here, there, copies));
    member.shutdown().await;
}
