//! A small initial upload can require a full profile. Test what an ordinary
//! private conversation receives after the daemon has reopened its stores.
mod fresh;

use super::{
    Host, Member, Reply, ScriptedProvider, WhileAway, balance, call, close, context, enable_drafts,
    failed_review, host, initiative, reject, restart, reviewed, snapshot,
};
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_actions::ActionAddress;
use tilo_actions::remote::{
    RemoteActionTarget, WORKSPACE_AGENT_CREATE, WORKSPACE_AGENT_UPDATE, person_day,
};
use tilo_member_types::MemberId;
use tilo_person_services::model_answers::protocol::{Content, ModelRequest, Role};
use tilo_person_services::person_learned as learned;

const FIRST: &str = "I teach pottery at Cedar Hall.";
const SECOND: &str = "I run the Juniper choir.";
const SOURCE: &str = "Apple Notes excerpt (author unknown) [src:note-001]";

fn note() -> Value {
    let mut scan = snapshot(&format!("{FIRST} {SECOND}"));
    scan["platform"] = json!("macos");
    scan["clearDisabled"] = json!(true);
    scan["sections"]["notes"][0]["origin"] = json!("appleNotes");
    scan["sections"]["notes"][0]["modifiedIso"] = json!("2026-12-16T09:00:00Z");
    scan
}

fn profile(script: &ScriptedProvider, malformed: bool) {
    // A quick review could parse the first answer too. Check the number of
    // billed turns as well as what survives the full profile and restart.
    for _ in 0..3 {
        script.then(Reply::text(r#"{"callsToAction":[]}"#).costing(1));
    }
    script.then(Reply::text(r#"{"people":[]}"#).costing(1));
    script.then(Reply::text("{}").costing(1));
    if malformed {
        script.then(Reply::text("[").costing(1));
        return;
    }
    script.then(Reply::text(r#"{"lifeSummary":"Workshop notes"}"#).costing(1));
    // Both statements appear in the note, but only one citation exists.
    let audited = json!({"lifeSummary":"Workshop notes","callsToAction":[], "facts":[
        {"text":FIRST,"source":"Workshop notebook [src:note-001]"},
        {"text":SECOND,"source":"Choir notebook [src:note-999]"}
    ]});
    script.then(Reply::text(&audited.to_string()).costing(1));
}

async fn facts(owner: &Member) -> learned::Facts {
    serde_json::from_value(call(owner, learned::target(learned::LIST), json!({})).await).unwrap()
}

pub(super) fn words(request: &ModelRequest, role: Role) -> String {
    request
        .messages
        .iter()
        .filter(|m| m.role == role)
        .flat_map(|m| &m.content)
        .filter_map(|part| match part {
            Content::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

async fn check_chat(host: &Host, owner: &Member, script: &ScriptedProvider) {
    let before = script.asked().len();
    script.then(Reply::text("Good morning."));
    let chat = RemoteActionTarget {
        provider: "so.tilo.chat".into(),
        address: ActionAddress::new("tl:so.tilo.chat", "write_to"),
    };
    let who = MemberId::agent("scout", host.person());
    call(owner, chat, json!({"who":who, "body":"Hello, Scout."})).await;
    let asked = tilo_test_env::within("the private chat turn", async {
        loop {
            let asked = script.asked();
            if asked.len() > before {
                break asked;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(asked.len(), before + 1);
    let system = words(&asked[before].request, Role::System);
    assert!(system.contains(&format!("{FIRST} (from: {SOURCE})")));
    assert!(!system.contains("src:note-999"));
}

async fn first_upload(host: &Host, malformed: bool) -> (Member, Arc<WhileAway>, Value) {
    let owner = host.member("Notebook", host.workspace()).await;
    let model = enable_drafts(host, &owner).await;
    // Keep a separate automatic welcome turn out of the model script.
    call(
        &owner,
        person_day::target(person_day::FINISH_INTRO),
        json!({}),
    )
    .await;
    let hold = call(
        &owner,
        context::target(context::DISTILL),
        json!({"holdIntro":true}),
    )
    .await;
    assert_eq!(hold["introHeld"], true);
    profile(&model.script, malformed);
    let receipt = call(&owner, context::target(context::SYNC), note()).await;
    (owner, model, receipt["devices"][0]["contentHash"].clone())
}

async fn suggestions(owner: &Member, enabled: bool) {
    call(
        owner,
        initiative::target(initiative::PROPOSALS, initiative::SET_CONTEXT_SUGGESTIONS),
        json!({"enabled":enabled}),
    )
    .await;
}

async fn offer(owner: &Member) -> Value {
    let status = call(owner, context::target(context::STATUS), json!({})).await;
    assert_eq!(status["introHeld"], false);
    assert!(status["retryId"].is_string());
    json!({"retryId":status["retryId"]})
}

fn check_profile(recover: bool) {
    host::run(move |host| async move {
        let (mut owner, model, hash) = first_upload(&host, recover).await;
        let mut retry = None;
        if recover {
            failed_review(&host).await;
            let args = offer(&owner).await;
            assert!(facts(&owner).await.facts.is_empty());
            close(owner).await;
            restart(&host, &model).await;
            owner = host.member("Returning owner", host.workspace()).await;
            call(&owner, context::target(context::SYNC), note()).await;
            assert_eq!(offer(&owner).await, args);
            assert_eq!(model.script.asked().len(), 6);
            assert_eq!(balance(&host), (6, 0));
            profile(&model.script, false);
            let ack = call(&owner, context::target(context::DISTILL), args.clone()).await;
            assert_eq!(ack["introHeld"], false);
            retry = Some(args);
        }
        reviewed(&host).await;
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert_eq!(status["devices"][0]["distilledHash"], hash);
        assert!(status.get("retryId").is_none());
        let kept = facts(&owner).await;
        assert_eq!(
            kept.facts.len(),
            1,
            "after {} calls",
            model.script.asked().len()
        );
        assert_eq!(kept.facts[0].text, FIRST);
        assert_eq!(kept.facts[0].source, SOURCE);
        assert_eq!(kept.facts[0].by.as_deref(), Some("scout"));
        assert_eq!(status["devices"][0]["distilledFactsCount"], 1);

        suggestions(&owner, false).await;
        close(owner).await;
        restart(&host, &model).await;
        let owner = host.member("Chat", host.workspace()).await;
        assert_eq!(facts(&owner).await, kept);
        let replay = call(&owner, context::target(context::SYNC), note()).await;
        assert_eq!(replay["distillationPending"], false);
        assert_eq!(facts(&owner).await, kept);
        if let Some(args) = retry {
            reject(&owner, args, "already completed").await;
        }
        let calls = if recover { 13 } else { 7 };
        assert_eq!(model.script.asked().len(), calls);
        assert_eq!(balance(&host), (u64::try_from(calls).unwrap(), 0));
        check_chat(&host, &owner, &model.script).await;
        close(owner).await;
    });
}

#[test]
fn a_clean_initial_review_keeps_the_audited_fact_for_chat() {
    check_profile(false);
}

#[test]
fn retrying_the_initial_review_keeps_the_same_audited_fact_for_chat() {
    check_profile(true);
}

async fn assert_scout_member(host: &Host, owner: &Member) {
    let me = MemberId::person(host.person());
    let scout = MemberId::agent("scout", host.person());
    let rows = owner.members(host.workspace()).await.unwrap();
    assert!(
        rows.iter()
            .filter_map(|row| collab_types::Member::from_members_row(row, &me))
            .any(|member| member.id == scout && !member.removed)
    );
}

fn mac_parts(id: &str, excerpt: &str, scan_hash: &str) -> [Value; 3] {
    let groups = [
        json!({"messages":[]}),
        json!({"notes":[{"title":"Workshop notebook","folder":"Classes",
            "modifiedIso":"2026-12-16T09:00:00Z","origin":"appleNotes","excerpt":excerpt}]}),
        json!({"mail":[]}),
    ];
    std::array::from_fn(|index| {
        let sections = &groups[index];
        let hash = if index == 2 {
            scan_hash
        } else {
            context::PARTIAL_UPLOAD_HASH
        };
        json!({
            "deviceId":"mac-notebook","deviceName":"Notebook","platform":"macos",
            "enabledSources":["mail","messages","notes"],"clearDisabled":index==0,
            "transfer":{"id":id,"count":3,"index":index},"contentHash":hash,"sections":sections
        })
    })
}

async fn mac_scan(owner: &Member, id: &str, excerpt: &str, scan_hash: &str) -> Value {
    let mut receipt = Value::Null;
    for part in mac_parts(id, excerpt, scan_hash) {
        receipt = call(owner, context::target(context::SYNC), part).await;
    }
    assert_eq!(receipt["distillationPending"], true);
    receipt["devices"][0]["contentHash"].clone()
}

#[test]
fn a_paused_assistant_keeps_membership_and_receives_the_latest_mac_fact_after_restart() {
    host::run(|host| async move {
        let notebook = super::recovery::Mac::pair(&host).await;
        let owner = notebook.connect(&host).await;
        let governance =
            |action| RemoteActionTarget::workspace_governance(host.workspace(), action);
        call(
            &owner,
            governance(WORKSPACE_AGENT_CREATE),
            json!({"name":"Scout","id":"scout"}),
        )
        .await;
        let model = host.scripted_models([]);
        let update = governance(WORKSPACE_AGENT_UPDATE);
        call(
            &owner,
            update.clone(),
            json!({"action":"pause-agent","arguments":{"agent":"scout"}}),
        )
        .await;
        assert_scout_member(&host, &owner).await;

        // Two full transfers from one Mac. Only the final part carries the
        // Mac's scan hash. The service returns its own revision for each.
        let prior = mac_scan(
            &owner,
            "prior",
            "I used to teach at Elm Hall.",
            "8d9e469d63349305727454b92405ae20eabda8d561c4c561a983815f688bc306",
        )
        .await;
        let latest = mac_scan(
            &owner,
            "latest",
            &format!("{FIRST} {SECOND}"),
            "c7fcdc658899de2bd4e8a2a84516f69aab1e4ef0494583426851fcafd7d18c66",
        )
        .await;
        assert_ne!(prior, latest);
        close(owner).await;
        restart(&host, &model).await;

        let owner = notebook.connect(&host).await;
        assert_scout_member(&host, &owner).await;
        let held = call(
            &owner,
            context::target(context::DISTILL),
            json!({"holdIntro":true}),
        )
        .await;
        assert_eq!(held["devices"][0]["contentHash"], latest);
        assert_eq!(held["distillationPending"], true);
        assert!(model.asked().is_empty());
        close(owner).await;
        restart(&host, &model).await;
        let owner = notebook.connect(&host).await;
        profile(&model, false);
        call(
            &owner,
            update,
            json!({"action":"resume-agent","arguments":{"agent":"scout"}}),
        )
        .await;
        call(&owner, context::target(context::DISTILL), json!({})).await;
        reviewed(&host).await;
        let status = call(&owner, context::target(context::STATUS), json!({})).await;
        assert_eq!(status["devices"][0]["distilledHash"], latest);
        assert_eq!(model.asked().len(), 7);
        assert_eq!(balance(&host), (7, 0));
        close(owner).await;
        restart(&host, &model).await;

        let owner = host.member("Chat", host.workspace()).await;
        assert_scout_member(&host, &owner).await;
        let kept = facts(&owner).await;
        assert_eq!(kept.facts.len(), 1);
        assert_eq!(kept.facts[0].by.as_deref(), Some("scout"));
        check_chat(&host, &owner, &model).await;
        close(owner).await;
    });
}

#[test]
fn replacing_an_offer_keeps_the_profile_but_changing_the_note_does_not() {
    check_replaced_offer(false);
}

#[test]
fn a_parallel_classifier_observing_sent_belongs_to_the_same_retry() {
    check_replaced_offer(true);
}

fn check_replaced_offer(interleave: bool) {
    host::run(move |host| async move {
        let (owner, model, hash) = first_upload(&host, true).await;
        failed_review(&host).await;
        let old = offer(&owner).await;
        suggestions(&owner, false).await;
        reject(&owner, old.clone(), "paused").await;
        suggestions(&owner, true).await;
        let renewed = offer(&owner).await;
        assert_ne!(old, renewed);
        reject(&owner, old, "superseded").await;
        profile(&model.script, true);
        let publication = interleave.then(|| {
            super::PersonServices::of(host.daemon().workspaces()).interleave_profile_claim()
        });
        call(&owner, context::target(context::DISTILL), renewed.clone()).await;
        failed_review(&host).await;
        let failed = offer(&owner).await;
        assert_ne!(failed, renewed);
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(model.script.asked().len(), 12);
        assert_eq!(balance(&host), (12, 0));
        if let Some(mut publication) = publication {
            assert!(
                publication.try_recv().unwrap(),
                "claim exposed before ownership"
            );
            let calls = model.script.asked();
            for stage in ["Stage 2A", "Stage 2B", "Stage 2C"] {
                assert_eq!(
                    calls[6..9]
                        .iter()
                        .filter(|call| words(&call.request, Role::System).contains(stage))
                        .count(),
                    1,
                    "expected one {stage} classifier before graph synthesis"
                );
            }
        }

        let quick = Reply::text(r#"{"callsToAction":[]}"#).costing(1);
        model.script.then(quick.clone());
        let changed = call(&owner, context::target(context::SYNC), snapshot(SECOND)).await;
        assert_ne!(changed["devices"][0]["contentHash"], hash);
        reviewed(&host).await;
        reject(&owner, failed, "different note").await;
        assert_eq!(model.script.asked().len(), 13);

        // A genuine update to a reviewed note and its own explicit retry
        // both use just one call, even if a different intro is now on hold.
        model.script.then(Reply::text("[").costing(1));
        call(&owner, context::target(context::SYNC), snapshot(FIRST)).await;
        failed_review(&host).await;
        let retry = offer(&owner).await;
        call(
            &owner,
            context::target(context::DISTILL),
            json!({"holdIntro":true}),
        )
        .await;
        model.script.then(quick);
        call(&owner, context::target(context::DISTILL), retry).await;
        reviewed(&host).await;
        assert_eq!(model.script.asked().len(), 15);
        assert_eq!(balance(&host), (15, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn first_profile_and_signed_chat_need_no_standing_task_permission() {
    host::run(|host| async move {
        let owner = host.member("Notebook", host.workspace()).await;
        let create =
            RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE);
        call(&owner, create, json!({"name":"Scout","id":"scout"})).await;
        let script = host.scripted_models([]);
        call(
            &owner,
            context::target(context::DISTILL),
            json!({"holdIntro":true}),
        )
        .await;
        profile(&script, false);
        let receipt = call(&owner, context::target(context::SYNC), note()).await;
        reviewed(&host).await;
        let ready = call(&owner, context::target(context::STATUS), json!({})).await;
        assert_eq!(ready["briefingReady"], true);
        assert_eq!(
            ready["devices"][0]["distilledHash"],
            receipt["devices"][0]["contentHash"]
        );
        assert_eq!(facts(&owner).await.facts[0].text, FIRST);
        let settings = call(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::LIST),
            json!({}),
        )
        .await;
        assert_eq!(settings["contextSuggestions"], false);
        assert_eq!(settings["draftSeconds"], 0);
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        call(
            &owner,
            context::target(context::DISTILL),
            json!({"holdIntro":false}),
        )
        .await;
        close(owner).await;
        let fresh = ScriptedProvider::answering([]);
        restart(&host, &fresh).await;
        let owner = host.member("Chat", host.workspace()).await;
        assert_scout_member(&host, &owner).await;
        let who = MemberId::agent("scout", host.person());
        call(
            &owner,
            RemoteActionTarget {
                provider: "so.tilo.chat".into(),
                address: ActionAddress::new("tl:so.tilo.chat", "message_person"),
            },
            json!({"who":who}),
        )
        .await;
        check_chat(&host, &owner, &fresh).await;
        assert_eq!(script.asked().len(), 7);
        assert_eq!(fresh.asked().len(), 1);
        close(owner).await;
    });
}
