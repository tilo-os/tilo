//! The owner's control socket on a headless session: what the account whose desktop this is
//! drives with its own scripts — the action model and the state it shows — and nothing else,
//! with nothing invoked and nothing shown of what the lock covers while the screen is locked.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tilo_actions::remote::{RemoteActionMessage, RemoteActionTarget};

use crate::common::{action_answer, action_frame, invoking, listing, refused};
use tilo_desktop_model::{
    Layout, Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth, Workspace, WorkspaceId,
};
use tilo_session::{Options, Session};

const PERSON: &str = "Pat";
/// The window the shell shows: what the lock must not tell the owner's socket about.
const TITLE: &str = "Groceries";

/// The ops only a development session's test-control socket answers: synthetic input, the hosted
/// surfaces' controls, the fixtures and a picture of the screen.
const DEV_ONLY: [&str; 17] = [
    "click_at",
    "click_named",
    "drag",
    "key",
    "key_down",
    "key_up",
    "list_targets",
    "modifiers",
    "pinch",
    "pointer_button",
    "pointer_move",
    "scroll",
    "search_rows",
    "snapshot",
    "swipe",
    "type",
    "unlock",
];

/// Run frames until `done` holds; `false` when it never did.
fn reached(session: &mut Session, mut done: impl FnMut(&mut Session) -> bool) -> bool {
    crate::common::reached(session, |session| done(session))
}

/// An action no provider publishes.
fn missing() -> RemoteActionTarget {
    RemoteActionTarget {
        provider: "nothing".to_owned(),
        address: tilo_actions::ActionAddress::new("nowhere:missing", "missing"),
    }
}

/// Send `request` on the socket at `socket` as `tilo-control` does, running the session until it
/// answers.
fn ask(session: &mut Session, socket: &Path, request: &Value) -> Value {
    let socket = socket.to_path_buf();
    let request = request.to_string();
    let (answer, answered) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&socket).expect("the control socket");
        stream
            .write_all(format!("{request}\n").as_bytes())
            .expect("the socket reads");
        let mut line = String::new();
        BufReader::new(stream)
            .read_line(&mut line)
            .expect("an answer");
        answer
            .send(serde_json::from_str::<Value>(&line).expect("a JSON answer"))
            .unwrap();
    });
    crate::common::wait_for(session, "the control socket's answer", |_| {
        answered.try_recv().ok()
    })
}

/// The shell the session starts on: one workspace with one window in front.
fn layout_tree() -> Layout {
    let tabs = vec![Tab {
        id: 20,
        title: TITLE.into(),
        tile: TileContent::LocalApp {
            app_id: "so.tilo.notes".into(),
            label: TITLE.into(),
            note: String::new(),
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    }];
    let group = WindowGroup {
        id: 3,
        active_tab: tabs[0].id,
        tabs,
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    };
    let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Work");
    workspace.strips = vec![Strip {
        id: StripId(2),
        name: "Main".into(),
        window_groups: vec![group],
    }];
    let mut tree = Layout {
        active: workspace.id(),
        workspaces: vec![workspace],
        ..Default::default()
    };
    tree.active_strip
        .insert(WorkspaceId::from_u128(1), StripId(2));
    tree.active_group.insert(StripId(2), 3);
    tree
}

/// The headless session: its shell with one window on it and both control sockets.
fn session(root: &Path) -> Session {
    let mut session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        test_control: Some(root.join("test-control.sock")),
        admin_control: Some(root.join("admin-control.sock")),
        ..Options::default()
    });
    session.handle().replace_tree(layout_tree());
    session.step(Duration::from_millis(1)).expect("a turn");
    session
}

fn run_cli(session: &mut Session, root: &Path, args: &[&str]) -> std::process::Output {
    use tilo_test_env::SpawnUnderEnvLock as _;
    let mut command = std::process::Command::new(tilo_test_env::sibling_binary("tilo-cli", "tilo"));
    command
        .args(args)
        .env_clear()
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .current_dir(root);
    // The daemon fixture owns the environment lock on this thread.
    // Only draining the pipes and waiting for exit can move off the session loop.
    let process = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn_locked()
        .unwrap();
    let child = std::thread::spawn(move || process.wait_with_output().unwrap());
    crate::common::wait_for(session, format!("tilo {args:?}"), |_| {
        child.is_finished().then_some(())
    });
    child.join().unwrap()
}

#[test]
fn the_owners_cli_creates_a_note_in_the_desktops_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let dir = root.path().join(tilo_paths::login::SESSION_DIR);
    std::fs::create_dir(&dir).unwrap();
    let mut fixture = crate::common::linked::Builder::installing(crate::common::NOTES)
        .start_with_admin_control(Some(dir.join("admin-control.sock")));
    let opened = run_cli(&mut fixture.session, root.path(), &["open", "notes"]);
    assert!(opened.status.success(), "{opened:?}");
    fixture.until_published(crate::common::NOTES);
    let offered = run_cli(
        &mut fixture.session,
        root.path(),
        &["--json", "action", "list", "new note"],
    );
    assert!(offered.status.success(), "{offered:?}");
    let actions: Value = serde_json::from_slice(&offered.stdout).unwrap();
    assert!(
        actions["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["path"]
                .as_str()
                .is_some_and(|path| path.ends_with("#new_note") || path.ends_with("#new-note"))),
        "{actions}"
    );
    let made = run_cli(
        &mut fixture.session,
        root.path(),
        &["do", "notes#new-note", "title=Packing list", "--json"],
    );
    assert!(made.status.success(), "{made:?}; offered: {offered:?}");
    let answer: Value = serde_json::from_slice(&made.stdout).unwrap();
    assert_eq!(answer["status"], "ok", "{answer}");
    let listed = run_cli(
        &mut fixture.session,
        root.path(),
        &["--json", "action", "list", "Packing list"],
    );
    assert!(listed.status.success(), "{listed:?}");
    let found: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(
        found["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["label"]
                .as_str()
                .is_some_and(|label| label.contains("Packing list"))),
        "{found}"
    );
}

/// An SSH login has the runtime directory but no graphical environment. Drive
/// the same window through the installed command's walk before and after lock.
#[test]
fn the_owners_cli_obeys_the_desktop_lock() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let dir = root.path().join(tilo_paths::login::SESSION_DIR);
    std::fs::create_dir(&dir).unwrap();
    let mut session = session(&dir);
    let run = |session: &mut Session, args: &[&str]| run_cli(session, root.path(), args);
    let listed = run(&mut session, &["action", "list", TITLE]);
    assert!(
        listed.status.success() && String::from_utf8_lossy(&listed.stdout).contains(TITLE),
        "{listed:?}"
    );

    session.compositor().lock_now().unwrap();
    assert!(reached(&mut session, |session| session
        .compositor()
        .locked()));
    session.step(Duration::from_millis(1)).unwrap();
    let close = ["do", "desktop:tab:20#close-tab"];
    let denied = run(&mut session, &close);
    assert!(!denied.status.success(), "{denied:?}");

    session.compositor().unlock().unwrap();
    assert!(reached(&mut session, |session| !session
        .compositor()
        .locked()));
    session.step(Duration::from_millis(1)).unwrap();
    let owner = dir.join("admin-control.sock");
    let windows = json!({"op": "windows"});
    assert_eq!(
        ask(&mut session, &owner, &windows)["answer"]["windows"][0]["title"],
        TITLE
    );
    let closed = run(&mut session, &close);
    assert!(closed.status.success(), "{closed:?}");
    assert_eq!(
        ask(&mut session, &owner, &windows)["answer"]["windows"],
        json!([])
    );
}

/// The owner's socket serves the action model and the state it shows, and refuses every op only a
/// development session's socket answers.
#[test]
fn the_owner_socket_serves_the_action_model_and_the_state_it_shows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let owner = root.path().join("admin-control.sock");
    let dev = root.path().join("test-control.sock");
    let mut session = session(root.path());

    // A person's own scripts drive the desktop through the model it publishes: the actions it lists
    // and invokes, and the state it shows.
    let listed = ask(&mut session, &owner, &listing(""));
    assert!(
        !crate::common::listed(&listed).is_empty(),
        "the actions are listed: {listed}"
    );
    let invoked = ask(&mut session, &owner, &invoking(&missing(), &json!({})));
    assert_eq!(
        refused(&invoked),
        Some("unknown_action"),
        "the socket invokes through the broker, which says no such action: {invoked}"
    );
    let invocation = tilo_actions::InvocationId::new();
    let status = ask(
        &mut session,
        &owner,
        &action_frame(RemoteActionMessage::Observe {
            correlation: 1,
            invocation,
            wait_ms: None,
            seen: None,
        }),
    );
    assert!(
        matches!(
            action_answer(&status),
            RemoteActionMessage::Update { state: None, .. }
        ),
        "the socket follows an invocation, and knows of none it never started: {status}"
    );
    let cancelled = ask(
        &mut session,
        &owner,
        &action_frame(RemoteActionMessage::Cancel { invocation }),
    );
    assert!(
        matches!(
            action_answer(&cancelled),
            RemoteActionMessage::CancelResponse { result: Err(_), .. }
        ),
        "the socket cancels an invocation, and none it never started: {cancelled}"
    );
    let state = ask(&mut session, &owner, &json!({"op": "state_dump"}));
    assert_eq!(state["state"]["chrome"]["session_locked"], false, "{state}");
    assert!(
        state["state"]["workspace_tree"].is_object(),
        "the shell is shown while it is unlocked: {state}"
    );
    let windows = ask(&mut session, &owner, &json!({"op": "windows"}));
    assert_eq!(
        windows["answer"]["windows"][0]["title"], TITLE,
        "the windows are shown while the shell is unlocked: {windows}"
    );
    assert_eq!(
        ask(&mut session, &owner, &json!({"op": "watch"})),
        json!({"ok": {}}),
        "the socket streams the state it shows"
    );
    assert_eq!(
        ask(
            &mut session,
            &owner,
            &json!({"op": "watch", "watching": false})
        ),
        json!({"ok": {}})
    );

    // Every op that reaches into the seat — injected input, screenshots of the person's screen, the
    // hosted surfaces' controls, the fixtures — is refused there, by name.
    for op in DEV_ONLY {
        let refused = ask(&mut session, &owner, &json!({"op": op}));
        assert_eq!(
            refused["error"]["code"], "not_permitted",
            "{op} is not the owner's socket's: {refused}"
        );
        assert!(
            refused["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(op)),
            "{op} is named in its refusal: {refused}"
        );
        // The development socket is unchanged: the same op reaches what answers it.
        let dev_answer = ask(&mut session, &dev, &json!({"op": op}));
        assert_ne!(
            dev_answer["error"]["code"], "not_permitted",
            "a development session answers {op}: {dev_answer}"
        );
    }
    // The test identity is a development fixture too, and the owner's socket mints none.
    let minted = ask(
        &mut session,
        &owner,
        &json!({"op": "provision_test_identity"}),
    );
    assert_eq!(minted["error"]["code"], "not_permitted", "{minted}");

    // An op the protocol does not answer is unsupported on both sockets, and each names its own.
    let unknown = ask(&mut session, &owner, &json!({"op": "nonsense"}));
    assert_eq!(unknown["error"]["code"], "unsupported", "{unknown}");
    let message = unknown["error"]["message"].as_str().unwrap();
    assert!(!message.contains("`snapshot`"), "{unknown}");
    assert!(message.contains("`state_dump`"), "{unknown}");
}

/// A locked session invokes nothing through the owner's socket, and shows nothing of what the lock
/// covers — while the development socket, which drives the seat, still sees the shell.
#[test]
fn a_locked_session_invokes_nothing_through_the_owner_socket() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let owner = root.path().join("admin-control.sock");
    let dev = root.path().join("test-control.sock");
    let mut session = session(root.path());

    session.compositor().lock_now().expect("the screen locks");
    assert!(
        reached(&mut session, |session| session.compositor().locked()),
        "the session is locked"
    );
    // A pass more, so the socket reads the lock the frame was drawn under.
    session.step(Duration::from_millis(1)).expect("a turn");

    let invoked = ask(&mut session, &owner, &invoking(&missing(), &json!({})));
    assert!(
        refused(&invoked).is_some() && invoked.to_string().contains("locked"),
        "the owner's socket invokes nothing while the screen is locked: {invoked}"
    );
    // The socket answers the listing while locked, with nothing offered: the same lock that
    // hides the windows and the workspace tree leaves the shell's catalogue empty.
    let listed = ask(&mut session, &owner, &listing(""));
    assert!(
        crate::common::listed(&listed).is_empty(),
        "a locked shell offers no actions: {listed}"
    );
    // The state it shows carries nothing the lock hides: no windows, no workspaces, no titles.
    let locked = ask(&mut session, &owner, &json!({"op": "state_dump"}));
    assert_eq!(
        locked["state"]["chrome"]["session_locked"], true,
        "{locked}"
    );
    assert_eq!(
        locked["state"]["workspace_tree"],
        Value::Null,
        "nothing of the shell is shown while it is locked: {locked}"
    );
    assert_eq!(locked["state"]["held_workspaces"], json!([]), "{locked}");
    assert!(
        !locked.to_string().contains(TITLE),
        "no title of a window is shown while it is locked: {locked}"
    );
    let windows = ask(&mut session, &owner, &json!({"op": "windows"}));
    assert_eq!(
        windows["answer"]["windows"],
        json!([]),
        "no window is listed while the screen is locked: {windows}"
    );
    let watcher = ask(&mut session, &owner, &json!({"op": "watch"}));
    assert_eq!(watcher, json!({"ok": {}}), "{watcher}");
    assert_eq!(
        ask(
            &mut session,
            &owner,
            &json!({"op": "watch", "watching": false})
        ),
        json!({"ok": {}})
    );

    // The development socket drives the seat it was started for: it sees the shell it drives.
    let driven = ask(&mut session, &dev, &json!({"op": "state_dump"}));
    assert!(
        driven["state"]["workspace_tree"].is_object(),
        "a development socket sees the locked shell: {driven}"
    );

    unlock_through_the_development_socket(&mut session, root.path(), &dev, &owner);
}

/// A tool that drives the display unlocks the session the one way it unlocks — and no picture
/// leaves the session while it is locked, not even through the development socket that drives it.
fn unlock_through_the_development_socket(
    session: &mut Session,
    root: &Path,
    dev: &Path,
    owner: &Path,
) {
    let locked_png = root.join("locked.png");
    let shot = ask(
        session,
        dev,
        &json!({"op": "snapshot", "path": locked_png.to_string_lossy()}),
    );
    assert_eq!(
        shot["error"]["code"], "session_locked",
        "a locked session takes no picture: {shot}"
    );
    assert!(
        !locked_png.exists(),
        "nothing was written for the refused picture"
    );

    // The screen leaves and the lock comes down with it, as for an accepted password.
    let unlocked = ask(session, dev, &json!({"op": "unlock"}));
    assert_eq!(
        unlocked,
        json!({"ok": {"locked": false, "was_locked": true}}),
        "the lock comes down"
    );
    assert!(
        reached(session, |session| !session.compositor().locked()),
        "the session is unlocked"
    );
    let again = ask(session, dev, &json!({"op": "unlock"}));
    assert_eq!(
        again["ok"]["was_locked"], false,
        "a session already unlocked is left as it is: {again}"
    );
    session.step(Duration::from_millis(1)).expect("a turn");
    let shown = ask(session, owner, &json!({"op": "state_dump"}));
    assert!(
        shown["state"]["workspace_tree"].is_object(),
        "the shell is shown again once it is unlocked: {shown}"
    );
    let listed = ask(session, owner, &listing(""));
    assert!(
        !crate::common::listed(&listed).is_empty(),
        "the actions are listed again once it is unlocked: {listed}"
    );
    let unlocked_png = root.join("unlocked.png");
    let shot = ask(
        session,
        dev,
        &json!({"op": "snapshot", "path": unlocked_png.to_string_lossy()}),
    );
    assert_eq!(
        shot,
        json!({"ok": {"frame": 0}}),
        "the picture is taken once the session is unlocked"
    );
    assert!(unlocked_png.exists(), "the picture is written");
    let invoked = ask(session, owner, &invoking(&missing(), &json!({})));
    assert_eq!(
        refused(&invoked),
        Some("unknown_action"),
        "the socket invokes again once the screen is unlocked: {invoked}"
    );
}

/// The chrome advertises its shortcuts by the table's own ids, and a person's socket runs an
/// advertised one: asking for a shortcut the shell publishes is never answered as an action that
/// does not exist.
#[test]
fn the_owner_socket_runs_an_advertised_desktop_shortcut() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let owner = root.path().join("admin-control.sock");
    let mut session = session(root.path());
    session.compositor().unlock().expect("the screen unlocks");
    assert!(
        reached(&mut session, |session| !session.compositor().locked()),
        "the session is unlocked"
    );
    session.step(Duration::from_millis(1)).expect("a turn");

    let listed = ask(&mut session, &owner, &listing("shortcut"));
    let advertised = crate::common::listed(&listed)
        .into_iter()
        .filter_map(|row| {
            Some(RemoteActionTarget {
                provider: row.provider,
                address: row.action?.address,
            })
        })
        .find(|target| {
            target.address.resource == "desktop:chrome" && target.address.action == "shortcut"
        })
        .unwrap_or_else(|| panic!("the chrome advertises its shortcut action: {listed}"));

    // `tab_menu` is a shortcut of the table, and the shell runs it.
    let invoked = ask(
        &mut session,
        &owner,
        &invoking(&advertised, &json!({"action": "tab_menu"})),
    );
    assert_eq!(refused(&invoked), None, "the shell runs it: {invoked}");

    // A step the shell does not publish is told apart from one it would not run: a caller reads
    // that no such action exists, rather than that its own authority was refused.
    let unpublished = RemoteActionTarget {
        provider: advertised.provider,
        address: tilo_actions::ActionAddress::new("desktop:chrome", "not-a-shortcut"),
    };
    let missing = ask(&mut session, &owner, &invoking(&unpublished, &json!({})));
    assert_eq!(
        refused(&missing),
        Some("unknown_action"),
        "an address the shell publishes nothing at says so: {missing}"
    );
}
