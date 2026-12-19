//! One person's unassigned promise can be visible in two private workspaces.
//! A restart must not let the second assistant charge for the same review.

use std::sync::Arc;

use serde_json::json;
use tilo_actions::remote::{RemoteActionTarget, WORKSPACE_AGENT_CREATE, WORKSPACE_AGENT_UPDATE};
use tilo_app_host::agents::{discovery, turn_context};
use tilo_clock::testing::OwnProcess;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::ProviderProtocol;
use tilo_person_services::model_answers::scripted::{Linking, Reply, ScriptedProvider};
use tilo_workspace_service::agent_shortcuts::TASK;

use super::promise_clock::{
    check_failed_review, check_result, failed_review, iso, next_wake, pin, reviewed, sent_mail,
};
use super::{Host, Member, Query, WhileAway, call, context, enable_drafts, host, initiative};

const FIRST: &str = "Brief Asha on the water samples";
const SECOND: &str = "Update Leon about the wetland survey";
const RESULT: &str = "Leon, we are still waiting for the wetland survey results.";
const MODEL: &str = "fieldwork-script";

pub(super) async fn create_fieldwork(host: &Host) -> String {
    let (status, made) = host
        .key("Workspace manager")
        .post(
            "/v1/resources/account/workspaces/actions/create",
            &json!({"name":"Fieldwork"}),
        )
        .await;
    assert_eq!(status, 200, "{made}");
    let workspace = made["result"]["workspace"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(workspace, host.workspace());
    workspace
}

pub(super) async fn link_fieldwork_model(host: &Host, workspace: &str) -> String {
    PersonServices::of(host.daemon().workspaces())
        .link_model_for(
            workspace,
            &Linking {
                name: "Fieldwork",
                protocol: ProviderProtocol::OpenAiCompatible,
                endpoint: "http://127.0.0.1:9/v1",
                key: None,
                models: &[MODEL],
            },
            true,
        )
        .await
        .unwrap()
}

pub(super) async fn fieldwork(host: &Host) -> String {
    let workspace = create_fieldwork(host).await;
    let owner = host.member("Field notebook", &workspace).await;
    let provider = link_fieldwork_model(host, &workspace).await;
    call(
        &owner,
        RemoteActionTarget::workspace_governance(&workspace, WORKSPACE_AGENT_CREATE),
        json!({"id":"reed", "name":"Reed"}),
    )
    .await;
    call(
        &owner,
        RemoteActionTarget::workspace_governance(&workspace, WORKSPACE_AGENT_UPDATE),
        json!({"action":"set-agent-model","arguments":{
            "agent":"reed","model":format!("{provider}/{MODEL}")
        }}),
    )
    .await;
    let permission = call(
        &owner,
        initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
        json!({"enabled":true,"draftSeconds":45}),
    )
    .await;
    assert_eq!(permission["draftSeconds"], 45);
    owner.endpoint().close().await;
    workspace
}

async fn eligible(host: &Host, workspace: &str, id: &str, spent: u64) {
    let daemon = host.daemon();
    let workspaces = daemon.workspaces();
    let person = workspaces.device_person();
    assert!(PersonServices::of(workspaces).owns_for_person(&person, workspace));
    assert!(turn_context::owns_workspace(workspaces, &person, workspace).await);
    let active = discovery::active_agents(workspaces, workspace)
        .await
        .unwrap();
    let assistant = discovery::primary_assistants(&active)
        .remove(&person)
        .unwrap();
    assert_eq!(assistant.id.0, id);
    assert_eq!(assistant.spent.map_or(0, |day| day.cost_micros), spent);
}

async fn restart(host: &Host, model: &Arc<WhileAway>) {
    host.daemon().workspaces().stop();
    host.restart().await;
    PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
}

async fn only_reed(host: &Host, model: &Arc<WhileAway>, later: i64) -> (String, Member) {
    // A second attempt would also cost 37. Bring the other workspace online
    // only after the first assistant has been charged, then restart at once.
    model.script.then(Reply::text("{}").costing(37));
    let workspace = fieldwork(host).await;
    eligible(host, host.workspace(), "scout", 37).await;
    eligible(host, &workspace, "reed", 0).await;
    restart(host, model).await;
    eligible(host, host.workspace(), "scout", 37).await;
    eligible(host, &workspace, "reed", 0).await;
    let reader = host.member("Fieldwork owner", &workspace).await;
    call(&reader, context::target(context::DISTILL), json!({})).await;
    next_wake(host, later, &model.script).await;

    // Consume the first wake hint above, then have only Reed arm it again.
    // This also forces a real turn in the other workspace as a positive control.
    let owner = host.member("Owner", host.workspace()).await;
    call(
        &owner,
        RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_UPDATE),
        json!({"action":"pause-agent","arguments":{"agent":"scout"}}),
    )
    .await;
    call(&reader, context::target(context::DISTILL), json!({})).await;
    next_wake(host, later, &model.script).await;
    eligible(host, &workspace, "reed", 0).await;
    (workspace, reader)
}

async fn check(host: &Host, process: OwnProcess) {
    let owner = host.member("Notebook", host.workspace()).await;
    let model = enable_drafts(host, &owner).await;
    let now = tilo_clock::unix_now_ms_i64();
    let _initial = pin(process, now);
    let first = now.saturating_add(120_000);
    let later = first.saturating_add(120_000);
    let samples = format!(
        "I will update you by {} even if the lab is still busy.",
        iso(first)
    );
    let survey = format!(
        "I will report back at {} even if the survey is pending.",
        iso(later)
    );
    let (data, review) = sent_mail(
        now,
        &[(FIRST, &samples, first), (SECOND, &survey, later)],
        None,
    );
    model.script.then(review);
    call(&owner, context::target(context::SYNC), data).await;
    let waiting = reviewed(host).await;
    assert_eq!(waiting.len(), 2);
    let earlier = waiting.iter().find(|item| item.title == FIRST).unwrap();
    let next = waiting.iter().find(|item| item.title == SECOND).unwrap();
    assert_eq!(earlier.review_at_ms, Some(first));
    assert_eq!(next.review_at_ms, Some(later));
    owner.endpoint().close().await;
    drop(owner);
    restart(host, &model).await;

    let owner = host.member("Owner", host.workspace()).await;
    model.script.then(Reply::text("{}").costing(37));
    let _overdue = pin(process, first.saturating_add(1_000));
    call(&owner, context::target(context::DISTILL), json!({})).await;
    failed_review(host).await;
    check_failed_review(host, &waiting).await;
    owner.endpoint().close().await;
    drop(owner);

    let (workspace, reader) = Box::pin(only_reed(host, &model, later)).await;
    check_failed_review(host, &waiting).await;

    let update = json!({"callsToAction":[{
        "priorLoopId":next.id, "area":"Fieldwork", "title":SECOND,
        "status":"waiting-on-other", "source":"Mail",
        "promised":survey, "reviewAt":iso(later), "evidence":survey,
        "sourceRefs":["src:mail-002"]
    }],"resolvedLoopIds":[]});
    let replies = ScriptedProvider::answering([
        Reply::text(&update.to_string()).costing(11),
        Reply::text(&json!({"draft":RESULT}).to_string()),
    ]);
    PersonServices::of(host.daemon().workspaces()).answer_models_with(replies.clone());
    let _later = pin(process, later);
    call(&reader, context::target(context::DISTILL), json!({})).await;
    let current = reviewed(host).await;
    let item = current.iter().find(|item| item.id == next.id).unwrap();
    assert_eq!(item.linked_task.as_ref().unwrap().workspace, workspace);
    check_result(host, &reader, item, RESULT).await;
    let first = current.iter().find(|item| item.id == earlier.id).unwrap();
    assert!(first.state.is_active() && first.linked_task.is_none());
    eligible(host, &workspace, "reed", 11).await;
    assert_eq!(model.script.asked().len(), 2);
    let calls = replies.asked();
    assert_eq!(calls.len(), 2);
    assert!(calls.iter().all(|call| call.model == MODEL));
    for (id, count) in [(host.workspace(), 0), (workspace.as_str(), 1)] {
        let rows = host
            .daemon()
            .workspaces()
            .store_found(id, Query::of(TASK, 2))
            .await
            .unwrap();
        assert_eq!(rows.len(), count);
    }
}

#[test]
fn two_private_workspaces_share_a_single_attempt_for_an_unlinked_promise() {
    tilo_test_env::in_own_process(
        module_path!(),
        "two_private_workspaces_share_a_single_attempt_for_an_unlinked_promise",
        || {
            host::run(|host| async move {
                let process = OwnProcess::of_a_test_in_its_own_process();
                Box::pin(check(&host, process)).await;
            });
        },
    );
}
