//! The two directories both hold the ordinary pages. Only the window that shows one
//! offers its engine actions on the live surface the broker keeps.

use super::*;
use tilo_actions::remote::TestProvider;

const BROWSER: &str = "so.tilo.browser";
const FIRST: &str = "tl:so.tilo.browser:first";
const SECOND: &str = "tl:so.tilo.browser:second";
const CLOSED: &str = "tl:so.tilo.browser:closed";
const PRIVATE: &str = "tl:so.tilo.browser:private";

fn offer(peer: &str, key: &str, label: &str, verb: &str) -> CatalogueRow {
    let mut contract = tilo_actions::ActionContract::view();
    contract.tags.push(tilo_actions::WINDOW_PAGE_TAG.into());
    CatalogueRow::for_action(
        peer,
        BROWSER,
        ActionDescriptor {
            address: tilo_actions::ActionAddress::new(key, verb),
            resource_kind: "tl.so.tilo.browser.Page".into(),
            resource_label: label.into(),
            action_label: verb.into(),
            kind: tilo_actions::OperationKind::View,
            contract,
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            state: tilo_actions::ActionState::default(),
            icon: None,
            semantic_identity: None,
            keywords: Vec::new(),
            did: None,
            description: None,
            view: None,
        },
    )
}

fn windows(live: Arc<Mutex<Vec<CatalogueRow>>>) -> Arc<TestProvider> {
    let catalogue = Arc::clone(&live);
    let host = TestProvider::new().with_catalogue(move |_, query| {
        let rows = match query.provider.as_deref() {
            Some(peer @ ("1" | "2")) => [
                (FIRST, "Harbour"),
                (SECOND, "Mountain"),
                (CLOSED, "Library"),
            ]
            .into_iter()
            .flat_map(|(page, label)| {
                ["read", "read_page", "click_page"].map(|verb| offer(peer, page, label, verb))
            })
            .collect(),
            None if query.target.is_some() => catalogue.lock().unwrap().clone(),
            _ => Vec::new(),
        };
        let mut page = CataloguePage::from_rows("revision".into(), rows, &query);
        if query.provider.is_none() {
            page.providers = [
                ("1", BROWSER, WORKSPACE_ID, true),
                ("2", BROWSER, WORKSPACE_ID, true),
                ("3", BROWSER, "another-workspace", true),
                ("4", OTHER_APP, WORKSPACE_ID, true),
                ("0", BROWSER, WORKSPACE_ID, false),
            ]
            .map(|(provider, app, workspace, live)| CatalogueProvider {
                provider: provider.to_owned(),
                app_id: app.to_owned(),
                workspace: workspace.to_owned(),
                document_id: String::new(),
                live,
                browsable: true,
            })
            .to_vec();
        }
        Ok(page)
    });
    Arc::new(host.answering(move |_, request| {
        let target = &request.target;
        let visible = live.lock().unwrap().iter().any(|row| {
            row.provider == target.provider
                && row
                    .action
                    .as_ref()
                    .is_some_and(|action| action.address == target.address)
        });
        if !visible {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Completed {
                output: tilo_actions::ActionOutput {
                    value: Some(json!({"title": "Window", "item": target.address.resource})),
                    resources: Vec::new(),
                },
            },
        }))
    }))
}

#[test]
fn an_agent_uses_the_window_showing_each_page_even_after_another_call() {
    let live = Arc::new(Mutex::new(vec![
        offer("1", FIRST, "Harbour", "read_page"),
        offer("1", FIRST, "Harbour", "read"),
        offer("2", SECOND, "Mountain", "read_page"),
        offer("2", SECOND, "Mountain", "click_page"),
    ]));
    let host = windows(Arc::clone(&live));
    let server = agent(&host);
    run(async {
        let (text, failed) = tool(&server, "tilo_ls", json!({"path":"browser"})).await;
        assert!(
            !failed && text.contains("Harbour") && text.contains("Mountain"),
            "{text}"
        );
        assert!(!text.contains(PRIVATE));
        for (name, page, peer) in [
            ("tilo_do", format!("browser/{FIRST}#read_page"), "1"),
            ("tilo_do", format!("browser/{SECOND}#read_page"), "2"),
            ("tilo_read", format!("browser/{FIRST}"), "1"),
            ("tilo_do", "browser/Harbour#read_page".to_owned(), "1"),
            ("tilo_do", "browser@2/Mountain#read_page".to_owned(), "2"),
            ("tilo_do", format!("browser/{SECOND}#click_page"), "2"),
        ] {
            let (text, failed) = tool(&server, name, json!({"path":page})).await;
            assert!(!failed, "{page} failed: {text}");
            let asked = host.take_asked();
            assert_eq!(asked.len(), 1, "{page} must run just once");
            assert_eq!(asked[0].target.provider, peer);
        }
        // A pin that names the wrong window stays pinned. Its refusal is final.
        let (_, failed) = tool(
            &server,
            "tilo_do",
            json!({"path":"browser@2/Harbour#read_page"}),
        )
        .await;
        assert!(failed);
        let asked = host.take_asked();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].target.provider, "2");
        // A directory may still list the same page after its engine closes. Never retry a click.
        live.lock().unwrap().clear();
        let (_, failed) = tool(
            &server,
            "tilo_do",
            json!({"path":format!("browser/{SECOND}#click_page")}),
        )
        .await;
        assert!(failed);
        assert!(host.asked().is_empty());
    });
}

#[test]
fn missing_hidden_denied_and_ambiguous_page_targets_never_reach_another_window() {
    let live = Arc::new(Mutex::new(vec![
        offer("3", CLOSED, "Library", "read_page"),
        offer("4", CLOSED, "Library", "read_page"),
        offer("0", CLOSED, "Library", "read_page"),
        offer("1", PRIVATE, "Private", "read_page"),
        offer("1", FIRST, "Harbour", "read_page"),
        offer("2", FIRST, "Harbour", "read_page"),
    ]));
    let mut denied = offer("2", SECOND, "Mountain", "read_page");
    denied.action.as_mut().unwrap().contract.availability = Availability::not_allowed(None);
    live.lock().unwrap().push(denied);
    let host = windows(live);
    let server = agent(&host);
    run(async {
        for page in [CLOSED, PRIVATE, FIRST, SECOND, "tl:so.tilo.browser:missing"] {
            let (text, failed) = tool(
                &server,
                "tilo_do",
                json!({"path":format!("browser/{page}#read_page")}),
            )
            .await;
            assert!(failed, "{page} was accepted: {text}");
            assert!(host.asked().is_empty(), "no invocation for {page}");
        }
    });
}

#[test]
fn a_placed_windows_directory_serves_only_the_exact_page_the_host_names() {
    // A host that places its one Browser on a VM answers with that window's provider and
    // record. A query naming that provider reaches the VM, which has the directory.
    let host = Arc::new(TestProvider::new().with_catalogue(|_, query| {
        if query.provider.is_none() {
            return Ok(CataloguePage {
                providers: vec![CatalogueProvider {
                    provider: "8".into(),
                    app_id: BROWSER.into(),
                    workspace: WORKSPACE_ID.into(),
                    document_id: "first".into(),
                    live: false,
                    browsable: true,
                }],
                ..CataloguePage::default()
            });
        }
        let rows = vec![
            offer("8", FIRST, "Harbour", "read_page"),
            offer("8", SECOND, "Mountain", "read_page"),
        ];
        Ok(CataloguePage::from_rows("v1".into(), rows, &query))
    }));
    let server = agent(&host);
    run(async {
        for (page, expected) in [(FIRST, true), (SECOND, false)] {
            let (text, failed) = tool(
                &server,
                "tilo_do",
                json!({"path":format!("browser/{page}#read_page")}),
            )
            .await;
            assert_eq!(!failed, expected, "{text}");
        }
        let asked = host.asked();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].target.provider, "8");
        assert_eq!(asked[0].target.address.resource, FIRST);
    });
}
