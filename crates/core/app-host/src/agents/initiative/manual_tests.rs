//! Exercise the registered owner actions and the assistant's signed turn using
//! the same daemon workspaces. The Tasks package itself is exercised in the
//! daemon tests. This fixture records what is handed to its dispatch.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a fixture failing is its test failing"
)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};
use tilo_actions::ActionOutput;
use tilo_actions::remote::person_initiative as pi;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CatalogueQuery, InvokeArgument, InvokeRequest,
    ReceiptStatus, TestProvider,
};
use tilo_person_services::model_answers::scripted::{Linking, ScriptedProvider};
use tilo_workspace_service::workspaces::{
    Workspaces,
    fixtures::{admit, host_dispatch, record_grants},
    providers::Reach,
};

use super::{EngineActions, Initiative};
use crate::agents::{FixedKeys, ServerAgents, assistant, device_turn_tests, going, invocation_of};

mod snapshot;
mod suggestions;

pub(super) fn manual(ws: &Workspaces, broker: Arc<TestProvider>) -> Arc<Initiative> {
    let _ = host_dispatch(ws);
    let cert = ws.device_cert().clone();
    Initiative::manual_on_device(
        ws,
        EngineActions::new(broker.clone(), Arc::new(FixedKeys)),
        move |caller, seen| {
            assert_eq!(seen, &cert);
            assert_eq!(caller.device_public_key(), Some(&cert.device_public_key));
            Ok(broker.clone())
        },
    )
}

pub(super) fn device_owner(ws: &Workspaces, workspace: &str) -> Caller {
    let cert = ws.device_cert();
    Caller::authenticated(cert.user_public_key, cert.device_public_key).in_workspace(workspace)
}

pub(super) fn ask(resource: &str, action: &str, args: Value) -> InvokeRequest {
    let Value::Object(args) = args else {
        panic!("named arguments")
    };
    invocation_of(pi::target(resource, action), InvokeArgument::Json(args))
}

pub(super) async fn snapshot_model(
    ws: &Workspaces,
    workspace: &str,
) -> (Arc<ScriptedProvider>, String) {
    let services = tilo_person_services::PersonServices::of(ws);
    let model = ScriptedProvider::answering([]);
    services.answer_models_with(model.clone());
    let provider = services
        .link_model_for(
            workspace,
            &Linking {
                name: "Fixture provider",
                protocol: agent_provider_config::ProviderProtocol::OpenAiCompatible,
                endpoint: "https://model.example.test/v1/private-path?secret=query",
                key: Some("fixture-credential"),
                models: &["fixture-model"],
            },
            true,
        )
        .await
        .unwrap();
    services
        .set_vision_for(workspace, &provider, "fixture-model", true)
        .unwrap();
    (model, provider)
}

pub(super) async fn answer(
    device: &(dyn ActionProvider + Sync),
    caller: &Caller,
    request: InvokeRequest,
) -> Result<Value, String> {
    let invocation = request.invocation;
    let mut receipt = device
        .invoke(caller, request)
        .await
        .unwrap()
        .map_err(|error| error.own_words())?;
    tilo_test_env::within("the private operation ends", async {
        loop {
            match receipt.status {
                ReceiptStatus::Completed { output } => return Ok(output.value.unwrap()),
                ReceiptStatus::Rejected { error } => return Err(error.own_words()),
                ReceiptStatus::Failed { error } => return Err(error.message),
                ReceiptStatus::Cancelled { .. } => return Err("cancelled".to_owned()),
                ReceiptStatus::Accepted => {
                    if let Some(change) = device.next_change(caller, &invocation) {
                        change.await.unwrap();
                    }
                    receipt = device.observe(caller, &invocation).unwrap().receipt();
                }
            }
        }
    })
    .await
}

async fn offered(provider: &(dyn ActionProvider + Sync), caller: &Caller) -> Vec<String> {
    let query = CatalogueQuery {
        provider: Some(pi::PROVIDER.to_owned()),
        max_results: 50,
        ..Default::default()
    };
    let page = provider.query(caller, query).await.unwrap().unwrap();
    page.rows
        .into_iter()
        .filter_map(|r| r.action)
        .map(|action| {
            assert_eq!(action.address.resource, pi::PROPOSALS);
            assert!(action.params.iter().all(|p| p.name.as_ref() != "event"));
            action.address.action
        })
        .collect()
}

fn snapshot_contracts(ws: &Workspaces, rows: &[String]) {
    for (action, protected) in [
        (pi::SNAPSHOT_OPTIONS, None),
        (pi::SNAPSHOT_CONTEXT, Some("lookup")),
        (pi::ASSESS, Some("snapshot")),
    ] {
        assert!(rows.iter().any(|row| row == action));
        let request = ask(pi::PROPOSALS, action, json!({}));
        let provider = ws.providers().in_workspace(&request.target).unwrap();
        let contract = provider.contract(&request.target).unwrap();
        assert!(contract.validate_declaration().is_empty());
        assert!(contract.person_answers() && !contract.reaches_agents());
        assert!(contract.answers_a_secret() && ws.secret_answers()(&request));
        assert!(contract.execution.cancellable() && !contract.retry.may_auto_retry());
        assert_eq!(
            ws.secret_parameters()(&request.target).unwrap(),
            protected.into_iter().collect::<Vec<_>>()
        );
    }
}

// A failed review can reach clients that have no retry offer. Read the real
// status the worker publishes, including when no model could be selected.
async fn check_failed_analysis(onboarding: bool, answers: &[&str], expected: &str) {
    use tilo_person_services::PersonServices;
    use tilo_person_services::model_answers::scripted::Reply;

    let scratch = tempfile::tempdir().unwrap();
    let (host, workspace, _) = device_turn_tests::scout_on_a_device(scratch.path()).await;
    host.away();
    let ws = host.workspaces();
    let person = ws.device_cert().user_public_key;
    let services = PersonServices::of(ws);
    let script = if answers.is_empty() {
        let unused = ScriptedProvider::answering([]);
        services.answer_models_with(unused.clone());
        unused
    } else {
        let (script, _) = snapshot_model(ws, &workspace).await;
        for answer in answers {
            script.then(Reply::text(answer));
        }
        script
    };
    let scout = assistant::assistant_of(ws, &workspace, &person)
        .await
        .unwrap()
        .unwrap();
    let broker = Arc::new(TestProvider::new());
    let agents = ServerAgents::on_device(ws.clone(), broker, Arc::new(FixedKeys));
    let upload = serde_json::from_value(json!({
        "deviceId": "notebook", "deviceName": "Notebook", "enabledSources": ["notes"],
        "sections": {"notes": [{"title": "Workshop", "excerpt": "The hall has 12 seats."}]}
    }))
    .unwrap();
    services
        .sync_device_context((&person, Some(&workspace)), upload)
        .await
        .unwrap();
    if onboarding {
        services.set_device_onboarding_hold(&person, true);
        services
            .pending_fixture_profile(&person, Some(&workspace))
            .await
            .unwrap();
    }
    let mut changes = services.device_context_changes();
    agents
        .maybe_distill_device_contexts_in(&workspace, &[(scout.id.0.clone(), scout)].into())
        .await;
    let status = tilo_test_env::within("the review to report its outcome", async {
        loop {
            let status = services.person_device_context_status(&person, Some(&workspace));
            if status.distillation_stage.as_deref() == Some("failed") || status.briefing_ready {
                break status;
            }
            changes.changed().await.unwrap();
        }
    })
    .await;
    assert_eq!(status.distillation_stage.as_deref(), Some("failed"));
    assert_eq!(status.distillation_detail.as_deref(), Some(expected));
    assert!(status.distillation_pending && !status.briefing_ready);
    assert!(status.retry_id.is_none());
    assert_eq!(script.asked().len(), answers.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unconfigured_review_reports_no_response_without_diagnosing_a_connection() {
    let update = "I couldn't get a model response to check this update.";
    Box::pin(check_failed_analysis(false, &[], update)).await;
    let plan = "I couldn't get a model response to prepare your plan.";
    Box::pin(check_failed_analysis(true, &[], plan)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unusable_answer_is_distinct_from_no_response() {
    let update = "I couldn't read the model's answer to this update.";
    Box::pin(check_failed_analysis(false, &["["], update)).await;
    let plan = "I couldn't use the model's answer to prepare your plan.";
    Box::pin(check_failed_analysis(true, &["{}", "{}", "{}", "["], plan)).await;
    // Three classifications, synthesis, company and a malformed plan. No critique.
    let replies = ["{}", "{}", "{}", r#"{"people":[]}"#, "{}", "["];
    Box::pin(check_failed_analysis(true, &replies, plan)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_graph_that_fails_verification_reports_the_evidence_failure() {
    let replies = ["{}", "{}", "{}", r#"{"facts":[]}"#];
    let detail = "I couldn't verify the model's answer to prepare your plan.";
    Box::pin(check_failed_analysis(true, &replies, detail)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_local_person_can_decide_and_an_unsupported_schedule_stays_off() {
    let scratch = tempfile::tempdir().unwrap();
    let (host, workspace, person) = device_turn_tests::scout_on_a_device(scratch.path()).await;
    let ws = host.workspaces();
    let broker = Arc::new(TestProvider::new());
    let init = manual(ws, broker.clone());
    let registered = ws.providers().get(pi::PROVIDER).unwrap();
    assert_eq!(registered.reach, Reach::ThisDevice);
    let device = &registered.answers;
    let owner = device_owner(ws, &workspace);
    let rows = offered(&**device, &owner).await;
    assert!(rows.iter().any(|row| row == pi::ACCEPT));
    assert!(rows.iter().any(|row| row == pi::SET_CONTEXT_SUGGESTIONS));
    assert!(!rows.iter().any(|row| row == pi::PROPOSE));
    snapshot_contracts(ws, &rows);
    let list = || ask(pi::PROPOSALS, pi::LIST, json!({}));
    let shown = device.invoke(&owner, list()).await.unwrap().unwrap();
    assert!(matches!(shown.status, ReceiptStatus::Completed { .. }));
    let root = ws.device_cert().user_public_key;
    let enable = || {
        ask(
            pi::PROPOSALS,
            pi::SET_CONTEXT_SUGGESTIONS,
            json!({"enabled":true}),
        )
    };
    for wrong in [
        Caller::own_person(person.clone()),
        Caller::local_person(person.clone()).in_workspace(&workspace),
        Caller::own_person(hex::encode([9; 32])).in_workspace(&workspace),
        Caller::own_person(person.clone())
            .in_workspace(&workspace)
            .from_another_device(),
        owner.clone().running_shortcut("approver"),
        owner.clone().from_program("agent"),
        owner.clone().through_app("so.tilo.notes"),
        Caller::own_key(root, [9; 32], "key").in_workspace(&workspace),
        Caller::authenticated([9; 32], [8; 32]).in_workspace(&workspace),
        Caller::authenticated(root, [9; 32])
            .delegated_to("scout")
            .in_workspace(&workspace),
    ] {
        assert!(offered(&**device, &wrong).await.is_empty());
        for action in [pi::SNAPSHOT_OPTIONS, pi::SNAPSHOT_CONTEXT, pi::ASSESS] {
            let request = ask(pi::PROPOSALS, action, json!({}));
            assert!(answer(&**device, &wrong, request).await.is_err());
        }
        assert_eq!(
            device.invoke(&wrong, list()).await.unwrap(),
            Err(ActionCallError::UnknownAction)
        );
        assert_eq!(
            device.invoke(&wrong, enable()).await.unwrap(),
            Err(ActionCallError::UnknownAction)
        );
    }
    for denied in [
        ask(pi::LOOK_ROUND, pi::TURN_ON, json!({})),
        ask(pi::LOOK_ROUND, pi::LOOK_NOW, json!({})),
        ask(
            pi::PROPOSALS,
            pi::PROPOSE,
            json!({"kind":"review","title":"A","why":"B"}),
        ),
    ] {
        assert_eq!(
            device.invoke(&owner, denied).await.unwrap(),
            Err(ActionCallError::UnknownAction)
        );
    }
    assert!(init.draft_seconds(&workspace, &root).await.is_none());
    let enabled = device.invoke(&owner, enable()).await.unwrap().unwrap();
    assert!(matches!(enabled.status, ReceiptStatus::Completed { .. }));
    assert_eq!(init.draft_seconds(&workspace, &root).await, Some(0));
    // Joining another member must not expose the person's private proposals
    // even to the previously authorized connection in the changed workspace.
    admit(ws, &workspace, ws.device_cert(), 83).await;
    let blocked = device.invoke(&owner, list()).await.unwrap();
    assert_eq!(blocked, Err(ActionCallError::UnknownAction));
    assert!(init.draft_seconds(&workspace, &root).await.is_none());
    let blocked = device.invoke(&owner, enable()).await.unwrap();
    assert_eq!(blocked, Err(ActionCallError::UnknownAction));
    assert!(broker.asked().is_empty());
    drop(init);
    assert!(offered(&**device, &owner).await.is_empty());
    host.shutdown().await;
}

fn proposal() -> InvokeRequest {
    ask(
        pi::PROPOSALS,
        pi::PROPOSE,
        json!({"kind":"review", "title":"Check the draft", "why":"New evidence"}),
    )
}

async fn check_denials(provider: &(dyn ActionProvider + Sync), caller: &Caller) {
    let stranger = caller
        .clone()
        .on_roster_turn(tilo_action_policy::turn::Turn::new("another", "chat"));
    assert!(offered(provider, &stranger).await.is_empty());
    for (who, request) in [
        (&stranger, proposal()),
        (caller, ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({}))),
        (caller, ask(pi::PROPOSALS, pi::SNAPSHOT_CONTEXT, json!({}))),
        (caller, ask(pi::PROPOSALS, pi::ASSESS, json!({}))),
        (
            caller,
            ask(
                pi::PROPOSALS,
                pi::SET_CONTEXT_SUGGESTIONS,
                json!({"enabled":true}),
            ),
        ),
        (
            caller,
            ask(pi::PROPOSALS, pi::ACCEPT, json!({"proposal":"untrusted"})),
        ),
        (
            caller,
            ask(
                pi::PROPOSALS,
                pi::PROPOSE,
                json!({
                    "kind":"review", "title":"Check the draft", "why":"New evidence",
                    "event":{"name":"Wake", "when":"every 600 seconds", "instruction":"Start"}
                }),
            ),
        ),
    ] {
        let receipt = provider.invoke(who, request).await.unwrap().unwrap();
        assert!(matches!(receipt.status, ReceiptStatus::Rejected { .. }));
    }
}

async fn replay_after_acceptance(
    provider: &(dyn ActionProvider + Sync),
    caller: &Caller,
    submitted: InvokeRequest,
    proposed: &pi::Proposal,
) {
    let replay = provider
        .invoke(caller, submitted.clone())
        .await
        .unwrap()
        .unwrap();
    let ReceiptStatus::Completed { output } = replay.status else {
        panic!("the original proposal is still available")
    };
    let replayed: pi::Proposal = serde_json::from_value(output.value.unwrap()).unwrap();
    assert_eq!(replayed.id, proposed.id);
    assert_eq!(replayed.state, pi::State::Accepted);
    let mut conflict = submitted;
    conflict.argument = InvokeArgument::Json(
        json!({"kind":"review","title":"Change it","why":"Different work"})
            .as_object()
            .unwrap()
            .clone(),
    );
    let bad = provider.invoke(caller, conflict).await.unwrap().unwrap();
    assert!(matches!(
        bad.status,
        ReceiptStatus::Rejected {
            error: ActionCallError::InvocationConflict
        }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_private_turn_proposes_for_its_owner_and_loses_access_when_stopped() {
    let scratch = tempfile::tempdir().unwrap();
    let (host, workspace, person) = device_turn_tests::scout_on_a_device(scratch.path()).await;
    let ws = host.workspaces();
    let broker = Arc::new(TestProvider::new().completing(|request| {
        ActionOutput {
            value: (request.target.address.action == "new_task")
                .then(|| json!({"made":[{"address":"tl:so.tilo.tasks:proposal-task"}]})),
            ..Default::default()
        }
    }));
    let engine = ServerAgents::on_device(ws.clone(), broker.clone(), Arc::new(FixedKeys));
    let init = manual(ws, broker.clone());
    let engine = engine.with_initiative(init.clone());
    let mut turn = going::tests::wrote("Check the draft");
    turn.person = person.clone();
    turn.agent = assistant::assistant_of(ws, &workspace, &ws.device_cert().user_public_key)
        .await
        .unwrap()
        .unwrap();
    assert!(!init.for_private_turn(&workspace, &turn).await);
    turn.private = true;
    turn.typed = false;
    assert!(!init.for_private_turn(&workspace, &turn).await);
    turn.typed = true;
    assert!(init.for_private_turn(&workspace, &turn).await);
    let mut scope = engine.scope(&workspace, &turn).await.unwrap();
    engine
        .attach_tools(&mut scope, &turn, Arc::new(AtomicBool::default()), None)
        .await;
    let caller = scope.reply(&turn).caller;
    let actions = offered(&scope.provider, &caller).await;
    assert_eq!(actions, [pi::LIST, pi::PROPOSE]);
    Box::pin(check_denials(&scope.provider, &caller)).await;
    let submitted = proposal();
    let receipt = scope
        .provider
        .invoke(&caller, submitted.clone())
        .await
        .unwrap()
        .unwrap();
    let ReceiptStatus::Completed { output } = receipt.status else {
        panic!("proposal was not filed: {:?}", receipt.status)
    };
    let proposed: pi::Proposal = serde_json::from_value(output.value.unwrap()).unwrap();
    assert_eq!(proposed.state, pi::State::Proposed);
    let device = ws.providers().get(pi::PROVIDER).unwrap().answers;
    let owner = device_owner(ws, &workspace);
    let receipt = device
        .invoke(
            &owner,
            ask(pi::PROPOSALS, pi::ACCEPT, json!({"proposal":proposed.id})),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(receipt.status, ReceiptStatus::Completed { .. }));
    replay_after_acceptance(&scope.provider, &caller, submitted, &proposed).await;
    let asks = broker.asked();
    assert_eq!(asks.len(), 2);
    assert_eq!(asks[0].target.address.action, "new_task");
    assert_eq!(asks[1].target.address.action, "decide_proposal");
    assert_eq!(
        asks[1].target.address.resource,
        "tl:so.tilo.tasks:proposal-task"
    );
    record_grants(
        ws,
        &workspace,
        &[tilo_action_policy::agent_answers::stop_grant(
            &workspace, "scout", &person,
        )],
    )
    .await;
    assert!(!init.for_private_turn(&workspace, &turn).await);
    assert!(offered(&scope.provider, &caller).await.is_empty());
    let denied = scope
        .provider
        .invoke(&caller, proposal())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(denied.status, ReceiptStatus::Rejected { .. }));
    assert_eq!(broker.asked().len(), 2);
    host.shutdown().await;
}

async fn reject_indirect_decisions(
    device: &dyn tilo_workspace_service::workspaces::providers::WorkspaceAnswers,
    good: tilo_workspace_service::workspaces::providers::WorkspaceCall<'_>,
    query: &CatalogueQuery,
    enable: &InvokeRequest,
) {
    use tilo_server_protocol::WorkspaceId;
    use tilo_workspace_service::workspaces::providers::WorkspaceCall;
    let cert = good.certificate.unwrap();
    let caller = good.caller;
    let workspace = good.workspace.unwrap().to_string();
    let wrong_key = Caller::authenticated(cert.user_public_key, [1; 32]).in_workspace(&workspace);
    let wrong_owner =
        Caller::authenticated([3; 32], cert.device_public_key).in_workspace(&workspace);
    let program = caller.clone().from_program("untrusted");
    let shortcut = caller.clone().running_shortcut("rule");
    let scoped = Caller::own_key(cert.user_public_key, cert.device_public_key, "client")
        .in_workspace(&workspace);
    let mut restricted = cert.clone();
    restricted.capabilities = tilo_user_identity::DeviceCapabilities::stand_in_approver();
    for bad in [
        WorkspaceCall {
            certificate: None,
            ..good
        },
        WorkspaceCall {
            certificate: Some(&restricted),
            ..good
        },
        WorkspaceCall {
            workspace: None,
            ..good
        },
        WorkspaceCall {
            workspace: Some(WorkspaceId::from_u128(202)),
            ..good
        },
        WorkspaceCall {
            caller: &wrong_key,
            ..good
        },
        WorkspaceCall {
            caller: &wrong_owner,
            ..good
        },
        WorkspaceCall {
            caller: &program,
            ..good
        },
        WorkspaceCall {
            caller: &shortcut,
            ..good
        },
        WorkspaceCall {
            caller: &scoped,
            ..good
        },
    ] {
        assert!(device.offer(bad, query).await.is_empty());
        assert!(device.tree_rows(bad, &workspace).await.is_empty());
        assert!(matches!(
            device.answer(bad, enable).await,
            Err(ActionCallError::UnknownAction)
        ));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proposal_decisions_require_the_transport_verified_owner_device() {
    use tilo_server_protocol::WorkspaceId;
    use tilo_workspace_service::workspaces::providers::{Answered, WorkspaceCall};
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, _) = device_turn_tests::scout_on_a_device(dir.path()).await;
    let ws = host.workspaces();
    let cert = ws.device_cert();
    let _init = manual(ws, Arc::new(TestProvider::new()));
    let request = ask(pi::PROPOSALS, pi::LIST, json!({}));
    let device = ws
        .providers()
        .in_workspace(&request.target)
        .expect("the host answers the admitted workspace call");
    let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .from_another_device()
        .in_workspace(&workspace);
    let good = WorkspaceCall {
        workspace: WorkspaceId::parse(&workspace),
        caller: &caller,
        certificate: Some(cert),
    };
    let query = CatalogueQuery {
        provider: Some(pi::PROVIDER.to_owned()),
        ..CatalogueQuery::default()
    };
    assert!(!device.offer(good, &query).await.is_empty());
    let Answered::Value(value) = device.answer(good, &request).await.unwrap() else {
        panic!("one list")
    };
    assert_eq!(value["contextSuggestions"], false);
    let mut nested = ask(pi::PROPOSALS, pi::SNAPSHOT_OPTIONS, json!({}));
    nested.on_behalf_of = Some(request.invocation);
    assert!(matches!(
        device.answer(good, &nested).await,
        Err(ActionCallError::UnknownAction)
    ));
    let enable = ask(
        pi::PROPOSALS,
        pi::SET_CONTEXT_SUGGESTIONS,
        json!({"enabled":true}),
    );
    let Answered::Value(value) = device.answer(good, &enable).await.unwrap() else {
        panic!("one answer")
    };
    assert_eq!(value["contextSuggestions"], true);
    reject_indirect_decisions(&*device, good, &query, &enable).await;
    assert!(matches!(
        device.answer(good, &proposal()).await,
        Err(ActionCallError::UnknownAction)
    ));
    admit(ws, &workspace, cert, 99).await;
    assert!(device.offer(good, &query).await.is_empty());
    assert!(matches!(
        device.answer(good, &request).await,
        Err(ActionCallError::UnknownAction)
    ));
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn decision_in_the_workspace_tree_is_the_same_owner_decision() {
    use tilo_actions::remote::{WORKSPACE_GOVERNANCE_PROVIDER, workspace_governance_child};
    use tilo_server_protocol::WorkspaceId;
    use tilo_workspace_service::workspaces::providers::{Answered, WorkspaceCall};
    let dir = tempfile::tempdir().unwrap();
    let (host, workspace, _) = device_turn_tests::scout_on_a_device(dir.path()).await;
    let ws = host.workspaces();
    let cert = ws.device_cert();
    let _init = manual(ws, Arc::new(TestProvider::new()));
    let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .from_another_device()
        .in_workspace(&workspace);
    let good = WorkspaceCall {
        workspace: WorkspaceId::parse(&workspace),
        caller: &caller,
        certificate: Some(cert),
    };
    let direct = ask(pi::PROPOSALS, pi::LIST, json!({}));
    let mut enable = ask(
        pi::PROPOSALS,
        pi::SET_CONTEXT_SUGGESTIONS,
        json!({"enabled":true}),
    );
    enable.target.provider = WORKSPACE_GOVERNANCE_PROVIDER.to_owned();
    enable.target.address.resource = workspace_governance_child(&workspace, Some(pi::PROPOSALS));
    let device = ws.providers().in_workspace(&enable.target).unwrap();
    assert!(device.tree_rows(good, "elsewhere").await.is_empty());
    let rows = device.tree_rows(good, &workspace).await;
    assert!(
        rows.iter()
            .all(|row| row.resource.id == enable.target.address.resource)
    );
    let menu: Vec<_> = rows.iter().filter_map(|row| row.action.as_ref()).collect();
    assert!(menu.iter().any(|a| a.address == enable.target.address));
    assert!(menu.iter().any(|a| {
        a.address.action == pi::LIST
            && a.contract
                .tags
                .iter()
                .any(|tag| tag == tilo_actions::DOCUMENT_READ_TAG)
    }));
    assert!(!menu.iter().any(|a| a.address.action == pi::PROPOSE));
    for action in [pi::SNAPSHOT_OPTIONS, pi::SNAPSHOT_CONTEXT, pi::ASSESS] {
        let mut alias = enable.clone();
        alias.target.address.action = action.into();
        assert!(!menu.iter().any(|a| a.address == alias.target.address));
        assert!(matches!(
            device.answer(good, &alias).await,
            Err(ActionCallError::UnknownAction)
        ));
    }
    assert_eq!(device.params(&enable.target).unwrap()[0].name, "enabled");
    let mut crossed = enable.clone();
    crossed.target.address.resource = workspace_governance_child(
        &WorkspaceId::from_u128(202).to_string(),
        Some(pi::PROPOSALS),
    );
    let mut spoofed = enable.clone();
    spoofed.target.provider = pi::PROVIDER.to_owned();
    for ask in [&crossed, &spoofed] {
        assert!(matches!(
            device.answer(good, ask).await,
            Err(ActionCallError::UnknownAction)
        ));
    }
    let Answered::Value(before) = device.answer(good, &direct).await.unwrap() else {
        panic!("one list")
    };
    assert_eq!(before["contextSuggestions"], false);
    device.answer(good, &enable).await.unwrap();
    let Answered::Value(after) = device.answer(good, &direct).await.unwrap() else {
        panic!("one list")
    };
    assert_eq!(after["contextSuggestions"], true);
    admit(ws, &workspace, cert, 99).await;
    assert!(device.tree_rows(good, &workspace).await.is_empty());
    assert!(matches!(
        device.answer(good, &enable).await,
        Err(ActionCallError::UnknownAction)
    ));
    host.shutdown().await;
}
