//! What the person copied is the session's own reading: the panel the session runs itself reads it
//! over the wire, and an app whose package declares none of it is refused the reading, as it is
//! refused an action.
//!
//! The session is a computer's, the shell of a device daemon of its own, and both apps are
//! launches the daemon decides: the panel is a program the person's computer has, which the
//! session runs itself, and the app is a package it starts in the launcher's sandbox.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              lives until the app it serves is done"
)]

use std::sync::Arc;
use std::time::Duration;

use runtime_collab::CollabClient;
use tilo_compositor::clipboard_history::TEXT_MIME;
use tilo_compositor::{OutputConfig, Selection};
use tilo_session::{AppSocket, CLIPBOARD_RESOURCE, Launches, Options, Session};

use crate::common::played_app::Played;

/// The panel the person's device shows the session's own state in: a program of the computer's,
/// which the session runs itself, as Quick Settings is a session's surface.
const PANEL: &str = "so.tilo.quick-settings";
/// An app of its own: a package the session starts in the launcher's sandbox, which reads what it
/// declares and not the person's state.
const APP: &str = "so.tilo.notes";

/// A session as a computer starts one: the shell of a device daemon of its own, its app wire on
/// `root` 's socket, its apps started through the launcher this test stands in, and the workspace
/// the daemon holds in front.
fn session(root: &std::path::Path, launches: Arc<Launches>) -> (Session, String, Played) {
    let played = std::cell::RefCell::new(None);
    let mut session = crate::common::on_its_daemon_with(
        &[OutputConfig::new("HEADLESS-1", 1280, 720)],
        |device| {
            // The app that declares none of the session's readings is a package this computer has
            // installed: the daemon starts it from the store it reads, and the session plans the
            // launch from the same one.
            let installed = crate::common::dev_apps::install_named(&device.store(), &[APP]);
            assert_eq!(
                installed,
                [APP],
                "the app this session starts is installed on this computer"
            );
            // The launcher stands in for the computer's own, so the apps it starts are this test's
            // children: made once this computer's home is, where the identity socket they reach is
            // served.
            let made = Played::new(root, Arc::clone(&launches), &root.join("app.sock"));
            let options = made.starting(Options {
                // This computer's own store serves its workspaces: nothing here waits on a peer
                // network for what the person's own device holds.
                collab: false,
                state: Some(root.join("state")),
                app_socket: AppSocket::At(root.join("app.sock")),
                ..Options::default()
            });
            *played.borrow_mut() = Some(made);
            options
        },
    );
    // The app runs in the workspace the device holds, which is the workspace it reads the session's
    // resources in.
    let workspace =
        crate::common::wait_for(&mut session, "the workspace a device holds", |session| {
            session.workspace_in_front()
        });
    (
        session,
        workspace,
        played.into_inner().expect("the played apps"),
    )
}

/// What the app read of the clipboard: its reading now, and the first one its watch delivered,
/// each the refusal when the session refused it. A watch that delivered nothing is `Ok(None)`.
#[derive(Debug)]
struct Seen {
    snapshot: Result<Option<String>, String>,
    watched: Result<Option<String>, String>,
}

/// How long a watch is given to deliver its first reading: a reading the session refuses never
/// comes, and the daemon asks again rather than answering a refusal.
const DELIVERED: Duration = Duration::from_secs(5);

/// The app's side of the wire: the connection the launch handed its process, then a read and a
/// watch of the clipboard.
fn app(played: &Played, id: &str, workspace: &str, seen: &std::sync::mpsc::Sender<Seen>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime for the app");
    runtime.block_on(async {
        let workspace = uuid::Uuid::parse_str(workspace).expect("a workspace id");
        let (stream, _identity) = played
            .open(id, workspace)
            .unwrap_or_else(|why| panic!("the app's connection: {why}"));
        stream
            .set_nonblocking(true)
            .expect("the connection is ready for the runtime");
        let stream = tokio::net::UnixStream::from_std(stream).expect("a runtime stream");
        let (reader, writer) = stream.into_split();
        let (client, carrying) = CollabClient::over(reader, writer);
        tokio::spawn(carrying);
        let services = client.services();
        let snapshot = match services.snapshot(CLIPBOARD_RESOURCE).await {
            Ok(snapshot) => Ok(snapshot.reading),
            Err(error) => Err(error.to_string()),
        };
        let watched = match services.watch(CLIPBOARD_RESOURCE).await {
            Ok(readings) => match tokio::time::timeout(DELIVERED, readings.read()).await {
                Ok(Ok(reading)) => Ok(reading.reading),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_never) => Ok(None),
            },
            Err(error) => Err(error.to_string()),
        };
        let _ = seen.send(Seen { snapshot, watched });
    });
}

/// The session's pass until the app is done, as the session runs its loop.
fn until_the_app_is_done(session: &mut Session, seen: &std::sync::mpsc::Receiver<Seen>) -> Seen {
    crate::common::wait_for(session, "the app to finish its calls", |session| {
        session.settle_services();
        session.step(std::time::Duration::from_millis(1)).unwrap();
        seen.try_recv().ok()
    })
}

/// Copy `text` in the app in front, and let the clipboard keep it.
fn copy(session: &mut Session, text: &str) {
    session
        .compositor()
        .set_selection(
            Selection::Clipboard,
            vec![(TEXT_MIME.to_owned(), text.as_bytes().to_vec())],
        )
        .expect("the app copies");
    for _ in 0..5 {
        session.step(Duration::from_millis(1)).expect("step");
    }
}

/// What the person copied reaches the panel's launch, and an app whose package declares none of it
/// reads nothing.
#[test]
fn the_panel_reads_what_the_person_copied_and_an_app_is_refused_it() {
    let root = crate::common::private_home();
    let (mut session, workspace, played) = session(root.path(), Arc::new(Launches::default()));
    copy(&mut session, "the copied line");

    // The panel is a program the session runs itself, as it runs a surface of its own: the person's
    // own programs read the person's clipboard, though it belongs to no app.
    played.start_host(&mut session, PANEL, &workspace);
    let (panel_sent, panel_received) = std::sync::mpsc::channel();
    let panel_seen = std::thread::scope(|scope| {
        scope.spawn(|| app(&played, PANEL, &workspace, &panel_sent));
        until_the_app_is_done(&mut session, &panel_received)
    });

    // The app that declares none of it is refused as it asks.
    played.start(&mut session, APP, &workspace);
    let (sent, received) = std::sync::mpsc::channel();
    let app_seen = std::thread::scope(|scope| {
        scope.spawn(|| app(&played, APP, &workspace, &sent));
        until_the_app_is_done(&mut session, &received)
    });

    let reading = panel_seen
        .snapshot
        .as_ref()
        .expect("the panel reads what the person copied")
        .as_deref()
        .expect("what the person copied is a reading");
    let copies: serde_json::Value = serde_json::from_str(reading).expect("a reading is JSON");
    let listed = copies["copies"]
        .as_array()
        .expect("the copies are a list")
        .iter()
        .any(|copy| copy["text"] == serde_json::json!("the copied line"));
    assert!(listed, "the line the person copied is the panel's to list");
    let watched = panel_seen
        .watched
        .as_ref()
        .expect("the panel watches the clipboard")
        .as_deref()
        .expect("the watch begins at a reading");
    assert_eq!(
        watched, reading,
        "the panel's watch begins where the reading stands"
    );
    // The app that declares none of it is refused as it asks: the session answers a read on its
    // own pass, and what the app's signed manifest declares decides it there. Its watch never
    // delivers the person's copies either.
    let refusal = app_seen
        .snapshot
        .as_ref()
        .expect_err("an ordinary app is refused the reading");
    assert!(
        refusal.contains("does not declare"),
        "refused as a reading neither the session's own program nor the app's manifest grants: \
         {refusal}"
    );
    assert!(
        !matches!(app_seen.watched, Ok(Some(_))),
        "the person's copies never reach an app that declared none of them: {:?}",
        app_seen.watched
    );
}

/// A session with nobody attached: what the verbs of the clipboard can be invoked on directly.
fn plain_session() -> Session {
    Session::headless(
        Options::default(),
        &[OutputConfig::new("HEADLESS-1", 1280, 720)],
    )
    .expect("session")
}

/// The history as its reading lists it: each copy's key, its text and whether the person keeps it,
/// newest first.
fn listed(session: &Session) -> Vec<(String, Option<String>, bool)> {
    session
        .read(CLIPBOARD_RESOURCE)
        .expect("the session publishes the clipboard")["copies"]
        .as_array()
        .expect("the history is a list")
        .iter()
        .map(|copy| {
            (
                copy["key"].as_str().expect("a key").to_owned(),
                copy["text"].as_str().map(str::to_owned),
                copy["pinned"].as_bool().expect("a pin"),
            )
        })
        .collect()
}

/// The key of the copy whose text is `text` .
fn key_of(session: &Session, text: &str) -> String {
    listed(session)
        .into_iter()
        .find(|(_, copied, _)| copied.as_deref() == Some(text))
        .map_or_else(|| panic!("{text} is not in the history"), |(key, _, _)| key)
}

fn invoke(session: &mut Session, action: &str, arguments: serde_json::Value) {
    session
        .invoke(
            CLIPBOARD_RESOURCE,
            action,
            &serde_json::from_value(arguments).expect("an object of arguments"),
        )
        .unwrap_or_else(|error| panic!("{action}: {error}"));
}

/// What the person does with the history is what the clipboard resource offers: keeping a copy,
/// dropping one, and clearing the rest.
#[test]
fn the_history_is_pinned_removed_and_cleared_through_its_published_verbs() {
    let mut session = plain_session();
    // The history is the device's, kept across sessions: what this test copied is named so a run
    // never reads another's copies.
    let kept_text = format!("keep me {}", std::process::id());
    let dropped_text = format!("let me go {}", std::process::id());
    copy(&mut session, &kept_text);
    copy(&mut session, &dropped_text);
    let kept = key_of(&session, &kept_text);
    let dropped = key_of(&session, &dropped_text);

    invoke(
        &mut session,
        "pin",
        serde_json::json!({ "copy": kept, "pinned": true }),
    );
    assert!(
        listed(&session).contains(&(kept.clone(), Some(kept_text.clone()), true)),
        "the copy the person kept is pinned: {:?}",
        listed(&session)
    );

    invoke(
        &mut session,
        "remove",
        serde_json::json!({ "copy": dropped }),
    );
    assert!(
        !listed(&session).iter().any(|(key, _, _)| *key == dropped),
        "the copy they dropped is gone: {:?}",
        listed(&session)
    );

    invoke(&mut session, "clear", serde_json::json!({}));
    let left = listed(&session);
    assert!(
        left.contains(&(kept, Some(kept_text), true)),
        "clearing the history keeps what the person pinned: {left:?}"
    );
    assert!(
        left.iter().all(|(_, _, pinned)| *pinned),
        "nothing the person did not pin is kept: {left:?}"
    );
}

/// A picture larger than a pipe holds, copied on a device, is in the person's clipboard history,
/// and is a record of their own workspace, as their next device reads it: the record names the
/// picture's bytes by their content, at their whole size, and carries none of them.
#[test]
fn a_picture_copied_is_a_record_the_persons_devices_read() {
    use collab_types::store::wire::{Command, Reply};
    use runtime_collab::wire::shell::{ShellCall, ShellReply};
    use settings_store::clipboard_history::{CopyRecord, KIND, record_id};

    let root = crate::common::private_home();
    // The device's content shelf, where a record's bytes are kept as any record's pictures are.
    let blobs = root.path().join("blobs.sock");
    let _content = tilo_runtime::profile::MediaHost::start(&root.path().join("store"), &blobs)
        .expect("the device serves its content");
    let person = std::cell::RefCell::new(None);
    let mut session = crate::common::on_its_daemon_with(
        &[OutputConfig::new("HEADLESS-1", 1280, 720)],
        |device| {
            *person.borrow_mut() =
                Some((crate::common::person_shell(device), device.person.clone()));
            Options {
                collab: false,
                state: Some(root.path().join("state")),
                content_socket: Some(blobs.clone()),
                ..Options::default()
            }
        },
    );
    let (shell, person) = person.into_inner().expect("the device's person");
    let picture: Vec<u8> = (0..200 * 1024u32)
        .map(|at| u8::try_from(at % 251).unwrap())
        .collect();
    // An app copies it through the session's clipboard, as an app with no display of its own
    // does, and goes at once, as a copy from the command line does.
    let socket = launcher::services::socket_for(launcher::services::CLIPBOARD_SERVICE);
    let app = tilo_clipboard::service::connect_session(&socket).expect("the clipboard serves");
    assert!(
        tilo_clipboard::service::Connected::connect(app)
            .expect("the clipboard answers")
            .copy("image/png", &picture),
        "the clipboard takes the picture"
    );
    let key = tilo_compositor::clipboard_history::Copy::new("image/png", picture, 0).key();
    crate::common::wait_for(&mut session, "the picture in the history", |session| {
        listed(session)
            .iter()
            .any(|(listed, _, _)| *listed == key)
            .then_some(())
    });

    // The person as their actor names them: their key, in hex, after what kind of actor it is.
    let person: [u8; 32] = hex::decode(person.rsplit(':').next().unwrap_or_default())
        .expect("the person's key is hex")
        .try_into()
        .expect("a key of 32 bytes");
    let workspace = tilo_server_protocol::servers::person_workspace_id(&person);
    let record = crate::common::wait_for(&mut session, "the picture's record", |_| {
        let command = serde_json::to_string(&Command::Contents {
            kind: KIND.to_owned(),
            ids: vec![record_id(&key)],
        })
        .expect("a command encodes");
        let Ok(ShellReply::Resources(Ok(answer))) = shell.ask_blocking(ShellCall::Resources {
            workspace: workspace.clone(),
            app: settings_store::workspace::SURFACE_APP.to_owned(),
            command,
        }) else {
            return None;
        };
        match serde_json::from_str(&answer).expect("the daemon's answer reads") {
            Reply::Contents(mut contents) => contents
                .pop()
                .flatten()
                .map(|content| serde_json::from_value::<CopyRecord>(content).expect("a copy")),
            other => panic!("the daemon answered {other:?}"),
        }
    });
    assert_eq!(record.mime, "image/png");
    assert_eq!(
        record.size,
        200 * 1024,
        "the record names the picture whole"
    );
    assert!(
        record.content.len() < 256,
        "the record names the bytes and carries none of them: {} bytes",
        record.content.len()
    );
    // The workspace reads the record as naming the picture's bytes, which is what hands them to
    // the person's other devices.
    assert!(
        tilo_resource::Bytes::stored_address(&record.content).is_some(),
        "the workspace reads the record as naming the picture's bytes: {}",
        record.content
    );
}
