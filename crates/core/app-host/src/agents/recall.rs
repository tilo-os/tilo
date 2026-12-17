//! Recall reads only Chat's projection of the exact conversation that triggered this turn.

use super::{CHAT, RECALLED, Recalled, triggered};
use serde_json::Value;
use std::sync::Arc;
use tilo_member_types::MemberId;

fn fields(row: &Value) -> &Value {
    row.get("fields").unwrap_or(row)
}

fn messages(read: &Value) -> Option<&[Value]> {
    let page = fields(read).get("messages")?;
    page.get("items")
        .unwrap_or(page)
        .as_array()
        .map(Vec::as_slice)
}

fn is_ask(row: &Value, asked: &str) -> bool {
    row.as_str()
        .into_iter()
        .chain(
            ["$id", "id"]
                .iter()
                .filter_map(|key| row.get(key).and_then(Value::as_str)),
        )
        .any(|id| id == asked || id.strip_prefix("tl:so.tilo.chat:") == Some(asked))
}

fn by_agent(who: &Value, agent: &MemberId) -> bool {
    if let Some(actor) = who.get("actor") {
        return triggered::participant(actor).as_ref() == Some(agent);
    }
    agent.agent_id().is_some_and(|id| {
        who.get("agent").and_then(Value::as_str) == Some(id) || who.as_str() == Some(id)
    })
}

fn line(row: &Value, agent: &MemberId) -> Option<Recalled> {
    let mut words = Vec::new();
    triggered::collect_text(fields(row).get("body")?, &mut words);
    let text = words.join("\n").trim().to_owned();
    if text.is_empty() {
        return None;
    }
    let who = row.pointer("/created/who").unwrap_or(&Value::Null);
    let by = who
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| who.as_str())
        .unwrap_or("Someone")
        .to_owned();
    Some(Recalled {
        by_agent: by_agent(who, agent),
        by,
        text,
    })
}

pub(super) fn recalled(read: &Value, asked: &str, agent: &MemberId) -> Vec<Recalled> {
    let rows = messages(read).unwrap_or_default();
    let Some(before) = rows.iter().position(|row| is_ask(row, asked)) else {
        return Vec::new();
    };
    let mut out = summary(read);
    out.extend(
        rows.iter()
            .take(before)
            .skip(before.saturating_sub(RECALLED))
            .filter_map(|row| line(row, agent)),
    );
    out
}

fn summary(read: &Value) -> Vec<Recalled> {
    let mut out = Vec::new();
    if let Some(summary) = fields(read)
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push(Recalled {
            by_agent: false,
            by: "What came before, in short".to_owned(),
            text: summary.to_owned(),
        });
    }
    out
}

/// Find the latest non-view reply message written by `agent` in response to `asked` so retries
/// update that single message in place instead of posting duplicates.
pub(super) fn existing_reply(read: &Value, asked: &str, agent: &MemberId) -> Option<String> {
    let messages = messages(read)?;
    messages.iter().rev().find_map(|message| {
        let sent_view = fields(message)
            .get("sent_view")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !sent_view.trim().is_empty() {
            return None;
        }
        let reply_to = fields(message).get("reply_to")?;
        if !is_ask(reply_to, asked) {
            return None;
        }
        let who = message.pointer("/created/who")?;
        if !by_agent(who, agent) {
            return None;
        }
        let id = ["$id", "id"]
            .iter()
            .find_map(|key| message.get(*key).and_then(Value::as_str))?;
        if id.starts_with("tl:") {
            Some(id.to_owned())
        } else {
            Some(triggered::published(CHAT, id))
        }
    })
}

/// The record index doesn't include the child messages. Ask Chat for the same
/// bounded page its other readers see, under the turn's existing delegation.
/// Only keep words before the triggering message. A refused or incomplete
/// read cannot become history, even if an earlier page was visible.
pub(super) async fn direct(
    provider: Arc<dyn super::ActionProvider + Send + Sync>,
    caller: &super::Caller,
    workspace: &str,
    place: &tilo_workspace_service::work::Where,
    agent: &MemberId,
) -> Option<(Vec<Recalled>, Option<String>)> {
    let resource = triggered::published(CHAT, &place.record);
    let route = super::DocumentRoute {
        app_id: CHAT.to_owned(),
        cluster_id: workspace.to_owned(),
        document: String::new(),
    };
    let mut after: Option<String> = None;
    let mut anchored = None;
    let mut reply = None;
    let mut prior = std::collections::VecDeque::with_capacity(RECALLED);
    loop {
        let mut args = serde_json::Map::from_iter([
            ("field".into(), Value::from("messages")),
            ("limit".into(), Value::from(RECALLED)),
        ]);
        if let Some(cursor) = &after {
            args.insert("after".into(), Value::String(cursor.clone()));
        }
        let Ok(answer) = super::invoke_at(
            Arc::clone(&provider),
            caller,
            super::target_named(&route, &resource, "read"),
            super::InvokeArgument::Json(args),
        )
        .await
        else {
            tracing::warn!("Chat did not grant a complete history page to this turn");
            return None;
        };
        let value = answer.get("value")?;
        let decoded;
        let read = if let Some(text) = value.as_str() {
            let Ok(page) = serde_json::from_str::<Value>(text) else {
                tracing::warn!("Chat returned an unreadable message page");
                return None;
            };
            decoded = page;
            &decoded
        } else {
            value
        };
        if read.get("item")?.as_str()? != resource {
            return None;
        }
        let rows = messages(read)?;
        if anchored.is_none() {
            for row in rows {
                if is_ask(row, &place.item) {
                    let mut history = summary(read);
                    history.extend(std::mem::take(&mut prior).into_iter().flatten());
                    anchored = Some(history);
                    break;
                }
                if prior.len() == RECALLED {
                    prior.pop_front();
                }
                prior.push_back(line(row, agent));
            }
        }
        // A retry's answer can be on a later page. No later words enter the prompt.
        if anchored.is_some() {
            reply = existing_reply(read, &place.item, agent).or(reply);
        }
        let next = fields(read).pointer("/messages/next");
        let Some(cursor) = next.filter(|value| !value.is_null()) else {
            return Some((anchored?, reply));
        };
        let next = cursor.as_str()?;
        if rows.last()?.get("item")?.as_str()? != next || after.as_deref() == Some(next) {
            return None;
        }
        after = Some(next.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_anchored_conversation_supplies_prior_words() {
        let agent = MemberId::agent("scout", hex::encode([7; 32]));
        let other = MemberId::agent("scout", hex::encode([8; 32]));
        let projected = json!({"fields": {"messages": {"items": [
            {"id": "first", "fields": {"body": {"text": "Copper river"}, "files": [{"text":"private"}]}},
            {"id": "answer", "created": {"who": {"actor": {"member": agent}}}, "fields": {"body": "Noted"}},
            {"id": "other", "created": {"who": {"actor": {"member": other}}}, "fields": {"body": "Hello"}},
            {"id": "ask", "fields": {"body": "What colour?"}},
            {"id": "later", "fields": {"body": "Later"}}
        ]}}, "unrelated": {"messages": [{"body":"outside"}]}});
        let history = recalled(&projected, "ask", &agent);
        let shown = history
            .iter()
            .map(|line| (line.text.as_str(), line.by_agent))
            .collect::<Vec<_>>();
        assert_eq!(
            shown,
            [("Copper river", false), ("Noted", true), ("Hello", false)]
        );
        assert!(recalled(&projected, "absent", &agent).is_empty());
        assert!(recalled(&json!({"nested":projected}), "ask", &agent).is_empty());
        let flat = json!({"messages":[
            {"$id":"first","body":"Copper river"},
            {"$id":"answer","created":{"who":{"agent":"scout"}},"body":"Noted"},
            {"$id":"tl:so.tilo.chat:ask","body":"What colour?"}
        ]});
        let old = recalled(&flat, "ask", &agent);
        assert_eq!(
            old.iter()
                .map(|line| (line.text.as_str(), line.by_agent))
                .collect::<Vec<_>>(),
            &shown[..2]
        );
    }

    fn direct_question() -> tilo_workspace_service::work::Where {
        tilo_workspace_service::work::Where {
            app: CHAT.into(),
            kind: tilo_workspace_service::agent_shortcuts::MESSAGE.into(),
            item: "root/ask".into(),
            record: "root/direct".into(),
            change: "change".into(),
            assignment_generation: None,
        }
    }

    #[derive(Clone, Copy)]
    enum SecondPage {
        Complete,
        Refused,
        OtherConversation,
        ExistingReply,
    }

    fn first_page(retry: bool) -> serde_json::Value {
        let rows = (0..RECALLED)
            .map(|i| {
                json!({
                    "id": if retry && i == 39 { "root/ask".to_owned() } else { format!("root/{i}") },
                    "item": format!("tl:so.tilo.chat:root/{i}"),
                    "fields": {"body": format!("line {i}")}
                })
            })
            .collect::<Vec<_>>();
        json!({"items": rows, "next": "tl:so.tilo.chat:root/39"})
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_read_is_scoped_bounded_and_discards_partial_history_on_refusal() {
        use super::super::{EngineActions, FixedKeys, WorkspaceActionProvider};
        use tilo_actions::remote::{
            ActionCallError, Caller, InvocationReceipt, Pending, ReceiptStatus, TestProvider,
        };
        let workspace = tilo_server_protocol::WorkspaceId::from_u128(61);
        let caller = Caller::delegated_agent("scout", [7; 32], [3; 32])
            .on_roster(1, [7; 32])
            .in_workspace(workspace.to_string());
        let agent = MemberId::agent("scout", hex::encode([7; 32]));
        let place = direct_question();
        for second in [
            SecondPage::Complete,
            SecondPage::Refused,
            SecondPage::OtherConversation,
            SecondPage::ExistingReply,
        ] {
            let retry = matches!(second, SecondPage::ExistingReply);
            let responder = TestProvider::new().answering(move |who, request| {
                assert_eq!(who.acting().agent_id(), Some("scout"));
                assert_eq!(request.target.provider, CHAT);
                assert_eq!(
                    request.target.address.resource,
                    "tl:so.tilo.chat:root/direct"
                );
                assert_eq!(request.target.address.action, "read");
                let args = request.argument.object_or_empty();
                assert_eq!(args.get("field"), Some(&json!("messages")));
                assert_eq!(args.get("limit"), Some(&json!(RECALLED)));
                let page = if let Some(after) = args.get("after") {
                    assert_eq!(after, "tl:so.tilo.chat:root/39");
                    if matches!(second, SecondPage::Refused) {
                        return Pending::ready(Err(ActionCallError::Refused {
                            reason: "read withdrawn".into(),
                        }));
                    }
                    if retry {
                        json!({"items": [
                            {"id": "root/reply", "created":{"who":{"agent":"scout"}},
                             "fields":{"reply_to":"root/ask","body":"existing reply"}}
                        ]})
                    } else {
                        json!({"items": [
                            {"id": "root/40", "fields": {"body": "last"}},
                            {"id": "root/ask", "fields": {"body": "question"}},
                            {"id": "root/later", "fields": {"body": "future"}}
                        ]})
                    }
                } else {
                    first_page(retry)
                };
                let item = if args.contains_key("after")
                    && matches!(second, SecondPage::OtherConversation)
                {
                    "tl:so.tilo.chat:root/other"
                } else {
                    "tl:so.tilo.chat:root/direct"
                };
                let output = tilo_actions::ActionOutput {
                    value: Some(json!({
                        "item": item,
                        "fields": {"messages": page}
                    })),
                    resources: Vec::new(),
                };
                Pending::ready(Ok(InvocationReceipt {
                    invocation: request.invocation,
                    status: ReceiptStatus::Completed { output },
                }))
            });
            let calls = Arc::new(responder);
            let provider = WorkspaceActionProvider::new(
                EngineActions::new(calls.clone(), Arc::new(FixedKeys)),
                workspace,
            );
            let got = direct(
                Arc::new(provider),
                &caller,
                &workspace.to_string(),
                &place,
                &agent,
            )
            .await;
            assert_eq!(calls.asked().len(), 2);
            if matches!(second, SecondPage::Refused | SecondPage::OtherConversation) {
                assert!(got.is_none());
            } else {
                let (lines, reply) = got.expect("readable history");
                if retry {
                    assert_eq!(reply.as_deref(), Some("tl:so.tilo.chat:root/reply"));
                    assert_eq!(lines.len(), 39);
                    continue;
                }
                assert!(reply.is_none());
                assert_eq!(lines.len(), RECALLED);
                assert_eq!(lines.first().map(|l| l.text.as_str()), Some("line 1"));
                assert_eq!(lines.last().map(|l| l.text.as_str()), Some("last"));
            }
        }
    }
}
