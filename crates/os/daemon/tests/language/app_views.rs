//! A view of an app installed on the device: the daemon starts an instance of the app with no
//! session, and the instance's window, a sandboxed tilolang process on the signed runtimes the
//! app names, lays the view out for whoever opened it. Nothing here stands in for the app, its
//! runtimes or the sandbox: they are the ones a person's computer starts.

#![cfg(unix)]

use tilo_server_protocol::page::window::{WindowAsk, WindowLink};
use tilo_server_protocol::page::{PageAction, PageAddress};
use tilo_workspace_service::app_serving::PageAct;

use crate::language::host;
use crate::language::host::button_labelled;

/// The app the views show.
const NOTES: &str = "so.tilo.notes";

/// A member opens a view of Notes on the device and its window answers the page whole: the
/// app's own name over what the app lays out.
#[test]
fn a_view_of_an_installed_app_is_laid_out_by_its_own_window() {
    host::run_with(&["notes"], |host| async move {
        let (daemon, caller, workspace) =
            (host.daemon(), host.caller(), host.workspace().to_owned());
        let (title, css, body) = tokio::task::spawn_blocking(move || {
            let link = daemon
                .open_view(&caller, NOTES, &workspace, None, None)
                .expect("the view opens");
            WindowLink::over(link).open(None)
        })
        .await
        .unwrap()
        .expect("its window answers the page");
        assert_eq!(title, "Notes", "{body}");
        assert!(!css.is_empty(), "the theme's stylesheet comes with it");
        assert!(body.contains('<'), "the body is the view laid out: {body}");
    });
}

/// A page that takes a phone's width tells its window so through the daemon, and the view lays
/// itself out again at that size, as a narrow window does; the same size told again changes
/// nothing.
#[test]
fn a_page_that_narrows_lays_its_view_out_again_through_the_daemon() {
    host::run_with(&["notes"], |host| async move {
        let (daemon, caller, workspace) =
            (host.daemon(), host.caller(), host.workspace().to_owned());
        let (narrowed, again) = tokio::task::spawn_blocking(move || {
            let link = daemon
                .open_view(&caller, NOTES, &workspace, None, None)
                .expect("the view opens");
            let mut window = WindowLink::over(link);
            window.open(None).expect("its window answers the page");
            let resize = || WindowAsk::Act {
                id: 0,
                target: None,
                action: PageAction::Resize {
                    width: 390,
                    height: 844,
                },
                signed: None,
                invoker: None,
                press: None,
            };
            let narrowed = window.act(&resize()).expect("the window takes the size");
            let again = window.act(&resize()).expect("the window takes it again");
            (narrowed, again)
        })
        .await
        .unwrap();
        assert!(
            !narrowed.is_empty(),
            "the view laid out at a phone's width changes the page"
        );
        assert!(
            again.is_empty(),
            "the same size again changes nothing: {again:?}"
        );
    });
}

/// A workspace that refuses an app's publisher runs none of the app's code: a view of the app
/// there does not open, and says the publisher is refused, while the person's other workspace,
/// which refuses no one, opens it. What each workspace refuses is read from the copy this device
/// holds of that one workspace, as the daemon starts the view's process.
#[test]
fn a_publisher_the_workspace_refuses_opens_no_view_there() {
    host::run_with(&["notes"], |host| async move {
        let refusing = host
            .daemon()
            .workspaces()
            .create("Refusing")
            .await
            .expect("the person makes a second workspace")
            .workspace;
        host.install_app_into(&refusing, NOTES).await;
        let publisher = package_store::find_installed(NOTES)
            .expect("the device's packages read")
            .expect("Notes is installed")
            .publisher_key_hex;
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        super::govern(
            workspaces,
            &refusing,
            workspaces.device_cert(),
            "trust.revoke",
            serde_json::json!({"pubkey": publisher, "reason": "its signing key leaked"}),
        )
        .await
        .expect("the owner refuses the publisher");

        let (daemon, person, open) = (
            host.daemon(),
            host.person().to_owned(),
            host.workspace().to_owned(),
        );
        let (refused, opened) = tokio::task::spawn_blocking(move || {
            let caller = |workspace: &str| {
                tilo_actions::remote::Caller::local_person(&person).in_workspace(workspace)
            };
            let refused = daemon
                .open_view(&caller(&refusing), NOTES, &refusing, None, None)
                .map(|_| ());
            let opened = daemon
                .open_view(&caller(&open), NOTES, &open, None, None)
                .map(|link| WindowLink::over(link).open(None));
            (refused, opened)
        })
        .await
        .unwrap();
        let refused = refused.expect_err("the refusing workspace opens no view of the app");
        assert!(refused.contains("revoked"), "{refused}");
        assert!(refused.contains("its signing key leaked"), "{refused}");
        opened
            .expect("the person's own workspace opens the view")
            .expect("and its window answers the page");
    });
}

/// The person at a Chat view the daemon started reads the workspace's people by the names it
/// keeps: their own `/me` row says the name they go by, never "Unknown member".
#[test]
fn a_view_of_chat_names_the_person_at_it_as_the_workspace_does() {
    host::run_with(&["chat"], |host| async move {
        let workspace = host.workspace().to_owned();
        // The name the workspace keeps for the person whose device founded it: the name they go
        // by, which their own desktop calls them.
        let name = tilo_identity::provisioning::login_account_display_name();
        let (daemon, caller, viewing) = (host.daemon(), host.caller(), workspace.clone());
        let (mut window, title, body) = tokio::task::spawn_blocking(move || {
            let link = daemon
                .open_view(&caller, "so.tilo.chat", &viewing, None, None)
                .expect("the view opens");
            let mut window = WindowLink::over(link);
            let (_, _css, body) = window.open(None)?;
            // The person starts a channel, as Chat's own button does: the sidebar holding their
            // `/me` row stands beside the conversation.
            let new_channel = host::button_labelled(&body, "New text channel")
                .unwrap_or_else(|| panic!("the chat offers a new channel: {body}"));
            window.act(&WindowAsk::Act {
                id: new_channel,
                target: None,
                action: PageAction::Activate,
                signed: None,
                invoker: None,
                press: None,
            })?;
            let (title, _css, body) = window.open(None)?;
            Ok::<_, std::io::Error>((window, title, body))
        })
        .await
        .unwrap()
        .expect("its window answers the page");
        assert!(
            body.contains(&name) && !body.contains("Unknown member"),
            "{title} names the person at its window by the workspace's name for them: {body}"
        );

        // The person renames themself, after their window opened: the workspace's members moved,
        // and the window still open names them by the new one, without another open.
        let laptop = host.member("Ada's laptop", &workspace).await;
        let renamed = laptop
            .call(
                tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER,
                tilo_actions::remote::workspace_governance_address(&workspace, "member.name"),
                &serde_json::json!({"name": "Adelaide"}),
            )
            .await;
        assert!(
            matches!(
                renamed,
                Ok(tilo_actions::InvocationUpdate::Succeeded { .. })
            ),
            "the person is renamed in the workspace: {renamed:?}"
        );
        let body = tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            loop {
                let (_, _, body) = window.open(None)?;
                if body.contains("Adelaide") || std::time::Instant::now() > deadline {
                    return Ok::<_, std::io::Error>(body);
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        })
        .await
        .unwrap()
        .expect("its window answers the page");
        assert!(
            body.contains("Adelaide"),
            "the window open on the chat names the person by their new name: {body}"
        );
    });
}

/// A caller admitted to another workspace opens no view of this one.
#[test]
fn a_caller_of_another_workspace_opens_no_view() {
    host::run(|host| async move {
        let caller =
            tilo_actions::remote::Caller::local_person(host.person()).in_workspace("elsewhere");
        let refused = host
            .daemon()
            .open_view(&caller, NOTES, host.workspace(), None, None)
            .expect_err("a caller admitted elsewhere is refused");
        assert!(refused.contains("another workspace"), "{refused}");
    });
}

/// A member opens the page of an installed tilolang app (`/w/<workspace>/calculator`) on the
/// daemon's page path, as their browser's page session asks it: the app's own window lays the
/// view out and the page shows it, and a press on one of its keys comes back as what changed.
#[test]
fn a_page_of_an_installed_app_is_drawn_by_its_own_window() {
    host::run_with(&["calculator"], |host| async move {
        let (daemon, (caller, cert), workspace) =
            (host.daemon(), host.browser(), host.workspace().to_owned());
        let (opened, pressed) = tokio::task::spawn_blocking(move || {
            let pages = daemon
                .pages()
                .expect("the daemon serves its workspace's pages");
            let workspace_id =
                tilo_desktop_model::WorkspaceId::parse(&workspace).expect("a workspace id");
            let opened = settled(pages.open(
                workspace_id,
                (&caller, &cert),
                PageAddress {
                    workspace,
                    app: "calculator".to_owned(),
                    show: None,
                },
            ))
            .expect("the calculator's page opens");
            let seven = button_labelled(&opened.body, "7")
                .unwrap_or_else(|| panic!("the page shows the calculator's keys: {}", opened.body));
            let pressed = settled(pages.act(
                workspace_id,
                opened.page,
                Some(PageAct {
                    id: seven,
                    target: None,
                    action: PageAction::Activate,
                    signed: None,
                }),
            ))
            .expect("the press is taken");
            pages.close(workspace_id, opened.page);
            (opened, pressed)
        })
        .await
        .unwrap();
        assert_eq!(opened.title, "Calculator", "{}", opened.body);
        assert!(
            !opened.css.is_empty(),
            "the theme's stylesheet comes with it"
        );
        assert!(
            pressed
                .iter()
                .any(|patch| patch.html().is_some_and(|html| html.contains('7'))),
            "the display shows the key pressed: {pressed:?}"
        );
    });
}

/// The apps a start opens: the sheets, and another with a window of its own.
const SHEETS: &str = "so.tilo.sheets";
const COUNTER: &str = "so.tilo.lang.counter";

/// A second start of a tilolang app that is open brings its window forward: it answers the window
/// the first start opened as activated, with no error, and starts no second writer.
#[test]
fn a_second_start_of_a_running_app_brings_its_window_forward() {
    host::in_own_process_with(&["sheets", "counter"], |profile| {
        let running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let native = running.native_socket().to_owned();
        let ask = |request: serde_json::Value| {
            use std::io::{BufRead as _, BufReader, Write as _};
            let mut stream =
                std::os::unix::net::UnixStream::connect(&native).expect("the daemon answers");
            writeln!(stream, "{request}").expect("the request is written");
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).unwrap();
            line
        };
        // The person's first call founds their workspace, as their own client's does.
        ask(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"ping"}));
        let status = ask(serde_json::json!({"native": "status"}));
        let workspace = serde_json::from_str::<serde_json::Value>(&status).unwrap()["workspace"]
            .as_str()
            .expect("the person's workspace is founded")
            .to_owned();
        let start = |app: &str| {
            let answered = ask(serde_json::json!({
                "native": "launch",
                "app_id": app,
                "workspace": workspace,
                "presentation": true,
            }));
            let answered: serde_json::Value =
                serde_json::from_str(&answered).unwrap_or_else(|error| {
                    panic!("{app}'s start answers a line ({error}): {answered}")
                });
            answered
        };

        // The first start shows the app's window on the person's layout.
        assert_eq!(start(SHEETS), serde_json::json!({"started": true}));
        let sheets = window_showing(&layout(&native, &workspace), SHEETS);
        // A window of another app opens after it.
        assert_eq!(start(COUNTER), serde_json::json!({"started": true}));
        // A second start of the sheets brings the window it opened forward, and starts no
        // second writer: it answers the same window as activated, and nothing fails.
        assert_eq!(start(SHEETS), serde_json::json!({"activated": true}));
        let after = layout(&native, &workspace);
        assert_eq!(
            window_showing(&after, SHEETS),
            sheets,
            "the window the first start opened stands"
        );
        assert_eq!(
            after["windows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|window| window["app"] == SHEETS)
                .count(),
            1,
            "one window of the sheets stands: {after}"
        );
    });
}

/// The person's layout of `workspace`, as their shell reads it: its windows, each by key with the
/// app it shows, and the strips.
fn layout(native: &std::path::Path, workspace: &str) -> serde_json::Value {
    use tilo_action_line::LineClient;
    use tilo_actions::InvocationId;
    use tilo_actions::remote::{
        ActionProvider as _, Caller, InvokeArgument, InvokeRequest, ReceiptStatus,
        RemoteActionTarget,
    };
    let line = LineClient::connect(native).unwrap();
    let caller = Caller::local_person(workspace);
    let request = InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: "tilo.layout".into(),
            address: tilo_actions::ActionAddress::new("workspace:layout", "read"),
        },
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: Some(5_000),
        appearance: None,
        signed: None,
    };
    let status = settled(line.invoke(&caller, request))
        .expect("the layout answers")
        .status;
    match status {
        ReceiptStatus::Completed { output } => output.value.expect("the layout reads as a value"),
        other => panic!("the layout did not read: {other:?}"),
    }
}

/// The key of the window `layout` has showing `app`.
fn window_showing(layout: &serde_json::Value, app: &str) -> serde_json::Value {
    layout["windows"]
        .as_array()
        .and_then(|windows| windows.iter().find(|window| window["app"] == app))
        .and_then(|window| window["key"].as_str())
        .map_or_else(
            || panic!("the layout shows {app}: {layout}"),
            |key| serde_json::json!(key),
        )
}

/// What `answer` settles to, waited for as a page's session waits.
fn settled<T>(answer: tilo_actions::remote::Pending<T>) -> T {
    answer
        .wait_timeout(std::time::Duration::from_secs(60))
        .ok()
        .flatten()
        .expect("the page answers")
}
