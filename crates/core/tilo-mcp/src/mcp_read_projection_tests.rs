//! One MCP session reading the same Tasks record as text and as typed data.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use tilo_actions::remote::TestProvider;
use tilo_workspace_records::search::{Found, is_search};

const TASKS: &str = "so.tilo.tasks";
const ROOT: &str = "tl:so.tilo.tasks:root-tasks";
const KIND: &str = "tl.so.tilo.tasks.Tasks";
const PATH: &str = "tasks/Tasks";

fn completed(value: Value) -> ReceiptStatus {
    ReceiptStatus::Completed {
        output: tilo_actions::ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        },
    }
}

fn tasks(
    read: impl Fn(&InvokeRequest) -> ReceiptStatus + Send + Sync + 'static,
) -> McpServer<Arc<TestProvider>> {
    let mut contract = tilo_actions::ActionContract::view();
    contract.tags.push(tilo_actions::DOCUMENT_READ_TAG.into());
    let row = CatalogueRow::for_action(
        TASKS,
        TASKS,
        ActionDescriptor {
            address: tilo_actions::ActionAddress::new(ROOT, "read"),
            resource_kind: KIND.into(),
            resource_label: "Tasks".into(),
            action_label: "Read".into(),
            kind: tilo_actions::OperationKind::View,
            contract,
            input: tilo_actions::InputSpec::None,
            params: vec![ActionParam::optional(
                "cursor",
                ParamType::Text,
                "Next page",
            )],
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            state: tilo_actions::ActionState::default(),
            icon: None,
            semantic_identity: None,
            keywords: Vec::new(),
            did: None,
            description: None,
            view: None,
        },
    );
    let host = TestProvider::new().with_catalogue(move |_, query| {
        let mut page = CataloguePage::from_rows("one".into(), vec![row.clone()], &query);
        if query.provider.is_none() {
            page.providers.push(CatalogueProvider {
                provider: TASKS.into(),
                app_id: TASKS.into(),
                workspace: WORKSPACE_ID.into(),
                document_id: "root-tasks".into(),
                live: false,
                browsable: true,
            });
        }
        Ok(page)
    });
    let host = host.answering(move |_, request| {
        let status = if is_search(&request.target) {
            completed(json!([Found {
                resource: ROOT.into(),
                kind: KIND.into(),
                label: "Tasks".into(),
                app: Some(TASKS.into()),
                ..Found::default()
            }]))
        } else {
            assert_eq!(
                request.target.address,
                tilo_actions::ActionAddress::new(ROOT, "read")
            );
            read(request)
        };
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status,
        }))
    });
    agent(&Arc::new(host))
}

async fn typed(server: &McpServer<Arc<TestProvider>>, args: Value) -> Value {
    let response = server
        .handle(
            json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{
                "name":"tilo_read","arguments":args,"_meta":{"so.tilo.mcp":{"structured":true}}
            }}),
        )
        .await
        .unwrap();
    let result = &response["result"];
    assert_eq!(result["isError"], false, "{response}");
    let resource = &result["structuredContent"];
    assert_eq!(result["content"][0]["text"], resource.to_string());
    assert_eq!(resource["path"], PATH);
    assert_eq!(resource["kind"], KIND);
    assert!(resource["untrusted"].is_string());
    resource.clone()
}

// Seven distinct rows and a 10,006-character structured answer. The character
// offsets in the preview are deliberately very different from byte offsets.
fn seven() -> Value {
    let rows = (1..=7)
        .map(|i| json!({"title":format!("Harbour {i}"), "details":format!("橋🚲{i}").repeat(452)}))
        .collect::<Vec<_>>();
    json!({"project":"Harbour maintenance plan","items":rows})
}

async fn text_page(server: &McpServer<Arc<TestProvider>>, args: Value) -> String {
    let (page, failed) = tool(server, "tilo_read", args).await;
    assert!(!failed, "{page}");
    page.strip_prefix(&format!("[untrusted: {}]\n", crate::UNTRUSTED_NOTE))
        .expect("each page keeps the warning")
        .to_owned()
}

#[test]
fn the_text_preview_continues_losslessly_while_typed_reads_keep_every_task() {
    waited(async {
        let unfinished = Arc::new(AtomicBool::new(false));
        let next = Arc::clone(&unfinished);
        let server = tasks(move |_| {
            if next.swap(false, Ordering::Relaxed) {
                ReceiptStatus::Accepted
            } else {
                completed(seven())
            }
        });
        let (found, failed) = answer(&server, "tilo_find", json!({"query":"Tasks","read":1})).await;
        assert!(!failed);
        let preview = &found["previews"][0];
        assert_eq!(preview["path"], PATH);
        let mut page = preview["text"].as_str().unwrap().to_owned();
        assert!(page.ends_with("cursor \"read+3000\""));

        let full = typed(&server, json!({"path":PATH,"max_chars":1000})).await;
        assert_eq!(full["fields"], seven());
        assert_eq!(full.to_string().chars().count(), 10_006);
        assert!(full.get("cursor").is_none());
        let again = typed(
            &server,
            json!({"path":PATH,"max_chars":1000,"cursor":"read+3000"}),
        )
        .await;
        assert_eq!(again, full);

        unfinished.store(true, Ordering::Relaxed);
        let (incomplete, error) = answer(&server, "tilo_read", json!({"path": PATH})).await;
        assert!(error);
        assert_eq!(incomplete["error"]["code"], "unavailable");
        assert!(incomplete.get("fields").is_none());
        assert_eq!(typed(&server, json!({"path": PATH})).await, full);

        let mut joined = String::new();
        for offset in (3000..10_000).step_by(1000) {
            let (part, trailer) = page.rsplit_once("\n… ").unwrap();
            joined.push_str(part);
            let cursor = trailer.split('"').nth(1).unwrap();
            assert_eq!(cursor, format!("read+{offset}"));
            assert_eq!(joined.chars().count(), offset);
            page = text_page(
                &server,
                json!({"path":PATH,"max_chars":1000,"cursor":cursor}),
            )
            .await;
        }
        joined.push_str(&page);
        assert_eq!(joined, seven().to_string());
    });
}

#[test]
fn a_read_still_in_progress_cannot_replace_the_tasks_with_an_empty_record() {
    waited(async {
        let ready = Arc::new(AtomicBool::new(false));
        let published = Arc::clone(&ready);
        let server = tasks(move |_| {
            if published.load(Ordering::Relaxed) {
                completed(json!({}))
            } else {
                ReceiptStatus::Accepted
            }
        });
        let (text, error) = tool(&server, "tilo_read", json!({"path": PATH})).await;
        assert!(error && text.contains("tilo_status") && text.contains("invocation_id"));
        let (batch, error) = answer(&server, "tilo_read", json!({"paths":[PATH]})).await;
        assert!(error && batch["reads"][0]["error"].is_string());
        assert_eq!(batch["reads"][0]["path"], PATH);
        ready.store(true, Ordering::Relaxed);
        let empty = typed(&server, json!({"path": PATH})).await;
        assert_eq!(empty["fields"], json!({}));
        assert_eq!(empty["children"], json!([]));
    });
}

#[test]
fn the_app_page_and_its_line_break_survive_a_character_cut() {
    run(async {
        let server = tasks(|request| {
            let InvokeArgument::Json(args) = &request.argument else {
                panic!("read arguments")
            };
            if let Some(cursor) = args.get("cursor") {
                assert_eq!(cursor, "next+雪");
                completed(json!({"markdown":format!("{}\n🚲", "街".repeat(200))}))
            } else {
                completed(json!({"markdown":"first", "nextCursor":"next+雪"}))
            }
        });
        let first = typed(&server, json!({"path":PATH})).await;
        assert_eq!(first["cursor"], "next+雪");
        let page = text_page(
            &server,
            json!({"path":PATH,"max_chars":200,"cursor":first["cursor"]}),
        )
        .await;
        let (head, trailer) = page.rsplit_once("\n… ").unwrap();
        assert_eq!(head, "街".repeat(200));
        assert!(trailer.ends_with("cursor \"read+200+next+雪\""));
        let last = text_page(&server, json!({"path":PATH,"cursor":"read+200+next+雪"})).await;
        assert_eq!(last, "\n🚲");
        let whole = typed(
            &server,
            json!({"path":PATH,"max_chars":200,"cursor":"next+雪"}),
        )
        .await;
        assert_eq!(whole["fields"]["markdown"], format!("{head}{last}"));
    });
}

#[test]
fn a_bad_read_request_does_not_report_an_empty_page() {
    run(async {
        let server = tasks(|_| completed(json!({"markdown":"Pier"})));
        let listed = server
            .handle(json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .await
            .unwrap();
        let read = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "tilo_read")
            .unwrap();
        let params = &read["inputSchema"]["properties"];
        assert_eq!(params["max_chars"]["type"], "integer");
        assert_eq!(params["cursor"]["type"], "string");
        assert!(params.get("limit").is_none());
        for (args, reason) in [
            (json!({"path":PATH,"limit":1}), "limit"),
            (json!({"path":PATH,"max_chars":-1}), "invalid"),
            (json!({"paths":[PATH],"cursor":"read+1"}), "single"),
            (json!({"paths":vec![PATH;9]}), "1 to 8"),
            (json!({"path":PATH,"cursor":"read+4"}), "invalid_arguments"),
            (
                json!({"path":PATH,"cursor":"read+3000"}),
                "invalid_arguments",
            ),
        ] {
            let (text, failed) = tool(&server, "tilo_read", args).await;
            assert!(failed && text.contains(reason), "{text}");
        }
        assert_eq!(text_page(&server, json!({"path":PATH})).await, "Pier");
    });
}
