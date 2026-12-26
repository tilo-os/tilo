//! Startup and a signed saved review must not compete to classify a historical receipt.
use super::*;
use crate::fixtures::{caller, host_dispatch, hosted, hosting_device, test_host};
use crate::person_vault::vault_tests::ask_at;
use tilo_actions::remote::person_device_context as context;
use tilo_workspace_service::workspaces::fixtures::remember_admitted;

fn with_suggestions(s: &PersonServices) -> Arc<dyn ReviewConsent> {
    let grant: Arc<dyn ReviewConsent> = Arc::new(TestRoute {
        suggestions: Some(ReviewEligibility {
            grant: "suggestions".into(),
            state: "active".into(),
        }),
        ..TestRoute::default()
    });
    s.bind_review_consent(Arc::downgrade(&grant));
    grant
}

#[tokio::test]
async fn a_prior_suggestions_grant_leaves_the_signed_saved_choice_intact() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let (ws, saved, choice) = {
        let host = test_host(dir.path(), &key, &owner).await;
        let s = PersonServices::of(host.workspaces());
        let ws = hosted(&s).await.0;
        let _grant = with_suggestions(&s);
        let (saved, _) = receive_copy(
            &s,
            who,
            &ws,
            "three-parts",
            r#"{"contacts":[],"notes":[{"excerpt":"The kiln keys are in the green cupboard.","folder":"","modifiedIso":"2026-01-03T09:00:00Z","title":"Supplies"}],"reminders":[]}"#,
        );
        accounts::sealed_blob::remove(&s.uploads_dir(who), "desk").unwrap();
        save(&s, who, &saved);
        let offered = ask_at(
            &host_dispatch(&s),
            collab_types::WorkspaceId::parse(&ws).unwrap(),
            (&owner, &caller(&owner)),
            context::target(context::ANALYSIS_OFFER),
            json!({"version":3}),
        )
        .await
        .unwrap();
        let choice = accept(serde_json::from_value(offered).unwrap(), &saved);
        (ws, saved, choice)
    };
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _grant = with_suggestions(&s);
    let changes = s.device_context_changes();
    // Exercise the locked recheck too, as if a sweep had selected a
    // different version immediately before the committed input changed.
    s.recover_upload_scope(who, &ws).await.unwrap();
    s.set_context_retry_enabled(who, &ws, true).await.unwrap();
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    assert!(!s.needs_upload_scope(who, &ws));
    assert!(!changes.has_changed().unwrap());
    assert!(
        s.person_pending_device_distillation(who, Some(&ws))
            .await
            .is_none()
    );
    let pending = ask_at(
        &host_dispatch(&s),
        collab_types::WorkspaceId::parse(&ws).unwrap(),
        (&owner, &caller(&owner)),
        context::target(context::STATUS),
        json!({}),
    )
    .await
    .unwrap();
    assert_eq!(pending["distillationPending"], true);
    assert_eq!(pending["briefingReady"], false);
    assert!(pending["retryId"].is_null());
    let signer = &owner.device_public_key;
    s.claim_analysis_once(who, &ws, &choice, None, signer)
        .await
        .unwrap();
    s.recover_upload_scope(who, &ws).await.unwrap();
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
}

#[tokio::test]
async fn an_earlier_offer_and_a_dispatched_retry_have_the_same_record() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let ws = hosted(&s).await.0;
    let _grant = with_suggestions(&s);
    let mut saved = saved_upload(&s, who, &ws, "existing");
    let revision = saved.input_version(&saved.devices["desk"]);
    // Shape persisted by a host that already recovered this receipt.
    let mut previous = initial::Attempt::new(Some(&ws));
    previous.legacy = true;
    previous.eligibility = s.current_review_consent(who, &ws).await;
    saved
        .upload_attempts
        .insert(revision.clone(), previous.clone());
    save(&s, who, &saved);
    s.recover_upload_scope(who, &ws).await.unwrap();
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Err(AnalysisHold::AlreadyAttempted)
    ));

    ask_at(
        &host_dispatch(&s),
        collab_types::WorkspaceId::parse(&ws).unwrap(),
        (&owner, &caller(&owner)),
        context::target(context::DISTILL),
        json!({"retryId":previous.id}),
    )
    .await
    .unwrap();
    let dispatch = s
        .person_pending_device_distillation(who, Some(&ws))
        .await
        .unwrap()
        .dispatch
        .unwrap();
    assert_eq!(dispatch.profile_review(), None);
    let deadline = tilo_clock::now()
        .checked_add(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(dispatch.start(&s, Some(&ws), deadline).await.unwrap());
    let sent = s.load_device_context_store(who).unwrap();
    assert_ne!(previous.id, sent.upload_attempts[&revision].id);
    previous.id.clone_from(&sent.upload_attempts[&revision].id);
    assert_eq!(previous, sent.upload_attempts[&revision]);
    s.recover_upload_scope(who, &ws).await.unwrap();
    assert_eq!(s.load_device_context_store(who).unwrap(), sent);
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Err(AnalysisHold::AlreadyAttempted)
    ));
    assert!(
        s.person_pending_device_distillation(who, Some(&ws))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn an_update_requires_a_current_choice_and_can_only_dispatch_once() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let ws = hosted(&s).await.0;
    let saved = saved_upload(&s, who, &ws, "undated");
    save(&s, who, &saved);
    let refused: Arc<dyn ReviewConsent> = Arc::new(TestRoute {
        suggestions: Some(ReviewEligibility {
            grant: "suggestions".into(),
            state: "active".into(),
        }),
        refuse: Some((
            s.committed_sections(who, &saved, "desk").unwrap(),
            saved.devices["desk"].updated_at_ms,
        )),
        ..TestRoute::default()
    });
    let status = || staging::send(&s, &ws, &owner, context::STATUS, json!({}));
    let choose = |id: &serde_json::Value| {
        staging::send(&s, &ws, &owner, context::DISTILL, json!({"retryId":id}))
    };
    // The earlier publisher left a queued hint until restart, even
    // though this upload has no dispatchable worker.
    s.set_device_distillation_progress(who, Some("queued"), None, false);
    let _absent = bind(&s);
    let held = status().await.unwrap();
    assert_eq!(held["distillationStage"], "failed");
    assert!(held["retryId"].is_null());
    s.bind_review_consent(Arc::downgrade(&refused));
    let old = status().await.unwrap()["retryId"].clone();
    assert!(old.is_string());
    assert_eq!(status().await.unwrap()["retryId"], old);
    let _eligible = with_suggestions(&s);
    assert!(choose(&old).await.is_err());
    assert!(status().await.unwrap()["retryId"].is_null());
    let v3 = accept(
        current(&s, who, &ws, &owner.device_public_key)
            .await
            .unwrap(),
        &saved,
    );
    assert!(choose(&json!(v3.offer_id)).await.is_err());

    s.bind_review_consent(Arc::downgrade(&refused));
    let stale = status().await.unwrap()["retryId"].clone();
    s.set_context_retry_enabled(who, &ws, false).await.unwrap();
    s.set_context_retry_enabled(who, &ws, true).await.unwrap();
    assert!(choose(&stale).await.is_err());
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    let id = status().await.unwrap()["retryId"].clone();
    choose(&id).await.unwrap();
    assert!(choose(&id).await.is_err());
    assert!(
        s.claim_analysis_once(who, &ws, &v3, None, &owner.device_public_key)
            .await
            .is_err()
    );
    let dispatch = s
        .person_pending_device_distillation(who, Some(&ws))
        .await
        .unwrap()
        .dispatch
        .unwrap();
    assert!(dispatch.update_only());
    let deadline = tilo_clock::now()
        .checked_add(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(dispatch.start(&s, Some(&ws), deadline).await.unwrap());
    assert!(!dispatch.start(&s, Some(&ws), deadline).await.unwrap());
    assert!(choose(&id).await.is_err());
    assert!(matches!(
        current(&s, who, &ws, &owner.device_public_key).await,
        Err(AnalysisHold::AlreadyAttempted)
    ));
}

#[tokio::test]
async fn stale_update_before_and_after_the_first_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    remember_admitted(&owner, &key);
    let who = &owner.user_public_key;
    let host = test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let ws = hosted(&s).await.0;
    let saved = saved_upload(&s, who, &ws, "stale");
    save(&s, who, &saved);
    let update: Arc<dyn ReviewConsent> = Arc::new(TestRoute {
        suggestions: Some(ReviewEligibility {
            grant: "suggestions".into(),
            state: "active".into(),
        }),
        refuse: Some((
            s.committed_sections(who, &saved, "desk").unwrap(),
            saved.devices["desk"].updated_at_ms,
        )),
        ..TestRoute::default()
    });
    let status = || staging::send(&s, &ws, &owner, context::STATUS, json!({}));
    let choose = |id: &serde_json::Value| {
        staging::send(&s, &ws, &owner, context::DISTILL, json!({"retryId":id}))
    };
    let pending = || s.person_pending_device_distillation(who, Some(&ws));
    let deadline = tilo_clock::now()
        .checked_add(std::time::Duration::from_secs(30))
        .unwrap();
    s.bind_review_consent(Arc::downgrade(&update));
    let first = status().await.unwrap()["retryId"].clone();
    choose(&first).await.unwrap();
    let queued = pending().await.unwrap().dispatch.unwrap();
    assert!(queued.matches_update_route(&s, "fiction").await);
    assert!(!queued.matches_update_route(&s, "another").await);
    let writer = DeviceContextWrite::acquire(who).await;
    let handoff = queued.start(&s, Some(&ws), deadline);
    tokio::pin!(handoff);
    tokio::select! {
        biased;
        _ = &mut handoff => panic!("dispatch passed a busy source writer"),
        () = tokio::task::yield_now() => {}
    }
    let _absent = bind(&s);
    drop(writer);
    assert!(!handoff.await.unwrap());
    assert_eq!(s.load_device_context_store(who).unwrap(), saved);
    s.bind_review_consent(Arc::downgrade(&update));
    assert!(choose(&first).await.is_err());
    let next = status().await.unwrap()["retryId"].clone();
    choose(&next).await.unwrap();
    assert!(!queued.start(&s, Some(&ws), deadline).await.unwrap());
    let sent = pending().await.unwrap().dispatch.unwrap();
    assert!(sent.start(&s, Some(&ws), deadline).await.unwrap());
    s.set_device_distillation_progress(who, Some("failed"), None, false);
    let retry = status().await.unwrap()["retryId"].clone();
    choose(&retry).await.unwrap();
    let repeat = pending().await.unwrap().dispatch.unwrap();
    assert!(repeat.update_only());
    s.set_context_retry_enabled(who, &ws, false).await.unwrap();
    s.set_context_retry_enabled(who, &ws, true).await.unwrap();
    assert!(pending().await.is_none());
    assert!(!repeat.start(&s, Some(&ws), deadline).await.unwrap());
    assert!(matches!(
        current(&s, who, &ws, &owner.device_public_key).await,
        Err(AnalysisHold::AlreadyAttempted)
    ));
    assert!(choose(&retry).await.is_err());
    choose(&status().await.unwrap()["retryId"]).await.unwrap();
    assert!(pending().await.unwrap().dispatch.unwrap().update_only());
}
