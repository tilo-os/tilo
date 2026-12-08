//! The device's dispatch as the shell reaches it, against a daemon that answers on the link: a
//! call followed until it settles is answered once it does, however the link's thread is shared.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tilo_actions::remote::{
    Caller, InvocationReceipt, InvocationState, InvokeArgument, InvokeRequest, ReceiptStatus,
    RemoteActionFrame, RemoteActionMessage, RemoteActionTarget,
};
use tilo_actions::{ActionAddress, ActionOutput, InvocationId, InvocationUpdate};

use crate::ShellClient;

/// How long the daemon takes to finish a call it took up.
const RUNNING: Duration = Duration::from_millis(50);

/// A daemon at the other end of the link: it takes every call up, finishes it [`RUNNING`] later,
/// and holds a wait for a call until it finished.
fn daemon(link: std::os::unix::net::UnixStream) {
    let answers: tilo_action_line::link::Answers = Arc::new(|frame: RemoteActionFrame| {
        let (answered, answer) = tilo_actions::remote::pending();
        match frame.message {
            RemoteActionMessage::Invoke(request) => {
                answered.complete(RemoteActionMessage::Receipt(InvocationReceipt {
                    invocation: request.invocation,
                    status: ReceiptStatus::Accepted,
                }));
            }
            RemoteActionMessage::Observe {
                correlation,
                invocation,
                ..
            } => {
                std::thread::spawn(move || {
                    std::thread::sleep(RUNNING);
                    answered.complete(RemoteActionMessage::Update {
                        invocation,
                        state: Some(InvocationState::new(
                            invocation,
                            InvocationUpdate::Succeeded {
                                invocation,
                                output: ActionOutput {
                                    value: Some(serde_json::json!("done")),
                                    ..ActionOutput::default()
                                },
                            },
                        )),
                        correlation: Some(correlation),
                    });
                });
            }
            other => panic!("the daemon is asked nothing like {other:?}"),
        }
        answer
    });
    let daemon = tilo_action_line::link::Link::answering(link, answers, Box::new(|| {})).unwrap();
    // The daemon's end stands as long as the test runs.
    std::mem::forget(daemon);
}

/// The shell's dispatch over a link carried by one thread of its own, as a desktop's is.
fn dispatch() -> crate::ShellDispatch {
    let (near, far) = std::os::unix::net::UnixStream::pair().unwrap();
    daemon(far);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let handle = runtime.handle().clone();
    std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
    let shell = {
        let _entered = handle.enter();
        near.set_nonblocking(true).unwrap();
        ShellClient::open(
            tokio::net::UnixStream::from_std(near).unwrap(),
            tilo_action_calls::serve,
        )
        .0
    };
    shell.dispatch()
}

fn invoked(wait_ms: Option<u32>) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: "so.tilo.session".to_owned(),
            address: ActionAddress::new("desktop:chrome", "quick-settings"),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms,
        appearance: None,
        signed: None,
    }
}

/// A caller's call held until it settles (a script's step, a tool's call) is answered with how it
/// ended as soon as the daemon says it did: the wait looks again on the link's own thread when its
/// receipt and its wake arrive there, and is answered from what they brought rather than holding
/// that thread, and every other ask of the desktop's, for a look that cannot come.
#[test]
fn a_followed_call_is_answered_once_it_settles() {
    let dispatch = dispatch();
    let caller = Caller::local_system();
    for _ in 0..3 {
        let asked = Instant::now();
        let answer = tilo_action_calls::serve(
            &dispatch,
            &caller,
            RemoteActionMessage::Invoke(invoked(Some(10_000))),
        )
        .expect("an invoke is a request")
        .wait_timeout(Duration::from_secs(30))
        .ok()
        .flatten()
        .expect("the call is answered");
        let RemoteActionMessage::Receipt(receipt) = answer else {
            panic!("an invoke is answered with its receipt: {answer:?}");
        };
        assert!(
            matches!(&receipt.status, ReceiptStatus::Completed { output }
                if output.value == Some(serde_json::json!("done"))),
            "the receipt says how the call ended: {receipt:?}"
        );
        assert!(
            asked.elapsed() < Duration::from_secs(2),
            "the answer came once the call settled, not when a look gave up: {:?}",
            asked.elapsed()
        );
    }
}

/// The workspace the listing below is asked in.
const LISTED_IN: &str = "workspace";

/// One action of `app` on `resource`, as a listing offers it.
fn offered(provider: &str, app: &str, resource: &str) -> tilo_actions::remote::CatalogueRow {
    tilo_actions::remote::CatalogueRow::for_action(
        provider,
        app,
        tilo_actions::ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: ActionAddress::new(resource, "open"),
            resource_kind: format!("{app}.Item"),
            resource_label: resource.to_owned(),
            action_label: "Open".to_owned(),
            keywords: Vec::new(),
            icon: None,
            description: None,
            locus: tilo_actions::ExecutionLocus::ClientLocal,
            kind: tilo_actions::OperationKind::Document,
            contract: tilo_actions::ActionContract::default(),
            input: tilo_actions::InputSpec::None,
            params: Vec::new(),
            view: None,
        },
    )
}

/// A daemon whose listing in [`LISTED_IN`] names four publishers: Notes' window, opened on the app
/// itself and so on no record; Tasks' window, opened on one of its records; Clocks, closed, by its
/// installed surface; and a provider the device registered of its own. Each app answers one row,
/// asked by its address, as the device's dispatch answers it.
fn listing(link: std::os::unix::net::UnixStream) {
    use tilo_actions::remote::{CataloguePage, CatalogueProvider};
    let installed = tilo_actions::remote::application_provider_token(LISTED_IN, "so.tilo.clocks");
    let providers = vec![
        CatalogueProvider {
            provider: "3".to_owned(),
            app_id: "so.tilo.notes".to_owned(),
            workspace: LISTED_IN.to_owned(),
            document_id: String::new(),
            browsable: true,
            live: true,
        },
        CatalogueProvider {
            provider: "4".to_owned(),
            app_id: "so.tilo.tasks".to_owned(),
            workspace: LISTED_IN.to_owned(),
            document_id: "tasks-record".to_owned(),
            browsable: true,
            live: true,
        },
        CatalogueProvider {
            provider: installed,
            app_id: "so.tilo.clocks".to_owned(),
            workspace: LISTED_IN.to_owned(),
            document_id: String::new(),
            browsable: false,
            live: false,
        },
        CatalogueProvider {
            provider: "tilo.settings".to_owned(),
            app_id: "so.tilo.settings".to_owned(),
            workspace: LISTED_IN.to_owned(),
            document_id: String::new(),
            browsable: true,
            live: false,
        },
    ];
    let answers: tilo_action_line::link::Answers = Arc::new(move |frame: RemoteActionFrame| {
        let (answered, answer) = tilo_actions::remote::pending();
        let RemoteActionMessage::CatalogueRequest { correlation, query } = frame.message else {
            panic!(
                "the daemon is asked nothing but its listing: {:?}",
                frame.message
            );
        };
        let page = match query.provider.as_deref() {
            None => CataloguePage {
                providers: providers.clone(),
                exhausted: true,
                ..CataloguePage::default()
            },
            // A running window asked by its peer answers with its directory's top level: a
            // container of its records, offering no action of its own.
            Some(asked)
                if providers
                    .iter()
                    .any(|live| live.live && live.provider == asked) =>
            {
                let mut container = offered(asked, "", &format!("{asked}-records"));
                container.action = None;
                container.has_children = true;
                CataloguePage {
                    rows: vec![container],
                    exhausted: true,
                    ..CataloguePage::default()
                }
            }
            // An app asked by its address answers with the surface whichever of its instances
            // offers now, under that instance's peer, or its installed surface while it is closed.
            Some(asked) => {
                let publisher = providers
                    .iter()
                    .filter(|provider| {
                        provider.provider == asked
                            || tilo_actions::remote::application_provider_token(
                                &provider.workspace,
                                &provider.app_id,
                            ) == asked
                    })
                    .max_by_key(|provider| provider.live)
                    .unwrap_or_else(|| panic!("the listing names no provider {asked}"));
                let at = &publisher.provider;
                CataloguePage {
                    rows: vec![offered(at, &publisher.app_id, &format!("{at}-item"))],
                    exhausted: true,
                    ..CataloguePage::default()
                }
            }
        };
        answered.complete(RemoteActionMessage::CatalogueResponse {
            correlation,
            result: Ok(page),
        });
        answer
    });
    let daemon = tilo_action_line::link::Link::answering(link, answers, Box::new(|| {})).unwrap();
    // The daemon's end stands as long as the test runs.
    std::mem::forget(daemon);
}

/// The shell lists every app's actions by the app, whether it runs or not: a window opened on the
/// app itself names no record and is listed all the same, as one opened on a record is and as a
/// closed app's installed surface is, each once, under the address its actions are called at. A
/// provider the device registered of its own is no app's, and is not among them.
#[test]
fn an_apps_window_opened_on_no_record_lists_its_actions() {
    let (near, far) = std::os::unix::net::UnixStream::pair().unwrap();
    listing(far);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let handle = runtime.handle().clone();
    std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
    let dispatch = {
        let _entered = handle.enter();
        near.set_nonblocking(true).unwrap();
        ShellClient::open(
            tokio::net::UnixStream::from_std(near).unwrap(),
            tilo_action_calls::serve,
        )
        .0
        .dispatch()
    };
    let rows = dispatch
        .app_actions(vec![LISTED_IN.to_owned()])
        .wait_timeout(Duration::from_secs(30))
        .ok()
        .flatten()
        .expect("the listing is answered")
        .expect("the workspace lists its apps' actions");
    let mut listed: Vec<(String, String, String)> = rows
        .iter()
        .map(|row| {
            (
                row.app_id.clone(),
                row.provider.clone(),
                row.action
                    .as_ref()
                    .map(|action| action.address.resource.clone())
                    .unwrap_or_default(),
            )
        })
        .collect();
    listed.sort();
    let at = |app: &str| tilo_actions::remote::application_provider_token(LISTED_IN, app);
    let installed = at("so.tilo.clocks");
    assert_eq!(
        listed,
        vec![
            (
                "so.tilo.clocks".to_owned(),
                installed.clone(),
                format!("{installed}-item")
            ),
            (
                "so.tilo.notes".to_owned(),
                at("so.tilo.notes"),
                "3-item".to_owned()
            ),
            (
                "so.tilo.tasks".to_owned(),
                at("so.tilo.tasks"),
                "4-item".to_owned()
            ),
        ],
        "each app's actions once, by its app, and none of the device's own provider"
    );
}
