//! Stop the optional Chat action at its receipt, after an ordinary Mac review.
//! Accepting that action does not simulate a delivered message.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed fixture fails its test"
)]

use super::{CHAT, Intro, PersonServices, ServerAgents, WorkspaceId, json};
use crate::agents::{FixedKeys, assistant, device_turn_tests};
use std::sync::Arc;
use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, ReceiptStatus, TestProvider, pending,
};
use tilo_person_services::model_answers::{
    ProviderProtocol,
    scripted::{Linking, Reply, ScriptedProvider},
};

async fn studio_model(services: &PersonServices, workspace: &str) -> Arc<ScriptedProvider> {
    services
        .link_model_for(
            workspace,
            &Linking {
                name: "Studio model",
                protocol: ProviderProtocol::OpenAiCompatible,
                endpoint: "https://model.example.test/v1",
                key: Some("fixture"),
                models: &["fixture-model"],
            },
            true,
        )
        .await
        .unwrap();
    let script = ScriptedProvider::answering([
        Reply::text("{}"),
        Reply::text("{}"),
        Reply::text("{}"),
        Reply::text(r#"{"people":[]}"#),
        Reply::text("{}"),
        Reply::text(r#"{"lifeSummary":"Studio tools"}"#),
        Reply::text(
            r#"{"facts":[{"text":"Used Sketchpad.","value":"Sketchpad","source":"[src:apps]"}]}"#,
        ),
    ]);
    services.answer_models_with(script.clone());
    script
}

async fn review_with_intro(replace: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, _) = device_turn_tests::scout_on_a_device(dir.path()).await;
    host.away();
    let ws = host.workspaces();
    let keeper = ws.device_cert().user_public_key;
    let services = PersonServices::of(ws);
    let assistant = assistant::assistant_of(ws, &workspace, &keeper)
        .await
        .unwrap()
        .unwrap();
    let script = studio_model(&services, &workspace).await;
    services.set_device_onboarding_hold(&keeper, true);
    let scan = |minutes| {
        serde_json::from_value(json!({
            "deviceId":"studio-mac","deviceName":"Studio","platform":"macos",
            "enabledSources":["apps"],"clearDisabled":true,
            "sections":{"apps":{"apps":[{"name":"Sketchpad","minutes30d":minutes}]}}
        }))
        .unwrap()
    };
    let owner = (&keeper, Some(workspace.as_str()));
    let status = || services.person_device_context_status(&keeper, owner.1);
    let day = || services.person_day_in(&keeper, owner.1).intro;
    let receipt = services.sync_device_context(owner, scan(41)).await.unwrap();
    let review = services
        .person_pending_device_distillation(&keeper, owner.1)
        .await
        .unwrap();
    let (sent, mut writes) = tokio::sync::mpsc::unbounded_channel();
    let broker = Arc::new(TestProvider::new().answering(move |_, request| {
        let (reply, result) = pending();
        sent.send((request.clone(), reply)).unwrap();
        result
    }));
    let agents = ServerAgents::on_device(ws.clone(), broker, Arc::new(FixedKeys));
    let mut run = Box::pin(agents.run_device_context_distillation(
        workspace.clone(),
        WorkspaceId::parse(&workspace).unwrap(),
        keeper,
        assistant,
        review,
    ));
    let (request, reply) = tokio::select! {
        () = &mut run => panic!("missing intro after {} calls: {:?}", script.asked().len(), status()),
        write = writes.recv() => write.unwrap(),
    };
    assert_eq!(request.target.provider, CHAT);
    assert_eq!(request.target.address.action, "write_to");
    let committed = status();
    assert_eq!(
        committed.devices[0].distilled_hash,
        receipt.devices[0].content_hash
    );
    assert_eq!(committed.devices[0].distilled_facts_count, 1);
    assert_eq!(day(), Intro::NotStarted);
    if replace {
        services.sync_device_context(owner, scan(52)).await.unwrap();
        reply.complete(Err(ActionCallError::NotPermitted));
    } else {
        reply.complete(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput::default(),
            },
        }));
    }
    run.await;
    let after = status();
    assert_eq!(script.asked().len(), 7);
    assert!(writes.try_recv().is_err());
    if replace {
        assert_eq!(day(), Intro::NotStarted);
        assert_eq!(after.distillation_stage.as_deref(), Some("queued"));
        assert_ne!(
            after.devices[0].content_hash,
            receipt.devices[0].content_hash
        );
        assert!(
            after.distillation_pending && !after.briefing_ready && after.intro_held,
            "{after:?}"
        );
        let next = services
            .person_pending_device_distillation(&keeper, owner.1)
            .await
            .unwrap();
        assert_eq!(next.dispatch.unwrap().profile_review(), Some(false));
    } else {
        assert!(matches!(day(), Intro::Going { .. }));
        assert_eq!(after, committed);
        assert!(after.briefing_ready && after.intro_held, "{after:?}");
    }
    assert!(committed.briefing_ready && committed.intro_held && !committed.distillation_pending);
    assert_eq!(committed.distillation_stage.as_deref(), Some("ready"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn accepting_the_intro_only_starts_the_day_introduction() {
    review_with_intro(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_intro_denial_cannot_release_a_replacement() {
    review_with_intro(true).await;
}
