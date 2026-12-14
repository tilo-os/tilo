//! AI Agent Token & Round-Trip Cost Benchmark for `tilo-mcp`.
//!
//! Measures exact JSON-RPC bytes and estimated LLM tokens (~4 chars/token) for:
//! 1. `tools/list` schema overhead (paid on every LLM turn).
//! 2. Realistic multi-step Personal Assistant tasks via `tilo_ls`, `tilo_read`, `tilo_do`
//!    (single & batched), and `tilo_find`.
//! 3. Side-by-side comparison vs traditional Screenshot + Click Computer Use.
//!
//! Run with `t run --locked --release -p tilo-mcp --example token_bench`.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::cast_precision_loss,
    reason = "The benchmark fails on invalid fixtures and prints approximate ratios to stdout"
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

    fn resource(id: &str, kind: &str, label: &str) -> CatalogueResource {
        CatalogueResource {
            id: id.into(),
            kind: kind.into(),
            label: label.into(),
            presentation: None,
        }
    }

    fn rows() -> Vec<CatalogueRow> {
        let note_res = Self::resource("note:grocery", "notes.note", "Grocery List");
        let app_res = Self::resource("notes", "notes.notebook", "Notes");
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

fn est_tokens(bytes: usize) -> usize {
    bytes.div_ceil(4)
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
    let schema_tokens = est_tokens(tools_json.len());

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
            est_tokens(s.len()),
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
    let mut payload_bytes = 0usize;
    for (i, (tool_name, args)) in steps.iter().enumerate() {
        let params = json!({"name": tool_name, "arguments": args});
        let request_bytes = serde_json::to_vec(&params).unwrap().len();
        let reply = server
            .handle(json!({
                "jsonrpc": "2.0",
                "id": i.checked_add(10).expect("request ID overflow"),
                "method": "tools/call",
                "params": params
            }))
            .await
            .expect("tool call");
        let text = reply
            .pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("");
        payload_bytes = payload_bytes
            .checked_add(request_bytes)
            .and_then(|bytes| bytes.checked_add(text.len()))
            .expect("payload size overflow");
        println!(
            "  step {}: {:<10} req={:3}B (~{:2} tok) -> res={:3}B (~{:2} tok) | {:?}",
            i.checked_add(1).expect("step number overflow"),
            tool_name,
            request_bytes,
            est_tokens(request_bytes),
            text.len(),
            est_tokens(text.len()),
            text.lines().next().unwrap_or("")
        );
    }

    summary(steps.len(), schema_tokens, est_tokens(payload_bytes));
}

fn summary(rounds: usize, schema_tokens: usize, payload_tokens: usize) {
    // Traditional Screenshot+Click Computer Use baseline (1024x768 = ~1,048 vision tokens/screenshot,
    // ~10 steps: screenshot -> click Notes -> screenshot -> click Grocery List -> screenshot ->
    // click bottom -> type -> screenshot -> click New Note -> type -> screenshot).
    const CU_STEPS: usize = 10;
    const CU_VISION_TOKENS_PER_STEP: usize = 1048;
    const CU_SCHEMA: usize = 450;
    const CU_TEXT_PER_STEP: usize = 40;
    const CU_PAYLOAD: usize = CU_STEPS * (CU_VISION_TOKENS_PER_STEP + CU_TEXT_PER_STEP);
    const CU_TOTAL: usize = CU_SCHEMA + CU_PAYLOAD;

    let total = |schema_copies| {
        schema_tokens
            .checked_mul(schema_copies)
            .and_then(|tokens| tokens.checked_add(payload_tokens))
            .expect("token count overflow")
    };
    let tilo_total_cached = total(1);
    let tilo_total_uncached = total(rounds);

    println!("\n[summary]");
    println!(
        "  Tilo MCP:        {rounds} round-trips | schema=~{schema_tokens} tok | payload=~{payload_tokens} tok | total(cached)=~{tilo_total_cached} tok | total(uncached)=~{tilo_total_uncached} tok"
    );
    println!(
        "  Computer Use:    {CU_STEPS} round-trips | schema=~{CU_SCHEMA} tok | vision+actions=~{CU_PAYLOAD} tok | total(cached)=~{CU_TOTAL} tok"
    );
    println!(
        "  Efficiency gain: {:.1}x fewer tokens (cached) | {:.1}x fewer round-trips",
        CU_TOTAL as f64 / tilo_total_cached.max(1) as f64,
        CU_STEPS as f64 / rounds as f64
    );
}
