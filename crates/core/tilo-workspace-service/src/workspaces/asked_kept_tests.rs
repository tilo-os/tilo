//! The mark a device that keeps the person's root writes into a workspace's record of asked
//! calls reaches the device that asked: the record is how the answer travels, so a mark that
//! stays where it was written leaves the asker waiting for a root that already ran the call.

#![allow(
    clippy::too_many_lines,
    reason = "one test is one transcript between two devices, read in the order it happened"
)]

use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use tilo_user_identity::DeviceCapabilities;

use crate::workspaces::fixtures::{
    RootIn, TestGroupKeys, device_cert, hosting_device, persons_root, test_host_holding,
    test_host_holding_as_member,
};

/// The call this test keeps for the root, as the asker asks it, and the invocation it is.
fn asked_request() -> tilo_actions::remote::InvokeRequest {
    tilo_actions::remote::InvokeRequest::plain(
        tilo_server_protocol::device_tickets::target("issue"),
        serde_json::Map::new(),
    )
}

/// Read through the workspace's store, independently of the pending card in memory.
async fn stored(
    workspaces: &super::Workspaces,
    workspace: &str,
    invocation: tilo_actions::InvocationId,
) -> tilo_actions::remote::asked::KeptAsk {
    tilo_test_env::within("the signed question arrives", async {
        loop {
            if let Some(ask) = workspaces.asked_record(workspace, invocation).await {
                return ask;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

/// Ask on this device and check the actual signed write, including whose changes it claims.
async fn question(
    workspaces: &super::Workspaces,
    workspace: &str,
    expected: collab_types::ContentRetention,
) -> tilo_actions::remote::asked::KeptAsk {
    use automerge::{ROOT, ReadDoc as _};
    use tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER;

    let device = workspaces.device_cert();
    let request = asked_request();
    let at = workspaces
        .device_call_records()
        .unwrap()
        .write_asked(
            workspace,
            &super::fixtures::caller(device),
            &request,
            &tilo_actions::remote::asked::AskedFacts::default(),
        )
        .unwrap();
    let ask = stored(workspaces, workspace, request.invocation).await;
    assert_eq!(ask.at, at);
    assert_eq!(ask.person, hex::encode(device.user_public_key));
    let (author, signature) = ask.written_by.as_ref().unwrap();
    assert_eq!(*author, hex::encode(device.device_public_key));
    ed25519_dalek::VerifyingKey::from_bytes(&device.device_public_key)
        .unwrap()
        .verify_strict(
            &ask.signed_bytes(),
            &ed25519_dalek::Signature::from_slice(&hex::decode(signature).unwrap()).unwrap(),
        )
        .unwrap();
    // Marks from another device can arrive after the question. Follow the stored
    // question's change hash to its envelope, independently of author and arrival order.
    let bytes = workspaces
        .resource_document(
            workspace,
            WORKSPACE_INVOCATIONS_PROVIDER,
            super::asked_kept::RECORD,
        )
        .await
        .unwrap()
        .unwrap();
    let change = {
        let doc = automerge::AutoCommit::load(&bytes).unwrap();
        let (_, calls) = doc.get(ROOT, "calls").unwrap().unwrap();
        let (_, op) = doc.get(&calls, &ask.at.record).unwrap().unwrap();
        doc.hash_for_opid(&op).unwrap()
    };
    // The store exposes the change before the writer follows its envelope into
    // the replica. Both steps hold the workspace, so read after that turn ends.
    drop(workspaces.workspace(workspace).await.unwrap().lock().await);
    let history = workspaces
        .state(workspace)
        .await
        .unwrap()
        .publication()
        .sealed_history(
            WORKSPACE_INVOCATIONS_PROVIDER,
            &super::asked_kept::asked_document(),
        );
    let write = history
        .iter()
        .rev()
        .find(|write| write.claims.iter().any(|claim| claim.change == change.0))
        .expect("a signed envelope for this question");
    collab_types::crypto::verify_op(write).unwrap();
    assert_eq!(write.author.as_bytes(), &device.device_public_key);
    assert_eq!(write.encryption.unwrap().retention(), Some(expected));
    if expected == collab_types::ContentRetention::Delta {
        assert_eq!(write.claims.len(), 1);
        assert_eq!(
            write.claims[0].invoker.as_deref(),
            Some(super::fixtures::caller(device).acting())
        );
    }
    ask
}

/// Two people use the same foreground workspace. Each must be able to ask a question after
/// the other wrote one, without acquiring the right to answer or write as that other person.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn questions_from_different_people_keep_their_own_signatures_across_a_restart() {
    use super::asked_kept::{KIND, RECORD};
    use super::fixtures::{caller, member_service, settled, shared};
    use automerge::{ROOT, ReadDoc as _, transaction::Transactable as _};
    use collab_types::ContentRetention::{Checkpoint, Delta};
    use tilo_actions::remote::ActionCallError;
    use tilo_actions::remote::asked::{Offer, Resolve};
    use tilo_remote_actions::asked::{ANSWERED, NOT_YOURS};

    let home = tempfile::tempdir().unwrap();
    let away = tempfile::tempdir().unwrap();
    let (host, device, created, invitation) = shared(home.path(), "Studio", 34).await;
    let workspace = &created.workspace;
    let owner = host.workspaces();
    let owner_caller = caller(owner.device_cert());
    let member_caller = caller(&device.1);
    assert_ne!(
        owner.device_cert().user_public_key,
        device.1.user_public_key
    );

    // A joining member receives existing questions, including a second same-person write.
    let earlier = question(owner, workspace, Checkpoint).await;
    let first = question(owner, workspace, Checkpoint).await;
    let joined = member_service(away.path(), device.clone()).await;
    let member = joined.workspaces();
    member.join_member(&invitation).await.unwrap();
    assert_eq!(
        stored(member, workspace, first.request.invocation).await,
        first
    );

    let second = question(member, workspace, Delta).await;
    assert_eq!(
        stored(owner, workspace, second.request.invocation).await,
        second
    );
    let third = question(owner, workspace, Delta).await;
    assert_eq!(
        stored(member, workspace, third.request.invocation).await,
        third
    );

    let decline = Resolve {
        resolution: Offer::Decline,
        ..Resolve::default()
    };
    let cards = member.asked_store().unwrap();
    assert!(matches!(
        settled(cards.resolve(&second.at, &owner_caller, &decline)).await,
        Err(ActionCallError::Refused { reason }) if reason == NOT_YOURS
    ));
    assert!(cards.kept_ask(&second.at).is_some());
    drop(cards);

    // A new change claiming the other person's edit without their signed invocation still
    // fails. Merely switching the envelope to a delta must never legitimize that claim.
    let refused = owner
        .author_record(
            workspace,
            (
                tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
                KIND,
                RECORD,
            ),
            |doc| {
                let (_, calls) = doc.get(ROOT, "calls").unwrap().unwrap();
                doc.delete(&calls, &second.at.record).unwrap();
                let message =
                    tilo_actions::ActionContext::whole_edit_by(member_caller.acting(), doc);
                doc.commit_with(
                    automerge::transaction::CommitOptions::default().with_message(message),
                );
                Ok(())
            },
        )
        .await;
    assert!(refused.is_err());
    assert_eq!(
        owner
            .asked_record(workspace, second.request.invocation)
            .await,
        Some(second.clone())
    );

    let cards = member.asked_store().unwrap();
    settled(cards.resolve(&second.at, &member_caller, &decline))
        .await
        .unwrap();
    assert!(matches!(
        settled(cards.resolve(&second.at, &member_caller, &decline)).await,
        Err(ActionCallError::Refused { reason }) if reason == ANSWERED
    ));
    drop(cards);
    tilo_test_env::within("only the member's answered question is removed", async {
        while owner
            .asked_record(workspace, second.request.invocation)
            .await
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    // A member relaunches on the same store and can ask again, even though their last
    // question is gone. Their earlier signed edit still belongs to the record's history.
    joined.shutdown().await;
    let reopened = member_service(away.path(), device).await;
    let member = reopened.workspaces();
    for ask in [&earlier, &first, &third] {
        assert_eq!(
            stored(member, workspace, ask.request.invocation).await,
            *ask
        );
    }
    assert!(
        member
            .asked_record(workspace, second.request.invocation)
            .await
            .is_none()
    );
    let fourth = question(member, workspace, Delta).await;
    assert_eq!(
        stored(owner, workspace, fourth.request.invocation).await,
        fourth
    );
    reopened.shutdown().await;
    host.shutdown().await;
}

/// The device that asks keeps a call for the person's root, the root's device takes it and marks
/// it, and the asker reads that mark.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mark_the_root_writes_reaches_the_device_that_asked() {
    // The device that asks, hosting the workspace: its record of asked calls is kept here.
    let asking_state = tempfile::tempdir().unwrap();
    let (asking_key, asking_cert) = hosting_device();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    let workspace = asking.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    // The root's device is admitted here, so this host serves an address to reach it at.
    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    asking
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("the root's device is admitted to the workspace");
    let at = asking
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the root's device")
        .remove(0);
    // The root's device keeps a copy of the workspace and runs what waits for the root.
    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    // The group lets the root's device in before it holds the workspace, as the person's key
    // service does: a device that started holding it first would found a genesis of the group's
    // own, which the asker's keys never learn of, and nothing either wrote would open for the other.
    root_keys.hand_every_member_of(&asking_keys, &workspace);
    let kept = root.workspaces().hold_as_members([(id, vec![at])]).await;
    assert!(
        kept.is_empty(),
        "the root's device keeps the workspace: {kept:?}"
    );
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");

    // The asker keeps a call for the root, and waits for a device that keeps the root to reach it.
    let request = tilo_actions::remote::InvokeRequest::plain(
        tilo_server_protocol::device_tickets::target("issue"),
        serde_json::Map::new(),
    );
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(60), Duration::from_secs(300)),
                    None,
                )
                .await;
        })
    };
    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    waiting.abort();
    assert!(
        reached,
        "the mark the root wrote into the asked record reached the device that asked"
    );
}

/// The asker and the root mark one call each, both writes made before the other's reaches its
/// device, and the merge keeps both: a mark is a change of its own, never a replacement of the
/// call it is written beside.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn marks_written_at_once_by_the_asker_and_the_root_are_both_read() {
    let asking_state = tempfile::tempdir().unwrap();
    let (asking_key, asking_cert) = hosting_device();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    let workspace = asking.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    asking
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("the root's device is admitted to the workspace");
    let at = asking
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the root's device")
        .remove(0);
    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    // Let in before it holds the workspace, as above.
    root_keys.hand_every_member_of(&asking_keys, &workspace);
    root.workspaces().hold_as_members([(id, vec![at])]).await;
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");
    // The asker keeps the call, and the root's mark reaches it.
    let request = asked_request();
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(60), Duration::from_secs(300)),
                    None,
                )
                .await;
        })
    };
    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    // The asker stops waiting, so the end it writes below is this test's own.
    waiting.abort();
    assert!(reached, "the root's mark reaches the asker");
    // The root's link goes: the asker ends the call on the copy it holds, without the mark the
    // root wrote, and only then do the two copies meet again.
    root.workspaces().set_member_link(id, false);
    asking
        .workspaces()
        .asked_store()
        .expect("the asker keeps asked calls")
        .settle_for(
            invocation,
            tilo_actions::InvocationUpdate::Cancelled {
                invocation,
                message: Some("the answer took longer than the caller waits".to_owned()),
            },
        );
    root.workspaces().set_member_link(id, true);
    let merged = tilo_test_env::within("the asker reads both marks", async {
        loop {
            if let Some(ask) = asking
                .workspaces()
                .asked_record(&workspace, invocation)
                .await
                && ask.seen.is_some()
                && ask.outcome.is_some()
            {
                break ask;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        merged.seen.is_some(),
        "the mark the root wrote is on the call the asker reads"
    );
    assert!(
        merged.outcome.is_some(),
        "the end the asker wrote is on the call the asker reads"
    );
}

/// The root's device starts holding the workspace before the group lets it in, so it founds a
/// genesis of its own, which loses: it opens nothing the asker wrote, and what the asker makes
/// again when asked is sealed under keys the root does not hold yet. Once the keys that won reach
/// the root, it reads the call, and the mark it writes reaches the asker.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mark_reaches_the_asker_when_the_root_holds_the_keys_that_won_late() {
    let asking_state = tempfile::tempdir().unwrap();
    let (asking_key, asking_cert) = hosting_device();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    let workspace = asking.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    asking
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("the root's device is admitted to the workspace");
    let at = asking
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the root's device")
        .remove(0);
    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    let kept = root.workspaces().hold_as_members([(id, vec![at])]).await;
    assert!(
        kept.is_empty(),
        "the root's device keeps the workspace: {kept:?}"
    );
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");
    tilo_test_env::within("the root's device founds a genesis of its own", async {
        while root_keys.founded(&workspace, collab_types::EVERY_MEMBER) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    let request = asked_request();
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(60), Duration::from_secs(300)),
                    None,
                )
                .await;
        })
    };
    // The root asks for writes it cannot open, and they are made again under keys it does not
    // hold yet.
    tilo_test_env::within("the root asks for a write to be made again", async {
        while asking.workspaces().remake_answers().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // The keys that won reach the root's device late.
    root_keys.hand_every_member_of(&asking_keys, &workspace);
    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    waiting.abort();
    assert!(
        reached,
        "the mark the root wrote reached the asker once the root held the keys that won"
    );
}

/// The root's mark lands while the asker's key service is in a pass of its own: the keys are
/// here, the service only answers that it is busy. The asker takes the mark in once the pass is
/// over, as a write whose keys it holds, and reads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mark_that_lands_while_the_askers_key_service_is_busy_reaches_it() {
    let asking_state = tempfile::tempdir().unwrap();
    let (asking_key, asking_cert) = hosting_device();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    let workspace = asking.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();
    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "desk",
        DeviceCapabilities::primary(),
    );
    asking
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("the root's device is admitted to the workspace");
    let at = asking
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the root's device")
        .remove(0);
    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    root_keys.hand_every_member_of(&asking_keys, &workspace);
    root.workspaces().hold_as_members([(id, vec![at])]).await;
    // The asker keeps the call while no device that keeps the root runs what waits for it.
    let request = asked_request();
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(60), Duration::from_secs(300)),
                    None,
                )
                .await;
        })
    };
    tilo_test_env::within("the asker keeps the call", async {
        while asking
            .workspaces()
            .asked_record(&workspace, invocation)
            .await
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // The asker's key service goes into a pass, and the root takes the call up and marks it.
    asking_keys.key_service_in_a_pass(8);
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");
    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    waiting.abort();
    assert!(
        reached,
        "the mark that landed while the asker's key service was busy reached the asker"
    );
}

/// Real server-install topology #1: the root device hosts the person's workspace (and already has
/// prior history on the `asked` record), while the newly enrolled server joins as a member copy
/// and asks a call at root. The root's `seen`, `taken`, and `outcome` must all reach the member.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn host_root_mark_and_outcome_reach_member_asker() {
    let root_state = tempfile::tempdir().unwrap();
    let (root_key, root_cert) = hosting_device();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    let workspace = root.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();

    // Seed prior writes on `asked` before the new member joins, like a real long-lived workspace.
    let prior_req = asked_request();
    let prior_invocation = prior_req.invocation;
    let prior_caller = tilo_actions::remote::Caller::authenticated(
        root_cert.user_public_key,
        root_cert.device_public_key,
    );
    let prior_facts = tilo_actions::remote::asked::AskedFacts::default();
    let prior_wait = {
        let workspaces = root.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            let _ = workspaces
                .ask_at_root(
                    &workspace,
                    (&prior_caller, &prior_req),
                    &prior_facts,
                    (Duration::from_secs(10), Duration::from_secs(10)),
                    None,
                )
                .await;
        })
    };
    tilo_test_env::within("prior asked write lands on root", async {
        while root
            .workspaces()
            .asked_record(&workspace, prior_invocation)
            .await
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    prior_wait.abort();

    // Admit the new server device as a member copy.
    let (asking_key, asking_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "ryzen",
        DeviceCapabilities::primary(),
    );
    root.workspaces()
        .enter(&workspace, (&asking_cert, &asking_key))
        .await
        .expect("the asking device is admitted to the workspace");
    let at = root
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("the host says where it reaches the asking device")
        .remove(0);

    let asking_state = tempfile::tempdir().unwrap();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding_as_member(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    asking_keys.hand_every_member_of(&root_keys, &workspace);
    let kept = asking.workspaces().hold_as_members([(id, vec![at])]).await;
    assert!(
        kept.is_empty(),
        "the asking device keeps the workspace: {kept:?}"
    );
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("the root's device runs what waits for it");

    // The member asks a call at root and waits for `seen`, then the root settles it with an outcome.
    let request = asked_request();
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(30), Duration::from_secs(60)),
                    None,
                )
                .await
        })
    };

    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    assert!(
        reached,
        "the mark the hosting root wrote must reach the member asker"
    );

    // Now the root device resolves/settles the call with a terminal outcome.
    root.workspaces()
        .asked_store()
        .expect("root keeps asked calls")
        .settle_for(
            invocation,
            tilo_actions::InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput {
                    value: Some(serde_json::json!({ "ok": true })),
                    resources: Vec::new(),
                },
            },
        );

    let outcome = tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("member asker receives terminal outcome in time")
        .expect("ask_at_root task did not panic")
        .expect("ask_at_root succeeded with terminal outcome");
    assert!(
        outcome.is_terminal(),
        "member asker received terminal outcome: {outcome:?}"
    );
}

/// Real server-install topology #2: a third server hosts the person's workspace (without holding
/// the root), while both the root device (laptop) and the asking device (new server) join as
/// member copies. The asking device's call must reach the root via the server, and the root's
/// `seen` + terminal `outcome` must travel back through the server to the asking device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn member_root_and_member_asker_exchange_marks_and_outcome_via_server() {
    let server_state = tempfile::tempdir().unwrap();
    let (server_key, server_cert) = hosting_device();
    let server_keys = Arc::new(TestGroupKeys::default());
    let server = test_host_holding(
        server_state.path(),
        &server_key,
        &server_cert,
        Arc::clone(&server_keys),
    )
    .await;
    let workspace = server.workspaces().create("Mine").await.unwrap().workspace;
    let id = tilo_server_protocol::WorkspaceId::parse(&workspace).unwrap();

    let (root_key, root_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "laptop",
        DeviceCapabilities::primary(),
    );
    let (asking_key, asking_cert) = device_cert(
        &SigningKey::from_bytes(&[1; 32]),
        "ryzen",
        DeviceCapabilities::primary(),
    );
    server
        .workspaces()
        .enter(&workspace, (&root_cert, &root_key))
        .await
        .expect("laptop admitted");
    server
        .workspaces()
        .enter(&workspace, (&asking_cert, &asking_key))
        .await
        .expect("ryzen admitted");
    let at = server
        .workspaces()
        .hosts(&workspace)
        .await
        .expect("server address")
        .remove(0);

    let root_state = tempfile::tempdir().unwrap();
    let root_keys = Arc::new(TestGroupKeys::default());
    let root = test_host_holding_as_member(
        root_state.path(),
        &root_key,
        &root_cert,
        Arc::clone(&root_keys),
    )
    .await;
    root_keys.hand_every_member_of(&server_keys, &workspace);
    assert!(
        root.workspaces()
            .hold_as_members([(id, vec![at.clone()])])
            .await
            .is_empty()
    );
    root.workspaces()
        .serve_at_root(Arc::new(RootIn(persons_root())))
        .expect("laptop serves at-root asks");

    let asking_state = tempfile::tempdir().unwrap();
    let asking_keys = Arc::new(TestGroupKeys::default());
    let asking = test_host_holding_as_member(
        asking_state.path(),
        &asking_key,
        &asking_cert,
        Arc::clone(&asking_keys),
    )
    .await;
    asking_keys.hand_every_member_of(&server_keys, &workspace);
    assert!(
        asking
            .workspaces()
            .hold_as_members([(id, vec![at])])
            .await
            .is_empty()
    );

    let request = asked_request();
    let invocation = request.invocation;
    let caller = tilo_actions::remote::Caller::authenticated(
        asking_cert.user_public_key,
        asking_cert.device_public_key,
    );
    let facts = tilo_actions::remote::asked::AskedFacts::default();
    let waiting = {
        let workspaces = asking.workspaces().clone();
        let workspace = workspace.clone();
        tokio::spawn(async move {
            workspaces
                .ask_at_root(
                    &workspace,
                    (&caller, &request),
                    &facts,
                    (Duration::from_secs(30), Duration::from_secs(60)),
                    None,
                )
                .await
        })
    };

    let reached = asking
        .workspaces()
        .reached_at_root(&workspace, invocation, Duration::from_secs(20))
        .await;
    assert!(
        reached,
        "the mark the member root wrote must reach the member asker through the server"
    );

    root.workspaces()
        .asked_store()
        .expect("laptop keeps asked calls")
        .settle_for(
            invocation,
            tilo_actions::InvocationUpdate::Succeeded {
                invocation,
                output: tilo_actions::ActionOutput {
                    value: Some(serde_json::json!({ "ok": true })),
                    resources: Vec::new(),
                },
            },
        );

    let outcome = tokio::time::timeout(Duration::from_secs(20), waiting)
        .await
        .expect("member asker receives terminal outcome via server in time")
        .expect("ask_at_root task did not panic")
        .expect("ask_at_root succeeded with terminal outcome");
    assert!(
        outcome.is_terminal(),
        "member asker received terminal outcome: {outcome:?}"
    );
}
