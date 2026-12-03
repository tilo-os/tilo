//! AI Agent Token & Round-Trip Cost Benchmark for `tilo-mcp`.
//!
//! Measures exact JSON-RPC bytes and estimated LLM tokens (~4 chars/token) for:
//! 1. `tools/list` schema overhead (paid on every LLM turn).
//! 2. Realistic multi-step Personal Assistant tasks via `tilo_ls`, `tilo_read`, `tilo_do`
//!    (single & batched), and `tilo_find`.
//! 3. Side-by-side comparison vs traditional Screenshot + Click Computer Use.
//!
//! Run with:
//!   t run --locked --release -p tilo-mcp --example token_bench

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::cast_precision_loss
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueProvider, CatalogueQuery,
    CatalogueResource, CatalogueRow, InvocationReceipt, InvocationState, InvokeRequest, Pending,
};
use tilo_actions::{
    ActionAddress, ActionContract, ActionDescriptor, ActionOutput, ActionParam, ExecutionLocus,
    InputSpec, InvocationId, InvocationUpdate, OperationKind, ParamType,
};
use tilo_mcp::McpServer;

struct AssistantProvider {
    states: Arc<Mutex<HashMap<InvocationId, InvocationState>>>,
}

impl AssistantProvider {
    fn new() -> Self {
        Self {
            states: Arc::default(),
        }
    }

    fn rows() -> Vec<CatalogueRow> {
        let note_res = CatalogueResource {
            id: "note:grocery".into(),
            kind: "notes.note".into(),
            label: "Grocery List".into(),
            presentation: None,
        };
        let app_res = CatalogueResource {
            id: "notes".into(),
            kind: "notes.notebook".into(),
            label: "Notes".into(),
            presentation: None,
        };
        let action = |res: &CatalogueResource,
                      parent: &str,
                      act: &str,
                      label: &str,
                      params: Vec<ActionParam>,
                      kind: OperationKind| CatalogueRow {
            offered: None,
            provider: "so.tilo.notes".into(),
            app_id: "so.tilo.notes".into(),
            parent_resource: parent.into(),
            resource: res.clone(),
            action: Some(ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address: ActionAddress::new(res.id.clone(), act),
                resource_kind: res.kind.clone(),
                resource_label: res.label.clone(),
                action_label: label.into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: ExecutionLocus::ClientLocal,
                kind,
                contract: ActionContract::default(),
                input: InputSpec::None,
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
                provider: "so.tilo.notes".into(),
                app_id: "so.tilo.notes".into(),
                parent_resource: String::new(),
                resource: app_res.clone(),
                action: None,
                has_children: true,
                visibility: None,
                surface: None,
            },
            action(
                &app_res,
                "",
                "create-note",
                "Create note",
                vec![ActionParam::required("title", ParamType::Text, "Title")],
                OperationKind::Effect,
            ),
            CatalogueRow {
                offered: None,
                provider: "so.tilo.notes".into(),
                app_id: "so.tilo.notes".into(),
                parent_resource: "notes".into(),
                resource: note_res.clone(),
                action: None,
                has_children: false,
                visibility: None,
                surface: None,
            },
            action(
                &note_res,
                "notes",
                "read",
                "Read note",
                vec![],
                OperationKind::View,
            ),
            action(
                &note_res,
                "notes",
                "append-paragraph",
                "Append paragraph",
                vec![ActionParam::required("text", ParamType::Text, "Text")],
                OperationKind::Effect,
            ),
            action(
                &note_res,
                "notes",
                "rename",
                "Rename note",
                vec![ActionParam::required("title", ParamType::Text, "Title")],
                OperationKind::Effect,
            ),
        ]
    }
}

impl ActionProvider for AssistantProvider {
    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let mut rows = Self::rows();
        if let Some(parent) = &query.parent_resource {
            rows.retain(|r| r.parent_resource == *parent);
        } else if let Some(target) = &query.target {
            rows.retain(|r| r.action.as_ref().is_some_and(|a| a.address == *target));
        } else if let Some(act) = &query.action {
            rows.retain(|r| r.action.as_ref().is_some_and(|a| a.address.action == *act));
        } else if let Some(name) = &query.resource_name {
            let n = name.to_lowercase();
            rows.retain(|r| {
                r.action.is_none()
                    && (r.resource.label.to_lowercase() == n || r.resource.id.to_lowercase() == n)
            });
        } else if query.app_id.is_none() && query.provider.is_none() && query.needle.is_empty() {
            rows.retain(|r| r.parent_resource.is_empty());
        }
        Pending::ready(Ok(CataloguePage {
            revision: "notes-1".into(),
            providers: vec![CatalogueProvider {
                provider: "so.tilo.notes".into(),
                app_id: "so.tilo.notes".into(),
                workspace: "ws-bench".into(),
                document_id: String::new(),
                browsable: true,
                live: false,
            }],
            rows,
            exhausted: true,
            ..CataloguePage::default()
        }))
    }

    fn invoke(
        &self,
        _caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let output = match request.target.address.action.as_str() {
            "read" => ActionOutput {
                value: Some(json!({
                    "markdown": "# Grocery List\n- Milk ^b1\n- Eggs ^b2\n- Coffee ^b3\n"
                })),
                ..ActionOutput::default()
            },
            "create-note" => ActionOutput {
                value: Some(json!({"id": "note:weekly", "title": "Weekly Plan"})),
                ..ActionOutput::default()
            },
            "append-paragraph" => ActionOutput {
                value: Some(json!({"block": "b4"})),
                ..ActionOutput::default()
            },
            "rename" => ActionOutput {
                value: Some(json!({"ok": true})),
                ..ActionOutput::default()
            },
            _ => ActionOutput::default(),
        };
        let inv = request.invocation;
        let state = InvocationState::new(
            inv,
            InvocationUpdate::Succeeded {
                invocation: inv,
                output,
            },
        );
        let receipt = state.receipt();
        self.states.lock().unwrap().insert(inv, state);
        Pending::ready(Ok(receipt))
    }

    fn observe(&self, _caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        self.states.lock().unwrap().get(id).cloned()
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}

fn est_tokens(s: &str) -> usize {
    // Standard ~4 chars/token approximation (matches cl100k/Claude BPE within ~5% on JSON/English).
    s.len().div_ceil(4)
}

#[tokio::main]
async fn main() {
    let provider = AssistantProvider::new();
    let server = McpServer::for_agent(provider, "ws-bench".to_owned(), "agent-1", "person-1");

    println!("=== Tilo MCP Token & Round-Trip Benchmark ===");

    // 1. Measure tools/list schema payload
    let list_reply = server
        .handle(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
        .await
        .expect("tools/list");
    let tools = list_reply
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array");
    let tools_json = serde_json::to_string(tools).unwrap();
    let schema_tokens = est_tokens(&tools_json);

    println!(
        "\n[tools/list] {} tools | {} bytes | ~{} tokens (fixed per-turn schema overhead)",
        tools.len(),
        tools_json.len(),
        schema_tokens
    );
    for t in tools {
        let name = t["name"].as_str().unwrap_or("");
        let s = serde_json::to_string(t).unwrap();
        let desc = t["description"].as_str().unwrap_or("");
        println!(
            "  - {:<12}: {:4} bytes (~{:3} tok) | desc={} chars",
            name,
            s.len(),
            est_tokens(&s),
            desc.len()
        );
    }

    // 2. Realistic multi-step Personal Assistant task:
    //    "Check my Grocery List note, add Sourdough Bread, and create a Weekly Plan note."
    let steps: Vec<(&str, Value)> = vec![
        ("tilo_ls", json!({})),
        ("tilo_ls", json!({"path": "notes"})),
        ("tilo_read", json!({"path": "notes/Grocery List"})),
        (
            "tilo_do",
            json!({
                "calls": [
                    {"path": "notes/Grocery List#append-paragraph", "args": {"text": "Sourdough Bread"}},
                    {"path": "notes#create-note", "args": {"title": "Weekly Plan"}}
                ]
            }),
        ),
    ];

    println!("\n[multi-step task: inspect -> read -> batch-edit+create]");
    let mut total_req_bytes = 0usize;
    let mut total_res_bytes = 0usize;
    for (i, (tool_name, args)) in steps.iter().enumerate() {
        let req_str =
            serde_json::to_string(&json!({"name": tool_name, "arguments": args})).unwrap();
        let reply = server
            .handle(json!({
                "jsonrpc": "2.0",
                "id": i + 10,
                "method": "tools/call",
                "params": {"name": tool_name, "arguments": args}
            }))
            .await
            .expect("tool call");
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("");
        total_req_bytes += req_str.len();
        total_res_bytes += text.len();
        println!(
            "  step {}: {:<10} req={:3}B (~{:2} tok) -> res={:3}B (~{:2} tok) | {:?}",
            i + 1,
            tool_name,
            req_str.len(),
            est_tokens(&req_str),
            text.len(),
            est_tokens(text),
            text.lines().next().unwrap_or("")
        );
    }

    let rounds = steps.len();
    let payload_tokens = est_tokens(&"x".repeat(total_req_bytes + total_res_bytes));
    // With prompt caching, schema is paid once; without caching, schema * rounds.
    let tilo_total_cached = schema_tokens + payload_tokens;
    let tilo_total_uncached = schema_tokens * rounds + payload_tokens;

    // Traditional Screenshot+Click Computer Use baseline (1024x768 = ~1,048 vision tokens/screenshot,
    // ~10 steps: screenshot -> click Notes -> screenshot -> click Grocery List -> screenshot ->
    // click bottom -> type -> screenshot -> click New Note -> type -> screenshot).
    let cu_steps = 10usize;
    let cu_vision_tokens_per_step = 1048usize; // Anthropic 1024x768 image token formula: (w*h)/750
    let cu_tool_schema_tokens = 450usize;
    let cu_text_per_step = 40usize;
    let cu_total_cached =
        cu_tool_schema_tokens + cu_steps * (cu_vision_tokens_per_step + cu_text_per_step);

    println!("\n[summary]");
    println!(
        "  Tilo MCP:        {} round-trips | schema=~{} tok | payload=~{} tok | total(cached)=~{} tok | total(uncached)=~{} tok",
        rounds, schema_tokens, payload_tokens, tilo_total_cached, tilo_total_uncached
    );
    println!(
        "  Computer Use:    {} round-trips | schema=~{} tok | vision+actions=~{} tok | total(cached)=~{} tok",
        cu_steps,
        cu_tool_schema_tokens,
        cu_steps * (cu_vision_tokens_per_step + cu_text_per_step),
        cu_total_cached
    );
    println!(
        "  Efficiency gain: {:.1}x fewer tokens (cached) | {:.1}x fewer round-trips",
        cu_total_cached as f64 / tilo_total_cached.max(1) as f64,
        cu_steps as f64 / rounds as f64
    );
}
