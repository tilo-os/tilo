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
        let saved = saved_upload(&s, who, &ws, "three-parts");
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
