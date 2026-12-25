//! A successful generation can be billable even when the answer is unusable.

mod profile;
mod recovery;

use super::promise_clock::{failed_review, reviewed};
use super::{
    Host, Member, SUBJECT, WhileAway, call, context, enable_drafts, host, on_return, review,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::{
    RemoteActionTarget, WORKSPACE_AGENT_CREATE, person_initiative as initiative,
};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Interaction, ModelProvider, Spender};
use tilo_server_protocol::WorkspaceId;
use tilo_test_env::SpawnUnderEnvLock as _;

const ORDER: &str = "The class needs twelve workbooks.";

fn snapshot(note: &str) -> Value {
    json!({"deviceId":"notebook","deviceName":"Notebook","enabledSources":["notes"],
        "sections":{"notes":[{"title":SUBJECT,"folder":"Workshops","excerpt":note}]}})
}

fn balance(host: &Host) -> (u64, u64) {
    balance_in(host, host.workspace())
}

fn balance_in(host: &Host, workspace: &str) -> (u64, u64) {
    let day = Spender {
        workspace: workspace.to_owned(),
        agent: "scout".into(),
        name: "Scout".into(),
        day: tilo_app_host::agents::today(),
        limit_micros: None,
    };
    let model = PersonServices::of(host.daemon().workspaces())
        .workspace_model(WorkspaceId::parse(workspace).unwrap(), Interaction::OneShot);
    (model.try_spent_by(&day).unwrap(), model.reserved_by(&day))
}

async fn observe(host: &Host, owner: &Member, label: &str, script: &ScriptedProvider) -> Value {
    observe_in(host, host.workspace(), owner, label, script).await
}

async fn observe_in(
    host: &Host,
    workspace: &str,
    owner: &Member,
    label: &str,
    script: &ScriptedProvider,
) -> Value {
    let status = call(owner, context::target(context::STATUS), json!({})).await;
    let loops = call(
        owner,
        context::target(context::OPEN_LOOPS),
        json!({"includeClosed":true}),
    )
    .await;
    let (spent, reserved) = balance_in(host, workspace);
    let device = &status["devices"][0];
    println!(
        "OBS {}",
        json!({"step":label,"spentMicros":spent,"reservedMicros":reserved,
        "calls":script.asked().len(),"retryOffered":status["retryId"].is_string(),"pending":status["distillationPending"],"stage":status["distillationStage"],
        "detail":status["distillationDetail"],"ready":status["briefingReady"],"hash":device["contentHash"],
        "completed":device["distilledHash"],"active":loops["active"].as_array().unwrap().len()})
    );
    status
}

async fn restart(host: &Host, provider: &Arc<impl ModelProvider + 'static>) {
    host.daemon().workspaces().stop();
    // The test host starts the daemon directly. Apply the same saved-profile
    // check as the executable before relying on any reopened membership.
    tilo_workspace_service::workspaces::preflight_workspaces(host.daemon().workspaces().dir())
        .unwrap();
    host.restart().await;
    PersonServices::of(host.daemon().workspaces()).answer_models_with(provider.clone());
}

async fn close(owner: Member) {
    owner.endpoint().close().await;
    drop(owner);
}

async fn upload(host: &Host, owner: Member, model: &WhileAway, raw: &str) -> Value {
    upload_in(host, host.workspace(), owner, model, raw).await
}

async fn upload_in(
    host: &Host,
    workspace: &str,
    owner: Member,
    model: &WhileAway,
    raw: &str,
) -> Value {
    let hold = model.connected.lock().await;
    model.script.then(Reply::text(raw).costing(37));
    let receipt = call(&owner, context::target(context::SYNC), snapshot(ORDER)).await;
    assert_eq!(receipt["distillationPending"], true);
    tilo_test_env::within("the initial provider dispatch", model.started.notified()).await;
    close(owner).await;
    drop(hold);
    super::promise_clock::failed_review_in(host, workspace).await;
    receipt["devices"][0]["contentHash"].clone()
}

async fn reject(owner: &Member, args: Value, case: &str) {
    use tilo_actions::remote::ActionCallError;
    let target = context::target(context::DISTILL);
    let variant = match owner.call(&target.provider, target.address, &args).await {
        Err(ActionCallError::Refused { .. }) => "ActionCallError::Refused",
        Err(ActionCallError::NotPermitted) => "ActionCallError::NotPermitted",
        Err(ActionCallError::InvalidRequest { .. }) => "ActionCallError::InvalidRequest",
        Ok(InvocationUpdate::Failed { .. }) => "InvocationUpdate::Failed",
        _ => panic!("expected refusal of {case}"),
    };
    println!(
        "OBS {}",
        json!({"step":"distill refused","case":case,"variant":variant})
    );
}

async fn retry(host: &Host, owner: &Member, model: &WhileAway, hash: &Value, id: &Value) {
    let hold = model.connected.lock().await;
    model.script.then(review(ORDER, None).costing(11));
    model
        .script
        .then(Reply::text(r#"{"draft":"Order 12 workbooks."}"#).costing(3));
    let args = json!({"retryId":id});
    let ack = call(owner, context::target(context::DISTILL), args.clone()).await;
    println!(
        "OBS {}",
        json!({
            "step":"distill accepted","variant":"InvocationUpdate::Succeeded",
            "status":{"distillationPending":ack["distillationPending"],"distillationStage":ack["distillationStage"],
                "distillationDetail":ack["distillationDetail"],"briefingReady":ack["briefingReady"],
                "introHeld":ack["introHeld"],"hasContext":ack["hasContext"]},
            "retryOffered":ack.get("retryId").is_some()
        })
    );
    assert!(ack.get("retryId").is_none());
    assert_eq!(&ack["devices"][0]["contentHash"], hash);
    assert_eq!(ack["distillationPending"], true);
    tilo_test_env::within("owner retry at the provider", model.started.notified()).await;
    for _ in 0..2 {
        reject(owner, args.clone(), "consumed in flight").await;
    }
    let pending = observe(host, owner, "retry in flight", &model.script).await;
    assert!(pending.get("retryId").is_none());
    drop(hold);
    let result = on_return(host, "in_review", None).await;
    assert_eq!(result["finding"], "Order 12 workbooks.");
    reviewed(host).await;
    let status = observe(host, owner, "retry", &model.script).await;
    assert!(status.get("retryId").is_none());
    reject(owner, args, "consumed after success").await;
    assert_eq!(status["distillationPending"], false);
    assert_eq!(&status["devices"][0]["distilledHash"], hash);
    println!(
        "OBS {}",
        json!({"step":"tasks","state":result["state"],"source":result["source"],"finding":result["finding"]})
    );
}

#[test]
fn a_paid_initial_failure_survives_restart_until_the_owner_retries() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let hash = upload(&host, owner, &model, "{}").await;
        let reader = host.member("Observer", host.workspace()).await;
        let failed = observe(&host, &reader, "disconnected failure", &model.script).await;
        let id = &failed["retryId"];
        assert!(id.is_string());
        assert_eq!(balance(&host), (37, 0));
        close(reader).await;
        for _ in 0..2 {
            let replay = Arc::new(WhileAway {
                script: ScriptedProvider::answering([Reply::text("{}").costing(37)]),
                connected: tokio::sync::Mutex::new(()),
                started: tokio::sync::Notify::new(),
            });
            restart(&host, &replay).await;
            let repeated = tokio::time::timeout(Duration::from_secs(3), replay.started.notified())
                .await
                .is_ok();
            if repeated {
                failed_review(&host).await;
            }
            let reader = host.member("Observer", host.workspace()).await;
            let status = observe(&host, &reader, "cold restart", &replay.script).await;
            assert_eq!(balance(&host), (37, 0));
            assert!(!repeated && replay.script.asked().is_empty());
            assert_eq!(status["distillationStage"], "failed");
            assert_eq!(status["retryId"], *id);
            for args in [
                json!({}),
                json!({"holdIntro":true}),
                json!({"holdIntro":false}),
            ] {
                call(&reader, context::target(context::DISTILL), args).await;
            }
            reject(
                &reader,
                json!({"retryId":id,"holdIntro":true}),
                "mixed holdIntro",
            )
            .await;
            reject(&reader, json!({"retryId":"unrelated"}), "wrong ID").await;
            assert_eq!(status["distillationPending"], true);
            assert_eq!(status["briefingReady"], false);
            assert_eq!(status["devices"][0]["distilledHash"], "");
            assert!(
                status["distillationDetail"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            );
            let mut same = snapshot(ORDER);
            for name in ["Notebook", "Renamed"] {
                same["deviceName"] = json!(name);
                let receipt = call(&reader, context::target(context::SYNC), same.clone()).await;
                assert_eq!(receipt["devices"][0]["contentHash"], hash);
                assert_eq!(receipt["distillationStage"], "failed");
            }
            let services = PersonServices::of(host.daemon().workspaces());
            assert!(
                services
                    .person_pending_device_distillation(
                        &services.device_person(),
                        Some(host.workspace())
                    )
                    .await
                    .is_none()
            );
            assert!(replay.script.asked().is_empty());
            close(reader).await;
        }
        PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
        let reader = host.member("Owner", host.workspace()).await;
        retry(&host, &reader, &model, &hash, id).await;
        assert_eq!(model.script.asked().len(), 3);
        assert_eq!(balance(&host), (51, 0));
    });
}

#[test]
fn an_owner_retry_is_pinned_to_this_failure_and_workspace() {
    host::run(|host| async move {
        let started = std::time::Instant::now();
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let hash = upload(&host, owner, &model, r#"{"lifeSummary":"No action list"}"#).await;
        let owner = host.member("Owner", host.workspace()).await;
        let first = observe(&host, &owner, "missing field", &model.script).await;
        assert!(first["retryId"].is_string());
        let args = json!({"retryId":first["retryId"]});
        let other = super::paired_reviews::fieldwork(&host).await;
        let wrong = host.member("Other workspace", &other).await;
        let hidden = call(&wrong, context::target(context::STATUS), json!({})).await;
        assert!(hidden.get("retryId").is_none());
        reject(&wrong, args.clone(), "wrong workspace").await;
        close(wrong).await;
        model.script.then(Reply::text("[").costing(13));
        call(&owner, context::target(context::DISTILL), args.clone()).await;
        tilo_test_env::within("same-process retry", model.started.notified()).await;
        failed_review(&host).await;
        let second = observe(&host, &owner, "second failure", &model.script).await;
        assert!(second["retryId"].is_string() && second["retryId"] != first["retryId"]);
        reject(&owner, args, "older failure").await;
        assert_eq!(balance(&host), (50, 0));
        retry(&host, &owner, &model, &hash, &second["retryId"]).await;
        assert!(started.elapsed() < Duration::from_secs(300));
        assert_eq!(model.script.asked().len(), 4);
        assert_eq!(balance(&host), (64, 0));
        assert!(model.script.asked().iter().all(|c| c.model == "scripted"));
    });
}

#[test]
fn new_evidence_only_and_no_retry_after_withdrawal() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let hash = upload(&host, owner, &model, "{}").await;
        let owner = host.member("Owner", host.workspace()).await;
        let first = observe(&host, &owner, "original failure", &model.script).await;
        let id = &first["retryId"];
        assert!(id.is_string());
        let gate = model.connected.lock().await;
        model.script.then(Reply::text("{}").costing(17));
        let receipt = call(
            &owner,
            context::target(context::SYNC),
            snapshot("We now need sixteen workbooks."),
        )
        .await;
        assert_ne!(receipt["devices"][0]["contentHash"], hash);
        tilo_test_env::within("new evidence", model.started.notified()).await;
        reject(&owner, json!({"retryId":id}), "changed in flight").await;
        drop(gate);
        failed_review(&host).await;
        let next = observe(&host, &owner, "new source", &model.script).await;
        assert!(next["retryId"].is_string() && next["retryId"] != *id);
        reject(&owner, json!({"retryId":id}), "changed revision").await;
        let args = json!({"retryId":next["retryId"]});
        call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
            json!({"enabled":false}),
        )
        .await;
        reject(&owner, args.clone(), "opted out").await;
        let stopped = observe(&host, &owner, "opt out", &model.script).await;
        assert!(stopped.get("retryId").is_none());
        close(owner).await;
        restart(&host, &model).await;
        let owner = host.member("Owner", host.workspace()).await;
        let paused = observe(&host, &owner, "still off", &model.script).await;
        assert_eq!(paused["distillationStage"], "failed");
        assert_eq!(paused["distillationDetail"], "Analysis stopped.");
        assert!(paused.get("retryId").is_none());
        reject(&owner, args.clone(), "paused after restart").await;
        call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
            json!({"enabled":true,"draftSeconds":45}),
        )
        .await;
        let offered = observe(&host, &owner, "re-enabled", &model.script).await;
        assert!(offered["retryId"].is_string() && offered["retryId"] != next["retryId"]);
        reject(&owner, args.clone(), "older before re-enable").await;
        let mut update = snapshot("We now need sixteen workbooks.");
        update["enabledSources"] = json!(["calendar", "notes"]);
        call(&owner, context::target(context::SYNC), update).await;
        let changed = observe(&host, &owner, "permissions only", &model.script).await;
        assert!(changed["retryId"].is_string() && changed["retryId"] != offered["retryId"]);
        reject(
            &owner,
            json!({"retryId":offered["retryId"]}),
            "permissions changed",
        )
        .await;
        assert_eq!(balance(&host), (54, 0));
        call(
            &owner,
            context::target(context::CLEAR),
            json!({"deviceId":"notebook"}),
        )
        .await;
        reject(&owner, args, "withdrawn old").await;
        reject(
            &owner,
            json!({"retryId":changed["retryId"]}),
            "withdrawn current",
        )
        .await;
        let cleared = observe(&host, &owner, "withdrawn", &model.script).await;
        assert_eq!(cleared["hasContext"], false);
        assert!(cleared.get("retryId").is_none());
        assert_eq!(balance(&host), (54, 0));
        assert_eq!(model.script.asked().len(), 2);
    });
}

#[test]
fn linking_a_provider_after_a_local_refusal_does_not_require_another_upload() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        call(
            &owner,
            RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE),
            json!({"name":"Scout","id":"scout"}),
        )
        .await;
        let unused = ScriptedProvider::answering([]);
        PersonServices::of(host.daemon().workspaces()).answer_models_with(unused.clone());
        let receipt = call(&owner, context::target(context::SYNC), snapshot(ORDER)).await;
        failed_review(&host).await;
        let refused = observe(&host, &owner, "no model", &unused).await;
        assert_eq!(refused["distillationPending"], true);
        assert!(unused.asked().is_empty());
        assert_eq!(balance(&host), (0, 0));
        let script = host
            .scripted_models([
                Reply::text(r#"{"callsToAction":[],"resolvedLoopIds":[]}"#).costing(7)
            ]);
        let status = tilo_test_env::within(
            "the same snapshot to finish on the newly linked provider",
            async {
                let mut changes =
                    PersonServices::of(host.daemon().workspaces()).device_context_changes();
                loop {
                    let status = call(&owner, context::target(context::STATUS), json!({})).await;
                    if status["distillationStage"] == "ready" {
                        break status;
                    }
                    changes.changed().await.unwrap();
                }
            },
        )
        .await;
        assert_eq!(
            status["devices"][0]["distilledHash"],
            receipt["devices"][0]["contentHash"]
        );
        observe(&host, &owner, "linked", &script).await;
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (7, 0));
    });
}

#[test]
#[expect(
    clippy::exit,
    reason = "interrupt the isolated host while the provider has the request, without unwinding"
)]
fn losing_the_daemon_after_the_provider_accepts_does_not_allow_another_dispatch() {
    const FIRST: &str = "TILO_TEST_INTERRUPT_REVIEW";
    if std::env::var_os(FIRST).is_some() {
        host::run(|host| async move {
            let owner = host.member("Notebook", host.workspace()).await;
            let model = enable_drafts(&host, &owner).await;
            let _gate = model.connected.lock().await;
            call(&owner, context::target(context::SYNC), snapshot(ORDER)).await;
            tilo_test_env::within("provider to accept the request", model.started.notified()).await;
            close(owner).await;
            std::process::exit(73);
        });
        return;
    }
    host::in_own_unclaimed_process(|_| {
        let first = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(FIRST, "1")
            .status_locked()
            .unwrap();
        assert_eq!(first.code(), Some(73));
        host::run(|host| async move {
            let replay = ScriptedProvider::answering([Reply::text("{}").costing(37)]);
            let services = PersonServices::of(host.daemon().workspaces());
            services.answer_models_with(replay.clone());
            let reader = host.member("Returning owner", host.workspace()).await;
            let status = observe(&host, &reader, "interrupted after handoff", &replay).await;
            assert!(status["retryId"].is_string());
            assert_eq!(status["distillationStage"], "failed");
            assert_eq!(status["distillationPending"], true);
            assert!(
                services
                    .person_pending_device_distillation(
                        &services.device_person(),
                        Some(host.workspace())
                    )
                    .await
                    .is_none()
            );
            assert!(replay.asked().is_empty());
            assert_eq!(balance(&host), (0, 0));
        });
    });
}

#[test]
fn a_due_promise_can_finish_without_acknowledging_a_failed_upload() {
    use super::promise_clock::{iso, pin, sent_mail};
    use tilo_clock::testing::OwnProcess;
    host::run(|host| async move {
        let process = OwnProcess::of_a_test_in_its_own_process();
        let now = tilo_clock::unix_now_ms_i64();
        let _initial = pin(process, now);
        let workspace = super::paired_reviews::create_fieldwork(&host).await;
        let workspace = workspace.as_str();
        let owner = host.member("Notebook", workspace).await;
        let model = super::enable_drafts_in(&host, workspace, &owner).await;
        let due = now.saturating_add(600_000);
        let promise = format!(
            "I will update you by {} even if the survey is pending.",
            iso(due)
        );
        let (mut source, report) = sent_mail(
            now,
            &[("Update Leon about the wetland survey", &promise, due)],
            None,
        );
        model.script.then(report.clone());
        call(&owner, context::target(context::SYNC), source.clone()).await;
        let items = super::promise_clock::reviewed_in(&host, workspace).await;
        assert_eq!(items[0].review_at_ms, Some(due));
        source["enabledSources"] = json!(["mail", "notes"]);
        source["sections"]["notes"] = snapshot(ORDER)["sections"]["notes"].take();
        model.script.then(Reply::text("{}").costing(37));
        call(&owner, context::target(context::SYNC), source).await;
        super::promise_clock::failed_review_in(&host, workspace).await;
        let before = observe_in(
            &host,
            workspace,
            &owner,
            "pending with a future promise",
            &model.script,
        )
        .await;
        assert!(before["retryId"].is_string());
        close(owner).await;
        restart(&host, &model).await;
        let owner = host.member("Owner", workspace).await;
        let _later = pin(process, due);
        model.script.then(report.costing(11));
        model
            .script
            .then(Reply::text(r#"{"draft":"Leon, the survey is still pending."}"#).costing(3));
        call(&owner, context::target(context::DISTILL), json!({})).await;
        let task = super::on_return_in(&host, workspace, "in_review", None).await;
        assert_eq!(task["anchor"], items[0].id);
        assert_eq!(task["finding"], "Leon, the survey is still pending.");
        let after = observe_in(
            &host,
            workspace,
            &owner,
            "independent promise finished",
            &model.script,
        )
        .await;
        assert_eq!(after["distillationPending"], true);
        assert_eq!(after["devices"][0]["distilledHash"], "");
        assert_eq!(after["retryId"], before["retryId"]);
        super::sharing::add_editor(&host, workspace, "Survey partner").await;
        let shared = call(&owner, context::target(context::STATUS), json!({})).await;
        assert!(shared.get("retryId").is_none());
        reject(
            &owner,
            json!({"retryId":before["retryId"]}),
            "no longer private",
        )
        .await;
        assert_eq!(model.script.asked().len(), 4);
    });
}

#[test]
fn an_opt_out_while_retrying_revokes_the_worker_across_restart() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let hash = upload(&host, owner, &model, "{}").await;
        let owner = host.member("Owner", host.workspace()).await;
        let failed = observe(&host, &owner, "before opt out", &model.script).await;
        let args = json!({"retryId":failed["retryId"]});
        let gate = model.connected.lock().await;
        model.script.then(review(ORDER, None).costing(13));
        call(&owner, context::target(context::DISTILL), args.clone()).await;
        tilo_test_env::within("the retry to reach the provider", model.started.notified()).await;
        let setting =
            || initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS);
        call(&owner, setting(), json!({"enabled":false})).await;
        drop(gate);
        tilo_test_env::within("the stale reply to be charged", async {
            while balance(&host) != (50, 0) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        close(owner).await;
        restart(&host, &model).await;
        let owner = host.member("Owner", host.workspace()).await;
        let status = observe(&host, &owner, "stopped during retry", &model.script).await;
        assert_eq!(status["distillationDetail"], "Analysis stopped.");
        assert_eq!(status["distillationPending"], true);
        assert_eq!(status["devices"][0]["distilledHash"], "");
        assert!(status.get("retryId").is_none());
        reject(&owner, args.clone(), "stopped in flight").await;
        call(&owner, setting(), json!({"enabled":true,"draftSeconds":45})).await;
        let next = observe(&host, &owner, "manual after opt out", &model.script).await;
        reject(&owner, args, "stale after re-enable").await;
        assert!(next["retryId"].is_string());
        assert_eq!(model.script.asked().len(), 2);
        retry(&host, &owner, &model, &hash, &next["retryId"]).await;
        assert_eq!(balance(&host), (64, 0));
    });
}

#[test]
fn a_local_refusal_does_not_hide_a_due_promise_during_cooldown() {
    use super::promise_clock::{iso, pin, sent_mail};
    use tilo_clock::testing::OwnProcess;
    host::run(|host| async move {
        let process = OwnProcess::of_a_test_in_its_own_process();
        let now = tilo_clock::unix_now_ms_i64();
        let _initial = pin(process, now);
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let due = now.saturating_add(600_000);
        let promise = format!(
            "I will update you by {} even if the survey is pending.",
            iso(due)
        );
        let (mut source, report) = sent_mail(
            now,
            &[("Update Leon about the wetland survey", &promise, due)],
            None,
        );
        model.script.then(report.clone());
        call(&owner, context::target(context::SYNC), source.clone()).await;
        let items = reviewed(&host).await;
        assert_eq!(items[0].review_at_ms, Some(due));
        let services = PersonServices::of(host.daemon().workspaces());
        // A local policy refusal precedes any provider call. Restore the
        // original policy without changing the provider or the upload key.
        services.call_private_model_addresses(false);
        source["enabledSources"] = json!(["mail", "notes"]);
        source["sections"]["notes"] = snapshot(ORDER)["sections"]["notes"].take();
        call(&owner, context::target(context::SYNC), source).await;
        failed_review(&host).await;
        let before = observe(&host, &owner, "refused before promise", &model.script).await;
        assert!(before.get("retryId").is_none());
        assert_eq!(model.script.asked().len(), 1);
        assert_eq!(balance(&host), (0, 0));
        services.call_private_model_addresses(true);
        model.script.then(report.costing(11));
        model
            .script
            .then(Reply::text(r#"{"draft":"Leon, the survey is still pending."}"#).costing(3));
        let _later = pin(process, due);
        call(&owner, context::target(context::DISTILL), json!({})).await;
        let task = on_return(&host, "in_review", None).await;
        assert_eq!(task["anchor"], items[0].id);
        assert_eq!(task["finding"], "Leon, the survey is still pending.");
        let after = observe(&host, &owner, "promise during cooldown", &model.script).await;
        assert_eq!(after["distillationPending"], true);
        assert_eq!(after["devices"][0]["distilledHash"], "");
        assert_eq!(model.script.asked().len(), 3);
        assert_eq!(balance(&host), (14, 0));
    });
}

#[test]
fn sharing_the_workspace_while_retrying_cannot_replay_after_restart() {
    share_while_retrying(Reply::text("{}"));
}

#[test]
fn sharing_the_workspace_drops_a_valid_actionable_retry_answer() {
    share_while_retrying(review(ORDER, None));
}

fn share_while_retrying(response: Reply) {
    host::run(move |host| async move {
        let workspace = super::paired_reviews::create_fieldwork(&host).await;
        let workspace = workspace.as_str();
        let owner = host.member("Notebook", workspace).await;
        let model = super::enable_drafts_in(&host, workspace, &owner).await;
        upload_in(&host, workspace, owner, &model, "{}").await;
        let owner = host.member("Owner", workspace).await;
        let failed = observe_in(&host, workspace, &owner, "before sharing", &model.script).await;
        let args = json!({"retryId":failed["retryId"]});
        let gate = model.connected.lock().await;
        model.script.then(response.costing(13));
        call(&owner, context::target(context::DISTILL), args.clone()).await;
        tilo_test_env::within("the retry to reach the provider", model.started.notified()).await;
        super::sharing::add_editor(&host, workspace, "Survey partner").await;
        drop(gate);
        super::promise_clock::failed_review_in(&host, workspace).await;
        let shared = observe_in(
            &host,
            workspace,
            &owner,
            "shared while retrying",
            &model.script,
        )
        .await;
        assert!(shared.get("retryId").is_none());
        assert_eq!(shared["distillationPending"], true);
        assert_eq!(shared["lifeSummary"], failed["lifeSummary"]);
        assert_eq!(shared["devices"][0]["distilledHash"], "");
        reject(&owner, args.clone(), "shared").await;
        close(owner).await;
        restart(&host, &model).await;
        let owner = host.member("Owner", workspace).await;
        let after = observe_in(&host, workspace, &owner, "shared on restart", &model.script).await;
        assert!(after.get("retryId").is_none());
        assert_eq!(after["distillationPending"], true);
        assert_eq!(after["devices"][0]["distilledHash"], "");
        let book = call(
            &owner,
            context::target(context::OPEN_LOOPS),
            json!({"includeClosed":true}),
        )
        .await;
        let active = book["active"].as_array().unwrap().len();
        let tasks = host
            .daemon()
            .workspaces()
            .store_found(workspace, super::Query::of(super::TASK, 2))
            .await
            .unwrap()
            .len();
        let workers = super::late_changes::attempts_in(&host, workspace)
            .await
            .len();
        println!(
            "OBS {}",
            json!({"step":"shared output","active":active,"tasks":tasks,"workers":workers})
        );
        assert_eq!((active, tasks, workers), (0, 0, 0));
        reject(&owner, args, "shared on restart").await;
        let services = PersonServices::of(host.daemon().workspaces());
        assert!(
            services
                .person_pending_device_distillation(&services.device_person(), Some(workspace))
                .await
                .is_none()
        );
        assert_eq!(model.script.asked().len(), 2);
        assert_eq!(balance_in(&host, workspace), (50, 0));
    });
}

#[test]
fn an_empty_review_of_a_promised_update_requires_an_owner_retry() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let note = "I’ll follow up with the organizer about the Cedar\nworkbook order tomorrow.";
        let empty = Reply::text(r#"{"callsToAction":[],"resolvedLoopIds":[]}"#);
        super::update(owner, &model, note, &[empty]).await;
        let reader = host.member("Returning owner", host.workspace()).await;
        let mut changes = PersonServices::of(host.daemon().workspaces()).device_context_changes();
        let status = tilo_test_env::within("the disconnected review to settle", async {
            loop {
                let status = call(&reader, context::target(context::STATUS), json!({})).await;
                if matches!(
                    status["distillationStage"].as_str(),
                    Some("ready" | "failed")
                ) {
                    break status;
                }
                changes.changed().await.unwrap();
            }
        })
        .await;
        assert_eq!(status["distillationStage"], "failed");
        assert_eq!(status["briefingReady"], false);
        assert!(status["retryId"].is_string());
        assert_eq!(model.script.asked().len(), 1);
        assert!(
            host.daemon()
                .workspaces()
                .store_found(
                    host.workspace(),
                    collab_types::store::Query::of(super::TASK, 1)
                )
                .await
                .unwrap()
                .is_empty()
        );

        model.script.then(review(note, None));
        let draft = "Could you confirm the number of Cedar workbooks needed?";
        model
            .script
            .then(Reply::text(&json!({"draft":draft}).to_string()));
        let args = json!({"retryId":status["retryId"]});
        call(&reader, context::target(context::DISTILL), args.clone()).await;
        let result = on_return(&host, "in_review", None).await;
        assert_eq!(result["finding"], draft);
        reject(&reader, args, "already reviewed").await;
        assert_eq!(model.script.asked().len(), 3);
    });
}

#[test]
fn a_wrapped_promise_in_an_automatic_draft_is_not_a_finding() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let model = enable_drafts(&host, &owner).await;
        let mut writes = host.daemon().workspaces().document_writes();
        let reply = Reply::text(&json!({"draft":"We’ll\npay the invoice tomorrow."}).to_string());
        super::update(owner, &model, ORDER, &[review(ORDER, None), reply]).await;
        tilo_test_env::within("the unsupported draft to stop", async {
            loop {
                let attempts = super::late_changes::attempts(&host).await;
                assert!(attempts.len() <= 1);
                if let [attempt] = attempts.as_slice() {
                    assert_eq!(attempt.scalar("finding").as_text(), None);
                    if let Some(reason) = attempt.scalar("stopped").as_text() {
                        assert_eq!(reason, "failed");
                        break;
                    }
                }
                assert_ne!(
                    writes.recv().await,
                    Err(tokio::sync::broadcast::error::RecvError::Closed)
                );
            }
        })
        .await;
        assert_eq!(model.script.asked().len(), 2);
    });
}
