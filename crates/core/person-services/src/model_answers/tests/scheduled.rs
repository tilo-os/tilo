//! Exercise the production reservation and dispatch boundaries. Every
//! model response is synthetic and the classifier transport is closed.

use super::*;
use crate::person_device_context::{PendingDeviceDistillation, ReviewDispatch, ScheduledQuestion};

async fn upload(services: &crate::PersonServices, text: &str) -> PendingDeviceDistillation {
    let person = services.device_cert().user_public_key;
    let workspace = ADA.to_string();
    let request = serde_json::from_value(serde_json::json!({
        "deviceId":"fieldbook","deviceName":"Fieldbook","enabledSources":["notes"],
        "sections":{"notes":[{"title":"Service","excerpt":text}]}
    }))
    .unwrap();
    services
        .sync_device_context((&person, Some(&workspace)), request)
        .await
        .unwrap();
    services
        .person_pending_device_distillation(&person, Some(&workspace))
        .await
        .unwrap()
}

async fn source(services: &crate::PersonServices, text: &str) -> ScheduledQuestion {
    let person = services.device_cert().user_public_key;
    let workspace = ADA.to_string();
    let pending = upload(services, text).await;
    services
        .record_device_context_distillation(
            &person,
            Some(&workspace),
            &pending.device_id,
            &pending.record_hash,
            "Waiting",
            0,
        )
        .await
        .unwrap();
    ScheduledQuestion {
        key: "first".into(),
        source: pending.record_hash,
        since_ms: 0,
    }
}

async fn due(
    services: &crate::PersonServices,
    questions: &[ScheduledQuestion],
) -> Option<ReviewDispatch> {
    // No live accounts. Reduce the interval to zero to exercise independent
    // attempts at the same instant without changing the application clock.
    services
        .person_live_reconciliation_with_questions(
            &services.device_cert().user_public_key,
            Some(&ADA.to_string()),
            0,
            questions,
        )
        .await?
        .dispatch
}

#[tokio::test]
async fn an_expired_attempt_releases_the_hold_and_a_second_dispatch_cannot_spend() {
    let dir = tempfile::tempdir().unwrap();
    let (server, model, script) =
        spend_model(dir.path(), &SOL, [Reply::text("{}").costing(1)]).await;
    let services = crate::PersonServices::of(server.workspaces());
    let first = [source(&services, "Check the quote").await];
    let price =
        tilo_model_gateway::pricing::estimated_max_cost_micros("gpt-6.2-sol", 1, 256).unwrap();
    let day = scout("2027-04-06", Some(price.saturating_mul(3)));
    let turn = TurnBudget::new(price);
    let model = model.spending_as(day.clone());
    let call = model
        .clone()
        .within_budget(Some(turn.clone()))
        .for_scheduled_review(Some(due(&services, &first).await.unwrap()));
    let request = asking("Work");
    let refusal = call
        .answer(&request, tilo_clock::now(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(refusal.model_error().kind, ErrorKind::TimedOut);
    assert!(script.asked().is_empty());
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.spent_by(&day), 0);
    assert_eq!(turn.spent_micros(), 0);
    // An independent scheduler already read the same opportunity.
    let replay = model
        .clone()
        .for_scheduled_review(Some(due(&services, &first).await.unwrap()));
    call.answer(&request, soon(), &mut |_| {}).await.unwrap();
    assert_eq!(turn.spent_micros(), 1);
    assert!(due(&services, &first).await.is_none());
    let stopped = replay
        .answer(&request, soon(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(stopped.model_error().kind, ErrorKind::Cancelled);
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.try_spent_by(&day), Ok(1));
    assert_eq!(script.asked().len(), 1);
    server.shutdown().await;
}

#[tokio::test]
async fn simultaneous_questions_are_independent_and_a_stale_source_cannot_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let (server, model, script) = spend_model(
        dir.path(),
        &SOL,
        [
            Reply::text("{}").costing(2),
            Reply::text("Second").costing(3),
        ],
    )
    .await;
    let services = crate::PersonServices::of(server.workspaces());
    let first = source(&services, "First version").await;
    let second = ScheduledQuestion {
        key: "second".into(),
        ..first.clone()
    };
    let questions = [first, second];
    let day = scout("2027-04-06", Some(1_000_000));
    let model = model.spending_as(day.clone());
    let one = model
        .clone()
        .for_scheduled_review(Some(due(&services, &questions).await.unwrap()));
    let same = model
        .clone()
        .for_scheduled_review(Some(due(&services, &questions).await.unwrap()));
    let request = asking("Work");
    let mut ignore = |_| {};
    let mut ignore_other = |_| {};
    let (a, b) = tokio::join!(
        one.answer(&request, soon(), &mut ignore),
        same.answer(&request, soon(), &mut ignore_other)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(script.asked().len(), 1);
    let other = model
        .clone()
        .for_scheduled_review(Some(due(&services, &questions).await.unwrap()));
    other.answer(&request, soon(), &mut |_| {}).await.unwrap();
    assert!(due(&services, &questions).await.is_none());
    assert_eq!(model.try_spent_by(&day), Ok(5));
    let old = [source(&services, "Second version").await];
    let pending = model
        .clone()
        .for_scheduled_review(Some(due(&services, &old).await.unwrap()));
    let current = [source(&services, "Third version").await];
    let cancelled = pending
        .answer(&request, soon(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(cancelled.model_error().kind, ErrorKind::Cancelled);
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.try_spent_by(&day), Ok(5));
    assert_eq!(script.asked().len(), 2);
    assert!(due(&services, &old).await.is_none());
    assert!(due(&services, &current).await.is_some());
    server.shutdown().await;
}

#[tokio::test]
async fn a_decision_and_the_main_review_share_one_dispatch() {
    let dir = tempfile::tempdir().unwrap();
    let (server, model, script) = spend_model(
        dir.path(),
        &GOOGLE,
        [Reply::text("normal review").costing(7)],
    )
    .await;
    let services = crate::PersonServices::of(server.workspaces());
    let first = [source(&services, "Classify the change").await];
    let day = scout("2027-04-06", Some(1_000_000));
    let model = model.spending_as(day.clone());
    let pass = model
        .clone()
        .for_scheduled_review(Some(due(&services, &first).await.unwrap()));
    let replay = model
        .clone()
        .for_scheduled_review(Some(due(&services, &first).await.unwrap()));
    let seen = AtomicBool::new(false);
    // Substitute only the actual send. No URL is contacted.
    let questions = [("current", "Is work pending?")];
    let outcome = pass
        .decisions_using("Work", &questions, soon(), |_, _| {
            seen.store(true, Ordering::Relaxed);
            std::future::ready(Err(crate::connections::wire::Problem::NoAnswer))
        })
        .await
        .unwrap();
    assert!(seen.load(Ordering::Relaxed));
    assert!(outcome.is_none());
    assert!(due(&services, &first).await.is_none());
    assert_eq!(model.reserved_by(&day), 0);
    seen.store(false, Ordering::Relaxed);
    let denied = replay
        .decisions_using("Work", &questions, soon(), |_, _| {
            seen.store(true, Ordering::Relaxed);
            std::future::ready(Err(crate::connections::wire::Problem::NoAnswer))
        })
        .await;
    assert!(denied.is_err());
    assert!(!seen.load(Ordering::Relaxed));
    pass.answer(&asking("Work"), soon(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(script.asked().len(), 1);
    assert_eq!(model.try_spent_by(&day), Ok(7));
    assert_eq!(model.reserved_by(&day), 0);
    server.shutdown().await;
}

pub(super) async fn on_device(services: &crate::PersonServices, script: &ScriptedProvider) {
    let first = [source(services, "A linked device can review this.").await];
    let day = scout("2027-04-06", Some(1_000_000));
    let model = services
        .workspace_model(ADA, Interaction::OneShot)
        .spending_as(day.clone());
    let pass = model
        .clone()
        .for_scheduled_review(Some(due(services, &first).await.unwrap()));
    let replay = model
        .clone()
        .for_scheduled_review(Some(due(services, &first).await.unwrap()));
    let request = asking("Check the update.");
    let before = script.asked().len();
    script.then(Reply::text("Device review"));
    assert_eq!(
        text_of(&pass.answer(&request, soon(), &mut |_| {}).await.unwrap()),
        "Device review"
    );
    assert!(due(services, &first).await.is_none());
    let refused = replay
        .answer(&request, soon(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(refused.model_error().kind, ErrorKind::Cancelled);
    assert_eq!(script.asked().len(), before.saturating_add(1));
    assert_eq!(model.reserved_by(&day), 0);
}

#[tokio::test]
async fn withdrawal_after_the_first_classifier_stops_the_queued_provider_calls() {
    use tilo_actions::remote::person_device_context::ClearDeviceContext;
    let dir = tempfile::tempdir().unwrap();
    let (server, model, script) = spend_model(
        dir.path(),
        &GOOGLE,
        [Reply::text("Must not run").costing(5)],
    )
    .await;
    let services = crate::PersonServices::of(server.workspaces());
    let first = [source(&services, "The original observation.").await];
    let day = scout("2027-04-06", Some(1_000_000));
    let pass = model
        .spending_as(day.clone())
        .for_scheduled_review(Some(due(&services, &first).await.unwrap()));
    let queued = pass.clone();
    let questions = [("current", "Is there work to do?")];
    let response = pass
        .decisions_using("Work", &questions, soon(), |_, _| async {
            // The classifier was already dispatched. Its response has not
            // returned, and the queued answer still holds the same handle.
            services
                .clear_device_context(
                    (
                        &services.device_cert().user_public_key,
                        Some(&ADA.to_string()),
                    ),
                    ClearDeviceContext {
                        device_id: Some("fieldbook".into()),
                        source: None,
                    },
                )
                .await
                .unwrap();
            Err(crate::connections::wire::Problem::NoAnswer)
        })
        .await
        .unwrap();
    assert!(response.is_none());
    let stopped = queued
        .answer(&asking("Work"), soon(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(stopped.model_error().kind, ErrorKind::Cancelled);
    let stopped = pass
        .decisions_using("Queued item", &questions, soon(), |_, _| {
            std::future::ready(Err(crate::connections::wire::Problem::NoAnswer))
        })
        .await
        .unwrap_err();
    assert_eq!(stopped.model_error().kind, ErrorKind::Cancelled);
    assert_eq!(pass.reserved_by(&day), 0);
    assert_eq!(pass.spent_by(&day), 0);
    assert!(script.asked().is_empty());
    server.shutdown().await;
}

#[cfg(any(unix, windows))]
#[tokio::test]
async fn only_the_committed_dispatch_can_send_for_an_upload() {
    use tilo_files::native::atomic::test_support::{Checkpoint, with_failure};

    let dir = tempfile::tempdir().unwrap();
    let (host, model, script) = spend_model(
        dir.path(),
        &SOL,
        [Reply::text("{}").costing(2), Reply::text("{}").costing(3)],
    )
    .await;
    let services = crate::PersonServices::of(host.workspaces());
    let person = services.device_cert().user_public_key;
    let workspace = ADA.to_string();
    let first = upload(&services, "Workshop quote").await;
    let competitor = services
        .person_pending_device_distillation(&person, Some(&workspace))
        .await
        .unwrap();
    assert_eq!(first.content_hash, competitor.content_hash);
    let mut changes = services.device_context_changes();
    let day = scout("2027-04-06", Some(1_000_000));
    let model = model.spending_as(day.clone());
    let answer = |review: &PendingDeviceDistillation| {
        model.clone().for_scheduled_review(review.dispatch.clone())
    };
    let request = asking("Work");
    let worker = answer(&first);
    let classifier = answer(&first);
    let other = answer(&competitor);
    let dispatch = first.dispatch.as_ref().unwrap();
    assert!(
        !dispatch
            .start(&services, Some(&BO.to_string()), soon())
            .await
            .unwrap()
    );

    // Inject at the atomic writer on the polling thread, after the strict
    // reload and the budget reservation, on both sides of publication.
    let refuse = async |call: &ModelAnswerer, checkpoint| {
        let mut ignore = |_| {};
        let mut attempt = std::pin::pin!(call.answer(&request, soon(), &mut ignore));
        let result =
            std::future::poll_fn(|cx| with_failure(checkpoint, || attempt.as_mut().poll(cx))).await;
        assert!(matches!(result, Err(ModelRefusal::SettingsUnreadable)));
        assert_eq!(model.reserved_by(&day), 0);
    };
    refuse(&worker, Checkpoint::BeforePublish).await;
    assert!(!changes.has_changed().unwrap());
    assert!(script.asked().is_empty());
    assert!(services.is_current_device_distillation(&person, &first));
    assert!(services.is_current_device_distillation(&person, &competitor));
    worker.answer(&request, soon(), &mut |_| {}).await.unwrap();
    assert!(changes.has_changed().unwrap());
    changes.borrow_and_update();
    assert!(services.is_current_device_distillation(&person, &first));
    assert!(!services.is_current_device_distillation(&person, &competitor));
    let denied = async |call: &ModelAnswerer| {
        let error = call
            .answer(&request, soon(), &mut |_| {})
            .await
            .unwrap_err();
        assert_eq!(error.model_error().kind, ErrorKind::Cancelled);
    };
    denied(&other).await;
    classifier
        .answer(&request, soon(), &mut |_| {})
        .await
        .unwrap();
    assert!(!changes.has_changed().unwrap());
    let updated = upload(&services, "Updated quote").await;
    denied(&worker).await;
    denied(&classifier).await;

    // A rename whose durability could not be confirmed has spent the
    // opportunity on disk. Neither this worker nor a reload may send.
    changes.borrow_and_update();
    let next = answer(&updated);
    refuse(&next, Checkpoint::BeforeCommit).await;
    assert!(!services.is_current_device_distillation(&person, &updated));
    assert!(
        services
            .person_pending_device_distillation(&person, Some(&workspace))
            .await
            .is_none()
    );
    denied(&next).await;
    denied(&answer(&updated)).await;
    assert!(!changes.has_changed().unwrap());
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.try_spent_by(&day), Ok(5));
    assert_eq!(script.asked().len(), 2);
    host.shutdown().await;
}

#[tokio::test]
async fn a_local_refusal_cannot_spend_or_consume_the_upload() {
    let dir = tempfile::tempdir().unwrap();
    let local = Linking {
        name: "Fieldbook",
        protocol: ProviderProtocol::OpenAiCompatible,
        endpoint: "http://127.0.0.1:9/v1",
        key: None,
        models: &["fieldbook"],
    };
    let (host, model, script) =
        spend_model(dir.path(), &local, [Reply::text("{}").costing(7)]).await;
    let services = crate::PersonServices::of(host.workspaces());
    // Only the in-process scripted provider handles this keyless test route.
    services.call_private_model_addresses(true);
    let person = services.device_cert().user_public_key;
    let workspace = ADA.to_string();
    let data = serde_json::from_value(serde_json::json!({
        "deviceId":"fieldbook","deviceName":"Fieldbook","enabledSources":["notes"],
        "sections":{"notes":[{"title":"Service","excerpt":"Check the quote."}]}
    }))
    .unwrap();
    services
        .sync_device_context((&person, Some(&workspace)), data)
        .await
        .unwrap();
    let pending = || services.person_pending_device_distillation(&person, Some(&workspace));
    let day = scout("2027-04-06", Some(50_000));
    let denied = model
        .clone()
        .spending_as(scout("2027-04-06", Some(0)))
        .for_scheduled_review(pending().await.unwrap().dispatch);
    assert!(matches!(
        denied.answer(&asking("Work"), soon(), &mut |_| {}).await,
        Err(ModelRefusal::DayLimitReached { .. })
    ));
    let model = model.spending_as(day.clone()).reserving(20);
    let first = model
        .clone()
        .for_scheduled_review(pending().await.unwrap().dispatch);
    let request = asking("Work");
    let expired = first
        .answer(&request, tilo_clock::now(), &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(expired.model_error().kind, ErrorKind::TimedOut);
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.spent_by(&day), 0);
    assert!(script.asked().is_empty());
    let other = model
        .clone()
        .for_scheduled_review(pending().await.unwrap().dispatch);
    let (mut left, mut right) = (|_| {}, |_| {});
    let (a, b) = tokio::join!(
        first.answer(&request, soon(), &mut left),
        other.answer(&request, soon(), &mut right)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(model.reserved_by(&day), 0);
    assert_eq!(model.try_spent_by(&day), Ok(7));
    assert_eq!(script.asked().len(), 1);
    assert!(script.asked().first().unwrap().protected);
    assert!(pending().await.is_none());
    host.shutdown().await;
}

#[tokio::test]
async fn an_unsized_upload_reserves_and_sends_the_same_answer_allowance() {
    use agent_provider_config::{OpenAiApi, wire};

    for (api, field, asked) in [
        (None, "max_output_tokens", 128_000),
        (
            Some(OpenAiApi::ChatCompletions),
            "max_completion_tokens",
            65_536,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (host, model, script) =
            spend_model(dir.path(), &SOL, [Reply::text("{}").costing(52_210)]).await;
        let services = crate::PersonServices::of(host.workspaces());
        let root = services.workspace_root(&ADA.to_string());
        let mut config = provider_config(&root);
        let profile = config.profiles.first_mut().unwrap();
        profile.openai_api = api;
        save_provider_config(&root, &config).unwrap();
        let initial = upload(&services, "Review the quote.").await;
        let call = model.for_scheduled_review(initial.dispatch);
        let mut request = asking("Work");
        request.tool_choice = ToolChoice::None;
        request.max_output_tokens = asked;

        // One input token and the standard 16,384 output tokens at the
        // selected model's rates. A local denial leaves the upload available.
        let day = scout("2027-04-06", Some(163_842));
        let short = call.clone().within_budget(Some(TurnBudget::new(163_841)));
        assert_eq!(
            short
                .answer(&request, soon(), &mut |_| {})
                .await
                .unwrap_err(),
            ModelRefusal::InsufficientBudget {
                estimated_micros: 163_842,
                remaining_micros: 163_841,
            }
        );
        assert!(script.asked().is_empty());
        let call = call.spending_as(day.clone());
        let mut held = 0;
        let result = call
            .answer(&request, soon(), &mut |_| {
                held = call.reserved_by(&day);
            })
            .await
            .unwrap();
        assert_eq!(held, 163_842);
        assert_eq!(call.reserved_by(&day), 0);
        assert_eq!(result.spent_today_micros, Some(52_210));
        assert_eq!(call.try_spent_by(&day), Ok(52_210));
        assert_eq!(request.max_output_tokens, asked);

        let sent = script.asked();
        assert_eq!(sent.len(), 1);
        let sent = &sent[0];
        assert!(sent.protected);
        assert_eq!(sent.model, "gpt-6.2-sol");
        assert_eq!(sent.endpoint, SOL.endpoint);
        assert_eq!(sent.request.messages, request.messages);
        assert_eq!(
            sent.request.max_output_tokens,
            ModelDescriptor::DEFAULT_OUTPUT_TOKENS
        );
        let profile = config.profiles.first().unwrap();
        let body = wire::body(profile, &sent.model, &sent.request, wire::Ask::default()).unwrap();
        assert_eq!(body[field], 16_384);
        assert_eq!(provider_config(&root), config);
        host.shutdown().await;
    }
}

#[tokio::test]
async fn the_upload_fallback_respects_explicit_limits_and_other_calls() {
    use agent_provider_config::{ModelRequestLimits, wire};

    let dir = tempfile::tempdir().unwrap();
    let (host, model, script) = spend_model(dir.path(), &SOL, []).await;
    let services = crate::PersonServices::of(host.workspaces());
    let questions = [source(&services, "First quote").await];
    let scheduled = due(&services, &questions).await.unwrap();
    let initial = upload(&services, "Second quote").await.dispatch.unwrap();
    let mut resolved = model.resolve().unwrap();
    let mut request = asking("Work");
    request.tool_choice = ToolChoice::None;
    request.max_output_tokens = 128_000;
    assert!(resolved.bounded_upload(None, &request).is_none());
    assert!(
        resolved
            .bounded_upload(Some(&scheduled), &request)
            .is_none()
    );
    request.max_output_tokens = 3072;
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    request.max_output_tokens = 128_000;
    resolved.model.context_window = Some(8192);
    let small = resolved.bounded_upload(Some(&initial), &request).unwrap();
    assert_eq!(small.max_output_tokens, 8192);
    resolved.model.context_window = None;
    resolved.model.max_output_tokens = Some(32_768);
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    resolved.model.max_output_tokens = None;
    resolved.model.request_limits = Some(ModelRequestLimits {
        max_output_tokens: 32_768,
        runtime_context_tokens: None,
        plan_timeout_ms: None,
    });
    resolved.profile.models[0] = resolved.model.clone();
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    assert_eq!(
        wire::output_cap(&resolved.profile, &resolved.model.id, 128_000).unwrap(),
        32_768
    );
    resolved.model.request_limits = None;
    resolved.profile.models[0] = resolved.model.clone();
    resolved
        .profile
        .omit_params
        .push("max_output_tokens".into());
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    resolved.profile.omit_params.clear();
    resolved.profile.endpoint = "https://api.openai.com.example.test/v1".into();
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    resolved.profile = ProviderProfile::hosted(ProviderProtocol::Anthropic);
    assert!(resolved.bounded_upload(Some(&initial), &request).is_none());
    assert!(script.asked().is_empty());
    host.shutdown().await;
}

#[tokio::test]
async fn full_profile_limits_follow_the_resolved_route_and_narrower_settings() {
    use agent_provider_config::{ModelRequestLimits, wire};

    let dir = tempfile::tempdir().unwrap();
    let (host, model, script) = spend_model(dir.path(), &SOL, []).await;
    let services = crate::PersonServices::of(host.workspaces());
    let person = services.device_cert().user_public_key;
    upload(&services, "Workshop").await;
    let initial = services
        .pending_fixture_profile(&person, Some(&ADA.to_string()))
        .await
        .unwrap();
    let call = model.clone().for_scheduled_review(initial.dispatch);
    let expected = ProfileLimits {
        context: 1_050_000,
        input: 922_000,
        output: 128_000,
    };
    let linked = call.linked_for_upload().unwrap();
    assert_eq!(linked.output_limit, Some(128_000));
    assert_eq!(linked.profile_limits, Some(expected));
    assert_eq!(
        model.clone().reviewed().unwrap().1.profile_limits,
        Some(expected)
    );
    assert!(model.linked_for_upload().unwrap().profile_limits.is_none());
    // Saving those same allowances by hand must produce the same review,
    // wire request and long-input reservation as the unconfigured route.
    let selected = model.resolve().unwrap();
    crate::person_settings::set_model_request_limits(
        &services.workspace_root(&ADA.to_string()),
        &selected.profile.id,
        &selected.model.id,
        (Some(128_000), Some(1_050_000), None),
    )
    .unwrap();
    assert_eq!(
        call.linked_for_upload().unwrap().profile_limits,
        Some(expected)
    );
    let mut resolved = model.resolve().unwrap();
    assert!(resolved.model.request_limits.is_some());
    assert!(script.asked().is_empty());

    // The first byte in the higher input tier must be priced before the
    // initial claim. Check the actual protected request and its wire body.
    let mut request = asking(&"x".repeat(1_088_001));
    request.tool_choice = ToolChoice::None;
    request.max_output_tokens = expected.output;
    let day = scout("2027-04-06", Some(3_008_004));
    let call = call.spending_as(day.clone());
    script.then(Reply::text("{}").costing(1_088_014));
    let mut held = 0;
    call.answer(&request, soon(), &mut |_| held = call.reserved_by(&day))
        .await
        .unwrap();
    assert_eq!(held, 3_008_004);
    assert_eq!(call.reserved_by(&day), 0);
    assert_eq!(call.try_spent_by(&day), Ok(1_088_014));
    let sent = script.asked();
    assert_eq!(sent.len(), 1);
    let sent = sent.first().unwrap();
    assert!(sent.protected);
    let body = wire::body(
        &resolved.profile,
        &sent.model,
        &sent.request,
        wire::Ask::default(),
    )
    .unwrap();
    assert_eq!(body["max_output_tokens"], 128_000);
    assert!(body.get("max_tokens").is_none());

    resolved.model.context_window = Some(120_000);
    resolved.model.max_output_tokens = Some(12_000);
    resolved.model.request_limits = Some(ModelRequestLimits {
        max_output_tokens: 8192,
        runtime_context_tokens: Some(64_000),
        plan_timeout_ms: None,
    });
    let restricted = resolved.profile_limits().unwrap();
    assert_eq!((restricted.context, restricted.output), (64_000, 8192));
    resolved.model.id.push_str("-other");
    assert!(resolved.profile_limits().is_none());
    resolved.model.id = "gpt-6.2-sol".into();
    resolved.profile.endpoint = "https://api.openai.com.example.test/v1".into();
    assert!(resolved.profile_limits().is_none());
    host.shutdown().await;
}
