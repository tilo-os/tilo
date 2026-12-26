//! Simulate an earlier upload with no attempt record using disposable sealed storage.
use super::*;
use crate::person_device_context::SyncDeviceContext;
use serde_json::json;
use tilo_actions::remote::person_device_context::PARTIAL_UPLOAD_HASH;

mod recovery;
mod staging;

// Reproduce the pre-attempt writer, including the real receive and commit-slot
// formats. No synthesized grant, review attempt, scheduled wake or provider.
fn saved_upload(
    services: &PersonServices,
    person: &[u8; 32],
    workspace: &str,
    transfer: &str,
) -> DeviceContextStore {
    let (state, _) = before_cleanup(services, person, workspace, transfer);
    accounts::sealed_blob::remove(&services.uploads_dir(person), "desk").unwrap();
    state
}

fn before_cleanup(
    services: &PersonServices,
    person: &[u8; 32],
    workspace: &str,
    transfer: &str,
) -> (DeviceContextStore, SyncDeviceContext) {
    receive_copy(
        services,
        person,
        workspace,
        transfer,
        r#"{"contacts":[],"notes":[{"excerpt":"Blue paper","folder":"","modifiedIso":"","title":"Kites"}],"reminders":[]}"#,
    )
}

fn receive_copy(
    services: &PersonServices,
    person: &[u8; 32],
    workspace: &str,
    transfer: &str,
    body: &str,
) -> (DeviceContextStore, SyncDeviceContext) {
    use sha2::{Digest as _, Sha256};
    let hash = hex::encode(
        Sha256::new()
            .chain_update(body)
            .chain_update("contacts,notes,reminders")
            .finalize(),
    );
    let value: serde_json::Value = serde_json::from_str(body).unwrap();
    let mut state = DeviceContextStore::default();
    for (index, section) in ["contacts", "reminders", "notes"].iter().enumerate() {
        let input: SyncDeviceContext = serde_json::from_value(json!({
            "deviceId":"desk","deviceName":"Desk","osVersion":"","platform":"macos",
            "enabledSources":["contacts","notes","reminders"],"clearDisabled":index==0,
            "sections":{(*section):value[*section]},
            "contentHash":if index==2{hash.as_str()}else{PARTIAL_UPLOAD_HASH},
            "transfer":{"id":transfer,"index":index,"count":3}
        }))
        .unwrap();
        let part = services
            .receive_context(person, Some(workspace), &state, input.clone(), None, None)
            .unwrap();
        if index < 2 {
            assert!(part.is_none());
            continue;
        }
        let scan = part.unwrap();
        let all = scan.args;
        let receipt = scan.receipt;
        let mut device = services
            .prepare_sections(person, &mut state, "desk", &all.sections)
            .unwrap()
            .unwrap();
        device.device_name = all.device_name;
        device.platform = all.platform;
        device.enabled_sources = all.enabled_sources;
        state.devices.insert("desk".into(), device);
        state.publication.generation = 1;
        state.receipts.insert("desk".into(), receipt.unwrap());
        return (state, input);
    }
    panic!("expected a committed final part")
}

fn save(services: &PersonServices, person: &[u8; 32], state: &DeviceContextStore) {
    crate::person_doc_store::write_json_bounded(
        &services.device_context_meta_path(person),
        state,
        MAX_META_STORE_BYTES,
        ERR_META_TOO_LARGE,
    )
    .unwrap();
}

#[tokio::test]
async fn exactly_one_original_record_and_all_receipt_parts_are_required() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let _route = bind(&services);
    let who = &owner.user_public_key;
    let state = saved_upload(&services, who, "home", "original");
    let verify = |s: &DeviceContextStore| {
        s.verified_upload(who, "home", |id| services.committed_sections(who, s, id))
    };
    let actual = verify(&state).unwrap();
    assert_eq!(actual.parts, 3);
    assert_eq!(
        actual.enabled,
        [
            ContextSource::Contacts,
            ContextSource::Notes,
            ContextSource::Reminders
        ]
    );
    assert!(
        state
            .verified_upload(who, "other", |_| Ok(actual.sections.clone()))
            .is_err()
    );
    let mut bad = actual.sections.clone();
    bad.notes.as_mut().unwrap()[0].title.push('!');
    assert!(state.verified_upload(who, "home", |_| Ok(bad)).is_err());
    let mut duplicate = state.clone();
    let mut extra = duplicate.devices["desk"].clone();
    extra.device_id = "second".into();
    duplicate.devices.insert("second".into(), extra);
    assert!(verify(&duplicate).is_err());
    for part in 0..3 {
        let mut wrong = serde_json::to_value(&state).unwrap();
        wrong["receipts"]["desk"]["batches"][part] = json!("wrong");
        assert!(verify(&serde_json::from_value(wrong).unwrap()).is_err());
    }
    let mut changed = state.clone();
    let dev = changed.devices.get_mut("desk").unwrap();
    dev.updated_at_ms = dev.updated_at_ms.saturating_sub(1);
    assert_ne!(verify(&changed).unwrap().revision, actual.revision);
    changed = state.clone();
    changed.publication.generation = 2;
    assert_ne!(verify(&changed).unwrap().revision, actual.revision);
    changed = state.clone();
    changed
        .devices
        .get_mut("desk")
        .unwrap()
        .enabled_sources
        .pop();
    assert!(verify(&changed).is_err());
    changed = state.clone();
    changed.receipts.clear();
    assert!(verify(&changed).is_err());
    changed = state.clone();
    changed.withdrawn_at.insert(ContextSource::Notes, 1);
    assert!(matches!(verify(&changed), Err(AnalysisHold::Withdrawn)));
    changed = state.clone();
    for variant in [
        initial::State::Fresh,
        initial::State::Sent,
        initial::State::Requested,
        initial::State::Paused,
    ] {
        let mut attempt = initial::Attempt::new(Some("home"));
        attempt.state = variant;
        changed
            .upload_attempts
            .insert(state.input_version(&state.devices["desk"]), attempt);
        assert!(verify(&changed).is_err());
    }
    let replacement = saved_upload(&services, who, "home", "replacement");
    assert_eq!(
        state.devices["desk"].content_hash,
        replacement.devices["desk"].content_hash
    );
    assert_ne!(actual.revision, verify(&replacement).unwrap().revision);
}

#[test]
fn each_visible_and_hidden_term_and_the_signer_are_bound() {
    let mut upload = Verified {
        revision: "test".into(),
        review: Review::Historical,
        observed_at_ms: 123,
        parts: 3,
        enabled: vec![],
        sections: DeviceContextSections::default(),
    };
    let scope = AnalysisScope {
        assistant: "solo".into(),
        activation: "one".into(),
        route: "route".into(),
        model: "fiction".into(),
        destination: "local".into(),
        day_limit_micros: AnalysisDayLimit::from_setting(Some(21)).unwrap(),
    };
    let original = upload.binding(&scope).unwrap();
    for field in 0..7 {
        let mut revised = scope.clone();
        match field {
            0 => revised.assistant.push('x'),
            1 => revised.activation.push('x'),
            2 => revised.route.push('x'),
            3 => revised.model.push('x'),
            4 => revised.destination.push('x'),
            5 => revised.day_limit_micros = AnalysisDayLimit::from_setting(Some(22)).unwrap(),
            _ => revised.day_limit_micros = AnalysisDayLimit::Unmetered,
        }
        assert_ne!(original, upload.binding(&revised).unwrap());
    }
    assert_eq!(upload.notes_scope(), None);
    upload.enabled.push(ContextSource::Notes);
    let mixed = upload.binding(&scope).unwrap();
    assert_ne!(original, mixed);
    upload.review = Review::FailedProfile;
    assert_ne!(mixed, upload.binding(&scope).unwrap());
    let bound = offer(&original, None, &[1; 32], 100).unwrap();
    assert_ne!(bound, offer(&original, None, &[2; 32], 100).unwrap());
    assert_ne!(bound, offer(&original, None, &[1; 32], 101).unwrap());
    assert!(check_expiry(100, 99).is_ok());
    assert_eq!(check_expiry(100, 100), Err(AnalysisHold::Expired));
    assert_eq!(
        check_expiry(101 + OFFER_MS, 100),
        Err(AnalysisHold::Expired)
    );
}

use crate::person_device_context::analysis::AnalysisFuture;
use crate::person_device_context::{ReviewConsent, ReviewEligibility};
use std::sync::Arc;

// The real projection belongs to the App Host. Here an explicit refusal
// verifies what happens on either side of a previously valid offer.
#[derive(Default)]
struct TestRoute {
    suggestions: Option<ReviewEligibility>,
    checked: tokio::sync::Notify,
    paused: std::sync::atomic::AtomicBool,
    unmetered: bool,
    refuse: Option<(DeviceContextSections, i64)>,
}
impl ReviewConsent for TestRoute {
    fn current<'a>(
        &'a self,
        _: &'a str,
        _: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<ReviewEligibility>> + Send + 'a>> {
        Box::pin(async { self.suggestions.clone() })
    }

    fn analysis_scope<'a>(
        &'a self,
        _: &'a str,
        _: &'a [u8; 32],
        check: AnalysisCheck<'a>,
    ) -> AnalysisFuture<'a, AnalysisScope> {
        Box::pin(async move {
            if matches!(&check, AnalysisCheck::OrdinaryRetry { .. }) && self.refuse.is_none() {
                return Err(AnalysisHold::Changed);
            }
            if let (
                Some((expected, at)),
                AnalysisCheck::Offer {
                    sections,
                    observed_at_ms,
                },
            ) = (&self.refuse, check)
            {
                assert!(sections.eq(expected));
                assert_eq!(observed_at_ms, *at);
                return Err(AnalysisHold::Incomplete);
            }
            self.checked.notify_one();
            if self.paused.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(AnalysisHold::Paused);
            }
            Ok(AnalysisScope {
                assistant: "guide".into(),
                activation: "first".into(),
                route: "fiction".into(),
                model: "local".into(),
                destination: "example".into(),
                day_limit_micros: AnalysisDayLimit::from_setting(
                    (!self.unmetered).then_some(250_000),
                )
                .unwrap(),
            })
        })
    }
}

fn bind(services: &PersonServices) -> Arc<dyn ReviewConsent> {
    let route: Arc<dyn ReviewConsent> = Arc::new(TestRoute::default());
    services.bind_review_consent(Arc::downgrade(&route));
    route
}

#[tokio::test]
async fn evidence_hold_leaves_the_receipt_and_one_use_decision_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let person = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&services, person, &ws, "preflight");
    save(&services, person, &state);
    let meta = services.device_context_meta_path(person);
    let original = std::fs::read(&meta).unwrap();
    let changes = services.device_context_changes();
    let _route = bind(&services);
    let request = accept(
        current(&services, person, &ws, signer).await.unwrap(),
        &state,
    );
    let sections = services.committed_sections(person, &state, "desk").unwrap();
    let refused: Arc<dyn ReviewConsent> = Arc::new(TestRoute {
        refuse: Some((sections, state.devices["desk"].updated_at_ms)),
        ..TestRoute::default()
    });
    services.bind_review_consent(Arc::downgrade(&refused));
    assert!(matches!(
        current(&services, person, &ws, signer).await,
        Err(AnalysisHold::Incomplete)
    ));
    assert!(matches!(
        services
            .claim_analysis_once(person, &ws, &request, None, signer)
            .await,
        Err(AnalysisHold::Incomplete)
    ));
    assert_eq!(std::fs::read(&meta).unwrap(), original);
    assert!(!changes.has_changed().unwrap());
}

use tilo_actions::remote::person_device_context::AnalysisApproval;

#[test]
fn current_version_requires_a_complete_committed_copy() {
    // Produced by the pre-attempt sync_device_context writer using fictional sections.
    let rows: Vec<(DeviceContextStore, DeviceContextSections)> =
        serde_json::from_str(include_str!("saved-uploads.json")).unwrap();
    let verify = |s: &DeviceContextStore, sections: &DeviceContextSections| {
        s.verified_upload(&[4; 32], "home", |_| Ok(sections.clone()))
    };
    assert_eq!(rows.len(), 6);
    let mut revisions = Vec::new();
    for (i, (s, sections)) in rows.iter().enumerate() {
        assert_eq!(s.publication.generation, [1, 1, 1, 2, 3, 5][i]);
        assert_eq!(s.pending_historical_review("home"), i != 5);
        assert!(s.isolated(&s.devices["desk"]));
        assert!(!s.dispatchable(&s.devices["desk"], Some("home")));

        let current = verify(s, sections);
        if i == 5 {
            assert!(matches!(current, Err(AnalysisHold::Withdrawn)));
            continue;
        }
        let verified = current.unwrap();
        assert_eq!(verified.parts, 3);
        revisions.push(verified.revision);
    }
    assert_eq!(revisions[0], revisions[1]);
    assert_ne!(revisions[0], revisions[2]);
    assert_ne!(revisions[0], revisions[4]);
    assert_eq!(rows[0].0.receipts, rows[4].0.receipts);
}

#[test]
fn invalid_generation_or_missing_parts_never_prove_a_review() {
    let rows: Vec<(DeviceContextStore, DeviceContextSections)> =
        serde_json::from_str(include_str!("saved-uploads.json")).unwrap();
    let verify = |s: &DeviceContextStore, sections: &DeviceContextSections| {
        s.verified_upload(&[4; 32], "home", |_| Ok(sections.clone()))
    };
    let (s, body) = &rows[3];
    assert!(matches!(
        s.verified_upload(&[4; 32], "other", |_| Ok(body.clone())),
        Err(AnalysisHold::UnverifiedUpload)
    ));
    assert!(matches!(
        verify(s, &rows[0].1),
        Err(AnalysisHold::UnverifiedUpload)
    ));
    for number in [0, u64::MAX] {
        let mut stale = s.clone();
        stale.publication.generation = number;
        assert!(matches!(verify(&stale, body), Err(AnalysisHold::Changed)));
    }
    let mut absent = serde_json::to_value(s).unwrap();
    absent.as_object_mut().unwrap().remove("generation");
    assert!(matches!(
        verify(&serde_json::from_value(absent).unwrap(), body,),
        Err(AnalysisHold::Changed)
    ));
    for part in 0..3 {
        let mut bad = serde_json::to_value(s).unwrap();
        bad["receipts"]["desk"]["batches"][part] = json!("invalid");
        assert!(matches!(
            verify(&serde_json::from_value(bad).unwrap(), body,),
            Err(AnalysisHold::UnverifiedUpload)
        ));
    }
    for time in [0, -1, i64::MAX] {
        let mut bad = s.clone();
        bad.devices.get_mut("desk").unwrap().updated_at_ms = time;
        assert!(matches!(
            verify(&bad, body),
            Err(AnalysisHold::UnverifiedUpload)
        ));
    }
    let mut bad = s.clone();
    bad.receipts.clear();
    assert!(matches!(
        verify(&bad, body),
        Err(AnalysisHold::UnverifiedUpload)
    ));
    let mut extra = s.clone();
    let mut other = s.devices["desk"].clone();
    other.device_id = "spare".into();
    extra.devices.insert("spare".into(), other);
    assert!(matches!(verify(&extra, body), Err(AnalysisHold::Changed)));
    for state in [
        initial::State::Paused,
        initial::State::Requested,
        initial::State::Fresh,
    ] {
        let mut prior = s.clone();
        let mut attempt = initial::Attempt::new(Some("home"));
        attempt.state = state;
        prior
            .upload_attempts
            .insert(s.input_version(&s.devices["desk"]), attempt);
        assert!(matches!(
            verify(&prior, body),
            Err(AnalysisHold::Paused | AnalysisHold::AlreadyAttempted)
        ));
    }
}

async fn current(
    s: &PersonServices,
    who: &[u8; 32],
    ws: &str,
    signer: &[u8; 32],
) -> Result<AnalysisStatus, AnalysisHold> {
    s.checked_analysis_status(who, ws, signer, ANALYSIS_FULL_VERSION)
        .await
}

fn accept(status: AnalysisStatus, state: &DeviceContextStore) -> AnalyzeOnceRequest {
    let AnalysisStatus::FullOffered {
        version,
        approval,
        notes_scope,
        max_calls,
        generation,
        recorded_at_ms,
        parts,
        enabled_sources,
        day_limit_micros,
        offer_id,
        expires_at_ms,
        ..
    } = status
    else {
        panic!("expected a scoped current-copy offer")
    };
    assert_eq!(version, 3);
    assert_eq!(max_calls, 7);
    assert_eq!(notes_scope, Some(AnalysisNotesScope::MixedSavedExcerpts));
    assert_eq!(approval, AnalysisApproval::LearnFromSavedContextOnce);
    assert_eq!(generation, state.publication.generation.to_string());
    assert_eq!(recorded_at_ms, state.devices["desk"].updated_at_ms);
    assert_eq!(parts, 3);
    assert_eq!(enabled_sources, state.devices["desk"].enabled_sources);
    assert_eq!(day_limit_micros.micros(), Some(250_000));
    AnalyzeOnceRequest {
        version,
        approval,
        offer_id,
        expires_at_ms,
    }
}

#[tokio::test]
async fn historical_unmetered_offer_requires_its_own_intent() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&services, who, &ws, "old-mac");
    save(&services, who, &state);
    let route: Arc<dyn ReviewConsent> = Arc::new(TestRoute {
        unmetered: true,
        ..TestRoute::default()
    });
    services.bind_review_consent(Arc::downgrade(&route));
    let AnalysisStatus::FullOffered {
        version,
        approval,
        offer_id,
        expires_at_ms,
        day_limit_micros: AnalysisDayLimit::Unmetered,
        notes_scope: Some(AnalysisNotesScope::MixedSavedExcerpts),
        max_calls: 7,
        ..
    } = current(&services, who, &ws, signer).await.unwrap()
    else {
        panic!("missing historical review")
    };
    assert_eq!(
        approval,
        AnalysisApproval::LearnFromSavedContextOnceUnmetered
    );
    let mut request = AnalyzeOnceRequest {
        version,
        approval,
        offer_id,
        expires_at_ms,
    };
    for wrong in [
        AnalysisApproval::LearnFromSavedContextOnce,
        AnalysisApproval::RetryFailedSavedContextOnceUnmetered,
    ] {
        request.approval = wrong;
        assert!(matches!(
            services
                .claim_analysis_once(who, &ws, &request, None, signer)
                .await,
            Err(AnalysisHold::Changed)
        ));
    }
    assert_eq!(services.load_device_context_store(who).unwrap(), state);
    request.approval = approval;
    services
        .claim_analysis_once(who, &ws, &request, None, signer)
        .await
        .unwrap();
    assert!(matches!(
        current(&services, who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
}

#[tokio::test]
async fn conditional_receipt_and_pending_replacement_are_not_offers() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let mut state = saved_upload(&s, who, &ws, "spring");
    state.publication.generation = 2;
    let body = s.committed_sections(who, &state, "desk").unwrap();
    let input=serde_json::from_value(json!({
        "deviceId":"desk","deviceName":"Desk","osVersion":"","platform":"macos",
        "enabledSources":["contacts","notes","reminders"],"clearDisabled":false,
        "sections":{"notes":body.notes},"baseHash":state.devices["desk"].content_hash,"contentHash":"updated"
    })).unwrap();
    let receipt = s
        .receive_context(who, Some(&ws), &state, input, None, None)
        .unwrap()
        .unwrap()
        .receipt;
    let mut conditional = state.clone();
    conditional.receipts.insert("desk".into(), receipt.unwrap());
    assert!(matches!(
        conditional.verified_upload(who, &ws, |_| Ok(body.clone())),
        Err(AnalysisHold::DeltaUpload)
    ));
    let mut malformed = serde_json::to_value(&conditional).unwrap();
    malformed["receipts"]["desk"]["batches"][0] = json!("broken");
    let damaged: DeviceContextStore = serde_json::from_value(malformed).unwrap();
    assert!(matches!(
        damaged.verified_upload(who, &ws, |_| Ok(body.clone())),
        Err(AnalysisHold::UnverifiedUpload)
    ));
    save(&s, who, &state);
    let prior = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
    let mut replaced = saved_upload(&s, who, &ws, "autumn");
    replaced.publication.generation = state.publication.generation;
    replaced.devices = state.devices.clone();
    save(&s, who, &replaced);
    assert!(matches!(
        s.claim_analysis_once(who, &ws, &prior, None, signer).await,
        Err(AnalysisHold::Changed)
    ));
    let next = accept(current(&s, who, &ws, signer).await.unwrap(), &replaced);
    let part = serde_json::from_value(json!({
        "deviceId":"desk","deviceName":"Desk","osVersion":"","platform":"macos",
        "enabledSources":["contacts","notes","reminders"],"clearDisabled":true,
        "sections":{"contacts":[]},"contentHash":PARTIAL_UPLOAD_HASH,
        "transfer":{"id":"winter","index":0,"count":3}
    }))
    .unwrap();
    assert!(
        s.receive_context(who, Some(&ws), &replaced, part, None, None)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Err(AnalysisHold::Incomplete)
    ));
    assert!(matches!(
        s.claim_analysis_once(who, &ws, &next, None, signer).await,
        Err(AnalysisHold::Incomplete)
    ));
    assert_eq!(s.load_device_context_store(who).unwrap(), replaced);
}

#[tokio::test]
async fn simultaneous_claims_cannot_replay_or_skip_a_stage_even_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws;
    let request;
    {
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let s = PersonServices::of(host.workspaces());
        let _route = bind(&s);
        ws = crate::fixtures::hosted(host.workspaces()).await.0;
        let state = saved_upload(&s, who, &ws, "concurrent");
        save(&s, who, &state);
        assert!(matches!(
            s.pre_claim_refusal(who, &ws, signer, AnalysisHold::Unavailable)
                .await,
            Ok(AnalysisStatus::NotStarted {
                reason: AnalysisHold::Unavailable
            })
        ));
        let mut old = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
        old.approval = AnalysisApproval::RetryFailedSavedContextOnce;
        assert!(matches!(
            s.claim_analysis_once(who, &ws, &old, None, signer).await,
            Err(AnalysisHold::Changed)
        ));
        // A genuine old offer ID for this exact input cannot be upgraded by
        // substituting a new approval string.
        old.approval = AnalysisApproval::LearnFromSavedContextOnce;
        let (_, upload) = s.analysis_upload(who, &ws).await.unwrap();
        let route = s
            .analysis_scope(who, &ws, AnalysisCheck::Current)
            .await
            .unwrap();
        let id = upload.binding(&route).unwrap();
        let prior = [
            (("learn-saved-context-v3-profile-limits", 7), id.clone()),
            (("learn-saved-context-v3", 7), id),
            (
                ("learn-current-version-once-v3", 6),
                fingerprint((&upload.revision, route)).unwrap(),
            ),
        ];
        for (domain, binding) in prior {
            old.offer_id =
                fingerprint((domain, binding, None::<String>, signer, old.expires_at_ms)).unwrap();
            assert!(matches!(
                s.claim_analysis_once(who, &ws, &old, None, signer).await,
                Err(AnalysisHold::Changed)
            ));
        }
        assert_eq!(s.load_device_context_store(who).unwrap(), state);
        request = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
        assert!(
            s.claim_analysis_once(who, &ws, &request, None, &[77; 32])
                .await
                .is_err()
        );
        let lease = tilo_actions::remote::ExecutionLease::mint();
        let (a, b) = tokio::join!(
            s.claim_analysis_once(who, &ws, &request, Some(lease.clone()), signer),
            s.claim_analysis_once(who, &ws, &request, Some(lease.clone()), signer)
        );
        let ((Ok(input), Err(_)) | (Err(_), Ok(input))) = (a, b) else {
            panic!("one claim")
        };
        assert!(matches!(
            s.pre_claim_refusal(who, &ws, signer, AnalysisHold::Changed)
                .await,
            Err(AnalysisHold::AlreadyAttempted)
        ));
        assert!(s.begin_learning_stage(&input, 2).await.is_err());
        s.begin_learning_stage(&input, 1).await.unwrap();
        assert!(s.begin_learning_stage(&input, 1).await.is_err());
        assert!(s.begin_learning_stage(&input, 7).await.is_err());
        assert!(
            s.complete_learning(
                &input,
                "early",
                vec![("Early".into(), "Unavailable".into(), None)]
            )
            .await
            .is_err()
        );
        lease.close();
        assert!(s.begin_learning_stage(&input, 2).await.is_err());
    }
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
    assert!(
        s.claim_analysis_once(who, &ws, &request, None, signer)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_missing_fact_or_failed_stage_cannot_mark_an_upload_ready() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&s, who, &ws, "incomplete");
    save(&s, who, &state);
    let req = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
    let input = s
        .claim_analysis_once(who, &ws, &req, None, signer)
        .await
        .unwrap();
    for step in 1..=6 {
        s.begin_learning_stage(&input, step).await.unwrap();
    }
    assert!(
        s.complete_learning(
            &input,
            "premature",
            vec![("Early".into(), "[src:note-001]".into(), None)]
        )
        .await
        .is_err()
    );
    s.begin_learning_stage(&input, 7).await.unwrap();
    assert_eq!(
        s.complete_learning(
            &input,
            "unconfirmed",
            vec![("Duplicate".into(), "[src:note-001]".into(), None); 2]
        )
        .await,
        Err(AnalysisHold::Incomplete)
    );
    assert!(s.learned_about(&ws).is_none());
    let stored = s.load_device_context_store(who).unwrap();
    assert!(stored.devices["desk"].distillation_pending);
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
}

// Literal historical encodings, independent of the current serializer.
#[tokio::test]
async fn previous_claims_starts_and_summaries_stay_spent_without_becoming_facts() {
    let receipt = json!({"binding":"scope","signer":"device","digest":"summary"});
    for record in [
        json!({"Claimed":"original"}),
        json!({"Started":"original"}),
        json!({"Ready":receipt}),
        json!({"CurrentClaimed":"current"}),
        json!({"CurrentStarted":"current"}),
        json!({"CurrentReady":receipt}),
        json!({"FullReview":{"offer":"spent","handed_off":3}}),
        json!({"Learned":{"workspace":"home","binding":"scope","signer":vec![1u8;32],"facts":["earlier"]}}),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let who = &owner.user_public_key;
        let signer = &owner.device_public_key;
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let s = PersonServices::of(host.workspaces());
        let _route = bind(&s);
        let ws = crate::fixtures::hosted(host.workspaces()).await.0;
        let state = saved_upload(&s, who, &ws, "sealed");
        let mut raw = serde_json::to_value(&state).unwrap();
        assert!(raw.get("analysisOnce").is_none());
        let upload = state
            .verified_upload(who, &ws, |id| s.committed_sections(who, &state, id))
            .unwrap();
        let scope = s
            .analysis_scope(who, &ws, upload.offer_check())
            .await
            .unwrap();
        let expires = DeviceContextRuntime::now_ms() + OFFER_MS;
        let request = AnalyzeOnceRequest {
            version: ANALYSIS_FULL_VERSION,
            approval: AnalysisApproval::LearnFromSavedContextOnce,
            offer_id: offer(&upload.binding(&scope).unwrap(), None, signer, expires).unwrap(),
            expires_at_ms: expires,
        };
        raw["analysisOnce"] = record.clone();
        let stored: DeviceContextStore = serde_json::from_value(raw).unwrap();
        save(&s, who, &stored);
        assert!(matches!(
            current(&s, who, &ws, signer).await,
            Ok(AnalysisStatus::Consumed)
        ));
        assert!(matches!(
            s.claim_analysis_once(who, &ws, &request, None, signer)
                .await,
            Err(AnalysisHold::AlreadyAttempted)
        ));
        let after = s.load_device_context_store(who).unwrap();
        assert_eq!(after, stored);
        assert_eq!(
            serde_json::to_value(after).unwrap()["generation"]["analysisOnce"],
            record
        );
    }
}

#[test]
fn old_generation_writers_cannot_drop_a_spent_decision() {
    #[derive(serde::Deserialize)]
    struct BeforeReview {
        #[serde(default)]
        generation: u64,
    }
    let old = json!({"devices":{},"generation":2,"analysisOnce":{"CurrentStarted":"claim"}});
    assert_eq!(
        serde_json::from_value::<BeforeReview>(old.clone())
            .unwrap()
            .generation,
        2
    );
    let current: DeviceContextStore = serde_json::from_value(old).unwrap();
    let mut durable = serde_json::to_value(&current).unwrap();
    assert!(serde_json::from_value::<BeforeReview>(durable.clone()).is_err());
    assert_eq!(
        serde_json::from_value::<DeviceContextStore>(durable.clone()).unwrap(),
        current
    );
    durable["analysisOnce"] = json!({"Claimed":"other"});
    for wrong in [
        durable,
        json!({"devices":{},"generation":2,"analysisOnce":null}),
        json!({"devices":{},"generation":null}),
        json!({"devices":{},"generation":{"number":2}}),
    ] {
        assert!(serde_json::from_value::<DeviceContextStore>(wrong).is_err());
    }
}

#[tokio::test]
async fn the_receipt_cannot_outlive_a_correction_or_authorize_another_stage() {
    use crate::person_learned::{FactAuthority, FactCorrection};
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&s, who, &ws, "written");
    save(&s, who, &state);
    let req = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
    let input = s
        .claim_analysis_once(who, &ws, &req, None, signer)
        .await
        .unwrap();
    for step in 1..=ANALYSIS_MAX_CALLS {
        s.begin_learning_stage(&input, step).await.unwrap();
    }
    assert!(s.begin_learning_stage(&input, 8).await.is_err());
    let text = "The workshop uses blue paper.";
    s.complete_learning(
        &input,
        text,
        vec![(text.to_owned(), "[src:note-001]".into(), None)],
    )
    .await
    .unwrap();
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Ok(AnalysisStatus::Learned { facts: 1 })
    ));
    let book = s.learned_about(&ws).unwrap();
    let id = book.facts.iter().next().unwrap().0.to_string();
    s.correct_dated_fact(
        who,
        &ws,
        None,
        &id,
        FactCorrection {
            text: "The workshop now uses linen.".into(),
            source: None,
            starts_on: None,
            ends_on: None,
            authority: FactAuthority::Person,
        },
    )
    .unwrap();
    assert!(current(&s, who, &ws, signer).await.is_err());
    let guard = DeviceContextWrite::acquire(who).await;
    let state = s.load_device_context_store(who).unwrap();
    assert!(
        s.verified_briefing(&guard, &state, Some(&ws))
            .await
            .is_err()
    );
    assert!(state.isolated(&state.devices["desk"]));
    drop(guard);
    assert!(
        s.claim_analysis_once(who, &ws, &req, None, signer)
            .await
            .is_err()
    );
    verify_independent_sync(&s, who, &ws).await;
}

async fn verify_independent_sync(s: &PersonServices, who: &[u8; 32], ws: &str) {
    // The successful device has no pending attempt. A later generation
    // must not make its raw notes or superseded briefing available again.
    let other: SyncDeviceContext = serde_json::from_value(json!({
        "deviceId":"other","deviceName":"Studio","osVersion":"","platform":"macos",
        "enabledSources":["files"],"clearDisabled":true,"contentHash":"",
        "sections":{"files":[tilo_actions::remote::person_device_context::FileProjectItem { name:"Letterpress".into(),stack:vec!["Rust".to_owned()],..Default::default()}]}
    }))
    .unwrap();
    let status = s.sync_device_context((who, Some(ws)), other).await.unwrap();
    assert!(!status.life_summary.contains("blue paper"));
    let state = s.load_device_context_store(who).unwrap();
    assert!(!state.devices["desk"].distillation_pending);
    assert!(state.isolated(&state.devices["desk"]));
    assert!(!state.isolated(&state.devices["other"]));
    let read = s
        .read_sections_view(
            who,
            &state,
            None,
            &serde_json::from_value(json!({"section":"all"})).unwrap(),
        )
        .unwrap();
    assert_eq!(read.devices.len(), 1);
    assert_eq!(read.devices[0].summary.device_id, "other");
    let hits = |query| {
        s.search_state(
            who,
            &state,
            &serde_json::from_value(json!({"query":query})).unwrap(),
        )
        .unwrap()
        .total_matches
    };
    assert_eq!(hits("Kites"), 0);
    assert_eq!(hits("Blue paper"), 0);
    assert!(hits("Letterpress") > 0);
    let next = s
        .person_pending_device_distillation(who, Some(ws))
        .await
        .unwrap();
    assert_eq!(next.device_id, "other");
    assert_eq!(next.sections.present_sources(), vec![ContextSource::Files]);
    assert!(
        s.learned_about(ws)
            .unwrap()
            .facts
            .iter()
            .any(|(_, f)| f.text == "The workshop now uses linen.")
    );
}

#[tokio::test]
async fn an_owner_edit_during_review_wins_without_partial_writes() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let who = &owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&s, who, &ws, "changed");
    save(&s, who, &state);
    let req = accept(current(&s, who, &ws, signer).await.unwrap(), &state);
    let input = s
        .claim_analysis_once(who, &ws, &req, None, signer)
        .await
        .unwrap();
    for step in 1..=ANALYSIS_MAX_CALLS {
        s.begin_learning_stage(&input, step).await.unwrap();
    }
    s.keep_dated_fact(
        who,
        &ws,
        None,
        &crate::person_learned::FactUpdate {
            text: "We changed the order.".into(),
            source: "Owner".into(),
            starts_on: None,
            ends_on: None,
            authority: crate::person_learned::FactAuthority::Person,
        },
    )
    .unwrap();
    let before = s.learned_version(&ws).unwrap();
    assert!(
        s.complete_learning(
            &input,
            "Earlier order",
            vec![("Earlier order".into(), "[src:note-001]".into(), None)]
        )
        .await
        .is_err()
    );
    assert_eq!(s.learned_version(&ws).unwrap(), before);
    assert!(matches!(
        current(&s, who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
}

#[tokio::test]
async fn an_existing_owner_correction_cannot_be_bypassed_by_an_unkeyed_fact() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let who = &owner.user_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    s.keep_dated_fact(
        who,
        &ws,
        None,
        &crate::person_learned::FactUpdate {
            text: "Our presses now use kraft paper.".into(),
            source: "My correction [src:note-001]".into(),
            starts_on: None,
            ends_on: None,
            authority: crate::person_learned::FactAuthority::Person,
        },
    )
    .unwrap();
    let before = s.learned_version(&ws).unwrap();
    assert!(
        s.keep_reviewed_facts(
            who,
            &ws,
            "scout",
            before,
            &[(
                "Our presses use rag paper.".into(),
                "[src:note-001]".into(),
                None
            )],
            |_| panic!("conflicting receipt")
        )
        .is_err()
    );
    assert_eq!(before, s.learned_version(&ws).unwrap());
}

#[tokio::test]
async fn approval_is_checked_after_waiting_for_the_learned_writer() {
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let _route = bind(&s);
    let who = owner.user_public_key;
    let signer = &owner.device_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let state = saved_upload(&s, &who, &ws, "writer");
    save(&s, &who, &state);
    let req = accept(current(&s, &who, &ws, signer).await.unwrap(), &state);
    let input = s
        .claim_analysis_once(&who, &ws, &req, None, signer)
        .await
        .unwrap();
    for step in 1..=ANALYSIS_MAX_CALLS {
        s.begin_learning_stage(&input, step).await.unwrap();
    }
    let route = Arc::new(TestRoute::default());
    let current_route: Arc<dyn ReviewConsent> = route.clone();
    s.bind_review_consent(Arc::downgrade(&current_route));
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let (release, locked) = std::sync::mpsc::channel();
    let services = s.clone();
    let workspace = ws.clone();
    let writer = tokio::task::spawn_blocking(move || {
        services
            .change_learned(&who, &workspace, None, |_| {
                entered.send(()).unwrap();
                locked
                    .recv_timeout(std::time::Duration::from_secs(20))
                    .unwrap();
                // The other writer leaves the version unchanged.
                Err::<(), _>("no edits".to_owned())
            })
            .unwrap_err()
    });
    waiting.await.unwrap();
    let publish = s.complete_learning(
        &input,
        "A reviewed claim",
        vec![("A reviewed claim".into(), "[src:note-001]".into(), None)],
    );
    let pause = async {
        route.checked.notified().await;
        route
            .paused
            .store(true, std::sync::atomic::Ordering::SeqCst);
        release.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(publish, pause);
    assert_eq!(writer.await.unwrap(), "no edits");
    assert!(result.is_err());
    assert!(s.learned_about(&ws).is_none());
    assert!(matches!(
        current(&s, &who, &ws, signer).await,
        Ok(AnalysisStatus::Consumed)
    ));
    assert!(
        !s.person_device_context_status(&who, Some(&ws))
            .briefing_ready
    );
}

#[tokio::test]
async fn real_owner_edits_survive_moved_citations_and_grouped_unkeyed_review() {
    use crate::person_learned::{CORRECT, FORGET, ObservedFact};
    use tilo_workspace_agent::learned::Observation;

    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let who = &owner.user_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let line = "I use rag paper for the workshop.";
    let another = "The archive is stored downstairs.";
    let observation = Observation {
        key: "workshop-paper".into(),
        observed_ms: 10,
    };
    assert_eq!(
        s.keep_observed_facts(
            who,
            &ws,
            "scout",
            &[ObservedFact {
                text: Some(line.into()),
                source: "[src:note-001]".into(),
                observation: observation.clone()
            }]
        )
        .unwrap(),
        1
    );
    let args = serde_json::json!({"fact":line, "text":"I use kraft paper for the workshop."});
    s.learned_invoke(who, &ws, None, CORRECT, args.as_object().unwrap())
        .unwrap();
    let facts = s.learned_about(&ws).unwrap();
    let edited = facts.facts.iter().next().unwrap().1;
    assert!(edited.by.is_none() && edited.is_confirmed());
    let keep = |text: &str, source: &str, key: Option<Observation>| {
        s.keep_reviewed_facts(
            who,
            &ws,
            "scout",
            s.learned_version(&ws).unwrap(),
            &[(text.into(), source.into(), key)],
            |_| Ok(()),
        )
    };
    assert!(keep(line, "[src:note-002]", None).is_err());
    assert!(
        keep(
            "I use linen paper.",
            "[src:note-003]",
            Some(Observation {
                observed_ms: 20,
                ..observation
            })
        )
        .is_err()
    );
    // An unrelated document can reuse the old scan position.
    keep(another, "[src:note-001]", None).unwrap();
    let args = serde_json::json!({"fact":another});
    s.learned_invoke(who, &ws, None, FORGET, args.as_object().unwrap())
        .unwrap();
    let before = s.learned_version(&ws).unwrap();
    assert!(keep("The archive is stored downstairs!", "[src:note-008]", None).is_err());
    assert!(
        s.keep_learned_fact(
            who,
            &ws,
            "scout",
            (
                &format!("The workshop is open. {another}"),
                "[src:note-032]"
            )
        )
        .is_err()
    );
    assert!(
        s.keep_learned_fact(who, &ws, "scout", (line, "[src:note-017]"))
            .is_err()
    );
    assert_eq!(s.learned_version(&ws).unwrap(), before);
}

#[tokio::test]
async fn a_known_observation_requires_the_exact_current_evidence_in_a_mixed_review() {
    use crate::person_learned::{CORRECT, FORGET, ObservedFact};
    use tilo_workspace_agent::learned::Observation;

    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let s = PersonServices::of(host.workspaces());
    let who = &owner.user_public_key;
    let ws = crate::fixtures::hosted(host.workspaces()).await.0;
    let text = "The archive is in the west annex.";
    let source = "Apple Notes excerpt (author unknown) [src:note-001]";
    let observed = |key: &str, observed_ms| Observation {
        key: key.into(),
        observed_ms,
    };
    let original = observed("archive-location", 30);
    s.keep_observed_facts(
        who,
        &ws,
        "scout",
        &[ObservedFact {
            text: Some(text.into()),
            source: source.into(),
            observation: original.clone(),
        }],
    )
    .unwrap();
    let known = s.learned_about(&ws).unwrap();
    let (id, fact) = known.facts.iter().next().unwrap();
    let fresh = (
        "You work at Gannet Printing.".to_owned(),
        "[src:profile]".to_owned(),
        None,
    );
    let known_row = (text.to_owned(), source.to_owned(), Some(original.clone()));
    let refused = |agent: &str, rows: &[_]| {
        let version = s.learned_version(&ws).unwrap();
        assert!(
            s.keep_reviewed_facts(who, &ws, agent, version, rows, |_| panic!(
                "invalid receipt"
            ))
            .is_err()
        );
        assert_eq!(version, s.learned_version(&ws).unwrap());
    };
    refused("scout", std::slice::from_ref(&known_row));
    refused("other", &[fresh.clone(), known_row.clone()]);
    for (citation, observation) in [
        ("[src:note-009]", Some(original)),
        (source, Some(observed("archive-location", 29))),
        (source, Some(observed("other-document", 30))),
        (source, None),
    ] {
        refused(
            "scout",
            &[fresh.clone(), (text.into(), citation.into(), observation)],
        );
    }
    s.keep_reviewed_facts(
        who,
        &ws,
        "scout",
        s.learned_version(&ws).unwrap(),
        &[fresh, known_row.clone()],
        |receipt| {
            assert_eq!(receipt.len(), 2);
            assert_eq!(
                receipt[1],
                crate::person_learned::review_fingerprint(id, fact)?
            );
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(s.learned_about(&ws).unwrap().facts.get(id), Some(fact));
    let routine = (
        "You used Inkwell for 235 minutes in the recorded 30 days.".into(),
        "[src:apps]".into(),
        None,
    );
    let edit = json!({"fact":text,"text":"The archive moved to the east annex."});
    s.learned_invoke(who, &ws, None, CORRECT, edit.as_object().unwrap())
        .unwrap();
    refused("scout", &[routine.clone(), known_row.clone()]);
    let remove = json!({"fact":"The archive moved to the east annex."});
    s.learned_invoke(who, &ws, None, FORGET, remove.as_object().unwrap())
        .unwrap();
    refused("scout", &[routine, known_row]);
}
