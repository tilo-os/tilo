//! A signed device uploads evidence. Only the provider's replies are synthetic.
use super::{CHAT, Host, SCOUT_ID, asked, host};
use crate::language::host::Member;
use serde_json::{Value, json};
use std::sync::Arc;
use tilo_actions::remote::{
    ActionCallError, RemoteActionTarget, WORKSPACE_AGENT_CREATE, person_device_context as context,
    person_initiative as initiative,
};
use tilo_actions::{ActionAddress, InvocationUpdate, MemberId};
use tilo_person_services::model_answers::protocol::{Content, ModelRequest, Role};
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{Events, ModelProvider, ProviderCall, ProviderFuture};
use tilo_person_services::{PersonServices, person_learned as learned};
use tilo_user_identity::DeviceCapabilities;

const OLD: &str = "The greenhouse tag is LARK-0ea8466d. The pottery kiln label is JUNO-cacba4c0.";
const NEW: &str = "The greenhouse tag is LARK-f7afd474. The pottery kiln label is JUNO-929af92b.";
const CONFLICT: &str = "The greenhouse tag is LARK-0ea8466d. The greenhouse tag is LARK-f7afd474.";
const REMINDER: &str = "The pottery kiln label is JUNO-cacba4c0.";
const FIRST: &str = "Which tag belongs to my greenhouse?";
const SECOND: &str = "Which label belongs to my pottery kiln?";
const SOURCE: &str = "Notes, [src:note-001]";

#[derive(Clone, Copy)]
enum Shape {
    Grouped,
    Split,
    Regroup,
}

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
struct Labels(Arc<ScriptedProvider>, Shape);

fn labels(system: &str) -> String {
    [
        "LARK-0ea8466d",
        "JUNO-cacba4c0",
        "LARK-f7afd474",
        "JUNO-929af92b",
    ]
    .into_iter()
    .filter(|s| system.contains(s))
    .collect::<Vec<_>>()
    .join(" ")
}

fn reply_to(user: &str, system: &str) -> String {
    let prefix = if user.rfind(FIRST) > user.rfind(SECOND) {
        "LARK-"
    } else {
        "JUNO-"
    };
    labels(system)
        .split_whitespace()
        .filter(|s| s.starts_with(prefix))
        .collect::<Vec<_>>()
        .join(" ")
}

impl ModelProvider for Labels {
    fn answer<'a>(&'a self, call: ProviderCall<'a>, events: Events<'a>) -> ProviderFuture<'a> {
        let system = words(call.request, Role::System);
        let user = words(call.request, Role::User);
        let reply = if call.json_object {
            let mut answer = json!({"callsToAction":[], "resolvedLoopIds":[]});
            if user.contains(CONFLICT) && user.contains(REMINDER) {
                // Pick one of two incompatible claims and try to reinstate a
                // stale label from a reminder with a later due date.
                answer["facts"] = json!([
                    {"text":"The greenhouse tag is LARK-0ea8466d.","source":SOURCE},
                    {"text":REMINDER,"source":"Reminders, [src:rem-001]"}
                ]);
            } else if let Some(evidence) = [OLD, NEW].into_iter().find(|line| user.contains(line)) {
                answer["lifeSummary"] = json!(evidence);
                let split = match self.1 {
                    Shape::Grouped => false,
                    Shape::Split => true,
                    Shape::Regroup => evidence == NEW,
                };
                answer["facts"] = if split {
                    json!(
                        evidence
                            .split_inclusive('.')
                            .map(|text| {
                                let mut fact = json!({"text":text.trim(),"source":SOURCE});
                                if matches!(self.1, Shape::Split) {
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
                    )
                } else {
                    json!([{"text":evidence,"source":SOURCE}])
                };
            }
            answer.to_string()
        } else {
            reply_to(&user, &system)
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
    let mut upload = json!({
        "deviceId":"fictionalmac","deviceName":"Fictional Mac","platform":"macos","osVersion":"26.4",
        "enabledSources":["apps","browsing","calendar","contacts","files","mail","messages","notes","profile","reminders"],
        "clearDisabled":text == OLD,
        "sections":{"notes":[{"title":"Studio inventory","folder":"Field notes","excerpt":text,"modifiedIso":at}]}
    });
    if text == OLD {
        upload["sections"]["profile"] = json!({"fullName":"Robin Fiction","timezone":"UTC","locale":"en_US","computerName":"Fictional Mac"});
    } else {
        let base = action(owner, context::target(context::STATUS), json!({})).await;
        upload["baseHash"] = base["devices"][0]["contentHash"].clone();
    }
    if text == CONFLICT {
        upload["sections"]["reminders"] =
            json!([{"title":REMINDER,"dueIso":"2027-01-03T08:30:00Z"}]);
    }
    let status = action(owner, context::target(context::SYNC), upload.clone()).await;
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
    if text != OLD {
        assert_eq!(ready["distillationStage"], "ready");
        assert_eq!(ready["briefingReady"], true);
    }
    if text == NEW {
        // This delta is based on the superseded revision. Neither the
        // edited bytes nor the completed review may be replaced by it.
        upload["sections"]["notes"][0]["excerpt"] = json!(OLD);
        let sync = context::target(context::SYNC);
        let stale = owner.call(&sync.provider, sync.address, &upload).await;
        assert!(
            matches!(&stale, Err(ActionCallError::Refused { reason })
            if reason.contains("Refresh it before sending more changes")),
            "{stale:?}"
        );
    }
    let count = if text == CONFLICT { 0 } else { 2 };
    assert_eq!(ready["devices"][0]["distilledFactsCount"], count);
    action(owner, learned::target(learned::LIST), json!({})).await
}

async fn chat(host: &Host, client: &Member, model: &Labels, question: &str) -> String {
    let n = model.0.asked().len();
    let who = MemberId::agent(SCOUT_ID, host.person());
    action(
        client,
        RemoteActionTarget {
            provider: CHAT.to_owned(),
            address: ActionAddress::new("tl:so.tilo.chat", "write_to"),
        },
        json!({"who":who,"body":question}),
    )
    .await;
    asked(&model.0, n + 1).await;
    let request = &model.0.asked()[n].request;
    assert!(words(request, Role::User).contains(question));
    let seen = labels(&words(request, Role::System));
    let answer = reply_to(question, &seen);
    assert!(!answer.is_empty());
    tilo_test_env::within("the assistant's answer in the Chat record", async {
        while crate::language::chat::chat_stands_with(host, &answer)
            .await
            .unwrap()
            != Some(true)
        {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await;
    seen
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
    edited_note(Shape::Split);
}

#[test]
fn the_same_two_statements_in_one_fact_follow_the_edited_note() {
    edited_note(Shape::Grouped);
}

#[test]
fn splitting_a_grouped_answer_does_not_leave_the_old_fact_in_chat() {
    edited_note(Shape::Regroup);
}

fn edited_note(shape: Shape) {
    host::run(move |host| async move {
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
        let model = Arc::new(Labels(host.scripted_models([]), shape));
        PersonServices::of(host.daemon().workspaces()).answer_models_with(model.clone());
        let before = upload(host, &owner, OLD, "2026-12-22T09:00:00Z").await;
        assert_eq!(before["facts"].as_array().unwrap().len(), 2);
        assert_eq!(model.0.asked().len(), 6);
        assert_eq!(chat(host, &owner, &model, FIRST).await, labels(OLD));
        restart(host, owner, &model).await;
        let owner = connect().await;
        assert_eq!(chat(host, &owner, &model, SECOND).await, labels(OLD));
        let after = upload(host, &owner, NEW, "2026-12-23T12:00:00Z").await;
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
        let calls = model.0.asked();
        assert_eq!(calls.len(), 9);
        let review = &calls[8];
        assert!(review.protected && review.request.tools.is_empty());
        assert_eq!(review.request.max_output_tokens, 3072);
        let input = words(&review.request, Role::User);
        assert!(input.contains(NEW) && !input.contains(OLD));
        let immediate = chat(host, &owner, &model, FIRST).await;
        restart(host, owner, &model).await;
        let owner = connect().await;
        assert_eq!(
            action(&owner, learned::target(learned::LIST), json!({})).await,
            after
        );
        let reopened = chat(host, &owner, &model, SECOND).await;
        assert_eq!((immediate, reopened), (labels(NEW), labels(NEW)));
        assert_ne!(before["revision"], after["revision"]);
        assert_eq!(model.0.asked().len(), 11);
        if matches!(shape, Shape::Grouped) {
            let partial = upload(host, &owner, CONFLICT, "2026-12-24T11:00:00Z").await;
            let facts = partial["facts"].as_array().unwrap();
            assert_eq!(facts.len(), 1);
            assert_eq!(facts[0]["text"], "The pottery kiln label is JUNO-929af92b.");
            restart(host, owner, &model).await;
            let owner = connect().await;
            assert_eq!(chat(host, &owner, &model, SECOND).await, "JUNO-929af92b");
            assert_eq!(model.0.asked().len(), 13);
            owner.endpoint().close().await;
        } else {
            owner.endpoint().close().await;
        }
    });
}
