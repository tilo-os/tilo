//! Exercise the production reservation and dispatch boundaries. Every
//! model response is synthetic and the classifier transport is closed.

use super::*;
use crate::person_device_context::{ReviewDispatch, ScheduledQuestion};

async fn source(services: &crate::PersonServices, text: &str) -> ScheduledQuestion {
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
    let pending = services
        .person_pending_device_distillation(&person, Some(&workspace))
        .await
        .unwrap();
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
