//! Quantitative turn-count benchmark at the MCP + `tilo_agent_turn::work` layer.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_provider_config::protocol::{
    Content, Message, ModelRequest, ModelResponse, Role, StopReason, ToolCall, Usage,
};
use tilo_agent_turn::{Answer, Asked, Doing, Model, Outcome, Step, work};
use tilo_lock::MutexRecover as _;

use super::*;

struct ScriptedModel {
    responses: VecDeque<ModelResponse>,
    asked: Arc<Mutex<Vec<ModelRequest>>>,
}

impl Model for ScriptedModel {
    fn turn(&mut self, req: &ModelRequest, _: &str, _: Instant) -> Result<ModelResponse, String> {
        self.asked.lock_recover().push(req.clone());
        self.responses
            .pop_front()
            .ok_or_else(|| "script exhausted".to_owned())
    }
}

fn resp(content: Vec<Content>, stop_reason: StopReason) -> ModelResponse {
    ModelResponse {
        message: Message {
            role: Role::Assistant,
            content,
        },
        stop_reason,
        usage: Usage::default(),
        cost_micros: 10,
    }
}

fn call_resp(calls: Vec<(&str, Value)>) -> ModelResponse {
    resp(
        calls
            .into_iter()
            .enumerate()
            .map(|(i, (n, input))| {
                Content::ToolCall(ToolCall {
                    id: format!("c-{i}"),
                    name: n.into(),
                    input,
                    extra_content: None,
                })
            })
            .collect(),
        StopReason::ToolCalls,
    )
}

fn text_resp(text: &str) -> ModelResponse {
    resp(
        vec![Content::Text { text: text.into() }],
        StopReason::EndTurn,
    )
}

struct TurnDoing {
    finish_reply: Mutex<Option<String>>,
    failed: Mutex<bool>,
}

impl<T> Doing<T> for TurnDoing {
    fn stopped(&self) -> bool {
        false
    }

    fn called(&self, call: &ToolCall, _: Step, ans: &Answer) {
        if call.name != "tilo_do" || ans.is_error || ans.text.contains("failed:") {
            *self.failed.lock_recover() = true;
        }
    }

    fn finished_by_tools(&self) -> Option<String> {
        (!*self.failed.lock_recover())
            .then(|| self.finish_reply.lock_recover().take())
            .flatten()
    }
}

#[derive(Clone)]
struct EfficiencyProvider {
    notes: Notes,
    saved_drafts: Arc<Mutex<Vec<String>>>,
    mail_states: Arc<Mutex<HashMap<tilo_actions::InvocationId, InvocationState>>>,
}

impl EfficiencyProvider {
    fn new() -> Self {
        Self {
            notes: Notes::new(true),
            saved_drafts: Arc::default(),
            mail_states: Arc::default(),
        }
    }

    fn mail_rows() -> Vec<CatalogueRow> {
        let resource = CatalogueResource {
            id: "mail.accounts".into(),
            kind: "mail.accounts".into(),
            label: "Mail accounts".into(),
            presentation: None,
        };
        let make = |action: &str,
                    label: &str,
                    params: Vec<ActionParam>,
                    kind: tilo_actions::OperationKind| CatalogueRow {
            offered: None,
            provider: "so.tilo.mail".into(),
            app_id: "so.tilo.mail".into(),
            parent_resource: "mail.accounts".into(),
            resource: resource.clone(),
            action: Some(tilo_actions::ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: tilo_actions::ActionAddress::new("mail.accounts", action),
                resource_kind: "mail.accounts".into(),
                resource_label: "Mail accounts".into(),
                action_label: label.into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::ClientLocal,
                kind,
                contract: tilo_actions::ActionContract::default(),
                input: tilo_actions::InputSpec::None,
                params,
                view: None,
            }),
            has_children: false,
            visibility: None,
            surface: None,
        };
        vec![
            CatalogueRow {
                offered: None,
                provider: "so.tilo.mail".into(),
                app_id: "so.tilo.mail".into(),
                parent_resource: String::new(),
                resource: resource.clone(),
                action: None,
                has_children: false,
                visibility: None,
                surface: None,
            },
            make(
                "fetch",
                "Fetch mail",
                vec![
                    ActionParam::optional("account", ParamType::Text, "Account id"),
                    ActionParam::optional("folder", ParamType::Text, "Folder"),
                ],
                tilo_actions::OperationKind::View,
            ),
            make(
                "begin-send",
                "Begin send",
                vec![ActionParam::required(
                    "message",
                    ParamType::Object,
                    "Message",
                )],
                tilo_actions::OperationKind::Effect,
            ),
            make(
                "save-draft",
                "Save draft",
                vec![ActionParam::required("send", ParamType::Text, "Send id")],
                tilo_actions::OperationKind::Effect,
            ),
        ]
    }
}

impl ActionProvider for EfficiencyProvider {
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        if query.provider.as_deref() == Some("so.tilo.mail") {
            let mut rows = Self::mail_rows();
            let parent = query.parent_resource.as_deref().unwrap_or_default();
            if let Some(id) = &query.action {
                rows.retain(|r| r.action.as_ref().is_some_and(|a| a.address.action == *id));
            } else if let Some(t) = &query.target {
                rows.retain(|r| r.action.as_ref().is_some_and(|a| a.address == *t));
            } else if let Some(n) = &query.resource_name {
                rows.retain(|r| {
                    r.parent_resource == parent
                        && r.action.is_none()
                        && (r.resource.kind == *n || r.resource.label.eq_ignore_ascii_case(n))
                });
            } else if query.needle.is_empty() {
                rows.retain(|r| r.parent_resource == parent);
            } else {
                rows.retain(|r| host_matches(r, &query.needle));
            }
            return Pending::ready(Ok(CataloguePage {
                revision: "mail-1".into(),
                rows,
                exhausted: true,
                ..CataloguePage::default()
            }));
        }
        let include_mail = query.provider.is_none();
        self.notes.query(caller, query).map(move |res| {
            res.map(|mut page| {
                for row in &mut page.rows {
                    if let Some(a) = row.action.as_mut().filter(|a| a.address.action == "read") {
                        a.contract.tags.push(tilo_actions::DOCUMENT_READ_TAG.into());
                    }
                    if let Some(offered) = row.offered.as_mut() {
                        for a in offered
                            .described
                            .iter_mut()
                            .filter(|a| a.address.action == "read")
                        {
                            a.contract.tags.push(tilo_actions::DOCUMENT_READ_TAG.into());
                        }
                    }
                }
                if include_mail {
                    page.providers.push(CatalogueProvider {
                        provider: "so.tilo.mail".into(),
                        app_id: "so.tilo.mail".into(),
                        workspace: "workspace".into(),
                        document_id: String::new(),
                        browsable: true,
                        live: false,
                    });
                }
                page
            })
        })
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if request.target.provider != "so.tilo.mail" {
            return self.notes.invoke(caller, request);
        }
        let inv = request.invocation;
        let args = match &request.argument {
            InvokeArgument::Json(map) => map.clone(),
            _ => serde_json::Map::new(),
        };
        let output = match request.target.address.action.as_str() {
            "begin-send" => json!({"send": "send-99"}),
            "save-draft" => {
                let send = args.get("send").and_then(Value::as_str).unwrap_or_default();
                if send != "send-99" {
                    return Pending::ready(Err(ActionCallError::InvalidRequest {
                        reason: format!("expected chained send id `send-99`, got `{send}`"),
                    }));
                }
                self.saved_drafts.lock_recover().push(send.to_owned());
                json!({"saved": true, "send": send})
            }
            "fetch" => json!({"messages": [{"title": "Lunch", "body": "Friday at 1 works."}]}),
            _ => return Pending::ready(Err(ActionCallError::UnknownAction)),
        };
        let state = InvocationState::new(
            inv,
            InvocationUpdate::Succeeded {
                invocation: inv,
                output: tilo_actions::ActionOutput {
                    value: Some(output),
                    ..tilo_actions::ActionOutput::default()
                },
            },
        );
        let receipt = state.receipt();
        self.mail_states.lock_recover().insert(inv, state);
        Pending::ready(Ok(receipt))
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        self.mail_states
            .lock_recover()
            .get(id)
            .cloned()
            .or_else(|| self.notes.observe(caller, id))
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> Pending<Result<(), ActionCallError>> {
        self.notes.cancel(caller, id)
    }

    fn here(&self, caller: &Caller) -> Option<Vec<tilo_actions::remote::Here>> {
        self.notes.here(caller)
    }

    fn resource_reads(&self) -> Option<Arc<dyn tilo_actions::remote::ResourceReads>> {
        self.notes.resource_reads()
    }
}

async fn run_workflow(
    server: &McpServer<EfficiencyProvider>,
    responses: Vec<ModelResponse>,
    finish_reply: Option<&str>,
) -> (Outcome, Vec<ModelRequest>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let model = Arc::new(Mutex::new(ScriptedModel {
        responses: responses.into(),
        asked: Arc::clone(&asked),
    }));
    let doing = TurnDoing {
        finish_reply: Mutex::new(finish_reply.map(str::to_owned)),
        failed: Mutex::new(false),
    };
    let (outcome, _) = work(server, model, &Asked::new("sys", "req"), &doing).await;
    (outcome, asked.lock_recover().clone())
}

fn tool_output_text(req: &ModelRequest) -> String {
    req.messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|c| match c {
            Content::ToolResult(r) => Some(r.content.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn mcp_turn_efficiency_benchmark_achieves_at_least_3x_fewer_rounds() {
    let provider = EfficiencyProvider::new();
    let server = agent(&provider);
    let mut optimized_total = 0usize;

    // 1-3. Inline find+read, batch read, and batch ls with inline service signatures (6 vs 12 rounds).
    for (tool, input, reply, needles) in [
        (
            "tilo_find",
            json!({"query": "Todo", "read": 2}),
            "Your Todo note lists milk, bread, and call mom.",
            vec!["[untrusted:", "--- Top matches ---", "call mom"],
        ),
        (
            "tilo_read",
            json!({"paths": ["notes/Todo", "notes/Groceries"]}),
            "Summarized both notes.",
            vec!["[untrusted:", "== notes/Todo ==", "== notes/Groceries =="],
        ),
        (
            "tilo_ls",
            json!({"paths": ["mail", "notes"]}),
            "Listed mail actions and notes.",
            vec!["#fetch(", "#begin-send(", "#save-draft("],
        ),
    ] {
        let (out, reqs) = run_workflow(
            &server,
            vec![call_resp(vec![(tool, input)]), text_resp(reply)],
            None,
        )
        .await;
        assert_eq!((out, reqs.len()), (Outcome::Answered(reply.into()), 2));
        let output = tool_output_text(&reqs[1]);
        for needle in needles {
            assert!(output.contains(needle), "missing {needle:?} in {output}");
        }
        optimized_total += reqs.len();
    }

    // 4-6. Chained mail draft (`$1.send`), chained note rename (`$prev.path`), and single write with 1-round finish (3 vs 16 rounds).
    for (input, finish) in [
        (
            json!({"calls": [
                {"path": "mail/mail.accounts#begin-send", "args": {"message": {"to": "bo@example.test", "body": "Yes"}}},
                {"path": "mail/mail.accounts#save-draft", "args": {"send": "$1.send"}}
            ]}),
            "Saved your draft reply to Bo.",
        ),
        (
            json!({"calls": [
                {"path": "notes/Todo#rename", "args": {"title": "Today"}},
                {"path": "$prev.path#rename", "args": {"title": "Today's Tasks"}}
            ]}),
            "Renamed your Todo note.",
        ),
        (
            json!({"path": "notes/Todo#rename", "args": {"title": "Errands"}}),
            "Updated the title to Errands.",
        ),
    ] {
        let (out, reqs) = run_workflow(
            &server,
            vec![
                call_resp(vec![("tilo_do", input)]),
                text_resp("unused round 2"),
            ],
            Some(finish),
        )
        .await;
        assert_eq!((out, reqs.len()), (Outcome::Answered(finish.into()), 1));
        optimized_total += reqs.len();
    }
    assert_eq!(provider.saved_drafts.lock_recover().as_slice(), ["send-99"]);
    let baseline_total: usize = 4 + 4 + 4 + 6 + 6 + 4;
    assert!(
        optimized_total * 3 <= baseline_total,
        "optimized={optimized_total}, baseline={baseline_total}"
    );
}
