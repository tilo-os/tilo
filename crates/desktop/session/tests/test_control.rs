//! The development session as `dist/dev/nested-session.sh` runs it: seen through the test-control
//! socket `tilo-control snapshot` writes a PNG over, with the tilolang apps seeded, and ending on
//! SIGTERM as it ends on its own.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a rectangle the test measured in the output it drew is within that output"
)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tilo_compositor::KeyRepeat;
use tilo_desktop_model::{
    Layout, Strip, StripId, WindowGroup, WindowWidth, Workspace, WorkspaceId,
};
use tilo_session::{Options, Session};
use tilo_session_core::desktop::verbs::{SEARCH_RESOURCE, SHELL_RESOURCE};
use tilo_test_env::DiesWithTheTest as _;
use tilo_test_env::SpawnUnderEnvLock as _;

use crate::common::tree::window;
use crate::common::{CANVAS, HEIGHT, PERSON, WIDTH, control as ask, private_home, reached};

/// Click the shell's control `name` through the test-control socket, as the person does: the
/// socket takes the click, and what it presses is what stands there.
fn click(session: &mut Session, socket: &Path, name: &str) {
    let (x, y, w, h) = session
        .shell_control(name)
        .unwrap_or_else(|| panic!("the shell shows {name}: {:?}", session.accessible_labels()));
    let clicked = ask(
        session,
        socket,
        &json!({"op": "click_at", "x": x + w / 2.0, "y": y + h / 2.0}),
    );
    assert_eq!(clicked, json!({"ok": {}}), "the click on {name} is taken");
}

/// The shell's preset menu, once the shell stands on the output: the bar names the preset the
/// shell shows, and which one that is depends on the shell the session starts from.
fn preset_menu(session: &mut Session) -> String {
    assert!(
        reached(session, |session| session
            .shell_control("Notifications")
            .is_some()),
        "the shell stands on the output: {:?}",
        session.accessible_labels()
    );
    session
        .accessible_labels()
        .into_iter()
        .find(|label| label.starts_with("Showing ") && session.shell_control(label).is_some())
        .expect("the shell's preset menu")
}

/// A headless session with the shell as the whole screen writes a PNG of it through
/// `tilo-control snapshot`'s request, and the bar stands in it.
#[test]
fn a_snapshot_through_the_test_control_socket_shows_the_shells_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        test_control: Some(socket.clone()),
        ..Options::default()
    });
    assert!(
        reached(&mut session, |session| session
            .shell_control("Notifications")
            .is_some_and(|(_, _, w, h)| w > 0.0 && h > 0.0)),
        "the bar's controls: {:?}",
        session.accessible_labels()
    );
    let (_, bar_y, _, bar_h) = session.shell_control("Notifications").unwrap();

    let png = root.path().join("shot.png");
    let answer = ask(
        &mut session,
        &socket,
        &json!({"op": "snapshot", "path": png.to_str().unwrap()}),
    );
    assert_eq!(answer, json!({"ok": {"frame": 0}}), "the snapshot is taken");

    let shot = image::open(&png).expect("a PNG").into_rgba8();
    assert_eq!(
        (shot.width(), shot.height()),
        (
            u32::try_from(WIDTH).unwrap(),
            u32::try_from(HEIGHT).unwrap()
        ),
        "the whole output"
    );
    // The bar's band, top to the bottom of its controls: drawn, not one flat colour.
    let band = (bar_y + bar_h).ceil() as u32;
    let first = *shot.get_pixel(0, 0);
    let mut distinct = std::collections::BTreeSet::new();
    for y in 0..band.min(shot.height()) {
        for x in 0..shot.width() {
            let pixel = shot.get_pixel(x, y);
            if *pixel != first {
                distinct.insert(pixel.0);
            }
        }
    }
    assert!(
        distinct.len() > 8,
        "the bar is drawn in the snapshot: {} colours besides the corner's {first:?} in its band",
        distinct.len()
    );

    // A click through the socket presses the screen's own control there: the bar's preset menu
    // opens, and the framed canvas it offers stands with its entry where the strips stood.
    let menu = preset_menu(&mut session);
    click(&mut session, &socket, &menu);
    assert!(
        reached(&mut session, |session| session
            .shell_control("Frames")
            .is_some()),
        "the preset menu offers Frames: {:?}",
        session.accessible_labels()
    );
    click(&mut session, &socket, "Frames");
    assert!(
        reached(&mut session, |session| session
            .shell_control(CANVAS)
            .is_some_and(|(_, _, w, h)| w > 0.0 && h > 0.0)),
        "the canvas: {:?}",
        session.accessible_labels()
    );

    // What the socket does not answer, it says so.
    let refused = ask(&mut session, &socket, &json!({"op": "nonsense"}));
    assert_eq!(refused["error"]["code"], "unsupported", "{refused}");
}

/// The seeded apps publish notes, tasks, chat and mail, each filled by its first scenario: the
/// notes are found by their title, and the inbox is among what the session publishes.
#[test]
fn the_seeded_apps_publish_their_records_to_the_session() {
    fn walk(
        resources: &[tilo_actions::ResourceSpec],
        kinds: &mut std::collections::BTreeSet<String>,
    ) {
        for resource in resources {
            kinds.insert(resource.kind.clone());
            walk(&resource.children, kinds);
        }
    }
    let apps = crate::common::seeded_apps();
    let resources = crate::common::published(&apps);
    let mut kinds = std::collections::BTreeSet::new();
    walk(&resources, &mut kinds);
    for kind in [
        "tl.so.tilo.notes.Note",
        "tl.so.tilo.tasks.Task",
        "tl.so.tilo.chat.TextChannel",
        "tl.so.tilo.mail.Mailbox",
    ] {
        assert!(kinds.contains(kind), "{kind} is published: {kinds:?}");
    }
}

/// Read each line `out` prints into `told`: a test waits for the socket a session prints on a
/// process's output without blocking on a process that prints nothing more.
fn printed(out: std::process::ChildStdout, told: std::sync::mpsc::Sender<String>) {
    let mut out = BufReader::new(out);
    let mut line = String::new();
    while out.read_line(&mut line).is_ok_and(|read| read > 0) {
        let _ = told.send(line.trim_end().to_owned());
        line.clear();
    }
}

/// A headless `tilo-session`, started as `dist/dev/nested-session.sh` starts its first pass, in a
/// runtime directory and a process group of its own.
struct StartedSession {
    child: std::process::Child,
    /// This account's daemon, which serves the session: a session is one of a computer's, and
    /// its identity is made through that computer's daemon.
    daemon: std::process::Child,
    /// The directory of its sockets, kept until the test ends.
    runtime: tempfile::TempDir,
    /// The home it reads, kept until the test ends.
    _home: tempfile::TempDir,
}

impl StartedSession {
    /// The session, up once it printed its test-control socket, the last of what it prints, with
    /// `env` set in its environment besides.
    fn start(env: &[(&str, &str)]) -> Self {
        Self::started(env, true)
    }

    /// The session, with `env` set in its environment besides, and its test-control socket named on
    /// its command line when `named`, as a harness names it. One nobody named a socket for is up
    /// once it printed its display.
    fn started(env: &[(&str, &str)], named: bool) -> Self {
        let runtime = private_home();
        let home = tempfile::tempdir().unwrap();
        let control = runtime.path().join("test-control.sock");
        std::fs::create_dir_all(home.path().join("identity")).unwrap();
        // The daemon and the session read one environment: the same home, identity store and
        // runtime directory, so the daemon the test starts is the computer the session finds.
        let configure = |command: &mut std::process::Command| {
            command
                .env("XDG_RUNTIME_DIR", runtime.path())
                .env("TILO_IDENTITY_ROOT", home.path().join("identity"))
                .env("HOME", home.path())
                .env("XDG_CONFIG_HOME", home.path().join(".config"))
                .env("XDG_DATA_HOME", home.path().join(".local/share"))
                .env("XDG_STATE_HOME", home.path().join(".local/state"))
                .env("XDG_CACHE_HOME", home.path().join(".cache"))
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("DISPLAY")
                .env_remove(tilo_machine::DAEMON_PROFILE_VAR);
        };
        // A session is one of a computer's: this account's daemon serves it, makes the
        // account's identity through `devices#found`, and once its person's services run starts
        // the person's shell — this build's session, which the test names — writing to the
        // daemon's output. So the test reads the socket it serves from the daemon's output.
        let mut daemon = std::process::Command::new(tilo_test_env::sibling_binary(
            "tilo-daemon",
            "tilo-runtime",
        ));
        configure(&mut daemon);
        let mut daemon = daemon
            .env(
                tilo_runtime::daemon::TEST_SHELL_ENV,
                tilo_test_env::package_binary!("tilo-session"),
            )
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            // Why the daemon refused a session or ended shows in the test's own output.
            .stderr(std::process::Stdio::inherit())
            // A group of its own, which holds the shell it starts: a test that ends the daemon
            // ends its shell with it.
            .process_group(0)
            .dies_with_the_test()
            .spawn_locked()
            .expect("this account's daemon starts");
        // What the session, or the shell the daemon starts in its place, prints: the socket it
        // serves is the last line it prints.
        let (told, heard) = std::sync::mpsc::channel::<String>();
        {
            let out = daemon.stdout.take().expect("the daemon's output");
            let told = told.clone();
            std::thread::spawn(move || printed(out, told));
        }
        // Where the daemon binds, as it reads it from the environment both are started in.
        let socket = {
            let mut environment = tilo_test_env::ScopedEnv::new();
            environment
                .set("XDG_RUNTIME_DIR", runtime.path())
                .set("TILO_IDENTITY_ROOT", home.path().join("identity"))
                .set("HOME", home.path())
                .set("XDG_CONFIG_HOME", home.path().join(".config"))
                .set("XDG_DATA_HOME", home.path().join(".local/share"))
                .set("XDG_STATE_HOME", home.path().join(".local/state"))
                .set("XDG_CACHE_HOME", home.path().join(".cache"))
                .remove(tilo_machine::DAEMON_PROFILE_VAR);
            tilo_api::daemon::this_computer()
                .expect("this account's daemon has a place to listen")
                .native()
        };
        let bound = std::time::Instant::now();
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(
                bound.elapsed() < tilo_test_env::hang_bound(),
                "this account's daemon does not answer at {}",
                socket.display()
            );
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let mut session =
            std::process::Command::new(tilo_test_env::package_binary!("tilo-session"));
        configure(&mut session);
        session.args([
            "--backend",
            "headless",
            "--no-x11",
            "--session-bus",
            "none",
            "--system-bus",
            "none",
        ]);
        if named {
            session.args(["--test-control", control.to_str().unwrap()]);
        }
        let mut child = session
            .envs(env.iter().copied())
            // A stop of the whole group, as a session is stopped in a terminal or
            // by a script, reaches it through this group; and one of the test itself ends it
            // where the test ends without running a destructor.
            .process_group(0)
            .dies_with_the_test()
            .stdout(std::process::Stdio::piped())
            .spawn_locked()
            .expect("tilo-session starts");
        {
            let out = child.stdout.take().expect("the session's output");
            std::thread::spawn(move || printed(out, told));
        }
        let listening = format!("TILO_TEST_CONTROL={}", control.display());
        let bound = std::time::Instant::now();
        loop {
            match heard.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(line) if named && line == listening => break,
                Ok(line) if !named && line.starts_with("WAYLAND_DISPLAY=") => break,
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!(
                    "the session ended before it listened: session {:?}, daemon {:?}",
                    child.try_wait(),
                    daemon.try_wait()
                ),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // The session stands in for the shell until it ends: one that ended printed
                    // no socket, and why is on the daemon's output or the test's own.
                    let ended = child.try_wait();
                    assert!(
                        ended.as_ref().is_ok_and(Option::is_none),
                        "the session ended before it listened: session {ended:?}, daemon {:?}",
                        daemon.try_wait()
                    );
                    assert!(
                        bound.elapsed() < tilo_test_env::hang_bound(),
                        "the session served no socket at {}: daemon {:?}",
                        control.display(),
                        daemon.try_wait()
                    );
                }
            }
        }
        Self {
            child,
            runtime,
            _home: home,
            daemon,
        }
    }
}

/// The group `child` leads: `kill(2)` reads a negative pid as every process in that process
/// group.
fn group_of(child: &std::process::Child) -> libc::pid_t {
    libc::pid_t::try_from(child.id())
        .expect("a pid fits a pid_t")
        .wrapping_neg()
}

impl Drop for StartedSession {
    /// A test that failed before it ended the session still leaves none behind, nor the daemon
    /// that served it, nor the shell the daemon started.
    fn drop(&mut self) {
        if self.child.try_wait().is_ok_and(|ended| ended.is_none()) {
            let group = group_of(&self.child);
            // SAFETY: a pid and a signal number are all kill(2) reads.
            let _ = unsafe { libc::kill(group, libc::SIGKILL) };
            let _ = self.child.wait();
        }
        if self.daemon.try_wait().is_ok_and(|ended| ended.is_none()) {
            // The daemon's group holds the shell it started: both end, so no session is left.
            let group = group_of(&self.daemon);
            // SAFETY: as above; the group is the daemon's own, made as it started.
            let _ = unsafe { libc::kill(group, libc::SIGKILL) };
            let _ = self.daemon.wait();
        }
    }
}

/// A session started as `dist/dev/nested-session.sh` starts it, beside another desktop
/// (`TILO_MACHINE=hosted`), serves its apps on the socket its launcher hands them: the apps, windows
/// and agents it starts find the collaboration broker there. It once served them on a socket of its
/// own that no launcher knew, so every app it started ran without one and its agents exited.
#[test]
fn a_hosted_session_serves_its_apps_where_its_launcher_hands_them() {
    let session = StartedSession::start(&[(tilo_machine::VAR, "hosted")]);
    let collab = session.runtime.path().join("tilo/services/collab.sock");
    assert!(
        collab.exists(),
        "the session serves its apps at {}: {:?}",
        collab.display(),
        std::fs::read_dir(session.runtime.path().join("tilo/services")).map(|entries| entries
            .flatten()
            .map(|entry| entry.file_name())
            .collect::<Vec<_>>())
    );
}

/// A session started as `dist/dev/nested-session.sh` starts it (`TILO_MACHINE=hosted`, no agent
/// key) serves the person's agents at the login's own path. It once served none, so no agent could
/// reach a nested session.
#[test]
fn a_hosted_session_serves_its_persons_agents() {
    let session = StartedSession::start(&[(tilo_machine::VAR, "hosted")]);
    let server = session
        .runtime
        .path()
        .join("tilo-session")
        .join(tilo_paths::login::AGENT_SOCKET_FILE);
    UnixStream::connect(&server)
        .unwrap_or_else(|error| panic!("an agent reaches {}: {error}", server.display()));
}

/// A session nobody started for tests serves no test-control socket, whatever its environment
/// says: not where `TILO_TEST_CONTROL` points, which anything that starts a session can set, nor at
/// the default path the dev image's tools dial. A development build once bound one at either, so a
/// login's session took synthetic input as the person from any program of the account that
/// connected.
#[test]
fn a_session_nobody_started_for_tests_serves_no_test_control_socket() {
    let elsewhere = tempfile::tempdir().unwrap();
    let pointed = elsewhere.path().join("control.sock");
    let mut driven = Vec::new();
    for env in [
        vec![],
        vec![("TILO_TEST_CONTROL", pointed.to_str().unwrap())],
    ] {
        let session = StartedSession::started(&env, false);
        let default = session
            .runtime
            .path()
            .join("tilo-session")
            .join(tilo_paths::login::TEST_CONTROL_SOCKET_FILE);
        for socket in [&pointed, &default] {
            if let Ok(mut stream) = UnixStream::connect(socket) {
                writeln!(stream, "{}", json!({"op": "type", "text": "a"})).unwrap();
                let mut answer = String::new();
                let _ = BufReader::new(stream).read_line(&mut answer);
                driven.push(format!(
                    "{env:?}: {} took a key: {answer}",
                    socket.display()
                ));
            }
        }
    }
    assert!(
        driven.is_empty(),
        "a program of the account drove the session: {driven:#?}"
    );
}

/// A session its harness started for tests, by naming the socket on its command line, serves it,
/// and the harness drives the session through it.
#[test]
fn a_session_started_for_tests_serves_the_socket_its_harness_named() {
    let session = StartedSession::started(&[], true);
    let socket = session.runtime.path().join("test-control.sock");
    let mut stream = UnixStream::connect(&socket)
        .unwrap_or_else(|error| panic!("the harness reaches {}: {error}", socket.display()));
    writeln!(stream, "{}", json!({"op": "type", "text": "a"})).unwrap();
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).unwrap();
    assert_eq!(answer.trim_end(), json!({"ok": {}}).to_string());
}

/// How many pixels of `shot` in `rect` (logical, at scale 1) are as light as text on the
/// dark theme's ground: what is written there.
fn written(shot: &image::RgbaImage, rect: (f64, f64, f64, f64)) -> usize {
    let (left, top, width, height) = rect;
    let mut light = 0usize;
    for row in (top as u32)..((top + height) as u32).min(shot.height()) {
        for column in (left as u32)..((left + width) as u32).min(shot.width()) {
            let [red, green, blue, _] = shot.get_pixel(column, row).0;
            let glow = u32::from(red)
                .saturating_add(u32::from(green))
                .saturating_add(u32::from(blue));
            if glow > 384 {
                light = light.saturating_add(1);
            }
        }
    }
    light
}

/// A sentence typed through the socket at the canvas's caret stands there in the order it was
/// typed: every key of one `type` reaches the caret after the one before it, a letter that recurs
/// ("summarise") included.
#[test]
fn a_sentence_typed_through_the_socket_reaches_the_canvas_caret_in_order() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        test_control: Some(socket.clone()),
        ..Options::default()
    });
    let menu = preset_menu(&mut session);
    click(&mut session, &socket, &menu);
    assert!(
        reached(&mut session, |session| session
            .shell_control("Frames")
            .is_some()),
        "the preset menu offers Frames: {:?}",
        session.accessible_labels()
    );
    click(&mut session, &socket, "Frames");
    assert!(
        reached(&mut session, |session| session
            .shell_control(CANVAS)
            .is_some()),
        "the canvas: {:?}",
        session.accessible_labels()
    );
    let (x, y, w, h) = session.shell_control(CANVAS).expect("the canvas");
    assert_eq!(
        ask(
            &mut session,
            &socket,
            &json!({"op": "click_at", "x": x + w / 2.0, "y": y + h / 2.0})
        ),
        json!({"ok": {}}),
        "the click on the canvas is taken"
    );
    // The caret the press puts there stands the frame after, holds the keyboard, and the keys go
    // to it.
    assert!(
        reached(&mut session, |session| {
            session.shell_control(crate::common::CANVAS_CARET).is_some()
        }),
        "the press put the caret on the canvas: {:?}",
        session.accessible_labels()
    );
    assert!(
        session.compositor().surface_takes_keys(),
        "the caret holds the keyboard: {:?}",
        session.accessible_labels()
    );
    let sentence = "summarise what changed in my notes this week";
    let typed = ask(
        &mut session,
        &socket,
        &json!({"op": "type", "text": sentence}),
    );
    assert_eq!(typed, json!({"ok": {}}), "the text is typed");
    assert!(
        reached(&mut session, |session| session.shell_says(sentence)),
        "the caret shows the sentence as typed; of its words it shows {:?}",
        ["summarise", "summaries", "summari", "what", "week"]
            .into_iter()
            .filter(|word| session.shell_says(word))
            .collect::<Vec<_>>()
    );
}

/// A note of the seeded notes app placed on the framed canvas is seen in the snapshot: its
/// title is drawn where the shell lays it out, not cut off by a canvas with no room.
#[test]
fn a_note_placed_on_the_canvas_is_drawn_in_the_snapshot() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let apps = crate::common::seeded_apps();
    let note = crate::common::published(&apps)
        .iter()
        .flat_map(|resource| resource.children.clone())
        .find(|resource| resource.label == "Groceries")
        .expect("the seeded note")
        .id
        .as_str()
        .to_owned();
    let mut session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        services: apps,
        test_control: Some(socket.clone()),
        ..Options::default()
    });
    let menu = preset_menu(&mut session);
    click(&mut session, &socket, &menu);
    assert!(reached(&mut session, |session| session
        .shell_control("Frames")
        .is_some()));
    click(&mut session, &socket, "Frames");
    assert!(reached(&mut session, |session| session
        .shell_control(CANVAS)
        .is_some()));

    let (workspace, row) = {
        let tree = session.handle().read(Clone::clone);
        let workspace = tree.active_workspace().expect("a workspace is in front");
        (
            workspace.id().to_string(),
            workspace.strips.first().expect("a row").id.0,
        )
    };
    let arguments = json!({
        "workspace": workspace,
        "row": row,
        "strip": session.handle().mint_id(),
        "place": session.handle().mint_id(),
        "resource": note,
        "x": 80,
        "y": 60,
        "width": 480,
        "height": 360,
    });
    session
        .invoke("shell:layout", "place", arguments.as_object().unwrap())
        .expect("the note is placed");
    assert!(
        reached(&mut session, |session| session.shell_says("Oat milk")),
        "the note's editor: {:?}",
        session.accessible_labels()
    );
    // As it stands once the frames after it settled, not only on the first.
    for _ in 0..50 {
        session.step(Duration::from_millis(1)).expect("step");
    }
    // A place drawn as content goes by its own title on the canvas: it is not a window, so its
    // app's name is not joined to it.
    let title = session
        .shell_control("Groceries")
        .expect("the place's title");

    let png = root.path().join("shot.png");
    let answer = ask(
        &mut session,
        &socket,
        &json!({"op": "snapshot", "path": png.to_str().unwrap()}),
    );
    assert_eq!(answer, json!({"ok": {"frame": 0}}), "the snapshot is taken");
    let shot = image::open(&png).expect("a PNG").into_rgba8();
    assert!(
        written(&shot, title) > 20,
        "the place's title is drawn where it is laid out, {title:?}"
    );
}

/// A shell of one strip holding `windows`, each in a group of its own, the last in front.
fn shell(windows: &[(u64, &str)]) -> Layout {
    let groups: Vec<WindowGroup> = windows
        .iter()
        .enumerate()
        .map(|(at, (id, title))| WindowGroup {
            id: u64::try_from(at).map_or(u64::MAX, |at| at.saturating_add(100)),
            active_tab: *id,
            tabs: vec![window(*id, title, "so.tilo.notes")],
            width: WindowWidth::Normal,
            maximized: false,
            focus_history: Vec::new(),
        })
        .collect();
    let front = groups.last().expect("a window").id;
    let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Work");
    workspace.strips = vec![Strip {
        id: StripId(2),
        name: "Main".into(),
        window_groups: groups,
    }];
    let mut tree = Layout {
        active: workspace.id(),
        workspaces: vec![workspace],
        ..Default::default()
    };
    tree.active_strip
        .insert(WorkspaceId::from_u128(1), StripId(2));
    tree.active_group.insert(StripId(2), front);
    tree
}

/// A shell of one window holding `tabs`, the last of them in front.
fn tabbed(tabs: &[(u64, &str)]) -> Layout {
    let front = tabs.last().map(|(id, _)| *id).expect("a tab");
    let group = WindowGroup {
        id: 100,
        active_tab: front,
        tabs: tabs
            .iter()
            .map(|(id, title)| window(*id, title, "so.tilo.notes"))
            .collect(),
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
    tree.active_group.insert(StripId(2), 100);
    tree
}

/// The tab the window `group` shows.
fn active_tab(session: &Session, group: u64) -> Option<u64> {
    session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .flat_map(|workspace| &workspace.strips)
            .flat_map(|strip| &strip.window_groups)
            .find(|candidate| candidate.id == group)
            .map(|candidate| candidate.active_tab)
    })
}

/// A headless session that shows `tree` and answers on the test-control `socket`.
fn session_showing(tree: Layout, socket: &Path) -> Session {
    let mut session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        test_control: Some(socket.to_path_buf()),
        ..Options::default()
    });
    session.handle().replace_tree(tree);
    session.desktop().pass();
    session.step(Duration::from_millis(1)).expect("step");
    session
}

/// Every group of the shell's first strip, with the tabs it holds, in order.
fn groups(session: &Session) -> Vec<(u64, Vec<u64>)> {
    session.handle().read(|tree| {
        tree.workspaces
            .first()
            .and_then(|workspace| workspace.strips.first())
            .map(|strip| {
                strip
                    .window_groups
                    .iter()
                    .map(|group| (group.id, group.tabs.iter().map(|tab| tab.id).collect()))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Where the control `name` stands, as `list_targets` reports it, in logical coordinates.
fn target_rect(answer: &Value, name: &str) -> Option<(f64, f64, f64, f64)> {
    let rect = answer["targets"]
        .as_array()?
        .iter()
        .find(|target| target["name"] == name)?
        .get("rect")?
        .as_array()?;
    Some((
        rect.first()?.as_f64()?,
        rect.get(1)?.as_f64()?,
        rect.get(2)?.as_f64()?,
        rect.get(3)?.as_f64()?,
    ))
}

/// The middle of a rectangle.
fn center((x, y, width, height): (f64, f64, f64, f64)) -> (f64, f64) {
    (x + width / 2.0, y + height / 2.0)
}

/// Each window's tab is named by the group that holds it, so a harness or an agent finds the
/// window it sees even where two windows carry one title.
#[test]
fn each_windows_tab_is_named_by_the_group_that_holds_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(shell(&[(20, "Alpha"), (21, "Beta")]), &socket);
    let answer = ask(&mut session, &socket, &json!({"op": "list_targets"}));
    let names: Vec<&str> = answer["targets"]
        .as_array()
        .expect("the targets are a list")
        .iter()
        .filter_map(|target| target["name"].as_str())
        .collect();
    for group in groups(&session).into_iter().map(|(group, _)| group) {
        let tagged = format!("[{group}]");
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("tab:") && name.ends_with(&tagged)),
            "the window in group {group} names its tab: {names:?}"
        );
    }
}

/// A listing narrowed to the controls a caller names answers those alone: waiting for one
/// control does not carry every control the desktop shows.
#[test]
fn list_targets_answers_only_the_controls_named() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(shell(&[(20, "Alpha"), (21, "Beta")]), &socket);
    let all = ask(&mut session, &socket, &json!({"op": "list_targets"}));
    let named = all["targets"]
        .as_array()
        .expect("the targets are a list")
        .iter()
        .filter_map(|target| target["name"].as_str())
        .find(|name| !name.is_empty())
        .expect("the shell names a control")
        .to_owned();
    let one = ask(
        &mut session,
        &socket,
        &json!({"op": "list_targets", "names": [named]}),
    );
    let rows = one["targets"].as_array().expect("the targets are a list");
    assert!(!rows.is_empty(), "the named control is listed: {rows:?}");
    assert!(
        rows.iter().all(|row| row["name"] == json!(named)),
        "only the control named is listed: {rows:?}"
    );
    let prefixed = ask(
        &mut session,
        &socket,
        &json!({"op": "list_targets", "prefixes": ["tab:"]}),
    );
    let rows = prefixed["targets"]
        .as_array()
        .expect("the targets are a list");
    assert!(
        rows.iter().all(|row| row["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("tab:"))),
        "only the prefix named is listed: {rows:?}"
    );
    assert!(
        rows.len() >= groups(&session).len(),
        "every window's tab is named: {rows:?}"
    );
}

/// The open search, as the shell publishes it.
fn search(session: &Session) -> Option<tilo_actions::ResourceSpec> {
    fn find(
        resources: &[tilo_actions::ResourceSpec],
        id: &str,
    ) -> Option<tilo_actions::ResourceSpec> {
        resources.iter().find_map(|resource| {
            if resource.id.as_str() == id {
                Some(resource.clone())
            } else {
                find(&resource.children, id)
            }
        })
    }
    find(&session.resources(), SEARCH_RESOURCE)
}

tilo_test_env::scenario! {
    fn the_test_control_socket_drives_the_session_as_a_person_does;

    phase text_typed_through_the_socket_reaches_the_open_search;
    // Letters typed through the socket land in the field the shell is listening through: the open
    // search's query, not the window behind it.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let root = private_home();
        let socket = root.path().join("test-control.sock");
        let mut session = session_showing(shell(&[(20, "Alpha")]), &socket);
        // A step of a headless session can take longer than a repeat waits; the text is typed once.
        session.compositor().set_key_repeat(KeyRepeat {
            delay: Duration::from_secs(60),
            rate: 0,
        });
        session
            .invoke(SHELL_RESOURCE, "search", &serde_json::Map::new())
            .expect("the search opens");
        assert!(
            reached(&mut session, |session| search(session).is_some()),
            "the search shows: {:?}",
            session.accessible_labels()
        );

        let typed = ask(&mut session, &socket, &json!({"op": "type", "text": "cal"}));
        assert_eq!(typed, json!({"ok": {}}), "the text is typed");
        assert!(
            reached(&mut session, |session| search(session)
                .is_some_and(|search| search.label == "cal")),
            "the query reads what was typed: {:?}",
            search(&session).map(|search| search.label)
        );
    }

    phase a_drag_through_the_socket_moves_a_tab_into_another_group;
    // A tab dragged through the socket from one window's bar to another's is the other window's,
    // as the person's own drag makes it.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let root = private_home();
        let socket = root.path().join("test-control.sock");
        let mut session = session_showing(shell(&[(20, "Alpha"), (21, "Beta")]), &socket);
        let targets = ask(&mut session, &socket, &json!({"op": "list_targets"}));
        let beta = target_rect(&targets, "Beta")
            .unwrap_or_else(|| panic!("the Beta pill stands somewhere: {targets}"));
        let (from_x, from_y) = center(beta);
        // The other window stands to the left, past the display's edge: the part of
        // its bar that shows still takes the drop.
        let dragged = ask(
            &mut session,
            &socket,
            &json!({
                "op": "drag",
                "x_from": from_x,
                "y_from": from_y,
                "x_to": 100.0,
                "y_to": from_y,
            }),
        );
        assert_eq!(dragged, json!({"ok": {}}), "the drag is taken");
        assert!(
            reached(&mut session, |session| groups(session)
                .iter()
                .any(|(_, tabs)| tabs.contains(&20) && tabs.contains(&21))),
            "the dragged tab shares the other window's group: {:?}",
            groups(&session)
        );
    }
}

/// Where the window titled `title` stands on the screen, as `list_targets` reports it, and the
/// picture the session shows, written to `png`.
fn swipe_frame(session: &mut Session, socket: &Path, title: &str, png: &Path) -> f64 {
    let shot = ask(
        session,
        socket,
        &json!({"op": "snapshot", "path": png.to_str().unwrap()}),
    );
    assert!(shot.get("ok").is_some(), "the snapshot is written: {shot}");
    let targets = ask(session, socket, &json!({"op": "list_targets"}));
    target_rect(&targets, title)
        .unwrap_or_else(|| panic!("{title} stands somewhere: {targets}"))
        .0
}

/// Three fingers through the socket carry a strip wider than the screen while they are down, each
/// held swipe going on with the same gesture, and lifted while moving the strip coasts on: the
/// test control drives the shell's gestures the way a touchpad does.
#[test]
fn a_held_swipe_through_the_socket_carries_the_strip_with_the_fingers() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let shots = std::env::var_os("STRIP_SWIPE_SHOTS")
        .map_or_else(|| root.path().to_path_buf(), PathBuf::from);
    let windows = [
        (20, "Alpha"),
        (21, "Beta"),
        (22, "Gamma"),
        (23, "Delta"),
        (24, "Epsilon"),
        (25, "Zeta"),
    ];
    let mut session = session_showing(shell(&windows), &socket);
    let before = swipe_frame(
        &mut session,
        &socket,
        "Epsilon",
        &shots.join("swipe-0-before.png"),
    );

    let swipe = |session: &mut Session, dx: f64, release: bool| {
        let answer = ask(
            session,
            &socket,
            &json!({"op": "swipe", "fingers": 3, "dx": dx, "dy": 0.0, "steps": 12,
                    "release": release}),
        );
        assert_eq!(answer, json!({"ok": {}}), "the swipe is taken");
    };
    // Rightward under natural scrolling, the default: the windows go with the fingers.
    swipe(&mut session, 150.0, false);
    let first = swipe_frame(
        &mut session,
        &socket,
        "Epsilon",
        &shots.join("swipe-1-held.png"),
    );
    swipe(&mut session, 150.0, false);
    let second = swipe_frame(
        &mut session,
        &socket,
        "Epsilon",
        &shots.join("swipe-2-held.png"),
    );
    assert!(
        (first - before - 150.0).abs() <= 2.0 && (second - first - 150.0).abs() <= 2.0,
        "the strip is where the fingers holding it took it: {before} then {first} then {second}"
    );
    // Lifted while still moving, the strip coasts on the way they went and rests there.
    swipe(&mut session, 150.0, true);
    for _ in 0..30 {
        session.step(Duration::from_millis(16)).expect("step");
    }
    let rested = swipe_frame(
        &mut session,
        &socket,
        "Epsilon",
        &shots.join("swipe-3-lifted.png"),
    );
    assert!(
        rested > second + 150.0,
        "the strip coasts past where the fingers lifted: {second} then {rested}"
    );
}

/// A secondary click through the socket on a window's bar opens the window's menu, as the
/// person's own right click does.
#[test]
fn a_secondary_click_through_the_socket_opens_the_window_menu() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(shell(&[(20, "Alpha")]), &socket);
    let targets = ask(&mut session, &socket, &json!({"op": "list_targets"}));
    let notes = target_rect(&targets, "Alpha")
        .unwrap_or_else(|| panic!("the Alpha pill stands somewhere: {targets}"));
    let (x, y) = center(notes);
    assert_eq!(
        ask(
            &mut session,
            &socket,
            &json!({"op": "pointer_move", "x": x, "y": y})
        ),
        json!({"ok": {}}),
        "the pointer stands on the pill"
    );
    assert_eq!(
        ask(
            &mut session,
            &socket,
            &json!({"op": "pointer_button", "button": "right", "pressed": true})
        ),
        json!({"ok": {}}),
        "the right button goes down"
    );
    assert_eq!(
        ask(
            &mut session,
            &socket,
            &json!({"op": "pointer_button", "button": "right", "pressed": false})
        ),
        json!({"ok": {}}),
        "and comes back up"
    );
    assert!(
        reached(&mut session, |session| session
            .shell_control("Close this window")
            .is_some()),
        "the window's menu stands open: {:?}",
        session.accessible_labels()
    );
}

/// A control invoked by the name the semantic tree gives it acts, without a point being aimed
/// at it: the other tab's pill brings that tab to the front.
#[test]
fn a_named_control_is_invoked_through_the_socket() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(tabbed(&[(20, "Alpha"), (21, "Beta")]), &socket);
    assert_eq!(
        active_tab(&session, 100),
        Some(21),
        "the last tab is in front"
    );
    let targets = ask(&mut session, &socket, &json!({"op": "list_targets"}));
    assert!(
        target_rect(&targets, "Alpha").is_some(),
        "the pill is named: {targets}"
    );
    assert_eq!(
        ask(
            &mut session,
            &socket,
            &json!({"op": "click_named", "name": "Alpha"})
        ),
        json!({"ok": {}}),
        "the pill is pressed by its name"
    );
    assert!(
        reached(&mut session, |session| active_tab(session, 100) == Some(20)),
        "the tab it names is the one in front: {:?}",
        active_tab(&session, 100)
    );
}

/// What is on the clipboard, as the socket reads the session: the text of a copy a person may see
/// again, and of a secret (a password from the vault) only that it is one, never its text.
#[test]
fn the_socket_says_a_secret_is_on_the_clipboard_and_never_its_text() {
    use tilo_compositor::Selection;
    use tilo_compositor::clipboard_history::SECRET_MIME;

    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(tabbed(&[(20, "Alpha")]), &socket);
    let clipboard = |session: &mut Session| {
        let mut state = ask(session, &socket, &json!({"op": "state_dump"}))["state"].take();
        (state["clipboard"].take(), state["clipboard_secret"].take())
    };
    assert_eq!(
        clipboard(&mut session),
        (Value::Null, json!(false)),
        "nothing is copied yet"
    );

    session
        .compositor()
        .set_selection(
            Selection::Clipboard,
            vec![
                ("text/plain".to_owned(), b"kept-in-the-vault".to_vec()),
                (SECRET_MIME.to_owned(), b"1".to_vec()),
            ],
        )
        .expect("the vault copies");
    assert!(
        reached(&mut session, |session| clipboard(session).1 == json!(true)),
        "a secret is on the clipboard: {:?}",
        clipboard(&mut session)
    );
    assert_eq!(
        clipboard(&mut session).0,
        Value::Null,
        "the secret's text is read by nobody but the app it is pasted into"
    );

    session
        .compositor()
        .set_selection(
            Selection::Clipboard,
            vec![("text/plain".to_owned(), b"a plain copy".to_vec())],
        )
        .expect("an app copies");
    assert!(
        reached(&mut session, |session| clipboard(session)
            == (json!("a plain copy"), json!(false))),
        "a copy after it is no secret: {:?}",
        clipboard(&mut session)
    );
}

/// An idle session answers its control socket at once: what a connection asks wakes the
/// session's own loop, parked with nothing of its own due, and the pass it brings answers it.
/// Every op once timed out on a dev session that had gone quiet.
#[test]
fn an_idle_session_answers_its_control_socket_at_once() {
    use std::io::Write as _;
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let mut session = session_showing(shell(&[(20, "Alpha")]), &socket);
    ask(&mut session, &socket, &json!({"op": "windows"}));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopping = std::sync::Arc::clone(&stop);
    let waker = session.compositor().waker();
    let (began, first_turn) = std::sync::mpsc::channel::<()>();
    let asking = socket.clone();
    let asker = std::thread::spawn(move || {
        first_turn.recv().expect("the loop runs");
        // The loop parks once its first turn is drawn: the ask comes to a loop that waits.
        std::thread::sleep(Duration::from_millis(300));
        let mut stream = UnixStream::connect(&asking).expect("the test-control socket");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("a read timeout");
        let asked = std::time::Instant::now();
        stream
            .write_all(b"{\"op\":\"windows\"}\n")
            .expect("the socket reads");
        let mut line = String::new();
        let answered = BufReader::new(stream).read_line(&mut line);
        let took = asked.elapsed();
        stopping.store(true, std::sync::atomic::Ordering::Release);
        waker.wake_by_ref();
        (answered.map(|_| line), took)
    });
    let mut began = Some(began);
    session
        .run(|_| {
            if let Some(began) = began.take() {
                let _ = began.send(());
            }
            stop.load(std::sync::atomic::Ordering::Acquire)
        })
        .expect("the session's loop runs");
    let (answer, took) = asker.join().expect("the asking thread");
    let answer = answer.expect("the socket answered");
    assert!(
        answer.contains("\"windows\""),
        "the op is answered: {answer}"
    );
    assert!(
        took < Duration::from_millis(100),
        "an idle session answered its control socket in {took:?}"
    );
}

/// A service whose records are kept in the person's workspace, its first moves answered as the
/// store answers a read it has not answered yet: the device is slow, as it is while its disk is
/// busy.
struct Keeps {
    /// Each move as it was answered, in order.
    moved: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// How many times the move was asked.
    asked: std::rc::Rc<std::cell::Cell<usize>>,
}

impl tilo_service::Service for Keeps {
    fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn read(&self, _resource: &str) -> Option<serde_json::Value> {
        None
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unavailable {
            code: "keeps-nothing".to_owned(),
            reason: format!("{resource}:{action} is not this test's"),
        })
    }

    fn keep_in_workspace(
        &mut self,
        _store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>,
    ) -> Result<bool, String> {
        let asked = self.asked.get() + 1;
        self.asked.set(asked);
        if asked <= MOVES_ON_ITS_WAY {
            self.moved.lock().unwrap().push("on its way".to_owned());
            return Err(tilolang_tilo::runtime::store::NOT_ANSWERED.to_owned());
        }
        self.moved.lock().unwrap().push("kept".to_owned());
        Ok(true)
    }
}

/// How many of the move's asks the device answers as one it has not answered yet.
const MOVES_ON_ITS_WAY: usize = 5;

/// The session's loop never waits on the device: a move whose answer is still on its way is the
/// move asked again on the next pass, never a refusal of the workspace, and the control socket
/// answers within a frame or two while it waits.
#[test]
fn the_control_socket_answers_while_the_store_has_not_answered_the_move() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let moved: std::sync::Arc<std::sync::Mutex<Vec<String>>> = std::sync::Arc::default();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = tilo_session::daemon_fixture::TestDaemon::start();
    daemon.serve_identity(&mut home);
    daemon.found_person_workspace();
    let person = hex::encode(daemon.certificate().user_public_key);
    let mut session = crate::common::headless_on(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        Options {
            person,
            collab: false,
            state: Some(home.state().to_path_buf()),
            services: vec![Box::new(Keeps {
                moved: std::sync::Arc::clone(&moved),
                asked: std::rc::Rc::clone(&asked),
            })],
            shell_link: Some(daemon.shell_link()),
            shell_daemon: Some(Box::new(daemon)),
            test_control: Some(socket.clone()),
            ..Options::default()
        },
    );
    // A pass that waited on the device would be seen here; the bound is loose because a pass that
    // draws the shell first is work of its own.
    let pass_bound = Duration::from_secs(5);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    // The move is asked, its answer on its way: the pass goes on, and the move is asked again
    // rather than refused by the workspace.
    while !session.apps_kept_in_workspace() {
        let state = session.apps_in_workspace();
        assert!(
            state.starts_with("waiting"),
            "an answer on its way is the move waited on, never refused: {state}"
        );
        assert!(
            std::time::Instant::now() < deadline,
            "the move was never kept: {state}"
        );
        // A control request answers within a frame or two while the move waits.
        let asking = socket.clone();
        let (sent, sending) = std::sync::mpsc::channel::<()>();
        let (answer, answered) = std::sync::mpsc::channel::<Result<String, std::io::Error>>();
        std::thread::spawn(move || {
            let mut stream = UnixStream::connect(&asking).expect("the test-control socket");
            stream
                .write_all(b"{\"op\":\"list_targets\"}\n")
                .expect("the socket reads");
            let _ = sent.send(());
            let mut line = String::new();
            let read = BufReader::new(stream).read_line(&mut line).map(|_| line);
            let _ = answer.send(read);
        });
        sending
            .recv_timeout(pass_bound)
            .expect("the request is made at once");
        let mut answered_line = None;
        let mut frames = 0;
        while answered_line.is_none() {
            if let Ok(read) = answered.try_recv() {
                answered_line = Some(read);
                break;
            }
            let began = std::time::Instant::now();
            session.step(Duration::from_millis(1)).expect("a turn");
            assert!(
                began.elapsed() < pass_bound,
                "a pass waited {:?} while the store had not answered",
                began.elapsed()
            );
            frames += 1;
            assert!(
                frames <= 2,
                "the control socket took {frames} frames while the move waited"
            );
        }
        let line = answered_line
            .expect("the loop answers")
            .expect("the socket answered");
        assert!(line.contains("\"targets\""), "the op is answered: {line}");
    }
    // What it came to: every ask answered on its way was asked again, and the last kept the
    // records in the workspace.
    let answered = moved.lock().unwrap().clone();
    assert_eq!(
        answered.len(),
        MOVES_ON_ITS_WAY + 1,
        "the move is asked again after each answer on its way: {answered:?}"
    );
    assert_eq!(answered.last().map(String::as_str), Some("kept"));
}
/// A service whose records are kept in the workspace, asking the workspace's store for them on
/// the pass it moves: the device's answer comes back to the pass after, and the move is done.
struct RoundTrip {
    /// How many times the store answered with the device's own answer.
    kept: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// How many times the move asked.
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl tilo_service::Service for RoundTrip {
    fn resources(&self) -> Vec<tilo_actions::ResourceSpec> {
        Vec::new()
    }

    fn read(&self, _resource: &str) -> Option<serde_json::Value> {
        None
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        _arguments: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<tilo_service::Started, tilo_actions::ApiError> {
        Err(tilo_actions::ApiError::Unavailable {
            code: "round-trip".to_owned(),
            reason: format!("{resource}:{action} is not this test's"),
        })
    }

    fn keep_in_workspace(
        &mut self,
        store: &std::rc::Rc<dyn tilo_service::WorkspaceStore>,
    ) -> Result<bool, String> {
        use std::sync::atomic::Ordering;
        self.asked.fetch_add(1, Ordering::Relaxed);
        let reply = store.command(
            "so.tilo.check",
            br#"{"Get":{"kind":"check.note","id":"check/note"}}"#,
        )?;
        // What the store answers a command the device has not answered yet is the read waiting,
        // never a failure: the move is asked again on the pass the answer comes.
        if String::from_utf8_lossy(&reply).contains("Pending") {
            return Err(tilolang_tilo::runtime::store::NOT_ANSWERED.to_owned());
        }
        self.kept.fetch_add(1, Ordering::Relaxed);
        Ok(true)
    }
}

/// The apps' records reach the workspace while the loop never waits on the device: the move asks,
/// goes on, and reads the device's answer on the pass the store wakes it for.
#[test]
fn the_move_of_the_apps_records_completes_with_the_loop_never_waiting() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let socket = root.path().join("test-control.sock");
    let kept = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = tilo_session::daemon_fixture::TestDaemon::start();
    daemon.serve_identity(&mut home);
    daemon.found_person_workspace();
    let person = hex::encode(daemon.certificate().user_public_key);
    let mut session = crate::common::headless_on(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        Options {
            person,
            collab: false,
            state: Some(home.state().to_path_buf()),
            services: vec![Box::new(RoundTrip {
                kept: std::sync::Arc::clone(&kept),
                asked: std::sync::Arc::clone(&asked),
            })],
            shell_link: Some(daemon.shell_link()),
            shell_daemon: Some(Box::new(daemon)),
            test_control: Some(socket),
            ..Options::default()
        },
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !session.apps_kept_in_workspace() {
        assert!(
            std::time::Instant::now() < deadline,
            "the apps' records never reached the workspace: {} after {} asks",
            session.apps_in_workspace(),
            asked.load(std::sync::atomic::Ordering::Relaxed)
        );
        // A pass that waited on the device would be seen here; the bound is loose because a pass
        // that draws the shell first is work of its own.
        let began = std::time::Instant::now();
        session.step(Duration::from_millis(1)).expect("a turn");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "a pass waited {:?} on the device",
            began.elapsed()
        );
    }
    assert!(
        kept.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the move read the device's answer, not only its waiting"
    );
}

/// What a program the session starts reads of `TILO_TEST_CONTROL`: nothing, whether the session
/// was started with it or `tilo-control` hands it the path itself. A program that read it could
/// drive the session as the person, synthetic input included.
#[test]
fn a_program_the_session_runs_is_handed_no_control_path() {
    let runtime = private_home();
    let home = tempfile::tempdir().unwrap();
    let control = runtime.path().join("test-control.sock");
    let report = runtime.path().join("env");
    let log = runtime.path().join("session.log");
    std::fs::create_dir_all(home.path().join("identity")).unwrap();
    let mut session = std::process::Command::new(tilo_test_env::package_binary!("tilo-session"));
    session
        .args([
            "--backend",
            "headless",
            "--no-x11",
            "--session-bus",
            "none",
            "--system-bus",
            "none",
            "--",
            "/bin/sh",
            "-c",
        ])
        .arg(format!(
            "printf '%s' \"$TILO_TEST_CONTROL\" > {}",
            report.display()
        ))
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("TILO_IDENTITY_ROOT", home.path().join("identity"))
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_DATA_HOME", home.path().join(".local/share"))
        .env("XDG_STATE_HOME", home.path().join(".local/state"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("TILO_TEST_CONTROL", &control)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env_remove(tilo_machine::DAEMON_PROFILE_VAR)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(
            std::fs::File::create(&log).unwrap(),
        ))
        .process_group(0)
        .dies_with_the_test();
    let mut session = session.spawn_locked().expect("tilo-session starts");
    let deadline = tilo_test_env::hang_deadline();
    while !report.exists() {
        let ended = session.try_wait().expect("the session's status");
        assert!(
            ended.is_none() && std::time::Instant::now() < deadline,
            "the program the session started reported nothing: {ended:?}\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    // The program ended, so the session it ran under ends as it does with no command left.
    session.wait().expect("the session ends with its program");
    let seen = std::fs::read_to_string(&report).unwrap();
    assert!(
        seen.is_empty(),
        "a program the session started is handed the control socket's path: {seen:?}"
    );
}

/// An app the session starts itself — a surface app, as its bar and its lock screen are — is
/// handed no `TILO_TEST_CONTROL` either.
#[test]
fn an_app_the_session_starts_is_handed_no_control_path() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = private_home();
    let report = root.path().join("env");
    let program = root.path().join("surface-app");
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nprintf '%s' \"$TILO_TEST_CONTROL\" > {}\n",
            report.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut environment = tilo_test_env::ScopedEnv::new();
    environment.set("TILO_TEST_CONTROL", root.path().join("test-control.sock"));
    let mut session = crate::common::headless(Options {
        collab: false,
        surfaces: vec![tilo_session::surfaces::Surface::new("probe", &program)],
        ..Options::default()
    });
    let deadline = tilo_test_env::hang_deadline();
    while !report.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the app the session started reported nothing: {:?}",
            session.surfaces().names()
        );
        session.step(Duration::from_millis(1)).expect("a turn");
    }
    let seen = std::fs::read_to_string(&report).unwrap();
    assert!(
        seen.is_empty(),
        "an app the session started is handed the control socket's path: {seen:?}"
    );
}

/// The commands the code editor's run job starts are what the person or their project chose, a
/// build script from a cloned repository among them: they see no `TILO_TEST_CONTROL`, the path of
/// the socket that drives the session as the person.
#[test]
fn a_command_the_code_editor_runs_is_handed_no_control_path() {
    use std::sync::{Arc, Condvar, Mutex};

    let root = private_home();
    let report = root.path().join("env");
    let mut environment = tilo_test_env::ScopedEnv::new();
    environment.set("TILO_TEST_CONTROL", root.path().join("test-control.sock"));
    // The session's own start: a variable alone opens no development socket, and the name is
    // taken out of the environment each program it runs inherits.
    assert_eq!(
        tilo_session::test_control::path(tilo_session::test_control::OPENED_BY_THIS_BUILD, None),
        None
    );
    code_engine::register();
    let ended = Arc::new((Mutex::new(false), Condvar::new()));
    let moved = {
        let ended = Arc::clone(&ended);
        tilolang_engine::JobSink::new(move |state, _detail| {
            if state.ended() {
                *ended.0.lock().unwrap() = true;
                ended.1.notify_all();
            }
        })
    };
    let ask = json!({
        "command": format!("printf '%s' \"$TILO_TEST_CONTROL\" > {}", report.display()),
        "cwd": root.path(),
    });
    tilolang_engine::begin(
        code_engine::APP,
        "control-path-run",
        "run",
        &ask.to_string(),
        moved,
    )
    .expect("the code editor's run job starts");
    let deadline = tilo_test_env::hang_deadline();
    let (finished, woken) = &*ended;
    let mut finished = finished.lock().unwrap();
    while !*finished {
        let (guard, waited) = woken
            .wait_timeout(finished, Duration::from_millis(25))
            .unwrap();
        finished = guard;
        assert!(
            !waited.timed_out() || std::time::Instant::now() < deadline,
            "the code editor's command did not end"
        );
    }
    drop(finished);
    let seen = std::fs::read_to_string(&report).unwrap();
    assert!(
        seen.is_empty(),
        "a command the code editor ran is handed the control socket's path: {seen:?}"
    );
}

/// A render service draws other workspaces' content on the session's behalf, and sees no
/// `TILO_TEST_CONTROL` either. It confines itself and runs no program of its own that could
/// report, so what it inherited is read from `/proc`, as a program of the same user reads it.
#[test]
fn a_render_service_the_session_starts_is_handed_no_control_path() {
    let runtime = private_home();
    let home = tempfile::tempdir().unwrap();
    let control = runtime.path().join("test-control.sock");
    let log = runtime.path().join("session.log");
    std::fs::create_dir_all(home.path().join("identity")).unwrap();
    let mut session = std::process::Command::new(tilo_test_env::package_binary!("tilo-session"));
    session
        .args([
            "--backend",
            "headless",
            "--no-x11",
            "--session-bus",
            "none",
            "--system-bus",
            "none",
        ])
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env("TILO_IDENTITY_ROOT", home.path().join("identity"))
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_DATA_HOME", home.path().join(".local/share"))
        .env("XDG_STATE_HOME", home.path().join(".local/state"))
        .env("XDG_CACHE_HOME", home.path().join(".cache"))
        .env("TILO_TEST_CONTROL", &control)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env_remove(tilo_machine::DAEMON_PROFILE_VAR)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::from(
            std::fs::File::create(&log).unwrap(),
        ))
        .process_group(0)
        .dies_with_the_test();
    let mut session = session.spawn_locked().expect("tilo-session starts");
    let deadline = tilo_test_env::hang_deadline();
    let (service, environ) = loop {
        assert!(
            std::time::Instant::now() < deadline,
            "the session started no render service\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        if let Some(service) = render_service_of(runtime.path()) {
            break service;
        }
        assert!(
            session.try_wait().expect("the session's status").is_none(),
            "the session ended before it started a render service\n{}",
            std::fs::read_to_string(&log).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let held = environ
        .split(|byte| *byte == 0)
        .find(|entry| entry.starts_with(b"TILO_TEST_CONTROL="))
        .map(|entry| String::from_utf8_lossy(entry).into_owned());
    assert_eq!(
        held, None,
        "the render service {service} the session started is handed the control socket's path"
    );
}

/// The session's render service running under `runtime`, with the environment it was started
/// with: the service confines itself and starts no program of its own, so what it inherited is
/// read from `/proc`, as a program of the same user reads it. The runtime directory names the
/// session it belongs to, which the service keeps in its environment even after the thread that
/// started it ends.
fn render_service_of(runtime: &Path) -> Option<(u32, Vec<u8>)> {
    let ours = format!("XDG_RUNTIME_DIR={}", runtime.display());
    for entry in std::fs::read_dir("/proc").ok()?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(cmdline) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
            continue;
        };
        let render_service = cmdline
            .split(|byte| *byte == 0)
            .any(|arg| arg == b"__render-service");
        if !render_service {
            continue;
        }
        let Ok(environ) = std::fs::read(format!("/proc/{pid}/environ")) else {
            continue;
        };
        if environ
            .split(|byte| *byte == 0)
            .any(|entry| entry == ours.as_bytes())
        {
            return Some((pid, environ));
        }
    }
    None
}
