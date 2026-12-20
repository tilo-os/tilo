//! Signed device observations only. No context grant, retry, drafting or
//! outside account. The standard host handles its own throwaway members.
use super::{Host, Member, context, host, promise_clock};
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::{RemoteActionTarget, WORKSPACE_AGENT_CREATE};
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};

fn quiet() -> Reply {
    Reply::text(r#"{"callsToAction":[],"resolvedLoopIds":[]}"#)
}

fn notes(material: &str) -> Value {
    json!({"deviceId":"studio","deviceName":"Studio","enabledSources":["notes"],
        "sections":{"notes":[{"title":"Stock","folder":"Materials","excerpt":material}]}})
}

async fn action(reader: &Member, target: RemoteActionTarget, args: Value) -> Value {
    let Ok(InvocationUpdate::Succeeded { output, .. }) =
        reader.call(&target.provider, target.address, &args).await
    else {
        panic!("the fixture action failed");
    };
    output.value.unwrap_or_default()
}

async fn signed(host: &Host, operation: &'static str, args: Value) -> Value {
    let reader = host.member("Reader", host.workspace()).await;
    let value = action(&reader, context::target(operation), args).await;
    reader.endpoint().close().await;
    value
}

async fn status(host: &Host) -> Value {
    signed(host, context::STATUS, json!({})).await
}

// Do not include input digests in a failing assertion.
fn same_input(first: &Value, second: &Value) -> bool {
    first["devices"][0]["contentHash"] == second["devices"][0]["contentHash"]
}

fn completed(row: &Value) -> bool {
    row["contentHash"] == row["distilledHash"]
}

async fn reviewed(host: &Host, script: &ScriptedProvider, count: usize) -> Value {
    promise_clock::reviewed(host).await;
    let ready = status(host).await;
    assert_eq!(ready["distillationPending"], false);
    assert!(ready["retryId"].is_null());
    assert_eq!(ready["distillationStage"], "ready");
    let row = &ready["devices"][0];
    assert!(row["contentHash"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(completed(row));
    assert_eq!(script.asked().len(), count);
    ready
}

async fn setup(host: &Host) -> Arc<ScriptedProvider> {
    let writer = host.member("Writer", host.workspace()).await;
    action(
        &writer,
        RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE),
        json!({"name":"Scout","id":"scout"}),
    )
    .await;
    let script = host.scripted_models([quiet()]);
    let mut data = notes("The glaze is white.");
    data["enabledSources"] = json!(["notes", "calendar"]);
    data["sections"]["calendar"] = json!({"events":[{"title":"Studio hours","startIso":"2030-03-04T10:00:00Z","endIso":"2030-03-04T11:00:00Z"}]});
    action(&writer, context::target(context::SYNC), data).await;
    writer.endpoint().close().await;
    reviewed(host, &script, 1).await;
    script
}

async fn remove_calendar(host: &Host) -> Value {
    signed(
        host,
        context::CLEAR,
        json!({"deviceId":"studio","source":"calendar"}),
    )
    .await
}

fn held(value: &Value, step: &str) -> bool {
    let stage = if value["distillationStage"].is_null() {
        "absent"
    } else if value["distillationStage"] == "failed" {
        "failed"
    } else {
        "other"
    };
    let misleading = value["distillationDetail"]
        .as_str()
        .is_some_and(|t| t.contains("original private workspace"));
    let explained = value["distillationDetail"].as_str().is_some_and(|detail| {
        detail == "A source was removed. This review can’t resume with the remaining data. Checking status won’t restart it."
    });
    println!(
        "HOLD {step} stage={stage} pending={} retry={} unverified={misleading} explained={explained}",
        value["distillationPending"] == true,
        !value["retryId"].is_null()
    );
    assert_eq!(value["hasContext"], true);
    assert_eq!(value["distillationPending"], true);
    assert_eq!(value["briefingReady"], false);
    assert!(value["retryId"].is_null());
    let device = &value["devices"][0];
    assert_eq!(device["distillationPending"], true);
    assert!(!completed(device));
    assert_eq!(device["presentSources"], json!(["notes"]));
    assert_eq!(device["enabledSources"], json!(["notes"]));
    stage == "absent" && !misleading && explained
}

async fn quiet_after(host: &Host, script: &ScriptedProvider) {
    let daemon = host.daemon();
    let spaces = daemon.workspaces();
    let services = PersonServices::of(spaces);
    let person = &spaces.device_cert().user_public_key;
    let workspace = Some(host.workspace());
    assert!(!services.needs_upload_scope(person, host.workspace()));
    assert!(
        services
            .person_pending_device_distillation(person, workspace)
            .await
            .is_none()
    );
    assert!(
        services
            .person_live_reconciliation_due(person, workspace, 3_600_000)
            .await
            .is_none()
    );
    assert!(services.told_after(person, 0).told.is_empty());
    assert_eq!(script.asked().len(), 1);
}

#[test]
fn partial_clear_is_an_explained_hold_on_the_receipt_and_the_next_signed_read() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let result = remove_calendar(&host).await;
        let first = held(&result, "clear");
        let later = held(&status(&host).await, "reader");
        let listed = signed(&host, context::READ, json!({"section":"summary"})).await;
        assert_eq!(listed["devices"].as_array().map(Vec::len), Some(0));
        let internal = {
            let daemon = host.daemon();
            let spaces = daemon.workspaces();
            let state = PersonServices::of(spaces).person_device_context_status(
                &spaces.device_cert().user_public_key,
                Some(host.workspace()),
            );
            held(&json!(state), "service")
        };
        quiet_after(&host, &script).await;
        println!("CASE private quiescent=true calls=1");
        assert!(
            first && later && internal,
            "withdrawal status must be truthful"
        );
    });
}

#[test]
fn restarting_does_not_mislabel_the_hold_or_request_an_analysis() {
    host::run(|host| async move {
        let script = setup(&host).await;
        remove_calendar(&host).await;
        host.daemon().workspaces().stop();
        host.restart().await;
        PersonServices::of(host.daemon().workspaces()).answer_models_with(script.clone());
        let honest = held(&status(&host).await, "restart");
        quiet_after(&host, &script).await;
        assert!(honest, "withdrawal status must survive restart");
    });
}

#[test]
fn a_noop_and_an_overlapping_upload_cannot_launder_retained_data() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let first = remove_calendar(&host).await;
        let data = notes("The glaze is white.");
        let same = signed(&host, context::SYNC, data.clone()).await;
        assert!(same_input(&first, &same));
        let honest = held(&same, "identical");
        let mut overlapping = data;
        overlapping["sections"]["notes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"title":"Stock","excerpt":"The bowl is blue."}));
        let receipt = signed(&host, context::SYNC, overlapping).await;
        assert!(!same_input(&first, &receipt));
        let retained = held(&status(&host).await, "overlap");
        quiet_after(&host, &script).await;
        assert!(honest && retained, "retained data stays on hold");
    });
}

#[test]
fn genuinely_replaced_input_is_reviewed_once_after_removal() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let old = remove_calendar(&host).await;
        quiet_after(&host, &script).await;
        script.then(quiet());
        let payload = notes("The new glaze is cobalt.");
        signed(&host, context::SYNC, payload.clone()).await;
        let current = reviewed(&host, &script, 2).await;
        assert!(!same_input(&old, &current));
        signed(&host, context::SYNC, payload).await;
        let still = status(&host).await;
        assert_eq!(still["distillationPending"], false);
        assert_eq!(script.asked().len(), 2);
    });
}

#[test]
fn full_clear_is_empty_without_a_failure_or_another_review() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let cleared = signed(&host, context::CLEAR, json!({})).await;
        for v in [&cleared, &status(&host).await] {
            assert_eq!(v["hasContext"], false);
            assert_eq!(v["distillationPending"], false);
            assert!(v["distillationStage"].is_null() && v["distillationDetail"].is_null());
            assert!(v["retryId"].is_null());
            assert_eq!(v["devices"].as_array().map(Vec::len), Some(0));
        }
        quiet_after(&host, &script).await;
    });
}

#[test]
fn ordinary_success_and_real_failure_remain_distinct() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let first = status(&host).await;
        assert_eq!(first["distillationPending"], false);
        assert_eq!(first["distillationStage"], "ready");
        script.then(Reply::text("{}"));
        let mut update = notes("Other supplies are yellow.");
        update["enabledSources"] = json!(["notes", "calendar"]);
        signed(&host, context::SYNC, update).await;
        promise_clock::failed_review(&host).await;
        let failed = status(&host).await;
        assert_eq!(failed["distillationStage"], "failed");
        assert_eq!(failed["distillationPending"], true);
        assert!(
            !failed["distillationDetail"]
                .as_str()
                .is_some_and(|s| s.contains("removed"))
        );
        assert_eq!(script.asked().len(), 2);
    });
}

#[test]
fn a_failed_new_upload_is_not_concealed_by_an_older_hold() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let prior = remove_calendar(&host).await;
        assert!(held(&prior, "first"));
        script.then(Reply::text("{}"));
        let mut fresh = notes("A separate inventory lists kraft paper.");
        fresh["deviceId"] = json!("warehouse");
        fresh["deviceName"] = json!("Warehouse");
        signed(&host, context::SYNC, fresh).await;
        promise_clock::failed_review(&host).await;
        let current = status(&host).await;
        assert_eq!(current["devices"].as_array().map(Vec::len), Some(2));
        assert_eq!(current["distillationStage"], "failed");
        assert_eq!(current["distillationPending"], true);
        assert_ne!(current["distillationDetail"], prior["distillationDetail"]);
        assert_eq!(script.asked().len(), 2);
    });
}

#[test]
fn clearing_a_source_by_sync_also_holds_the_remainder() {
    host::run(|host| async move {
        let script = setup(&host).await;
        let mut fresh = notes("The glaze is white.");
        fresh["clearDisabled"] = json!(true);
        let after = signed(&host, context::SYNC, fresh).await;
        assert!(held(&after, "disabled"));
        let wake = signed(&host, context::DISTILL, json!({})).await;
        assert!(held(&wake, "wake"));
        assert!(held(&status(&host).await, "after_wake"));
        quiet_after(&host, &script).await;
    });
}
