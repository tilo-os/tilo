//! What a person does in the moment before their own workspace's copy arrives on this device: the
//! shell already shows that workspace, which no device here holds yet. A look at the history in
//! that moment waits for the copy, and acts and reads there.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use serde_json::json;
use tilo_session::{Options, Session};
use tilo_session_core::desktop::state::ACTIVITY_APP;
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;

use crate::common::{HEIGHT, NOTES, WIDTH, wait_maybe};

/// A headless session on its own device's daemon, Notes installed on that device: what a person
/// sees when they sit down at their computer.
fn session(root: &std::path::Path) -> Session {
    crate::common::on_its_daemon_with_apps(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        &[NOTES],
        |device| Options {
            collab: false,
            state: Some(root.join("state")),
            asks: Some(crate::common::person_asked()),
            services: crate::common::seeded_apps_of(device),
            app_socket: tilo_session::AppSocket::At(root.join("app_wire.sock")),
            ..Options::default()
        },
    )
}

/// The workspace the shell shows, as the shell keeps it: the person's own, held here or not.
fn shown(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front")
}

/// The workspace the place of `app` stands in, as the shell publishes its layout: the window the
/// open made, whether its app has started in it yet or its place still says what is coming. The
/// shell names a place by its app once one runs and by the app's name while one comes.
fn place_in(session: &Session, app: &str, name: &str) -> Option<String> {
    let place = crate::common::places(session)
        .into_iter()
        .find(|place| place.shows == app || place.name == name)?;
    crate::common::strip(session, place.strip.parse().ok()?).map(|strip| strip.workspace)
}

/// The history opened before the person's own workspace's copy arrives reads it once a device
/// holds it: the view stays open, and its reading is a workspace's history, never nothing.
#[test]
fn a_history_opened_before_the_persons_workspace_arrives_reads_it_after() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = session(root.path());
    let pressed_in = shown(&session);
    session
        .invoke(
            CHROME_RESOURCE,
            "activity",
            json!({ "workspace": pressed_in, "view": "catch-up" })
                .as_object()
                .expect("an object"),
        )
        .expect("the history opens");
    let held = crate::common::wait_for(&mut session, "the workspace a device holds", |session| {
        session.workspace_in_front()
    });
    assert_eq!(
        pressed_in, held,
        "the history reads the workspace it was opened in"
    );
    let read = crate::common::wait_for(&mut session, "the history to read", |session| {
        session.settle_services();
        session
            .read("workspace.activity")
            .filter(|read| read.get("feed").is_some_and(|feed| !feed.is_null()))
    });
    assert!(
        read["feed"]["total"].is_number(),
        "the history reads the workspace's changes: {read}"
    );
    // The view a person sees stands in the person's own workspace, as its reading is that
    // workspace's history.
    let history =
        crate::common::wait_for(&mut session, "the history in that workspace", |session| {
            place_in(session, ACTIVITY_APP, "Activity").filter(|workspace| *workspace == held)
        });
    assert_eq!(history, held);
}

fn notes_cli(session: &mut Session, profile: &std::path::Path, args: &[&str]) -> serde_json::Value {
    use tilo_test_env::SpawnUnderEnvLock as _;
    let mut command = std::process::Command::new(tilo_test_env::sibling_binary("tilo-cli", "tilo"));
    let process = command
        .arg("--json")
        .args(args)
        .env("TILO_RUNTIME_PROFILE", profile)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn_locked()
        .expect("start the owner's CLI");
    let child = std::thread::spawn(move || process.wait_with_output().unwrap());
    wait_maybe(session, |_| child.is_finished().then_some(())).expect("the command finishes");
    let answer = child.join().unwrap();
    assert!(answer.status.success(), "the Notes command succeeds");
    serde_json::from_slice(&answer.stdout).unwrap()
}

fn notes_changes(
    session: &mut Session,
    minimum: usize,
) -> std::collections::BTreeMap<String, String> {
    wait_maybe(session, |s| {
        s.settle_services();
        let page = s.read("workspace.activity/feed~this~all-time~-~0")?;
        let changes = page["feed"]["entries"]
            .as_array()?
            .iter()
            .filter(|e| e["app"] == "Notes")
            .filter_map(|e| {
                Some((
                    e["id"].as_str()?.to_owned(),
                    e["change"].as_str()?.to_owned(),
                ))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        (changes.len() >= minimum).then_some(changes)
    })
    .expect("History reads the Notes changes")
}

/// The person's own device is turned off and on. The view is new, but a change
/// already committed to Notes still has the same identity in the workspace's History.
#[test]
fn a_note_keeps_its_history_entry_when_the_device_restarts() {
    use crate::common::{Device, dev_apps, device_daemon, device_home, start_daemon};

    let _settled = tilo_ui_base::motion::testing::settled();
    let home = device_home();
    let store = home.data().join("tilo-apps");
    dev_apps::install_named(&store, &[NOTES]);
    dev_apps::install_runtimes(&store.join("runtimes"));
    let device = device_daemon(home, Some("Garden Editor"));
    let state = tempfile::tempdir().expect("the session has its own state");
    let open = |device: &Device| {
        let mut session = device.session_with(Options {
            collab: false,
            state: Some(state.path().join("state")),
            app_socket: tilo_session::AppSocket::At(device.home.runtime().join("app_wire.sock")),
            ..Options::default()
        });
        crate::common::wait_for(&mut session, "the active workspace", |s| {
            s.workspace_in_front()
        });
        let workspace = shown(&session);
        session
            .invoke(
                CHROME_RESOURCE,
                "activity",
                json!({"workspace": workspace, "view": "explore"})
                    .as_object()
                    .unwrap(),
            )
            .expect("the history opens");
        wait_maybe(&mut session, |s| {
            place_in(s, ACTIVITY_APP, "Activity").filter(|id| *id == workspace)
        })
        .expect("the history in that workspace");
        session
    };
    let mut session = open(&device);
    let workspace = shown(&session);
    let create = |session: &mut Session, title: &str, body: &str| {
        let result = notes_cli(
            session,
            device.profile.path(),
            &["do", "notes#new_note", title, body],
        );
        assert_eq!(result["status"], "ok");
    };
    create(&mut session, "title=Seed list", "body=Radishes");
    // The first write creates the notebook and its first note. Only the next write
    // adds a single change to that existing resource.
    let initial = notes_changes(&mut session, 2);
    create(
        &mut session,
        "title=Garden inventory",
        "body=Mint and thyme",
    );
    let before = notes_changes(&mut session, initial.len() + 1);
    let mut added = before.keys().filter(|id| !initial.contains_key(*id));
    let id = added.next().unwrap();
    assert!(added.next().is_none());
    let verify = |session: &mut Session, device: &Device| {
        let note = notes_cli(
            session,
            device.profile.path(),
            &["read", "notes/Garden inventory"],
        );
        assert_eq!(note["fields"]["fields"]["body"], "Mint and thyme");
        wait_maybe(session, |s| {
            s.settle_services();
            let range = s.read(&format!("workspace.activity/range~{id}~{id}"))?;
            let detail = &range["detail"];
            if detail["gone"] != false {
                return None;
            }
            detail["resources"].as_array().cloned()
        })
        .expect("History shows the saved range")
    };
    let targets = verify(&mut session, &device);
    assert!(!targets.is_empty());
    drop(session);
    let Device {
        daemon,
        person,
        home,
        profile,
    } = device;
    daemon.stop().expect("the device stops");
    let daemon = start_daemon(profile.path());
    assert_eq!(daemon.person(tilo_test_env::hang_bound()).unwrap(), person);
    let restarted = Device {
        daemon,
        person,
        home,
        profile,
    };
    let mut session = open(&restarted);
    assert_eq!(shown(&session), workspace);
    assert_eq!(notes_changes(&mut session, before.len()), before);
    assert_eq!(verify(&mut session, &restarted), targets);
}
