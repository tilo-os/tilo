//! The apps a headless session launched open their workspace's record as the device's person,
//! each on its own connection: each reads, from the device's store, the change the other wrote.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              lives until the apps it serves are done"
)]

use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;

use automerge::transaction::Transactable as _;
use runtime_collab::CollabClient;
use tilo_desktop_model::{Layout, Workspace, WorkspaceId};
use tilo_session::daemon_fixture::TestDaemon;
use tilo_session::{AppLists, AppSocket, Launches, Lists, Options, Session};

use crate::common::held::{WORKSPACE, actor, opened};
use crate::common::played_app::Played;

/// The app whose record the channel carries.
const APP: &str = "so.tilo.notes";
/// The kind of `APP`'s record the apps change: a note.
const NOTE: &str = "tl.so.tilo.notes.Note";
/// The record of `APP` the apps change.
const RECORD: &str = "uuid:5c07c075-0000-4000-8000-0000000000aa";
/// The surface `APP`'s package declares: the note it keeps, the fields the tests write in one,
/// and the verb a window of it edits with. The store judges the app's changes by it.
const SURFACE: &str = r#"{"format":2,"resources":[{"fields":[{"path":"from-the-first","type":"text"},{"path":"from-the-second","type":"text"}],"kind":"tl.so.tilo.notes.Note","label":"Note","verbs":[{"id":"type","kind":"undoable","label":"Edit"}],"version":1}]}"#;

/// The workspace the apps run in.
fn workspace() -> uuid::Uuid {
    uuid::Uuid::parse_str(WORKSPACE).expect("a workspace id")
}

/// A shell showing the workspace, known by its id, owned by the device's person.
fn layout(owner: &[u8; 32]) -> Layout {
    let workspace = WorkspaceId::parse(WORKSPACE).expect("a workspace id");
    let mut workspace = Workspace::new(workspace, "Session");
    workspace.policy.set_owner(actor(owner));
    Layout {
        workspaces: vec![workspace.clone()],
        active: workspace.id(),
        ..Layout::default()
    }
}

/// The session the apps talk to, and the app this test plays on it: a device's daemon of the
/// test's own, holding the workspace the apps run in, deciding their launches and serving the app
/// wire the session attests their connections on.
struct Served {
    session: Session,
    played: Played,
    /// The daemon the session runs on, kept for as long as it does.
    _daemon: TestDaemon,
}

fn served(root: &Path, lists: Lists) -> Served {
    let socket = root.join("collab.sock");
    let daemon = TestDaemon::writing_and_deciding(&[WORKSPACE], &lists);
    // The app's surface, as installing a package names it to a device: the types the store decides
    // the app's changes by, and the hash the version the workspace runs names.
    let surface =
        collab_types::surface::canonical_json(SURFACE).expect("the app's surface is JSON");
    daemon
        .workspaces()
        .declare_package_surface(APP, surface.as_bytes());
    // The apps are installed in the workspace, as the person installs them there: what gives each
    // its own records.
    for app in [APP, SETTINGS] {
        daemon.install_app_in(WORKSPACE, app);
    }
    let owner = daemon.certificate().user_public_key;
    let launches = Arc::new(Launches::default());
    let played = Played::new(root, Arc::clone(&launches), &socket);
    let mut session = crate::common::headless(played.starting(Options {
        app_socket: AppSocket::At(socket),
        person: "Ada".to_owned(),
        services: vec![Box::new(settings_sections::service::SettingsService::new())],
        lists,
        shell_link: Some(daemon.shell_link()),
        ..Options::default()
    }));
    session.handle().replace_tree(layout(&owner));
    for _ in 0..4 {
        session
            .step(std::time::Duration::from_millis(1))
            .expect("step");
    }
    Served {
        session,
        played,
        _daemon: daemon,
    }
}

/// The app's connection to the session's services, as the launcher hands an app one: the one the
/// session admits as the launch the daemon recorded.
fn connect(played: &Played, app: &str) -> UnixStream {
    played
        .wire(app, workspace())
        .expect("the app the session launched connects")
}

/// The app's end of the connection the session admitted, on the wire `stream` ; called inside the
/// runtime the app's side of the wire runs on.
fn client(stream: UnixStream) -> CollabClient {
    stream
        .set_nonblocking(true)
        .expect("the connection is ready for the runtime");
    let stream = tokio::net::UnixStream::from_std(stream).expect("a runtime stream");
    let (reader, writer) = stream.into_split();
    let (client, carrying) = CollabClient::over(reader, writer);
    tokio::spawn(carrying);
    client
}

/// The channel key of `app` 's record in the workspace.
fn document_channel(app: &str) -> String {
    tilo_app_host::route::CrdtRoute::record(app, WORKSPACE, RECORD).channel_key()
}

/// The channel key of the app's record in the workspace.
fn channel() -> String {
    document_channel(APP)
}

/// The app whose settings the keyboard shortcuts are.
const SETTINGS: &str = "so.tilo.settings";

/// The channel key of Settings' record in the workspace.
fn settings_channel() -> String {
    document_channel(SETTINGS)
}

/// One change of the record: `value` written under `key` , as a window of the app writes it: under
/// the verb its surface declares, naming itself as the app whose write it is.
fn change(key: &str, value: &str) -> Vec<u8> {
    let mut document = automerge::AutoCommit::new();
    document
        .put(automerge::ROOT, key, value)
        .expect("the record takes the key");
    let acting = tilo_actions::Acting::by_app(APP);
    document.commit_with(
        automerge::transaction::CommitOptions::default().with_message(
            tilo_resource_store::Stamp {
                verb: tilo_resource_store::Stamp::TYPE_VERB.to_owned(),
                invoker: tilo_resource_store::Stamp::by(&acting.by),
                ..tilo_resource_store::Stamp::default()
            }
            .message(),
        ),
    );
    document.save_after(&[])
}

/// The app's note in the workspace, opened as a window of Notes opens one: naming the kind of
/// record it is, which the device founds it as.
async fn note(
    client: &CollabClient,
) -> Result<runtime_collab::RecordHandle, runtime_portal::NotAvailable> {
    let record = client.record(&channel(), NOTE);
    record.sealed().await?;
    Ok(record)
}

/// The device's store's answer to `command` about the channel's record.
async fn ask(
    channel: &runtime_collab::RecordHandle,
    command: &collab_types::store::wire::Command,
) -> collab_types::store::wire::Reply {
    let command = serde_json::to_vec(command).expect("a store command encodes");
    let reply = channel
        .resource_command(&command)
        .await
        .expect("the store answers the app");
    serde_json::from_slice(&reply).expect("the store's reply reads")
}

/// Hand the store the app's own change writing `value` under `key` .
async fn write(channel: &runtime_collab::RecordHandle, key: &str, value: &str) {
    let reply = ask(
        channel,
        &collab_types::store::wire::Command::RecordChange {
            changes: collab_types::store::wire::Bytes(change(key, value)),
            more: false,
            commit: None,
            record: None,
        },
    )
    .await;
    assert!(
        matches!(reply, collab_types::store::wire::Reply::Written),
        "the session takes the app's change: {reply:?}"
    );
}

/// The lists of a device whose app `app` declared it may invoke the workspace's actions, as an
/// installed Settings manifest does: the ceiling the daemon admits its calls against.
fn invoking(app: &str) -> Lists {
    Lists::fixed(AppLists {
        declared: [(
            app.to_owned(),
            tilo_app_host::app_actions::AppActionAccess {
                query: false,
                invoke: true,
            },
        )]
        .into(),
        ..AppLists::default()
    })
}

/// The record as the store holds it, every change of it read.
async fn record(channel: &runtime_collab::RecordHandle) -> automerge::AutoCommit {
    let collab_types::store::wire::Reply::RecordChanges {
        changes,
        next: None,
        ..
    } = ask(
        channel,
        &collab_types::store::wire::Command::RecordChanges {
            after: Vec::new(),
            from: 0,
            record: None,
        },
    )
    .await
    else {
        panic!("the store answers a small record's read with all its changes at once");
    };
    let mut document = automerge::AutoCommit::new();
    tilo_automerge::ApplyIncoming::load_incoming(&mut document, &changes.0)
        .expect("the changes load");
    document
}

/// What `document` holds under `key` .
fn written(document: &automerge::AutoCommit, key: &str) -> Option<String> {
    use automerge::ReadDoc as _;
    document
        .get(automerge::ROOT, key)
        .expect("the record reads")
        .and_then(|(value, _)| value.into_scalar().ok())
        .and_then(|scalar| scalar.into_string().ok())
}

/// The session's pass until the apps are done, as the session runs its loop.
fn until_the_apps_are_done<T>(session: &mut Session, received: &std::sync::mpsc::Receiver<T>) -> T {
    crate::common::wait_for(session, "the apps to finish their calls", |session| {
        session.settle_services();
        session
            .step(std::time::Duration::from_millis(1))
            .expect("step");
        match received.try_recv() {
            Ok(done) => Some(done),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                panic!("the apps' thread ended without finishing their calls")
            }
        }
    })
}

/// What the session answers to `message` on `handle` , as the status it leaves the invocation in.
async fn answered(
    handle: &runtime_collab::RecordHandle,
    message: tilo_actions::remote::RemoteActionMessage,
) -> tilo_actions::remote::ReceiptStatus {
    use tilo_actions::remote::{ReceiptStatus, RemoteActionFrame, RemoteActionMessage};
    let frame = RemoteActionFrame::new(message)
        .encode()
        .expect("a remote action encodes");
    let answer = handle
        .remote_action(&frame)
        .await
        .expect("the session answers the app");
    match RemoteActionFrame::decode(&answer)
        .expect("the answer decodes")
        .message
    {
        RemoteActionMessage::Receipt(receipt) => receipt.status,
        RemoteActionMessage::Update {
            state: Some(state), ..
        } => match state.update {
            tilo_actions::InvocationUpdate::Succeeded { output, .. } => {
                ReceiptStatus::Completed { output }
            }
            other => panic!("the invocation never succeeded: {other:?}"),
        },
        other => panic!("the session answered {other:?}"),
    }
}

/// Settings, the app the session launched, joins its workspace's channel and lists the desktop's
/// shortcuts through the session's services: the answer it gets back from the settings it holds.
fn settings_lists_shortcuts(wire: UnixStream) -> tilo_actions::remote::ReceiptStatus {
    use tilo_actions::remote::{
        InvokeArgument, InvokeRequest, RemoteActionMessage, RemoteActionTarget,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the app");
    runtime.block_on(async {
        let settings = client(wire);
        let handle = opened(&settings, &settings_channel())
            .await
            .expect("the app the session launched joins its workspace's channel");
        // The session's shortcuts reach the daemon a moment after it serves its seat: an app
        // asks again while the service it waits on starts, and so does this one.
        let deadline = std::time::Instant::now() + tilo_test_env::hang_bound();
        loop {
            let invocation = tilo_actions::InvocationId::new();
            let status = answered(
                &handle,
                RemoteActionMessage::Invoke(InvokeRequest {
                    asks: false,
                    invocation,
                    target: RemoteActionTarget {
                        provider: tilo_actions::remote::workspace_provider(WORKSPACE),
                        address: tilo_actions::ActionAddress::new("keyboard-shortcuts", "list"),
                    },
                    argument: InvokeArgument::None,
                    context: None,
                    confirmation: None,
                    on_behalf_of: None,
                    revision: None,
                    wait_ms: Some(5_000),
                    appearance: None,
                    signed: None,
                }),
            )
            .await;
            let status = if status.is_terminal() {
                status
            } else {
                answered(
                    &handle,
                    RemoteActionMessage::Observe {
                        correlation: 0,
                        invocation,
                        wait_ms: Some(5_000),
                        seen: None,
                    },
                )
                .await
            };
            let starting = matches!(
                &status,
                tilo_actions::remote::ReceiptStatus::Rejected {
                    error: tilo_actions::remote::ActionCallError::UnknownAction
                }
            );
            if !starting || std::time::Instant::now() >= deadline {
                return status;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
}

/// The settings `app` reads over the session's API, as the JSON document the session answered:
/// joined as the launch the session recorded for it.
fn settings_read(wire: UnixStream, app: &str) -> serde_json::Value {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the app");
    runtime.block_on(async {
        let client = client(wire);
        let handle = opened(&client, &document_channel(app))
            .await
            .expect("the app the session launched joins its workspace's channel");
        let view = handle
            .settings()
            .read(0)
            .await
            .expect("the session answers the app's settings");
        serde_json::from_slice(&view.document_json).expect("the settings view is JSON")
    })
}

/// What the apps found: the changes each read from the other.
struct Joined {
    first_reads: automerge::AutoCommit,
    second_reads: automerge::AutoCommit,
}

/// Two apps of this device, each on its own connection, both opening the workspace's record as
/// the device's person, each writing a change and reading the other's.
fn apps(first: UnixStream, second: UnixStream) -> Joined {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the apps");
    runtime.block_on(async {
        let first = client(first);
        let second = client(second);
        let first_record = note(&first)
            .await
            .expect("an app the session launched opens its workspace's record");
        let second_record = note(&second).await.expect("so does another");
        write(&first_record, "from-the-first", "hello").await;
        let heard = record(&second_record).await;
        write(&second_record, "from-the-second", "there").await;
        let answered = record(&first_record).await;

        Joined {
            first_reads: answered,
            second_reads: heard,
        }
    })
}

#[test]
fn two_apps_of_the_device_read_each_others_changes_of_its_workspaces_record() {
    let home = crate::common::private_home();
    let mut room = served(home.path(), Lists::default());
    room.played.start(&mut room.session, APP, WORKSPACE);
    let first = connect(&room.played, APP);
    let second = connect(&room.played, APP);

    let (done, received) = std::sync::mpsc::channel();
    let apps = std::thread::spawn(move || {
        let joined = apps(first, second);
        let _ = done.send(joined);
    });
    let joined = until_the_apps_are_done(&mut room.session, &received);
    apps.join().expect("the apps' thread");

    let heard = joined.first_reads;
    assert_eq!(
        written(&heard, "from-the-second").as_deref(),
        Some("there"),
        "the first app reads the change the second wrote"
    );
    let answered = joined.second_reads;
    assert_eq!(
        written(&answered, "from-the-first").as_deref(),
        Some("hello"),
        "and the second reads the first's"
    );
}

/// A session that keeps its state keeps its broker's admission journal, and still admits the app
/// its launcher started: Settings joins its workspace's channel, and the shortcuts it lists are the
/// settings this device holds.
#[test]
fn settings_lists_the_desktop_shortcuts_over_the_sessions_api() {
    use tilo_actions::remote::ReceiptStatus;
    let home = crate::common::private_home();
    let mut room = served(home.path(), invoking(SETTINGS));
    room.played.start(&mut room.session, SETTINGS, WORKSPACE);
    let wire = connect(&room.played, SETTINGS);

    let (done, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(settings_lists_shortcuts(wire));
    });
    let status = until_the_apps_are_done(&mut room.session, &received);

    let ReceiptStatus::Completed { output } = status else {
        panic!("Settings lists the desktop's shortcuts: {status:?}");
    };
    let value = output.value.expect("the list answers with its rows");
    let rows = value["shortcuts"]
        .as_array()
        .expect("the catalogue answers with its rows");
    assert!(!rows.is_empty(), "the desktop has shortcuts to list");
    assert!(
        rows.iter().any(|row| row["id"] == "open-terminal"
            && row["defaults"]
                .as_array()
                .is_some_and(|defaults| defaults.iter().any(|chord| chord == "Ctrl+Alt+T"))),
        "the desktop's own shortcuts are listed: {rows:?}"
    );
}

/// The device's settings app reaches every section of the settings document over the session's
/// API, because the app lists say its manifest declares the system reach; an app that declares
/// none reads the shared sections only.
#[test]
fn the_settings_app_the_app_lists_allow_reaches_every_section() {
    let settings = settings_of(SETTINGS, &[(SETTINGS, true)]);
    let notes = settings_of(APP, &[(APP, false)]);
    assert_eq!(
        settings["power"]["blank_minutes"], 7,
        "the device's settings app reads the whole document: {settings}"
    );
    assert!(
        notes.get("power").is_none(),
        "an app whose manifest declares no system reach reads the shared sections only: {notes}"
    );
}

/// What `app` reads of the settings over the session's API, in a session whose app lists say of
/// each of `declared` whether its manifest asks for the device's system settings reach.
fn settings_of(app: &str, declared: &[(&str, bool)]) -> serde_json::Value {
    use tilo_app_host::services::LaunchableApplication;
    let home = crate::common::private_home();
    // A section the session keeps and no app reads as a shared one: what only the device's own
    // settings app may see. It is set on a device whose session is not running, as `tilo` sets it
    // there: kept for the session that follows, and left at once for what the device's processes
    // read. A device whose session never ran has not named its key yet, so its sections stand
    // where the settings outside the session make them: `devices//settings/power`.
    settings_store::outside::set_on_this_device(
        &settings_store::placement::address(settings_store::power::SECTION, None, "").id,
        &settings_store::workspace::verb("blank_minutes"),
        &serde_json::json!(7),
    )
    .expect("the session keeps the power settings");
    let lists = AppLists {
        launchable: declared
            .iter()
            .map(|(package_id, asks)| LaunchableApplication {
                package_id: (*package_id).to_owned(),
                display_name: (*package_id).to_owned(),
                unconfined: false,
                offers: Vec::new(),
                capabilities: if *asks {
                    vec![settings_store::workspace::SET_EVERY_SETTING.to_owned()]
                } else {
                    Vec::new()
                },
                surface: None,
            })
            .collect(),
        ..AppLists::default()
    };
    let mut room = served(home.path(), Lists::fixed(lists));
    room.played.start(&mut room.session, app, WORKSPACE);
    let wire = connect(&room.played, app);
    let (done, received) = std::sync::mpsc::channel();
    let called = app.to_owned();
    std::thread::spawn(move || {
        let _ = done.send(settings_read(wire, &called));
    });
    until_the_apps_are_done(&mut room.session, &received)
}
