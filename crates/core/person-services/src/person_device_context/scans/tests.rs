use super::super::{tests::a_synced_device, *};

#[tokio::test]
async fn clearing_an_absent_source_cannot_rearm_a_claimed_promise() {
    use std::future::{Future, poll_fn};
    async fn at<T>(ms: u64, work: impl Future<Output = T>) -> T {
        let mut work = std::pin::pin!(work);
        poll_fn(|cx| tilo_clock::with_wall_ms(ms, || work.as_mut().poll(cx))).await
    }
    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = crate::fixtures::hosting_device();
    let person = &owner.user_public_key;
    let target = (person, None);
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let old = serde_json::from_value(serde_json::json!({"deviceId":"old","deviceName":"Old",
        "enabledSources":["profile"],"sections":{"profile":{"fullName":"Ada"}}}))
    .unwrap();
    services.sync_device_context(target, old).await.unwrap();
    services
        .clear_device_context(target, ClearDeviceContext::default())
        .await
        .unwrap();
    services
        .sync_device_context(target, a_synced_device("laptop"))
        .await
        .unwrap();
    let pending = services
        .person_pending_device_distillation(person, None)
        .await
        .unwrap();
    let now = tilo_clock::unix_now_ms();
    let due = now + 180_000;
    let request = DistilledOpenLoop {
        title: "Report on the documents".into(),
        state: person_device_context::OpenLoopState::WaitingOnOther,
        source_refs: vec!["src:note-001".into()],
        opened_evidence: "I promised an update.".into(),
        provenance: "source-verified".into(),
        review_at_ms: Some(i64::try_from(due).unwrap()),
        ..Default::default()
    };
    services
        .reconcile_device_open_loops(person, &pending, None, &[request], &[])
        .await
        .unwrap();
    services
        .record_device_context_distillation(
            person,
            None,
            &pending.device_id,
            &pending.record_hash,
            "Waiting",
            0,
        )
        .await
        .unwrap();
    let review = at(
        due,
        services.person_live_reconciliation_due(person, None, 3_600_000),
    )
    .await
    .unwrap();
    let deadline = tilo_clock::now()
        .checked_add(std::time::Duration::from_secs(30))
        .unwrap();
    assert!(
        review
            .dispatch
            .unwrap()
            .start(&services, None, deadline)
            .await
            .unwrap()
    );
    // A billable handoff with no successful result must remain consumed.
    let prior = services.load_device_context_store(person).unwrap();
    assert_eq!(prior.review_attempts.len(), 1);
    services
        .clear_device_context(
            target,
            ClearDeviceContext {
                device_id: None,
                source: Some(ContextSource::Profile),
            },
        )
        .await
        .unwrap();
    host.shutdown().await;
    let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    assert!(
        at(
            due + 90_000,
            services.person_live_reconciliation_due(person, None, 3_600_000)
        )
        .await
        .is_none()
    );
    let after = services.load_device_context_store(person).unwrap();
    assert_eq!(after.publication.generation, prior.publication.generation);
    assert_eq!(after.review_attempts, prior.review_attempts);
    assert_eq!(after.upload_attempts, prior.upload_attempts);
}

#[tokio::test]
async fn closing_the_lease_while_membership_waits_prevents_the_signed_write() {
    Box::pin(cancel_during_membership(Interruption::AfterWithdrawal)).await;
}

#[tokio::test]
async fn cancelling_the_first_signed_scan_cannot_publish_an_ordinary_review() {
    Box::pin(cancel_during_membership(Interruption::FirstScan)).await;
}

#[tokio::test]
async fn an_expired_signer_cannot_publish_an_unattributed_first_scan() {
    Box::pin(cancel_during_membership(Interruption::ExpiredSigner)).await;
}

enum Interruption {
    FirstScan,
    AfterWithdrawal,
    ExpiredSigner,
}

async fn cancel_during_membership(case: Interruption) {
    use crate::fixtures::{asking, caller, device_cert, hosted, signed_from, test_host};
    use std::task::{Context, Waker};
    use tilo_user_identity::{DeviceCapabilities, sign_device_cert};
    use tilo_workspace_service::workspaces::fixtures::remember_admitted;

    let dir = tempfile::tempdir().unwrap();
    let root = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let (key, mut owner) = device_cert(&root, "Studio", DeviceCapabilities::member());
    let expires = tilo_clock::unix_now_ms().checked_add(600_000).unwrap();
    owner.expires_at_ns = Some(expires.checked_mul(1_000_000).unwrap());
    sign_device_cert(&mut owner, &root).unwrap();
    remember_admitted(&owner, &key);
    let host = test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let (workspace, id, _) = hosted(host.workspaces()).await;
    let person = &owner.user_public_key;
    let target = (person, Some(workspace.as_str()));
    let mut args = a_synced_device("mac");
    args.platform = "macos".into();
    args.clear_disabled = true;
    let withdrawn = matches!(case, Interruption::AfterWithdrawal);
    if withdrawn {
        services
            .sync_device_context(target, args.clone())
            .await
            .unwrap();
        services
            .clear_device_context(target, ClearDeviceContext::default())
            .await
            .unwrap();
    }
    let device = caller(&owner).in_workspace(&workspace).in_new_execution();
    let auth = CallerAuth::Device(Some(&owner));
    let sign = |verb, body| {
        let mut req = asking("", body);
        req.target = person_device_context::target(verb);
        signed_from(&req, &workspace, (&owner, &device))
    };
    let invoke = async |request: &InvokeRequest| {
        services
            .device_context_invoke(Some(id), &device, auth, request)
            .await
    };
    let status = invoke(&sign(person_device_context::STATUS, serde_json::json!({})))
        .await
        .unwrap();
    args.scan_revision = status["scanRevision"].as_str().map(str::to_owned);
    assert_eq!(args.scan_revision.is_some(), withdrawn);
    invoke(&sign(
        person_device_context::DISTILL,
        serde_json::json!({"holdIntro":true}),
    ))
    .await
    .unwrap();
    let selected = || {
        services
            .scan_selection(person, &workspace, owner.device_public_key)
            .selected()
    };
    assert!(selected());
    let before = services.load_device_context_store(person).unwrap();
    let request = sign(
        person_device_context::SYNC,
        serde_json::to_value(&args).unwrap(),
    );
    // Hold the real membership reader after the synchronous proof check.
    let state = services.workspace(&workspace).await.unwrap();
    let guard = state.lock().await;
    let mut upload = std::pin::pin!(invoke(&request));
    assert!(
        upload
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let result = if matches!(case, Interruption::ExpiredSigner) {
        drop(guard);
        std::future::poll_fn(|cx| {
            tilo_clock::with_wall_ms(expires.checked_add(1).unwrap(), || upload.as_mut().poll(cx))
        })
        .await
    } else {
        device.retire_execution();
        drop(guard);
        upload.await
    };
    let pending = services
        .person_pending_device_distillation(person, Some(&workspace))
        .await;
    assert!(
        pending.is_none(),
        "cancelled scan became eligible for dispatch"
    );
    assert!(matches!(result, Err(ActionCallError::Refused { .. })));
    assert_eq!(services.load_device_context_store(person).unwrap(), before);
    assert!(selected());
}

#[tokio::test]
async fn an_ordinary_earlier_device_needs_no_lease_but_a_retired_one_cannot_write() {
    use crate::fixtures::{asking, caller, hosted, hosting_device, test_host};

    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let (workspace, id, _) = hosted(host.workspaces()).await;
    let auth = CallerAuth::Device(Some(&owner));
    let device = caller(&owner).in_workspace(&workspace);
    let retired = device.clone().in_new_execution();
    retired.retire_execution_because("This connection ended.");
    let mut request = asking(
        "",
        serde_json::json!({
            "deviceId":"old-phone", "deviceName":"Phone", "platform":"ios",
            "enabledSources":["profile"], "sections":{"profile":{"computerName":"Studio"}}
        }),
    );
    request.target = person_device_context::target(person_device_context::SYNC);
    assert!(matches!(
        services.device_context_invoke(Some(id), &retired, auth, &request).await,
        Err(ActionCallError::Refused { reason }) if reason == retired.execution_ended_words()
    ));
    let who = &owner.user_public_key;
    assert!(
        !services
            .device_status(who, Some(&workspace))
            .unwrap()
            .has_context
    );
    assert!(device.execution_lease().is_none());
    let result = services
        .device_context_invoke(Some(id), &device, auth, &request)
        .await
        .unwrap();
    assert_eq!(result["hasContext"], true);
    let state = services.load_device_context_store(who).unwrap();
    let attempt = state.attempt(&state.devices["old-phone"]).unwrap();
    assert_eq!(attempt.state, initial::State::Fresh);
    assert!(!attempt.profile && attempt.profile_sender.is_none());
}

mod overlap;
