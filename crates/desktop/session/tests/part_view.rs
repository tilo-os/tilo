//! Which view draws a part of the shell is the person's to choose: binding the window-menu part to
//! another app's view shows that view where the shell shipped its own, while the menu itself stays
//! the reading it was, and binding it again while the menu is up swaps the view under it.
//! The probe is an ordinary app the session starts for the part (`.tests/bin/surface_probe.rs`): it
//! reads `desktop:window-menu` through the connection the session attests and the device's daemon
//! serves, and reports what it saw.
//! A view written in tilolang is not a program the session starts: the session runs it itself, over
//! the same reading, and its presses reach the menu's own verbs through the session's API. The
//! view here is compiled against the surface the session publishes for the part, as a person
//! writing one does.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    clippy::arithmetic_side_effects,
    reason = "test fixtures: a failed step is the assertion, and the session \
              lives until the app it starts is done"
)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use settings_sections::service::SettingsService;
use tilo_compositor::InputEvent;
use tilo_desktop_model::Layout;
use tilo_session::parts::BINDINGS;
use tilo_session::shell::state::WINDOW_MENU;
use tilo_session::{AppSocket, Options, Session};
use tilo_test_env::{ScopedEnv, TestHome};

/// What a key sends, evdev codes.
const KEY_ESCAPE: u32 = 1;
const KEY_TAB: u32 = 15;
const KEY_ENTER: u32 = 28;
const KEY_F10: u32 = 68;
const KEY_LEFT_META: u32 = 125;

/// One display's refresh: how often the session asks its clients for their next frame.
const REFRESH: Duration = Duration::from_millis(16);

/// What a key sends, as the compositor sees it: the part's view takes the keys while it is up.
fn key(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
    session.step(REFRESH).expect("a turn of the session");
}

fn tap(session: &mut Session, keycode: u32) {
    key(session, keycode, true);
    key(session, keycode, false);
}

/// Super+F10, the window menu's chord.
fn press_window_menu(session: &mut Session) {
    key(session, KEY_LEFT_META, true);
    tap(session, KEY_F10);
    key(session, KEY_LEFT_META, false);
}

/// The pointer's primary button, as the compositor names it.
const BTN_LEFT: u32 = 0x110;

/// A view of the window menu written in tilolang, over the surface the session publishes for the
/// part: it says whether the menu is up, which it reads from the menu, and its buttons invoke the
/// menu's own verbs — one that moves the menu and leaves it up, one that closes it.
const MENU_VIEW: &str = r#"app so.tilo.partprobe "Window menu probe"

use desktop as desktop

view menu(m: desktop.WindowMenu) {
  stack {
    text(if m.tab != .none { "A window's menu" } else { "No window's menu" })
    button("Move the menu", on: desktop.open(m, tab: .none, anchor: .some("40,50"))) as moved
    button("Close the menu", on: desktop.close(m)) as close
  }
}
"#;

/// A view of the window menu written in tilolang that shows the rows the menu offers, each a button
/// invoking the menu's `choose` , over the surface the session publishes for the part. A rule
/// between groups is a line, not a choice, so it draws no button; the rows of a row that opens a
/// submenu are drawn beside it, as the menu itself offers them.
const ROWS_VIEW: &str = r#"app so.tilo.partrows "Window menu rows"

use desktop as desktop

view menu(m: desktop.WindowMenu) {
  stack {
    for item in m.rows {
      if not item.separator {
        button(item.label, on: desktop.choose(m, row: item.id))
        for child in item.children {
          button(child.label, on: desktop.choose(m, row: child.id))
        }
      }
    }
  }
}
"#;
use crate::common::probe::{probe_binary, reading, until_reported};
use crate::common::tree::layout_tree;
use tilo_compositor::OutputConfig;

/// The session the probe talks to: headless, its app wire on `socket` , showing one window, keeping
/// the person's settings as the session does.
fn session_with(socket: &Path, tree: Layout) -> Session {
    let mut session = crate::common::headless(Options {
        collab: false,
        app_socket: AppSocket::At(socket.to_path_buf()),
        services: vec![Box::new(SettingsService::new())],
        ..Options::default()
    });
    session.handle().replace_tree(tree);
    session.step(REFRESH).expect("a turn of the session");
    session
}

/// [`session_with`] on a device daemon of its own: a session's apps reach the published resources
/// through the device's daemon, so a view the session starts for a part reads the part only on the
/// daemon's wire. The window the menu is for stands on the workspace the person has in front, as a
/// window does: the shell lays out the workspace records its daemon holds, never a layout of the
/// test's own.
fn session_on_a_daemon(socket: &Path) -> Session {
    let mut session = crate::common::on_its_daemon_with(
        &[OutputConfig::new(
            "HEADLESS-1",
            crate::common::WIDTH,
            crate::common::HEIGHT,
        )],
        |_device| Options {
            collab: false,
            app_socket: AppSocket::At(socket.to_path_buf()),
            services: vec![Box::new(SettingsService::new())],
            ..Options::default()
        },
    );
    let active = crate::common::wait_for(&mut session, "a workspace in front", |session| {
        session.handle().read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        })
    });
    let mut tree = session.handle().read(Clone::clone);
    // The window the menu is for, on the workspace in front: the strip and group the other tests'
    // layout gives it.
    let strips = layout_tree().workspaces[0].strips.clone();
    let strip = strips[0].id;
    let group = strips[0].window_groups[0].id;
    let workspace = tree
        .workspaces
        .iter_mut()
        .find(|held| held.id() == active)
        .expect("the workspace in front is the person's");
    workspace.strips = strips;
    tree.active_strip.insert(active, strip);
    tree.active_group.insert(strip, group);
    session.handle().replace_tree(tree);
    session.step(REFRESH).expect("a turn of the session");
    session
}

/// The rows the menu offers, as the reading gives them.
fn rows(session: &Session) -> Value {
    session
        .read(WINDOW_MENU)
        .and_then(|reading| reading.get("rows").cloned())
        .expect("the menu is up and offers its rows")
}

/// Whether the view draws a control for every row `rows` offers, the rows of a submenu with them: a
/// row that opens one is a row too, and the rule between two groups is no choice to draw.
fn draws_every_row(session: &Session, rows: &Value) -> bool {
    rows.as_array().into_iter().flatten().all(|row| {
        let drawn = row["separator"].as_bool() == Some(true)
            || row["label"]
                .as_str()
                .is_some_and(|label| session.part_control("window-menu", label).is_some());
        drawn && draws_every_row(session, &row["children"])
    })
}

/// The label of the row `id` offers, in a submenu or not.
fn row_label(offered: &Value, id: &str) -> String {
    fn search<'a>(rows: &'a Value, id: &str) -> Option<&'a Value> {
        rows.as_array().into_iter().flatten().find_map(|row| {
            if row["id"] == json!(id) {
                Some(row)
            } else {
                search(&row["children"], id)
            }
        })
    }
    search(offered, id)
        .and_then(|row| row["label"].as_str())
        .unwrap_or_else(|| panic!("the menu offers `{id}`: {offered}"))
        .to_owned()
}

/// Bind the window-menu part to the view `view` of `app` , as a person or an agent does through the
/// settings API.
fn bind(session: &mut Session, app: &str, view: &str) {
    let mut arguments = Map::new();
    arguments.insert("part".into(), json!("window-menu"));
    arguments.insert("app".into(), json!(app));
    arguments.insert("view".into(), json!(view));
    session
        .invoke(BINDINGS, "bind", &arguments)
        .expect("the part takes a binding");
}

/// The program the probe is pointed at, under the name the app `app` 's view runs as:
/// `so.tilo.window-menu` runs as `tilo-window-menu`
/// ([`Binding::program`](tilo_session::parts::Binding::program)).
fn installed(environment: &mut ScopedEnv, app: &str, probe: &Path) {
    let program = format!(
        "tilo-{}",
        app.strip_prefix("so.tilo.")
            .unwrap_or(app)
            .replace('.', "-")
    );
    environment.set(
        format!("TILO_SURFACE_{}", program.to_uppercase().replace('-', "_")),
        probe,
    );
}

/// The session's turns until `done` holds.
#[track_caller]
fn until(session: &mut Session, what: &str, mut done: impl FnMut(&Session) -> bool) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        session.settle_services();
        session.step(REFRESH).expect("a turn of the session");
        if done(session) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the session never {what}: {:?}",
            session.part_labels("window-menu")
        );
    }
}

/// Press the control the part's view shows as `name` with the pointer, as a person does.
#[track_caller]
fn press(session: &mut Session, name: &str) {
    let (x, y, w, h) = session
        .part_control("window-menu", name)
        .unwrap_or_else(|| {
            panic!(
                "the part's view shows {name}: {:?}",
                session.part_labels("window-menu")
            )
        });
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    session
        .compositor()
        .input(InputEvent::PointerMotion { x, y })
        .expect("the pointer moves");
    session.step(REFRESH).expect("a turn of the session");
    for pressed in [true, false] {
        session
            .compositor()
            .input(InputEvent::PointerButton {
                button: BTN_LEFT,
                pressed,
            })
            .expect("the pointer presses");
        session.step(REFRESH).expect("a turn of the session");
    }
}

/// The package `source` compiles to, against the surface the session publishes for `part` and
/// written where the session finds a package of this machine: a payload directory holding
/// `app.wasm` , as an installed app's has.
#[track_caller]
fn package(dir: &Path, part: &str, source: &str) -> PathBuf {
    let surface = tilo_session::parts::surface(part).expect("the part's state has a surface");
    let surfaces = tilolang_tilo::catalogue::parse_surfaces(&surface.text)
        .expect("the surface the session publishes for the part");
    let meta = tilolang_tilo::catalogue::package_of(&surface.app, &surface.title, &surfaces);
    let compiled = tilolang_tilo::tilolang::compile_package(
        source,
        &tilolang_tilo::tilolang::IdsLock::new(),
        std::slice::from_ref(&meta),
    )
    .unwrap_or_else(|diagnostics| panic!("the view does not compile: {diagnostics:#?}"));
    std::fs::create_dir_all(dir).expect("the package's directory");
    std::fs::write(dir.join("app.wasm"), &compiled.wasm).expect("the package's module");
    std::fs::write(dir.join("app.ids"), compiled.ids.to_text()).expect("the package's ids");
    dir.to_path_buf()
}

#[test]
fn a_bound_view_draws_the_menu_and_binding_another_swaps_it_while_it_is_up() {
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let report = root.path().join("report");
    let mut environment = ScopedEnv::new();
    let probe = probe_binary();
    // The same probe under two names: what the session starts for the part when the person binds
    // one app's view, and another.
    installed(&mut environment, "so.tilo.probe-one", &probe);
    installed(&mut environment, "so.tilo.probe-two", &probe);
    environment.set("SURFACE_PROBE_REPORT", &report);
    environment.set("SURFACE_PROBE_RESOURCE", WINDOW_MENU);
    // The probe is the view that draws the part here: it stays up while the menu is, as a view
    // does, so the session keeps it as the part's.
    environment.set("SURFACE_PROBE_STAY", "1");
    let mut session = session_on_a_daemon(&socket);
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    let offered = rows(&session);
    let before = session.read(WINDOW_MENU).expect("the menu is up");

    // The person binds the part while the menu is up: the view they chose draws it, and it reads
    // the menu the shell published.
    bind(&mut session, "so.tilo.probe-one", "menu");
    let first = until_reported(&mut session, &report);
    let seen = reading(&first, "read: ");
    assert_eq!(
        seen["rows"], offered,
        "the view bound to the part shows the rows the menu offers: {first}"
    );
    assert_eq!(
        session.read(WINDOW_MENU).expect("the reading"),
        before,
        "and the menu itself is the same reading it was"
    );
    assert!(
        session.surfaces().running("window-menu"),
        "the view the person bound is what draws the part"
    );

    // Another binding, while the menu is still up: the view that drew it goes and the one bound now
    // starts, over the same reading.
    std::fs::remove_file(&report).expect("the report is the first view's");
    bind(&mut session, "so.tilo.probe-two", "menu");
    let second = until_reported(&mut session, &report);
    let seen = reading(&second, "read: ");
    assert_eq!(
        seen["rows"], offered,
        "the view bound now shows the same rows: {second}"
    );
    assert_eq!(
        session.read(WINDOW_MENU).expect("the reading"),
        before,
        "rebinding the part never touched the menu the shell publishes"
    );
}

#[test]
fn an_app_the_session_did_not_start_reads_nothing_of_the_part() {
    // What a part's view reads is the session's, reached through the launch the session records
    // for the view it starts: a process it never started is refused, though it names itself the
    // app the part is bound to. Binding a part is no grant to the reading on its own.
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let probe = probe_binary();
    let mut environment = ScopedEnv::new();
    installed(&mut environment, "so.tilo.probe-one", &probe);
    environment.set("SURFACE_PROBE_RESOURCE", WINDOW_MENU);
    // The view the part is bound to stays up as a view does, so the session's own start of it is
    // what stands beside the process that was never started.
    environment.set("SURFACE_PROBE_STAY", "1");
    let mut session = session_on_a_daemon(&socket);
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    let offered = rows(&session);
    assert!(
        offered.as_array().is_some_and(|rows| !rows.is_empty()),
        "the menu is up with rows: {offered}"
    );
    // The person binds the part to the app, and the session starts its view: what the reading
    // reaches is the launch of that view, never the binding alone.
    bind(&mut session, "so.tilo.probe-one", "menu");
    until(
        &mut session,
        "starts the view bound to the part",
        |session| session.surfaces().running("window-menu"),
    );

    // An app on the session's own wire that the session never started, naming itself the app bound
    // to the part and the workspace in front: the wire attests every launch, so its read is
    // refused and it is told why.
    let workspace = session.handle().read(|tree| tree.active.to_string());
    let (seen, received) = std::sync::mpsc::channel();
    let asking = socket;
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime for the app");
        runtime.block_on(async move {
            let mut stream =
                std::os::unix::net::UnixStream::connect(&asking).expect("the app wire's socket");
            launcher::services::write_collab_handoff(&mut stream, "so.tilo.probe-one", &workspace)
                .expect("the launcher names the app on the connection");
            stream
                .set_nonblocking(true)
                .expect("the connection is ready for the runtime");
            let stream = tokio::net::UnixStream::from_std(stream).expect("a runtime stream");
            let (reader, writer) = stream.into_split();
            let (client, carrying) = runtime_collab::CollabClient::over(reader, writer);
            tokio::spawn(carrying);
            let refused = client
                .services()
                .snapshot(WINDOW_MENU)
                .await
                .expect_err("the wire refuses an app the session did not start");
            seen.send(refused.to_string())
                .expect("the test waits for the refusal");
        });
    });
    let told = crate::common::wait_for(&mut session, "the refused read", |session| {
        session.settle_services();
        session.step(REFRESH).expect("a turn of the session");
        received.try_recv().ok()
    });
    assert!(
        told.contains("recorded no launch"),
        "the session refuses the reading to an app it did not start, and says why: {told}"
    );
}

#[test]
fn a_part_the_system_draws_refuses_a_binding() {
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let mut session = session_with(&socket, layout_tree());
    for part in ["lock", "consent", "portal", "auth", "display-confirm"] {
        let mut arguments = Map::new();
        arguments.insert("part".into(), json!(part));
        arguments.insert("app".into(), json!("so.tilo.probe-one"));
        arguments.insert("view".into(), json!("menu"));
        let refused = session
            .invoke(BINDINGS, "bind", &arguments)
            .expect_err("the system's own part refuses a view of someone else's");
        assert!(
            format!("{refused}").contains("draws"),
            "the refusal says the shell draws it itself: {refused}"
        );
    }
    let bound = session
        .read(BINDINGS)
        .and_then(|reading| reading.get("bindings").cloned())
        .expect("the settings read");
    assert_eq!(bound, json!({}), "and nothing was bound");
}

#[test]
fn a_package_bound_to_the_part_reads_the_menu_and_closes_it_through_its_own_verb() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let report = root.path().join("report");
    let payload = package(&root.path().join("part-probe"), "window-menu", MENU_VIEW);
    let mut environment = ScopedEnv::new();
    // The view the person binds, and the one the session ships with while they have bound none.
    installed(&mut environment, "so.tilo.partprobe", &payload);
    environment.set("SURFACE_PROBE_REPORT", &report);
    environment.set("SURFACE_PROBE_RESOURCE", WINDOW_MENU);
    let mut session = session_with(&socket, layout_tree());
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    until(&mut session, "the menu is up", |session| {
        session
            .read(WINDOW_MENU)
            .is_some_and(|reading| reading.get("tab") == Some(&json!("20")))
    });

    // The person binds a view written in tilolang: the session runs it itself, over the reading it
    // publishes for the part, and the program that drew the menu goes.
    bind(&mut session, "so.tilo.partprobe", "menu");
    until(&mut session, "draws the view the person bound", |session| {
        session
            .part_control("window-menu", "Close the menu")
            .is_some()
    });
    assert!(
        !session.surfaces().running("window-menu"),
        "the session runs the package in its own process, not as a program"
    );
    let labels = session.part_labels("window-menu");
    assert!(
        labels.iter().any(|label| label == "A window's menu"),
        "the view reads the menu the session publishes, which has a window's menu up: {labels:?}"
    );
    assert_eq!(
        session
            .read(WINDOW_MENU)
            .and_then(|reading| reading.get("tab").cloned()),
        Some(json!("20")),
        "and reading it changed nothing"
    );

    // The person presses what the view drew: the menu moves where the view's own argument says,
    // which no press of the session's own could do, so what ran is the verb the view asked for,
    // through the session's API.
    press(&mut session, "Move the menu");
    until(
        &mut session,
        "moves the menu where the view asked it to",
        |session| {
            session.read(WINDOW_MENU).is_some_and(|reading| {
                reading.get("anchor") == Some(&json!({ "x": 40.0, "y": 50.0 }))
            })
        },
    );
    assert_eq!(
        session
            .read(WINDOW_MENU)
            .and_then(|reading| reading.get("tab").cloned()),
        Some(json!("20")),
        "and the menu is still the menu it was, over the window it was for"
    );
    assert!(
        session
            .part_control("window-menu", "Close the menu")
            .is_some(),
        "the view stands where the reading puts it, with the menu still up"
    );

    // And pressing the button that closes the menu closes it.
    press(&mut session, "Close the menu");
    until(
        &mut session,
        "closes the menu the view asked it to",
        |session| {
            session
                .read(WINDOW_MENU)
                .is_some_and(|reading| reading.get("tab").is_some_and(Value::is_null))
        },
    );
    let namespace = tilo_session::surfaces::namespace(tilo_session::shell::state::WINDOW_MENU_PART);
    assert_eq!(
        session.compositor().layer_shown(&namespace),
        Some(false),
        "and the view it drew stands hidden until a menu opens again"
    );
}

#[test]
fn a_package_that_is_no_view_of_the_part_leaves_it_to_the_one_the_session_ships_with() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let report = root.path().join("report");
    let payload = package(&root.path().join("part-probe"), "window-menu", MENU_VIEW);
    let mut environment = ScopedEnv::new();
    installed(&mut environment, "so.tilo.partprobe", &payload);
    environment.set("SURFACE_PROBE_REPORT", &report);
    environment.set("SURFACE_PROBE_RESOURCE", WINDOW_MENU);
    let mut session = session_with(&socket, layout_tree());
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    until(
        &mut session,
        "draws the menu the session ships with",
        |session| session.part_control("window-menu", "Full screen").is_some(),
    );

    // The package the person bound declares no view by that name: it is no view for the part, and
    // the session puts its own back rather than leaving the menu undrawn.
    bind(&mut session, "so.tilo.partprobe", "no-such-view");
    until(
        &mut session,
        "draws the view the session ships with again",
        |session| session.part_control("window-menu", "Full screen").is_some(),
    );
    assert!(
        session
            .part_control("window-menu", "Move the menu")
            .is_none(),
        "and the package that did not run draws nothing"
    );
    assert_eq!(
        session
            .read(WINDOW_MENU)
            .and_then(|reading| reading.get("tab").cloned()),
        Some(json!("20")),
        "the menu is still the menu the person opened"
    );
}

#[test]
fn a_package_bound_to_the_part_shows_the_menu_rows_and_choosing_one_runs_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let payload = package(&root.path().join("part-rows"), "window-menu", ROWS_VIEW);
    let mut environment = ScopedEnv::new();
    installed(&mut environment, "so.tilo.partrows", &payload);
    let mut session = session_with(&socket, layout_tree());
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    until(&mut session, "the menu is up", |session| {
        session
            .read(WINDOW_MENU)
            .is_some_and(|reading| reading.get("tab") == Some(&json!("20")))
    });

    // The view the person bound shows every row the menu offers, each labelled as the menu labels
    // it, the rows of its submenus with them: the rows of another app's reading read as the records
    // the shell declares, and a submenu is a row of it rather than a second reading to walk.
    let offered = rows(&session);
    bind(&mut session, "so.tilo.partrows", "menu");
    until(&mut session, "shows the rows the menu offers", |session| {
        draws_every_row(session, &offered)
    });
    let shares = row_label(&offered, "window-width");
    assert!(
        session
            .part_control("window-menu", &row_label(&offered, "window-width-wide"))
            .is_some(),
        "the view reaches a row inside `{shares}`: {:?}",
        session.part_labels("window-menu")
    );

    // The person presses the row that maximizes the window: the view's own `choose` , through the
    // session's API, runs the command the row means and the menu closes.
    press(&mut session, &row_label(&offered, "window-maximize"));
    until(
        &mut session,
        "chooses the row the person pressed",
        |session| {
            session
                .read(WINDOW_MENU)
                .is_some_and(|reading| reading.get("tab").is_some_and(Value::is_null))
        },
    );

    // The window is maximized now, which only the row's command does: the menu opened again offers
    // its opposite, and the view draws that.
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens again");
    let reopened = rows(&session);
    assert!(
        reopened
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["id"] == json!("window-restore")),
        "the row the view chose maximized the window: {reopened}"
    );
    let restore = row_label(&reopened, "window-restore");
    until(
        &mut session,
        "draws the rows the window offers now",
        |session| session.part_control("window-menu", &restore).is_some(),
    );
}

/// The shortcut and the action draw the menu through the shell's own view, over the reading
/// `desktop:window-menu` publishes: every row the reading offers is drawn, Escape closes without
/// choosing, and the keyboard chooses a row as the pointer does.
#[test]
fn the_window_menu_chord_draws_the_shells_view_and_the_keyboard_chooses() {
    let _home = TestHome::new().expect("a home of the test's own");
    let _settled = tilo_ui_base::motion::testing::settled();
    // The store the session installs the shell from: the shipped view is the shell's window_menu.
    let _store = crate::common::app_store();
    assert!(
        app_catalogue::apps::read_one_from_env("so.tilo.shell")
            .expect("the store reads")
            .is_some(),
        "the shell is installed, so its own view draws the part"
    );
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let mut session = session_with(&socket, layout_tree());

    // Super+F10 opens the window in front's menu: the shell's view draws the rows the reading
    // offers, each named as the reading names it.
    press_window_menu(&mut session);
    until(&mut session, "draws the menu the chord opened", |session| {
        session.part_control("window-menu", "Full screen").is_some()
    });
    let offered = rows(&session);
    assert!(
        draws_every_row(&session, &offered),
        "the shell's view draws every row the menu offers: {:?}",
        session.part_labels("window-menu")
    );

    // Escape closes it without choosing: the reading says no window's menu is up, and the view
    // draws nothing.
    tap(&mut session, KEY_ESCAPE);
    until(&mut session, "closes the menu on Escape", |session| {
        session
            .read(WINDOW_MENU)
            .is_some_and(|reading| reading.get("tab").is_some_and(Value::is_null))
    });
    assert!(
        session
            .read(WINDOW_MENU)
            .is_some_and(|reading| reading.get("tab").is_some_and(Value::is_null)),
        "and the session holds no menu open any more"
    );
    let namespace = tilo_session::surfaces::namespace(tilo_session::shell::state::WINDOW_MENU_PART);
    assert_eq!(
        session.compositor().layer_shown(&namespace),
        Some(false),
        "and nothing of it is drawn once it is down"
    );

    // Opened again, the keyboard walks the rows and Enter chooses the first one the window
    // offers: revealing a window already in front is refused, so the first choice is Full screen.
    press_window_menu(&mut session);
    until(&mut session, "draws the menu again", |session| {
        session.part_control("window-menu", "Full screen").is_some()
    });
    tap(&mut session, KEY_TAB);
    tap(&mut session, KEY_ENTER);
    until(&mut session, "chooses a row with the keyboard", |session| {
        session
            .read(WINDOW_MENU)
            .is_some_and(|reading| reading.get("tab").is_some_and(Value::is_null))
    });

    // What the keyboard chose ran the row's command: the window is full screen, so the menu
    // opened again offers the way back.
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens again");
    let reopened = rows(&session);
    assert!(
        reopened
            .as_array()
            .into_iter()
            .flatten()
            .any(|row| row["id"] == json!("window-exit-fullscreen")),
        "the keyboard chose Full screen: {reopened}"
    );
}

/// Type "hi" into the part's field and say whether the view says it holds it.
fn type_into_the_field(session: &mut Session) -> bool {
    for letter in "hi".chars() {
        assert!(
            session.compositor().type_char(letter).unwrap(),
            "the key types {letter:?}"
        );
        session.step(REFRESH).expect("a turn of the session");
    }
    session.settle_services();
    session.step(REFRESH).expect("a turn of the session");
    session
        .part_labels("window-menu")
        .iter()
        .any(|label| label == "typed: hi")
}

/// A view of the window menu with an autofocus field: what the person types goes into the field
/// while the part holds the keyboard, and the words under it show what it holds.
const FIELD_VIEW: &str = r#"app so.tilo.fieldprobe "Window menu field"

use desktop as desktop

view menu(m: desktop.WindowMenu) {
  state typed: Text = ""
  stack {
    ui.TextInput(bind: typed, autofocus: true, placeholder: "Type")
    text("typed: {typed}")
    button("Close the menu", on: desktop.close(m)) as close
  }
}
"#;

/// A part that takes the keyboard types into the field it focused on arrival: the focus a
/// window's surface gets reaches a session-owned view's tree, and the view claims the keys its
/// field types into. (Escape, which puts a surface over the desktop away, stays the shell's:
/// `overlays::escape_closes_the_topmost_surface_that_answers_it` holds that side.)
#[test]
fn a_part_holding_the_keyboard_types_into_its_focused_field() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let _home = TestHome::new().expect("a home of the test's own");
    let root = crate::common::private_home();
    let socket = root.path().join("collab.sock");
    let report = root.path().join("report");
    let payload = package(&root.path().join("field-probe"), "window-menu", FIELD_VIEW);
    let mut environment = ScopedEnv::new();
    installed(&mut environment, "so.tilo.fieldprobe", &payload);
    environment.set("SURFACE_PROBE_REPORT", &report);
    environment.set("SURFACE_PROBE_RESOURCE", WINDOW_MENU);
    let mut session = session_with(&socket, layout_tree());
    session
        .invoke(
            WINDOW_MENU,
            "open",
            &json!({ "tab": "20" })
                .as_object()
                .expect("an object")
                .clone(),
        )
        .expect("the menu opens");
    bind(&mut session, "so.tilo.fieldprobe", "menu");
    until(&mut session, "draws the field's view", |session| {
        session
            .part_labels("window-menu")
            .iter()
            .any(|label| label.starts_with("typed:"))
    });

    // The part holds the keyboard: what is typed goes into the field it focused on arrival, with
    // no press to put it there first.
    assert!(
        type_into_the_field(&mut session),
        "the field took what was typed: {:?}",
        session.part_labels("window-menu")
    );
}
