//! A paired Mac asks the workspace directly. No restored store or seeded attempt.
mod before_dispatch;
mod continuation;
mod graph;
mod limits;
mod recall;
mod scan_revision;
mod selection;

use super::{
    Host, Member, PersonServices, Reply, ScriptedProvider, balance, call, close, context,
    failed_review, host, initiative, restart,
};
use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_actions::{
    ActionAddress, InvocationUpdate,
    remote::{
        ActionCallError, InvokeRequest, RemoteActionTarget, WORKSPACE_AGENT_CREATE,
        WORKSPACE_AGENT_UPDATE, person_day,
    },
};
use tilo_person_services::{
    model_answers::{
        Events, ModelProvider, ProviderCall, ProviderFuture, ProviderProtocol,
        protocol::{Content, Role, ToolCall},
        scripted::Linking,
    },
    person_learned as learned,
};
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::{DeviceCapabilities, DeviceCert};

const FIRST: &str = "The ceramics studio meets at Birch Lodge.";
const SECOND: &str = "The kiln keys are in the green cupboard.";

pub(super) struct Mac(SigningKey, DeviceCert);

impl Mac {
    pub(super) async fn pair(host: &Host) -> Self {
        let (key, cert) = host.certify("Studio Mac", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        Self(key, cert)
    }

    pub(super) async fn connect(&self, host: &Host) -> Member {
        host.dial(self.0.clone(), Some(self.1.clone()), host.workspace())
            .await
    }

    fn signed(&self, workspace: &str, verb: &str, args: &Value) -> InvokeRequest {
        self.signed_target(workspace, context::target(verb), args)
    }

    fn signed_target(
        &self,
        workspace: &str,
        target: RemoteActionTarget,
        args: &Value,
    ) -> InvokeRequest {
        let mut request = host::call(&target.provider, target.address, args);
        request.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation_now(
                workspace,
                &request,
                &self.1,
                &self.0,
                tilo_clock::unix_now_ns(),
            )
            .unwrap(),
        ));
        request
    }

    async fn send(
        &self,
        workspace: &str,
        owner: &Member,
        verb: &str,
        args: Value,
    ) -> Result<InvocationUpdate, ActionCallError> {
        owner.send(self.signed(workspace, verb, &args)).await
    }

    async fn ask(&self, host: &Host, owner: &Member, verb: &str, args: Value) -> Value {
        let answer = self.send(host.workspace(), owner, verb, args).await;
        let Ok(InvocationUpdate::Succeeded { output, .. }) = answer else {
            panic!("{verb}: {answer:?}")
        };
        output.value.unwrap()
    }
}

fn scan(split: bool) -> Vec<Value> {
    let notes = json!({"notes":[
        {"title":"Studio","folder":"Notes","modifiedIso":"2026-01-02T09:00:00Z","excerpt":FIRST,"origin":"appleNotes"},
        {"title":"Supplies","folder":"Notes","modifiedIso":"2026-01-03T09:00:00Z","excerpt":SECOND,"origin":"appleNotes"}
    ]});
    // Sorted sender JSON followed by the comma-separated enabled source names.
    let mut full = json!({"deviceId":"studio-mac","deviceName":"Studio","osVersion":"15.4","platform":"macos",
        "enabledSources":["notes"],"clearDisabled":true,"sections":notes,
        "contentHash":"c88a5f52dc604a7f3594010d48f0f06830d00aab021cf55344100372ec899a9f"});
    if !split {
        return vec![full];
    }
    full["enabledSources"] = json!(["messages", "notes"]);
    let mut start = full.clone();
    start["transfer"] = json!({"id":"studio-scan","index":0,"count":2});
    start["contentHash"] = json!("uploading");
    start["sections"] = json!({"messages":[]});
    full["clearDisabled"] = json!(false);
    full["transfer"] = json!({"id":"studio-scan","index":1,"count":2});
    full["contentHash"] = json!("ca9ac378a4c08f0150e75b3cad721a0c87194c45be35babd40f71d1a6054e947");
    vec![start, full]
}

async fn before_scan(host: &Host) -> (Mac, Member, Arc<ScriptedProvider>) {
    let mac = Mac::pair(host).await;
    let owner = mac.connect(host).await;
    call(
        &owner,
        RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE),
        json!({"name":"Scout","id":"scout"}),
    )
    .await;
    let script = ScriptedProvider::answering([]);
    let services = PersonServices::of(host.daemon().workspaces());
    services
        .link_model_for(
            host.workspace(),
            &Linking {
                name: "Studio model",
                protocol: ProviderProtocol::OpenAiCompatible,
                endpoint: "http://127.0.0.1:9/v1",
                key: None,
                models: &["gpt-6.2-sol"],
            },
            true,
        )
        .await
        .unwrap();
    services.answer_models_with(script.clone());
    drop(services);
    let settings = call(
        &owner,
        initiative::target(initiative::PROPOSALS, initiative::LIST),
        json!({}),
    )
    .await;
    assert_eq!(settings["contextSuggestions"], false);
    assert_eq!(settings["draftSeconds"], 0);
    (mac, owner, script)
}

pub(super) async fn setup(host: &Host) -> (Mac, Member, Arc<ScriptedProvider>) {
    let (mac, owner, script) = before_scan(host).await;
    let hold = mac
        .ask(host, &owner, context::DISTILL, json!({"holdIntro":true}))
        .await;
    assert_eq!(hold["introHeld"], true);
    (mac, owner, script)
}

async fn limit(host: &Host, owner: &Member, micros: u64) {
    set_limit(host, owner, Some(micros)).await;
}

async fn set_limit(host: &Host, owner: &Member, micros: Option<u64>) {
    let update = RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_UPDATE);
    let args = json!({"action":"set-agent-spend-limit","arguments":{"agent":"scout","limit_micros":micros}});
    call(owner, update, args).await;
}

async fn upload(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    script: &ScriptedProvider,
    parts: Vec<Value>,
    last: Option<Reply>,
) {
    outline(script);
    if let Some(reply) = last {
        script.then(reply);
    }
    for part in parts {
        mac.ask(host, owner, context::SYNC, part).await;
    }
}

fn classify(script: &ScriptedProvider) {
    for _ in 0..3 {
        script.then(Reply::text("{}").costing(1));
    }
}

fn outline(script: &ScriptedProvider) {
    classify(script);
    script.then(Reply::text(r#"{"people":[]}"#).costing(1));
    script.then(Reply::text("{}").costing(1));
}

fn studio_review(script: &ScriptedProvider) {
    outline(script);
    script.then(Reply::text(r#"{"lifeSummary":"Studio details"}"#).costing(1));
    let response = json!({"lifeSummary":"Studio details","facts":[
        {"text":FIRST,"source":"[src:note-001]"},{"text":SECOND,"source":"[src:note-002]"}]});
    script.then(Reply::text(&response.to_string()).costing(1));
}

fn malformed() -> Reply {
    Reply::text("{bad final answer").costing(7)
}

async fn failed(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    script: &ScriptedProvider,
    parts: Vec<Value>,
) {
    upload(host, mac, owner, script, parts, Some(malformed())).await;
    failed_review(host).await;
    assert_eq!(script.asked().len(), 6);
    assert_eq!(balance(host), (12, 0));
}

async fn offer(host: &Host, mac: &Mac, owner: &Member) -> Value {
    mac.ask(host, owner, context::ANALYSIS_OFFER, json!({"version":3}))
        .await
}

fn approval(o: &Value) -> Value {
    assert_eq!(o["state"], "fullOffered", "{o}");
    assert_eq!(o["approval"], "retryFailedSavedContextOnce");
    assert_eq!(o["maxCalls"], 7);
    if o["enabledSources"]
        .as_array()
        .unwrap()
        .iter()
        .any(|source| source == "notes")
    {
        assert_eq!(o["notesScope"], "mixedSavedExcerpts");
    } else {
        assert!(o.get("notesScope").is_none());
    }
    assert_eq!(o["dayLimitMicros"], 50_000_000);
    json!({"version":3,"approval":o["approval"],"offerId":o["offerId"],"expiresAtMs":o["expiresAtMs"]})
}

async fn failed_version(host: &Host, mac: &Mac, owner: &Member) -> Value {
    let status = mac.ask(host, owner, context::STATUS, json!({})).await;
    assert_eq!(status["distillationStage"], "failed");
    assert!(status.get("retryId").is_none());
    assert_eq!(status["briefingReady"], false);
    status["devices"][0]["contentHash"].clone()
}

async fn facts(owner: &Member) -> learned::Facts {
    serde_json::from_value(call(owner, learned::target(learned::LIST), json!({})).await).unwrap()
}

// This new provider has no script or prior conversation. Echo only the
// cited facts actually supplied in the ordinary Chat system prompt.
#[derive(Default)]
struct ReadBack(ScriptedProvider);

impl ModelProvider for ReadBack {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let answer = call
            .request
            .messages
            .iter()
            .filter(|m| m.role == Role::System)
            .flat_map(|m| &m.content)
            .filter_map(|part| match part {
                Content::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .flat_map(str::lines)
            .filter_map(|line| {
                line.strip_prefix("- ")?
                    .split_once(" (from: Apple Notes excerpt (author unknown) [src:note-")
                    .map(|(fact, _)| fact)
            })
            .collect::<Vec<_>>()
            .join(" ");
        self.0.then(Reply::text(&answer));
        self.0.answer(call, events)
    }
}

async fn chat(host: &Host, owner: &Member) {
    let who = tilo_member_types::MemberId::agent("scout", host.person());
    let chat = |verb| RemoteActionTarget {
        provider: "so.tilo.chat".into(),
        address: ActionAddress::new("tl:so.tilo.chat", verb),
    };
    call(owner, chat("message_person"), json!({"who":who})).await;
    call(
        owner,
        chat("write_to"),
        json!({"who":who,"body":"Where do we meet and where are the keys?"}),
    )
    .await;
    tilo_test_env::within(
        "the two remembered facts in the reply visible to the owner",
        async {
            loop {
                let (docs, _) = owner
                    .visible_documents(host.workspace(), "so.tilo.chat")
                    .await;
                if docs.iter().any(|(_, value)| {
                    let body = value.to_string();
                    body.contains(&format!("{FIRST} {SECOND}"))
                        || body.contains(&format!("{SECOND} {FIRST}"))
                }) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        },
    )
    .await;
}

async fn refusals(
    host: &Host,
    mac: &Mac,
    owner: &Member,
    script: &ScriptedProvider,
    decision: Value,
) -> learned::FactView {
    for legacy in [
        Some(json!("learnFromCurrentSavedVersionOnce")),
        Some(json!("retryFailedProfileOnce")),
        Some(Value::Null),
        None,
    ] {
        let mut invalid = decision.clone();
        if let Some(value) = legacy {
            invalid["approval"] = value;
        } else {
            invalid.as_object_mut().unwrap().remove("approval");
        }
        assert!(matches!(
            mac.send(host.workspace(), owner, context::ANALYZE_ONCE, invalid)
                .await,
            Err(ActionCallError::InvalidRequest { .. })
        ));
    }
    let mut historical = decision.clone();
    historical["approval"] = json!("learnFromSavedContextOnce");
    assert_eq!(
        mac.ask(host, owner, context::ANALYZE_ONCE, historical)
            .await,
        json!({"state":"notStarted","reason":"changed"})
    );
    let other = Mac::pair(host).await;
    let second = other.connect(host).await;
    assert_eq!(
        other
            .ask(host, &second, context::ANALYZE_ONCE, decision.clone())
            .await["state"],
        "notStarted"
    );
    close(second).await;
    limit(host, owner, 1).await;
    assert_eq!(offer(host, mac, owner).await["reason"], "budget");
    assert_eq!(
        mac.ask(host, owner, context::ANALYZE_ONCE, decision).await["state"],
        "notStarted"
    );
    limit(host, owner, 50_000_000).await;
    assert!(facts(owner).await.facts.is_empty());
    assert_eq!(script.asked().len(), 6);
    assert_eq!(balance(host), (12, 0));
    let stale = approval(&offer(host, mac, owner).await);
    call(
        owner,
        learned::target(learned::LEARN),
        json!({"text":"My bicycle is blue.","source":"My own note"}),
    )
    .await;
    let before = facts(owner).await.facts.remove(0);
    assert_eq!(
        mac.ask(host, owner, context::ANALYZE_ONCE, stale).await,
        json!({"state":"notStarted","reason":"changed"})
    );
    before
}

#[test]
fn fresh_small_profile() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        failed(&host, &mac, &owner, &script, scan(false)).await;
        let hash = failed_version(&host, &mac, &owner).await;
        limits::unmetered(&offer(&host, &mac, &owner).await);
        no_dispatch(&host, &script).await;
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(failed_version(&host, &mac, &owner).await, hash);
        limits::unmetered(&offer(&host, &mac, &owner).await);
        no_dispatch(&host, &script).await;
        limit(&host, &owner, 50_000_000).await;
        let offered = offer(&host, &mac, &owner).await;
        let decision = approval(&offered);
        assert_eq!(offered["parts"], 1);
        assert_eq!(offered["enabledSources"], json!(["notes"]));
        let before = refusals(&host, &mac, &owner, &script, decision).await;
        let request = approval(&offer(&host, &mac, &owner).await);
        studio_review(&script);
        let result = mac
            .ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
            .await;
        assert_eq!(
            result,
            json!({"state":"learned","facts":2}),
            "calls={} spend={:?}",
            script.asked().len(),
            balance(&host)
        );
        assert_eq!(offer(&host, &mac, &owner).await, result);
        assert_eq!(script.asked().len(), 13);
        assert!(
            script.asked()[6..]
                .iter()
                .all(|q| q.protected && q.request.tools.is_empty())
        );
        assert_eq!(balance(&host), (19, 0));
        call(
            &owner,
            person_day::target(person_day::FINISH_INTRO),
            json!({}),
        )
        .await;
        mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":false}))
            .await;
        close(owner).await;
        let fresh = Arc::new(ReadBack::default());
        restart(&host, &fresh).await;
        let owner = mac.connect(&host).await;
        let ready = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(ready["briefingReady"], true, "{ready}");
        assert_eq!(ready["devices"][0]["distilledHash"], hash);
        assert_eq!(offer(&host, &mac, &owner).await, result);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await,
            json!({"state":"held","reason":"alreadyAttempted"})
        );
        let saved = facts(&owner).await;
        assert_eq!(saved.facts.len(), 3);
        assert!(saved.facts.contains(&before));
        for (text, source) in [(FIRST, "[src:note-001]"), (SECOND, "[src:note-002]")] {
            assert!(
                saved
                    .facts
                    .iter()
                    .any(|f| f.text == text && f.source.ends_with(source))
            );
        }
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
        close(owner).await;
    });
}

#[test]
fn a_completed_plan_with_a_malformed_optional_critique_cannot_be_retried() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        outline(&script);
        let draft = json!({"lifeSummary":"Studio details","facts":[
            {"text":FIRST,"source":"[src:note-001]"}]});
        script.then(Reply::text(&draft.to_string()).costing(1));
        script.then(malformed());
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        super::reviewed(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        let status = mac.ask(&host, &owner, context::STATUS, json!({})).await;
        assert_eq!(status["briefingReady"], true);
        assert!(status.get("retryId").is_none());
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        assert_eq!(script.asked().len(), 7);
        close(owner).await;
    });
}

#[test]
fn retry_without_notes_discloses_only_the_saved_selection() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        let batch = json!({"deviceId":"studio-mac","deviceName":"Studio","osVersion":"15.4",
            "platform":"macos","enabledSources":["apps"],"clearDisabled":true,
            "sections":{"apps":{"apps":[{"name":"Glaze Lab","bundleId":"test.glaze","category":"Design",
                "minutes30d":42,"installed":true}],"activeHoursHistogram":[],"categories":["Design"]}},
            "contentHash":"5fa597365ed82c25c4880aa4e33e9655c0e8fdc3b7143362732e884a1504945b"});
        failed(&host, &mac, &owner, &script, vec![batch]).await;
        let offered = offer(&host, &mac, &owner).await;
        assert_eq!(offered["enabledSources"], json!(["apps"]));
        approval(&offered);
        no_dispatch(&host, &script).await;
        close(owner).await;
    });
}

// Full signed snapshots from the same sender, with and without a second
// document. The receipt is useful context but cannot establish a lasting fact.
const RECEIPT: &str = "Paid 12/24/2026";

async fn saved_receipt(host: &Host, mixed: bool) -> (Mac, Member, Arc<ScriptedProvider>) {
    let (mac, owner, first) = setup(host).await;
    limit(host, &owner, 50_000_000).await;
    let mut batch = scan(false).remove(0);
    let rows = batch["sections"]["notes"].as_array_mut().unwrap();
    rows[0] = json!({"title":"Receipt","folder":"Screenshots & Receipts",
        "modifiedIso":"2026-12-24T11:00:00Z","excerpt":RECEIPT});
    let digest = if mixed {
        "1e1009526ba3d4de979c5ce2f715ab237515bc623219a438fc32cd325a03aacb"
    } else {
        rows.truncate(1);
        "36b32339d20e4df7f5f58e00d1224bfde9d9719287689136b09907d271db54c7"
    };
    batch["contentHash"] = json!(digest);
    failed(host, &mac, &owner, &first, vec![batch]).await;
    close(owner).await;
    let saved = ScriptedProvider::answering([]);
    restart(host, &saved).await;
    let owner = mac.connect(host).await;
    assert_eq!(balance(host), (12, 0));
    (mac, owner, saved)
}

#[test]
fn documentary_context_alone_cannot_offer_or_charge_for_a_saved_review() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(saved_receipt(&host, false)).await;
        assert_eq!(
            offer(&host, &mac, &owner).await,
            json!({"state":"held","reason":"incomplete"})
        );
        assert!(script.asked().is_empty());
        assert_eq!(balance(&host), (12, 0));
        assert!(facts(&owner).await.facts.is_empty());
        close(owner).await;
    });
}

#[test]
fn a_saved_review_can_use_the_receipt_but_only_publish_the_supported_fact() {
    host::run(|host| async move {
        let (mac, owner, script) = Box::pin(saved_receipt(&host, true)).await;
        let request = approval(&offer(&host, &mac, &owner).await);
        assert!(script.asked().is_empty());
        outline(&script);
        let answer = json!({"facts":[
            {"text":RECEIPT,"source":"[src:note-001]"},
            {"text":SECOND,"source":"[src:note-002]"}
        ]});
        for _ in 0..2 {
            script.then(Reply::text(&answer.to_string()).costing(1));
        }
        let result = mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await;
        assert_eq!(result, json!({"state":"learned","facts":1}));
        let calls = script.asked();
        assert_eq!(calls.len(), 7);
        for call in &calls[2..] {
            let input = super::profile::words(&call.request, Role::User);
            assert!(input.contains(RECEIPT) && input.contains(SECOND));
        }
        assert_eq!(balance(&host), (19, 0));
        let kept = facts(&owner).await;
        assert_eq!(kept.facts.len(), 1);
        assert_eq!(kept.facts[0].text, SECOND);
        assert!(kept.facts[0].source.ends_with("[src:note-002]"));
        close(owner).await;
    });
}

#[test]
fn fresh_split_profile_spent_even_when_the_approved_review_fails() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        failed(&host, &mac, &owner, &script, scan(true)).await;
        let offered = offer(&host, &mac, &owner).await;
        let request = approval(&offered);
        assert_eq!(offered["parts"], 2);
        assert_eq!(offered["enabledSources"], json!(["messages", "notes"]));
        outline(&script);
        script.then(malformed());
        let consumed = json!({"state":"consumed"});
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
                .await,
            consumed
        );
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(offer(&host, &mac, &owner).await, consumed);
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await["reason"],
            "alreadyAttempted"
        );
        assert!(facts(&owner).await.facts.is_empty());
        assert_eq!(script.asked().len(), 12);
        close(owner).await;
    });
}

#[test]
#[expect(
    clippy::exit,
    reason = "stop only the isolated test host during provider handoff"
)]
fn unanswered_plan_is_held_during_the_call_and_after_a_crash() {
    const INTERRUPT: &str = "TILO_TEST_INTERRUPT_INITIAL_PLAN";
    if std::env::var_os(INTERRUPT).is_some() {
        host::run(|host| async move {
            let (mac, owner, script) = setup(&host).await;
            limit(&host, &owner, 50_000_000).await;
            upload(
                &host,
                &mac,
                &owner,
                &script,
                scan(false),
                Some(Reply::never()),
            )
            .await;
            tilo_test_env::within("the outstanding plan", async {
                while script.asked().len() < 6 {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await;
            assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
            assert_eq!(script.asked().len(), 6);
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
            .env(INTERRUPT, "1")
            .status_locked()
            .unwrap();
        assert_eq!(first.code(), Some(73));
        host::run(|host| async move {
            let script = ScriptedProvider::answering([]);
            PersonServices::of(host.daemon().workspaces()).answer_models_with(script.clone());
            let mac = Mac::pair(&host).await;
            let owner = mac.connect(&host).await;
            assert!(failed_version(&host, &mac, &owner).await.is_string());
            assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
            assert!(script.asked().is_empty());
            close(owner).await;
        });
    });
}

fn tool_stop() -> Reply {
    Reply::saying(vec![
        Content::Text { text: "[".into() },
        Content::ToolCall(ToolCall {
            id: "unfinished".into(),
            name: "unavailable".into(),
            input: json!({}),
            extra_content: None,
        }),
    ])
    .costing(7)
}

#[test]
fn malformed_text_is_not_terminal_on_a_tool_stop() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        upload(&host, &mac, &owner, &script, scan(false), Some(tool_stop())).await;
        failed_review(&host).await;
        let hash = failed_version(&host, &mac, &owner).await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(failed_version(&host, &mac, &owner).await, hash);
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        no_dispatch(&host, &script).await;
        assert_eq!(balance(&host), (12, 0));
        close(owner).await;
    });
}

#[test]
fn an_unverified_first_upload_cannot_be_repaired_by_a_later_receipt() {
    host::run(|host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        let mut bad = scan(false);
        bad[0]["contentHash"] = json!("0".repeat(64));
        failed(&host, &mac, &owner, &script, bad).await;
        assert_eq!(
            offer(&host, &mac, &owner).await["reason"],
            "unverifiedUpload"
        );
        mac.ask(&host, &owner, context::SYNC, scan(false).remove(0))
            .await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        assert_eq!(script.asked().len(), 6);
        close(owner).await;
    });
}

async fn ready_to_choose(host: &Host) -> (Mac, Member, Arc<ScriptedProvider>, Value) {
    let (mac, owner, script) = setup(host).await;
    limit(host, &owner, 50_000_000).await;
    failed(host, &mac, &owner, &script, scan(false)).await;
    let request = approval(&offer(host, &mac, &owner).await);
    (mac, owner, script, request)
}

#[test]
fn pausing_and_resuming_the_primary_retires_the_failure() {
    host::run(|host| async move {
        let (mac, owner, script, request) = ready_to_choose(&host).await;
        for action in ["pause-agent", "resume-agent"] {
            call(
                &owner,
                RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_UPDATE),
                json!({"action":action,"arguments":{"agent":"scout"}}),
            )
            .await;
            assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
            assert_ne!(
                mac.ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
                    .await["state"],
                "learned"
            );
        }
        assert_eq!(script.asked().len(), 6);
        close(owner).await;
    });
}

#[test]
fn a_staged_replacement_and_withdrawal_block_the_old_decision() {
    host::run(|host| async move {
        let (mac, owner, script, request) = ready_to_choose(&host).await;
        mac.ask(&host, &owner, context::SYNC, scan(true).remove(0))
            .await;
        assert_eq!(offer(&host, &mac, &owner).await["reason"], "incomplete");
        assert_eq!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request.clone())
                .await["state"],
            "notStarted"
        );
        mac.ask(
            &host,
            &owner,
            context::CLEAR,
            json!({"deviceId":"studio-mac"}),
        )
        .await;
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        assert_ne!(
            mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await["state"],
            "learned"
        );
        assert_eq!(script.asked().len(), 6);
        close(owner).await;
    });
}

#[test]
fn a_signed_choice_cannot_move_to_another_private_or_shared_workspace() {
    host::run(|host| async move {
        let (mac, owner, script, request) = ready_to_choose(&host).await;
        let other = super::super::paired_reviews::create_fieldwork(&host).await;
        host.daemon()
            .workspaces()
            .enter(&other, (&mac.1, &mac.0))
            .await
            .unwrap();
        let moved = host.dial(mac.0.clone(), Some(mac.1.clone()), &other).await;
        let result = mac
            .send(&other, &moved, context::ANALYZE_ONCE, request.clone())
            .await;
        let Ok(InvocationUpdate::Succeeded { output, .. }) = result else {
            panic!("moved choice: {result:?}")
        };
        assert_eq!(output.value.unwrap()["reason"], "alreadyAttempted");
        super::super::sharing::add_editor(&host, &other, "Workshop partner").await;
        for (verb, args) in [
            (context::ANALYSIS_OFFER, json!({"version":3})),
            (context::ANALYZE_ONCE, request),
        ] {
            assert!(matches!(
                mac.send(&other, &moved, verb, args).await,
                Err(ActionCallError::UnknownAction)
            ));
        }
        assert_eq!(script.asked().len(), 6);
        close(moved).await;
        close(owner).await;
    });
}

fn notes_and_reminders(id: &str, direct: bool, edited: bool) -> Vec<Value> {
    let mut batch = json!({"deviceId":"studio-mac","deviceName":"Studio","osVersion":"15.4",
        "platform":"macos","enabledSources":["notes","reminders"],"clearDisabled":true,
        "transfer":{"id":id,"count":2,"index":0},"contentHash":"uploading",
        "sections":{"reminders":[{"title":"Collect clay","list":"Studio","priority":0,
            "dueIso":"","notesExcerpt":"","completed":false}]}});
    let start = batch.clone();
    let mut note = json!({"title":"Studio","folder":"Notes","modifiedIso":"2026-01-02T09:00:00Z","excerpt":FIRST});
    if direct {
        note["origin"] = json!("appleNotes");
    }
    if edited {
        note["excerpt"] = json!("The ceramics studio meets at Fir Lodge.");
    }
    batch["transfer"]["index"] = json!(1);
    batch["clearDisabled"] = json!(false);
    batch["sections"] = json!({"notes":[note]});
    batch["contentHash"] = json!(if edited {
        "15b5b9b02710bdc4bc1f5116a1f6d7f77b0f1439b239cf8a42a42d20675785be"
    } else if direct {
        "900e28f9da12479d1c373662f586a7d2be46998541d3b637df75cc322f40987f"
    } else {
        "3d2ecf1b668c041562bac13104616da664c5de4c51cd658a06fbb7d5e4189f57"
    });
    vec![start, batch]
}

async fn no_dispatch(host: &Host, script: &ScriptedProvider) {
    let services = PersonServices::of(host.daemon().workspaces());
    assert!(
        services
            .person_pending_device_distillation(&services.device_person(), Some(host.workspace()))
            .await
            .is_none()
    );
    assert_eq!(script.asked().len(), 6);
}

fn retagged(terminal: bool) {
    host::run(move |host| async move {
        let (mac, owner, script) = setup(&host).await;
        limit(&host, &owner, 50_000_000).await;
        // An exhausted script reports a transport error. Only the other
        // run receives a finished plan from this initial handoff.
        upload(
            &host,
            &mac,
            &owner,
            &script,
            notes_and_reminders("before", false, false),
            terminal.then(|| Reply::text("[").costing(7)),
        )
        .await;
        failed_review(&host).await;
        let original = failed_version(&host, &mac, &owner).await;
        no_dispatch(&host, &script).await;
        let first = offer(&host, &mac, &owner).await;
        let prior = if terminal {
            Some(approval(&first))
        } else {
            assert_eq!(first["state"], "held");
            None
        };
        let spent = balance(&host);
        for part in notes_and_reminders("marked", true, false) {
            mac.ask(&host, &owner, context::SYNC, part).await;
        }
        no_dispatch(&host, &script).await;
        let marked = failed_version(&host, &mac, &owner).await;
        assert_ne!(original, marked);
        if let Some(request) = prior {
            let refused = mac.ask(&host, &owner, context::ANALYZE_ONCE, request).await;
            assert_eq!(refused["state"], "notStarted", "{refused}");
        }
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        close(owner).await;
        restart(&host, &script).await;
        let owner = mac.connect(&host).await;
        assert_eq!(failed_version(&host, &mac, &owner).await, marked);
        assert_eq!(offer(&host, &mac, &owner).await["state"], "held");
        no_dispatch(&host, &script).await;
        assert_eq!(balance(&host), spent);

        // A genuine edit is new input even though the Reminder is unchanged.
        mac.ask(&host, &owner, context::DISTILL, json!({"holdIntro":true}))
            .await;
        upload(
            &host,
            &mac,
            &owner,
            &script,
            notes_and_reminders("edited", true, true),
            Some(malformed()),
        )
        .await;
        failed_review(&host).await;
        assert_eq!(script.asked().len(), 12);
        approval(&offer(&host, &mac, &owner).await);
        close(owner).await;
    });
}

#[test]
fn tagging_notes_does_not_repeat_a_failed_profile() {
    retagged(true);
}

#[test]
fn tagging_notes_does_not_repeat_an_unanswered_profile() {
    retagged(false);
}
