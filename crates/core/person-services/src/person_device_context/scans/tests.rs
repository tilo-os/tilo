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
    use crate::fixtures::{asking, caller, hosted, hosting_device, test_host};
    use std::task::{Context, Waker};
    use tilo_actions::remote::ExecutionLease;

    let dir = tempfile::tempdir().unwrap();
    let (key, owner) = hosting_device();
    let host = test_host(dir.path(), &key, &owner).await;
    let services = PersonServices::of(host.workspaces());
    let (workspace, id, _) = hosted(host.workspaces()).await;
    let person = &owner.user_public_key;
    let target = (person, Some(workspace.as_str()));
    let mut args = a_synced_device("mac");
    args.platform = "macos".into();
    args.clear_disabled = true;
    services
        .sync_device_context(target, args.clone())
        .await
        .unwrap();
    services
        .clear_device_context(target, ClearDeviceContext::default())
        .await
        .unwrap();
    let sign = |verb, body| {
        let mut req = asking("", body);
        req.target = person_device_context::target(verb);
        req.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                &workspace,
                &req,
                &owner,
                &key,
                tilo_clock::unix_now_ns(),
            )
            .unwrap(),
        ));
        req
    };
    let lease = ExecutionLease::mint();
    let device = caller(&owner)
        .in_workspace(&workspace)
        .in_execution(lease.clone());
    let status = services
        .device_context_invoke(
            Some(id),
            &device,
            CallerAuth::Device(Some(&owner)),
            &sign(person_device_context::STATUS, serde_json::json!({})),
        )
        .await
        .unwrap();
    args.scan_revision = Some(status["scanRevision"].as_str().unwrap().to_owned());
    let request = sign(
        person_device_context::SYNC,
        serde_json::to_value(&args).unwrap(),
    );
    let call = WorkspaceCall {
        workspace: Some(id),
        caller: &device,
        certificate: Some(&owner),
    };
    assert!(services.signed_context_owner(call, &request).await.is_ok());

    // Hold the real membership reader after the synchronous proof check.
    let state = services.workspace(&workspace).await.unwrap();
    let guard = state.lock().await;
    let mut upload =
        std::pin::pin!(services.sync_from_device(target, args, Some((call, &request))));
    assert!(
        upload
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    lease.close();
    drop(guard);
    assert_eq!(upload.await.unwrap_err(), uploads::STALE_SCAN);
    assert!(!services.device_status(person).unwrap().has_context);
}
