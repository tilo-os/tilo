//! A signed device uploads evidence. Only the provider's replies are synthetic.
use super::{CHAT, Host, SCOUT_ID, asked, host};
use crate::language::host::Member;
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_actions::remote::{
    RemoteActionTarget, WORKSPACE_AGENT_CREATE, person_device_context as context,
    person_initiative as initiative,
};
use tilo_actions::{ActionAddress, InvocationUpdate, MemberId};
use tilo_person_services::model_answers::protocol::{Content, ModelRequest, Role};
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Events, ModelProvider, ProviderCall, ProviderFuture};
use tilo_person_services::{PersonServices, person_learned as learned};
use tilo_user_identity::DeviceCapabilities;

const OLD: &str = "The studio label is Mallow. The archive label is Sundial.";
const NEW: &str = "The studio label is Bracken. The archive label is Topaz.";
const ASK: &str = "What are my current studio and archive labels?";

fn words(request: &ModelRequest, role: Role) -> String {
    request
        .messages
        .iter()
        .filter(|m| m.role == role)
        .flat_map(|m| &m.content)
        .filter_map(|part| match part {
            Content::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Answer only from this request. In particular, Chat cannot use earlier
/// exchanges or the analysis responses as a substitute for its system context.
struct Labels(Arc<ScriptedProvider>);

fn labels(system: &str) -> String {
    ["Mallow", "Sundial", "Bracken", "Topaz"]
        .into_iter()
        .filter(|s| system.contains(s))
        .collect::<Vec<_>>()
        .join(" ")
}

impl ModelProvider for Labels {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let system = words(call.request, Role::System);
        let user = words(call.request, Role::User);
        let reply = if call.json_object {
            let wants = system.contains("\"facts\"") || user.contains("\"facts\"");
            let mut answer = json!({"callsToAction":[]});
            if wants && let Some(evidence) = [OLD, NEW].into_iter().find(|line| user.contains(line))
            {
                answer["facts"] = json!(
                    evidence
                        .split_inclusive('.')
                        .map(|text| {
                            let mut fact = json!({"text":text.trim(),"source":"[src:note-001]"});
                            if evidence == NEW {
                                fact["value"] = json!(
                                    text.trim_end_matches('.')
                                        .split_whitespace()
                                        .last()
                                        .unwrap()
                                );
                            }
                            fact
                        })
                        .collect::<Vec<_>>()
                );
            }
            answer.to_string()
        } else {
            labels(&system)
        };
        self.0.then(Reply::text(&reply));
        self.0.answer(call, events)
    }
}

async fn action(client: &Member, target: RemoteActionTarget, args: Value) -> Value {
    let result = client
        .call(&target.provider, target.address.clone(), &args)
        .await;
    let Ok(InvocationUpdate::Succeeded { output, .. }) = result else {
        panic!("{} failed: {result:?}", target.address.action);
    };
    output.value.unwrap_or_default()
}

async fn upload(host: &Host, owner: &Member, text: &str, at: &str) -> Value {
    let upload = json!({
        "deviceId": "studio", "deviceName": "Studio", "platform": "macOS",
        "enabledSources": ["notes"],
        "sections": {"notes": [{
            "title": "Labels", "folder": "Studio", "modifiedIso": at, "excerpt": text
        }]}
    });
    let status = action(owner, context::target(context::SYNC), upload).await;
    let mut changes = PersonServices::of(host.daemon().workspaces()).device_context_changes();
    let ready = tilo_test_env::within("review completion", async {
        loop {
            let current = action(owner, context::target(context::STATUS), json!({})).await;
            assert_ne!(current["distillationStage"], "failed");
            if current["distillationPending"] == false
                && matches!(
                    current["distillationStage"].as_str(),
                    Some("ready" | "briefing")
                )
            {
                break current;
            }
            changes.changed().await.unwrap();
        }
    })
    .await;
    assert_eq!(
        ready["devices"][0]["distilledHash"],
        status["devices"][0]["contentHash"]
    );
    let read = action(
        owner,
        context::target(context::READ),
        json!({"section":"notes"}),
    )
    .await;
    assert_eq!(read["devices"][0]["sections"]["notes"][0]["excerpt"], text);
    if text == NEW {
        assert_eq!(ready["distillationStage"], "ready");
        assert_eq!(ready["briefingReady"], true);
    }
    assert_eq!(ready["devices"][0]["distilledFactsCount"], 2);
    action(owner, learned::target(learned::LIST), json!({})).await
}

async fn chat(host: &Host, client: &Member, model: &Labels, expected: &str) {
    let n = model.0.asked().len();
    let who = MemberId::agent(SCOUT_ID, host.person());
    action(
        client,
        RemoteActionTarget {
            provider: CHAT.to_owned(),
            address: ActionAddress::new("tl:so.tilo.chat", "write_to"),
        },
        json!({"who":who,"body":ASK}),
    )
    .await;
    asked(&model.0, n + 1).await;
    let request = &model.0.asked()[n].request;
    assert!(words(request, Role::User).contains(ASK));
    assert_eq!(labels(&words(request, Role::System)), expected);
    assert!(crate::language::chat::chat_holds_soon(host, expected).await);
}

async fn restart(host: &Host, owner: Member, model: &Arc<Labels>) {
    owner.endpoint().close().await;
    drop(owner);
    host.daemon().workspaces().stop();
    host.restart().await;
    PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
}

#[test]
fn an_edited_note_updates_private_chat_after_a_single_review() {
    host::run(|host| async move {
        let host = host.as_ref();
        let (key, cert) = host.certify("Studio", DeviceCapabilities::member());
        host.daemon()
            .workspaces()
            .enter(host.workspace(), (&cert, &key))
            .await
            .unwrap();
        let connect = || host.dial(key.clone(), Some(cert.clone()), host.workspace());
        let owner = connect().await;
        action(
            &owner,
            RemoteActionTarget::workspace_governance(host.workspace(), WORKSPACE_AGENT_CREATE),
            json!({"name":"Scout","id":"scout"}),
        )
        .await;
        let prefs = action(
            &owner,
            initiative::target(initiative::PROPOSALS, initiative::LIST),
            json!({}),
        )
        .await;
        assert_eq!(prefs["contextSuggestions"], false);
        let held = action(
            &owner,
            context::target(context::DISTILL),
            json!({"holdIntro":true}),
        )
        .await;
        assert_eq!(held["introHeld"], true);
        let model = Arc::new(Labels(host.scripted_models([])));
        PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
        let before = upload(host, &owner, OLD, "2026-01-03T08:00:00Z").await;
        assert_eq!(before["facts"].as_array().unwrap().len(), 2);
        assert_eq!(model.0.asked().len(), 6);
        restart(host, owner, &model).await;
        let owner = connect().await;
        chat(host, &owner, &model, "Mallow Sundial").await;
        let after = upload(host, &owner, NEW, "2026-02-04T08:00:00Z").await;
        let calls = model.0.asked();
        assert_eq!(calls.len(), 8);
        let review = &calls[7];
        assert!(review.protected && review.request.tools.is_empty());
        assert_eq!(review.request.max_output_tokens, 3072);
        let input = words(&review.request, Role::User);
        assert!(input.contains(NEW) && !input.contains(OLD));
        assert_ne!(before["revision"], after["revision"]);
        assert_eq!(after["facts"].as_array().unwrap().len(), 2);
        for fact in after["facts"].as_array().unwrap() {
            assert_eq!(fact["by"], SCOUT_ID);
            assert!(
                before["facts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|old| old["id"] == fact["id"])
            );
        }
        chat(host, &owner, &model, "Bracken Topaz").await;
        restart(host, owner, &model).await;
        let owner = connect().await;
        assert_eq!(
            action(&owner, learned::target(learned::LIST), json!({})).await,
            after
        );
        chat(host, &owner, &model, "Bracken Topaz").await;
        assert_eq!(model.0.asked().len(), 10);
        owner.endpoint().close().await;
    });
}
