//! Keep the assistant paused across publication so the daemon can really
//! reopen a committed upload before the first provider handoff.
use super::super::reviewed;
use super::*;

pub(super) async fn agent(host: &Host, owner: &Member, action: &str) {
    call(
        owner,
        RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_UPDATE),
        json!({"action":action,"arguments":{"agent":"scout"}}),
    )
    .await;
}

async fn committed(host: &Host) -> (Mac, Member, Arc<ScriptedProvider>, Value) {
    let (mac, owner, script) = setup(host).await;
    agent(host, &owner, "pause-agent").await;
    call(
        &owner,
        person_day::target(person_day::FINISH_INTRO),
        json!({}),
    )
    .await;
    let mut parts = scan(true).into_iter();
    let staged = mac
        .ask(host, &owner, context::SYNC, parts.next().unwrap())
        .await;
    assert_eq!(staged["hasContext"], false);
    let receipt = mac
        .ask(host, &owner, context::SYNC, parts.next().unwrap())
        .await;
    assert_eq!(receipt["introHeld"], true);
    assert_eq!(receipt["distillationPending"], true);
    let version = receipt["devices"][0]["contentHash"].clone();
    assert!(version.is_string());
    assert!(script.asked().is_empty());
    assert_eq!(balance(host), (0, 0));
    close(owner).await;
    restart(host, &script).await;

    let owner = mac.connect(host).await;
    let pending = mac.ask(host, &owner, context::STATUS, json!({})).await;
    assert_eq!(pending["devices"][0]["contentHash"], version);
    assert_eq!(pending["introHeld"], false);
    assert_eq!(pending["distillationPending"], true);
    assert!(pending.get("retryId").is_none());
    assert!(script.asked().is_empty());
    assert_eq!(balance(host), (0, 0));
    (mac, owner, script, version)
}

fn edit(base: &Value) -> Value {
    json!({"deviceId":"studio-mac","deviceName":"Studio","platform":"macos",
        "enabledSources":["messages","notes"],"baseHash":base,
        "sections":{"notes":[{"title":"Studio","origin":"appleNotes",
            "modifiedIso":"2026-01-04T09:00:00Z","excerpt":"The studio is open."}]}})
}

#[test]
fn the_committed_selection_reaches_the_full_profile_and_cold_chat_once() {
    host::run(|host| async move {
        let (mac, owner, script, version) = Box::pin(committed(&host)).await;
        // A one-call update can parse this same answer, including both facts.
        let answer = json!({"lifeSummary":"Studio details","callsToAction":[],"facts":[
            {"text":FIRST,"source":"[src:note-001]"},{"text":SECOND,"source":"[src:note-002]"}]});
        let reply = Reply::text(&answer.to_string()).costing(1);
        for _ in 0..3 {
            script.then(reply.clone());
        }
        script.then(Reply::text(r#"{"people":[]}"#).costing(1));
        script.then(Reply::text("{}").costing(1));
        script.then(Reply::text(r#"{"lifeSummary":"Studio details"}"#).costing(1));
        script.then(reply);
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        reviewed(&host).await;

        let ready = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(ready["devices"][0]["distilledHash"], version);
        assert_eq!(ready["briefingReady"], true);
        let saved = facts(&owner).await;
        assert_eq!(
            saved.facts.len(),
            2,
            "calls={} balance={:?} {ready}",
            script.asked().len(),
            balance(&host)
        );
        for (text, source) in [(FIRST, "[src:note-001]"), (SECOND, "[src:note-002]")] {
            assert!(saved.facts.iter().any(|f| f.text == text
                && f.source.ends_with(source)
                && f.by.as_deref() == Some("scout")));
        }
        assert_eq!(script.asked().len(), 7);
        assert_eq!(balance(&host), (7, 0));
        close(owner).await;

        let fresh = Arc::new(ReadBack::default());
        restart(&host, &fresh).await;
        let owner = mac.connect(&host).await;
        let replay = mac
            .ask(&host, &owner, context::SYNC, scan(true).pop().unwrap())
            .await;
        assert_eq!(replay["distillationPending"], false);
        assert_eq!(replay["devices"][0]["distilledHash"], version);
        assert_eq!(facts(&owner).await, saved);
        let settings = call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::LIST),
            json!({}),
        )
        .await;
        assert_eq!(settings["contextSuggestions"], false);
        assert_eq!(settings["draftSeconds"], 0);
        assert!(fresh.0.asked().is_empty());
        chat(&host, &owner).await;
        assert_eq!(fresh.0.asked().len(), 1);
        assert_eq!(balance(&host), (7, 0));

        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        script.then(Reply::text(r#"{"callsToAction":[]}"#).costing(1));
        let changed = mac.ask(&host, &owner, context::SYNC, edit(&version)).await;
        assert_ne!(changed["devices"][0]["contentHash"], version);
        reviewed(&host).await;
        assert_eq!(script.asked().len(), 8);
        assert_eq!(balance(&host), (8, 0));
        close(owner).await;
    });
}

#[test]
fn a_replacement_does_not_inherit_the_undispatched_profile() {
    host::run(|host| async move {
        let (mac, owner, script, version) = Box::pin(committed(&host)).await;
        let changed = mac.ask(&host, &owner, context::SYNC, edit(&version)).await;
        script.then(Reply::text(r#"{"callsToAction":[]}"#).costing(1));
        agent(&host, &owner, "resume-agent").await;
        mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        reviewed(&host).await;
        let ready = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_ne!(changed["devices"][0]["contentHash"], version);
        assert_eq!(
            ready["devices"][0]["distilledHash"],
            changed["devices"][0]["contentHash"]
        );
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 1);
        assert_eq!(balance(&host), (1, 0));
        close(owner).await;
    });
}

#[test]
fn a_paused_selection_cannot_run_elsewhere_or_after_withdrawal() {
    host::run(|host| async move {
        let (mac, owner, script, _) = Box::pin(committed(&host)).await;
        let other = super::super::super::paired_reviews::create_fieldwork(&host).await;
        let services = PersonServices::of(host.daemon().workspaces());
        assert!(
            services
                .person_pending_device_distillation(&services.device_person(), Some(&other))
                .await
                .is_none()
        );
        let cleared = mac
            .ask(
                &host,
                &owner,
                context::CLEAR,
                json!({"deviceId":"studio-mac"}),
            )
            .await;
        assert_eq!(cleared["hasContext"], false);
        agent(&host, &owner, "resume-agent").await;
        let status = mac.ask(&host, &owner, context::DISTILL, json!({})).await;
        assert_eq!(status["distillationPending"], false);
        assert!(status.get("retryId").is_none());
        assert!(facts(&owner).await.facts.is_empty());
        assert!(script.asked().is_empty());
        assert_eq!(balance(&host), (0, 0));
        close(owner).await;
    });
}
