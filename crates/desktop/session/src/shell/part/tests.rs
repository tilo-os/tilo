#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "test fixtures"
)]

use super::*;
use tilo_session_core::surfaces::Published;
use tilolang_tilo::origin::OriginType;
use tilolang_tilo::runtime::origin::OriginWrite;
use tilolang_tilo::runtime::store::Store as _;
use tilolang_tilo::runtime::{ResourceRef, Value};
use tilolang_tilo::shell::{Mirror, SHELL_FILES};

fn reading() -> LayoutReading {
    LayoutReading {
        person: "Pat".to_owned(),
        rows: vec![LayoutRowReading {
            key: "1".to_owned(),
            workspace: "1".to_owned(),
            name: "Main".to_owned(),
            current: true,
            ..LayoutRowReading::default()
        }],
        workspaces: vec![
            LayoutWorkspaceReading {
                key: "1".to_owned(),
                name: "Home".to_owned(),
                current: true,
                home: String::new(),
            },
            LayoutWorkspaceReading {
                key: "2".to_owned(),
                name: "Studio".to_owned(),
                current: false,
                home: String::new(),
            },
        ],
        ..LayoutReading::default()
    }
}

use crate::shell::part::tests_support::{
    compiled, part_of, part_with, publish_notices, publish_time,
};

fn part() -> (ShellPart, Rc<SessionLink>) {
    part_with(reading())
}

/// The canvas, as assistive technology names it: the map the framed style stands its places
/// on, whose free ground a press puts the caret on.
const CANVAS: &str = "Canvas";
/// The launcher's field, announced the same way: the view's own words for it, not the state's
/// name in the code (`query`).
const LAUNCHER_SEARCH: &str = "Search apps, windows, actions and files";

fn click(part: &mut ShellPart, name: &str) {
    let (x, y, w, h) = part
        .control_bounds(name)
        .unwrap_or_else(|| panic!("the bar shows {name}: {:?}", part.accessible_labels()));
    part.pointer_motion(x + w / 2.0, y + h / 2.0);
    part.prepare_frame();
    part.pointer_button(0x110, true);
    part.prepare_frame();
    part.pointer_button(0x110, false);
    for _ in 0..6 {
        part.prepare_frame();
    }
}

/// Choose the style `style` from the bar's preset switch, shown there as `label`, and publish the
/// choice as the session does once it read it from the person's record
/// ([`tests_support::publish_styles_choosing`]): the shell draws its screen in the style the
/// session publishes, never one the bar itself read from the record.
fn choose_style(part: &mut ShellPart, link: &SessionLink, label: &str, style: &str) {
    click(part, "Showing Strips");
    click(part, label);
    super::tests_support::publish_styles_choosing(link, style);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
}

/// Type `text` into the field that has the keyboard, a key at a time.
fn type_into(part: &mut ShellPart, text: &str) {
    for letter in text.chars() {
        for pressed in [true, false] {
            let key = tilo_session_core::surface::SurfaceKey {
                keycode: 0,
                at: std::time::Instant::now(),
                pressed,
                repeat: false,
                keysym: u32::from(letter),
                unmodified_keysym: u32::from(letter),
                latin_keysym: u32::from(letter),
                text: pressed.then(|| letter.to_string()),
                modifiers: tilo_session_core::surface::KeyModifiers::default(),
            };
            tilo_session_core::surface::ShellSurface::key(part, &key);
            part.prepare_frame();
        }
    }
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
}

/// Whether the shell package file `name` is a fixture the session does not run: a scenario each
/// layout check stages (`*.scenario.tl`) or the helpers they call (`scenarios.tl`), which stand
/// the shell over other apps' records for its shots and the layout check. The session compiles
/// the shell without them and needs no other app's package to do so.
fn fixture(name: &str) -> bool {
    name == "scenarios.tl" || name.ends_with(".scenario.tl")
}

/// The shell the session ships is every file of the package the session runs: a file added to
/// `apps/tl/shell` and not listed here would compile in `tilolang check` and fail only in the
/// session. [`fixture`] names the files it does not ship: the harness the session runs nothing
/// of (`SHELL_FILES`).
#[test]
fn the_shell_ships_every_file_of_its_package() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/shell");
    // The files the package's compiler reads, in the order it reads them, but its fixtures.
    let on_disk: Vec<String> = tilolang_tilo::tilolang::source::source_paths(&dir)
        .expect("the shell's package")
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !fixture(name))
        .collect();
    let shipped: Vec<String> = SHELL_FILES
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    assert_eq!(
        shipped, on_disk,
        "SHELL_FILES lists the package's files the session runs, in path order"
    );
}

/// The shell reaches the session only by calling its actions (`session.focus(window(w))`): it
/// compiles with no outside effect at all, so no press of it is a string the API reads.
#[test]
fn the_shell_compiles_with_no_outside_effect() {
    compile_shell().expect("the shell compiles");
    for (name, text) in SHELL_FILES {
        assert!(
            !text.contains("outside("),
            "{name} hands the session an outside effect; call the session's action instead"
        );
    }
}

/// No app names one of the session's actions as a string: each calls it on the session's
/// package (`use so.tilo.session as session`), which the checker holds to what the API takes.
#[test]
fn no_app_hands_the_session_a_string() {
    let apps = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps");
    let mut pending = vec![apps];
    let mut found = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("apps/ reads") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "tl")
                && std::fs::read_to_string(&path)
                    .expect("a .tl file reads")
                    .contains("outside(\"session.")
            {
                found.push(path.display().to_string());
            }
        }
    }
    assert!(found.is_empty(), "outside(\"session.…\") in {found:?}");
}

/// The centre up, with its search field, and nothing changing: the part draws no frame.
/// The field reports itself dirty every frame, as a leaf does; that is no reason to draw.
///
/// The centre's presses call the centre's own actions (`device.dismiss(device.notifications,
/// ...)`): Clear all and a notice's Dismiss each reach the session as that action, at that press
/// rather than at the next input.
#[test]
fn the_centre_draws_nothing_at_rest_and_a_press_in_it_hands_the_session_its_notice_action() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        part_with(super::tests_support::Staged::from(reading()).showing("centre"));
    publish_notices(
        &link,
        &serde_json::json!([{
            "number": 1,
            "title": "Backup finished",
            "body": "12 GB safe",
            "from": "Settings",
            "kind": "info",
            "seen": true,
            "actions": [],
        }]),
    );
    for _ in 0..8 {
        part.prepare_frame();
    }
    assert!(
        part.control_bounds("Backup finished").is_some(),
        "the centre shows the notice"
    );
    let before = part.work();
    assert!(
        before.measuring > 0,
        "the frames that laid the centre out measured the room its chrome leaves"
    );
    for _ in 0..20 {
        part.prepare_frame();
    }
    let after = part.work();
    assert_eq!(
        (
            after.turns - before.turns,
            after.drawn - before.drawn,
            after.measuring - before.measuring
        ),
        (0, 0, 0),
        "idle, the centre runs, draws and measures nothing"
    );
    // The idle frames ran and drew nothing, so the centre the presses land on is the one that
    // settled. Each press is answered, as the session's turn answers it, before the next.
    let mut served = Vec::new();
    click(&mut part, "Actions for Backup finished");
    for name in ["Dismiss", "Clear all"] {
        click(&mut part, name);
        link.serve(|ask| {
            served.push(ask.clone());
            Ok(())
        });
    }
    assert_eq!(
        served,
        vec![
            Ask {
                resource: "session:notifications".to_owned(),
                action: "dismiss".to_owned(),
                arguments: BTreeMap::from([("notification".to_owned(), 1.into())]),
                from: None,
            },
            Ask {
                resource: "session:notifications".to_owned(),
                action: "clear".to_owned(),
                arguments: BTreeMap::new(),
                from: None,
            },
        ],
        "refusals {:?}",
        part.refusals()
    );
}

#[test]
fn a_press_on_the_bar_hands_its_effect_to_the_session() {
    let (mut part, link) = part();
    click(&mut part, "Notifications");
    let effects = part
        .host
        .instance
        .host()
        .map(|host| host.store().pending_effects().len());
    assert!(
        link.has_asks(),
        "the press reached the session: effects {effects:?}, {:?}, refusals {:?}",
        part.work(),
        part.refusals()
    );
    let opening = link.asked.borrow().front().map(|(ask, _)| ask.clone());
    assert_eq!(
        opening.as_ref().map(|ask| ask.action.clone()),
        Some("show-surface".to_owned())
    );
    assert_eq!(
        opening.map(|ask| ask.arguments.get("surface").cloned()),
        Some(Some("centre".into())),
        "the bell opens the notification centre"
    );
}

/// While the device's daemon has not said which workspace is the person's, the bar stands at once
/// and its workspace and people show the toolkit's waiting state where they stand, naming no
/// workspace; once the answer is read, they are the person's.
#[test]
fn the_bar_waits_for_the_persons_workspace_and_then_names_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part_with(LayoutReading {
        person: "Pat".to_owned(),
        waiting: true,
        ..LayoutReading::default()
    });
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.says("Loading"),
        "the workspace's parts wait: {:?}",
        part.accessible_labels()
    );
    assert!(
        !part.says("Workspaces"),
        "no workspace is named before the answer: {:?}",
        part.accessible_labels()
    );
    link.publish_layout(reading());
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.says("Home"),
        "the person's workspace is named: {:?}",
        part.accessible_labels()
    );
    assert!(
        !part.says("Loading"),
        "nothing waits once the answer is read: {:?}",
        part.accessible_labels()
    );
}

/// What one discrete change costs the bar: printed per kind of change, for the record
/// of its frame budget; each must land in one turn.
#[test]
fn each_change_is_one_turn() {
    type Change = (&'static str, fn(&mut LayoutReading, &SessionLink));
    let (mut part, link) = part();
    for _ in 0..4 {
        part.prepare_frame();
    }
    let mut now = reading();
    let changes: [Change; 3] = [
        ("minute", |_, link| publish_time(link, "4:29 PM")),
        ("notification", |_, link| {
            publish_notices(
                link,
                &serde_json::json!([{
                    "number": 1,
                    "title": "Backup finished",
                    "body": "",
                    "from": "",
                    "kind": "info",
                    "seen": false,
                    "actions": [],
                }]),
            );
        }),
        ("workspace switch", |r, _| {
            // The reading lists the strip the bar shows first, so the switch moves the
            // mark on to the workspace after it.
            let [home, studio, ..] = r.workspaces.as_mut_slice() else {
                panic!("the reading lists both of the bar's workspaces");
            };
            home.current = false;
            studio.current = true;
        }),
    ];
    for (name, change) in changes {
        change(&mut now, &link);
        link.publish_layout(now.clone());
        let before = part.work();
        part.prepare_frame();
        part.prepare_frame();
        let after = part.work();
        let ms = |a: std::time::Duration, b: std::time::Duration| {
            a.saturating_sub(b).as_secs_f64() * 1000.0
        };
        println!(
            "SHELL-CHANGE {name}: {} turns, {:.3} ms (update {:.3}, commit {:.3} of which sync {:.3}, receive {:.3}, layout {:.3}), {} drawn {:.3} ms",
            after.turns - before.turns,
            ms(after.turning, before.turning),
            ms(after.updating, before.updating),
            ms(after.committing, before.committing),
            ms(after.syncing, before.syncing),
            ms(after.receiving, before.receiving),
            ms(after.laying_out, before.laying_out),
            after.drawn - before.drawn,
            ms(after.drawing, before.drawing),
        );
        assert_eq!(after.turns - before.turns, 1, "{name} is one turn");
    }
}

#[test]
fn the_part_covers_the_screen_at_rest_and_while_its_menu_is_up() {
    let (mut part, _link) = part();
    assert_eq!(
        part.host.widgets.placement().size,
        (1280, 800),
        "the whole screen at rest"
    );
    assert!(
        part.accepts_pointer(900.0, 400.0),
        "the shell is the screen under the windows"
    );
    click(&mut part, "Home");
    assert_eq!(
        part.host.widgets.placement().size,
        (1280, 800),
        "still the whole screen"
    );
    assert!(part.control_bounds("Studio").is_some(), "the menu is up");
    assert!(
        part.below_windows(),
        "the open menu leaves the client visible"
    );
    assert!(
        part.layers().iter().any(|layer| layer.over_windows),
        "the menu itself must draw over the client"
    );
    assert!(
        part.accepts_over_windows(900.0, 400.0),
        "a press outside the menu must not reach the page beneath it"
    );
    // A press away from the menu closes it.
    part.pointer_motion(900.0, 400.0);
    part.prepare_frame();
    part.pointer_button(0x110, true);
    part.prepare_frame();
    part.pointer_button(0x110, false);
    for _ in 0..4 {
        part.prepare_frame();
    }
    assert!(part.control_bounds("Studio").is_none(), "the menu closed");
    assert!(!part.accepts_over_windows(900.0, 400.0));
}

/// A menu the person opened stands while the layout under it changes: a workspace the session
/// makes while they are choosing lists itself there, instead of the menu vanishing.
#[test]
fn the_workspaces_menu_stands_while_the_layout_changes_under_it() {
    let (mut part, link) = part();
    click(&mut part, "Home");
    assert!(part.control_bounds("Studio").is_some(), "the menu is up");
    // The session makes another workspace, in front.
    let mut reading = reading();
    reading.workspaces.push(LayoutWorkspaceReading {
        key: "3".to_owned(),
        name: "Garden".to_owned(),
        current: true,
        home: String::new(),
    });
    for workspace in &mut reading.workspaces {
        workspace.current = workspace.key == "3";
    }
    link.publish_layout(reading);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    assert!(
        part.control_bounds("Studio").is_some(),
        "the menu stands while the layout changes under it"
    );
    assert!(
        part.control_bounds("Garden").is_some(),
        "and lists the workspace the session made under it"
    );
    // And still chooses: the workspace in front is the one the person presses there.
    click(&mut part, "Studio");
    let asked = link.asked.borrow().front().map(|(ask, _)| ask.clone());
    assert_eq!(
        asked.map(|ask| (ask.action, ask.arguments)),
        Some((
            "switch-workspace".to_owned(),
            BTreeMap::from([("workspace".to_owned(), "2".into())])
        )),
        "{:?} {:?}",
        part.work(),
        part.refusals()
    );
}

/// A command the catalogue publishes as unable to run now is drawn disabled, with its reason
/// beside it, before anyone presses it: deleting the workspace in front is refused as the
/// person's own, and the row says so instead of asking and being refused. The link carries the
/// statement the session reads from its services' resources ([`SessionLink::publish_unavailable`]
/// is what `Shell::follow_places` publishes their actions through).
#[test]
fn a_command_the_catalogue_says_cannot_run_is_drawn_disabled_with_its_reason() {
    let (mut part, link) = part();
    let mut unavailable = tilolang_tilo::runtime::Unavailable::default();
    unavailable.insert("Desktop/delete-workspace", "own workspace");
    assert!(
        link.publish_unavailable(unavailable),
        "the catalogue said deleting that workspace cannot run"
    );
    click(&mut part, "Home");
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let nodes = part.widgets_mut().host_mut().a11y_nodes();
    let (_, node) = nodes
        .into_iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with("Delete Home"))
        })
        .unwrap_or_else(|| {
            panic!(
                "the menu offers deleting the workspace in front: {:?}",
                part.accessible_labels()
            )
        });
    assert_eq!(
        node.description(),
        Some("own workspace"),
        "the row says why it cannot run"
    );
    assert!(node.is_disabled(), "and it cannot be pressed");
}

/// A press on an app the person pinned to the dock asks the session to open that app
/// (`session.open_app(app)`), named by its app id: the session's API gets it on the shell's
/// chrome, and the app's place on the shell comes to the front.
#[test]
fn a_press_on_a_dock_app_asks_the_session_to_open_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part();
    let host = part.host.instance.host().expect("the shell runs");
    let app = part.host.instance.app().to_owned();
    let meta = host.package(&app).expect("the shell's package").meta;
    let shell = meta
        .named_roots
        .iter()
        .find(|root| root.name == SHELL_RECORD)
        .map(|root| root.ty.clone())
        .expect("the shell's record");
    let shell = host
        .root_resource(&app, &shell)
        .expect("the shell's record is made");
    let pin = meta
        .actions
        .iter()
        .find(|action| action.name == "pin")
        .expect("the shell's `pin`")
        .id
        .clone();
    // The person pins Sheets, as from a menu.
    host.runtime()
        .invoke_action(
            &tilolang_tilo::runtime::ids::MemberId::person("Pat").into(),
            (
                pin.as_str(),
                vec![
                    Value::resource(&shell),
                    Value::Text("so.tilo.sheets".to_owned()),
                    Value::Text("Sheets".to_owned()),
                    Value::Text("table".to_owned()),
                    Value::Text(String::new()),
                ],
            ),
        )
        .expect("Sheets is pinned");
    // The runtime wrote the pin to the shell's store: the next turn draws the dock over it.
    publish_time(&link, "4:29 PM");
    for _ in 0..6 {
        part.prepare_frame();
    }
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    assert!(
        part.control_bounds("Sheets").is_some(),
        "the dock shows Sheets: {labels:?}"
    );
    click(&mut part, "Sheets");
    let asked: Vec<Ask> = link
        .asked
        .borrow()
        .iter()
        .map(|(ask, _)| ask.clone())
        .collect();
    assert_eq!(
        asked,
        vec![Ask {
            resource: "desktop:chrome".to_owned(),
            action: "open-app".to_owned(),
            arguments: BTreeMap::from([("app".to_owned(), "so.tilo.sheets".into())]),
            from: None,
        }],
        "{:?}",
        part.refusals()
    );
}

/// A window fullscreen on the display a part stands on owns that display: the part steps aside,
/// with not a row of it over the window and no pointer taken there, and it is back over the
/// whole screen when the window leaves fullscreen. A window fullscreen on another display
/// leaves the part in place, and so does a surface of the shell's that is up: it is the person's
/// to look at over any window, a fullscreen one too.
#[test]
fn a_part_steps_aside_only_for_a_window_fullscreen_on_its_own_display() {
    // The surface that is up (`""`: the shell at rest), the displays fullscreen windows take,
    // and whether the part, which stands on `HEADLESS-1`, steps aside.
    let rows: [(&str, &[&str], bool); 4] = [
        ("", &["HEADLESS-1"], true),
        ("", &["HEADLESS-2"], false),
        ("", &["HEADLESS-2", "HEADLESS-1"], true),
        ("centre", &["HEADLESS-1"], false),
    ];
    let packages = compiled();
    for (here, fullscreen, aside) in rows {
        let (mut part, _link) = part_of(
            &packages,
            super::tests_support::Staged::from(reading()).showing(here),
            (1280, 800),
        );
        assert!(
            !part.aside(),
            "no window owns the display: the part stands ({here:?} up)"
        );
        assert_eq!(
            part.host.widgets.placement().size,
            (1280, 800),
            "the screen ({here:?} up)"
        );
        part.set_fullscreen(fullscreen.iter().map(|name| (*name).to_owned()).collect());
        assert_eq!(
            part.aside(),
            aside,
            "with a window fullscreen on {fullscreen:?} and {here:?} up"
        );
        if aside {
            // The window took the display the part stands on: it draws nothing there.
            assert_eq!(
                part.host.widgets.placement().size.1,
                1,
                "nothing of the part covers the window on {fullscreen:?}"
            );
            assert!(
                !part.accepts_pointer(100.0, 10.0),
                "the window under it takes the pointer on {fullscreen:?}"
            );
            assert!(
                part.layers().is_empty(),
                "not a row of the part is handed to the compositor over the window on \
                 {fullscreen:?}"
            );
        } else {
            assert_eq!(
                part.host.widgets.placement().size,
                (1280, 800),
                "the part stands over its screen with {fullscreen:?} fullscreen and {here:?} up"
            );
        }
        // The window leaves fullscreen: the part is back, over the whole screen.
        part.set_fullscreen(Vec::new());
        assert!(!part.aside(), "back after {fullscreen:?}");
        assert_eq!(
            part.host.widgets.placement().size,
            (1280, 800),
            "back over the screen after {fullscreen:?}"
        );
    }
}

#[test]
fn a_field_put_in_focus_takes_the_keys_and_a_press_elsewhere_hands_them_back() {
    // The compositor routes a key to the topmost surface that wants the keyboard. A part that
    // never says it wants it never hears a key, however the field is focused: the canvas's
    // caret (and every field the shell draws) stays empty.
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part();
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    assert!(
        !ShellSurface::wants_keyboard(&part),
        "a part nobody typed in leaves the keys to the window in front"
    );
    choose_style(&mut part, &link, CANVAS, "so.tilo.shell:frames");
    click(&mut part, CANVAS);
    assert!(
        ShellSurface::text_input(&part).is_some(),
        "the press on the canvas's free ground put the caret there"
    );
    assert!(
        ShellSurface::wants_keyboard(&part),
        "the caret takes the keys: what is typed goes to the part"
    );
    type_into(&mut part, "groceries");
    assert!(
        part.says("groceries"),
        "the entry shows what was typed: {:?}",
        part.accessible_labels()
    );
    // A press on a window over the shell (or anywhere off the part) hands the keys back: what
    // is typed next reaches what the person pressed on, and the entry keeps its words.
    ShellSurface::pressed_elsewhere(&mut part, 300.0, 300.0);
    part.prepare_frame();
    assert!(
        ShellSurface::text_input(&part).is_none(),
        "the field gave the keyboard up"
    );
    assert!(
        !ShellSurface::wants_keyboard(&part),
        "the part leaves the keys to the window again"
    );
    assert!(
        part.says("groceries"),
        "what was typed stands in the entry: {:?}",
        part.accessible_labels()
    );
}

#[test]
fn a_direction_the_views_have_nothing_left_for_is_the_desktops() {
    // The compositor hands the shell's part the keys while its own controls hold the focus. A
    // direction no control of its views lies that way is not the shell's: it asks the desktop to
    // move the focus on, so the bar and the windows are one order under the controller.
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, _link) = part();
    for _ in 0..4 {
        part.prepare_frame();
        part.draw();
    }
    let steps: Rc<std::cell::RefCell<Vec<FocusStep>>> = Rc::default();
    let held = Rc::clone(&steps);
    part.on_focus_leave(Rc::new(move |step| held.borrow_mut().push(step)));

    // The first direction seats the ring on the shell's first control: the key stays the views'.
    ShellSurface::key(&mut part, &super::tests_support::key(0xff54, true));
    assert!(
        part.host.widgets.takes_keys(),
        "the direction seated the ring on a control of the shell's"
    );
    assert!(
        steps.borrow().is_empty(),
        "the key that seated the ring did not leave the views: {:?}",
        steps.borrow()
    );

    // Leftwards at the leading edge of the ring, no control of the shell's lies that way: the
    // desktop moves the focus on to the window beside it.
    for _ in 0..6 {
        if !steps.borrow().is_empty() {
            break;
        }
        ShellSurface::key(&mut part, &super::tests_support::key(0xff51, true));
    }
    assert!(
        !steps.borrow().is_empty(),
        "a direction at the edge of the shell's controls left the views"
    );
    assert!(
        steps.borrow().iter().all(|step| *step == FocusStep::Left),
        "the desktop is told the way the press points: {:?}",
        steps.borrow()
    );
    assert!(
        part.host.widgets.takes_keys(),
        "with no window to go to the shell keeps its ring: the desktop takes it away when one takes the focus"
    );
}

#[test]
fn a_shell_holding_the_desktops_focus_takes_the_keys_a_window_would() {
    // No window holds the keyboard: the desktop's focus is the shell's, so its bar, dock and
    // surfaces answer the person's keys — how an empty desktop is reached by keyboard and by a
    // controller.
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part();
    for _ in 0..4 {
        part.prepare_frame();
        part.draw();
    }
    assert!(
        !ShellSurface::wants_keyboard(&part),
        "a window in front keeps the keys while the shell's own controls hold none"
    );
    link.seat().set(true);
    assert!(
        ShellSurface::wants_keyboard(&part),
        "the shell holding the desktop's focus answers the keys"
    );
}

#[test]
fn a_part_whose_display_went_stands_nowhere_until_it_comes_back() {
    let (mut part, _link) = part();
    let display = part.placement().expect("the part stands on its display");
    part.set_display(None, 1.0);
    assert!(part.layers().is_empty(), "nothing of it is drawn");
    assert!(!part.accepts_pointer(100.0, 10.0), "it takes no pointer");
    assert!(
        !tilo_session_core::surfaces::Published::offered(&part),
        "the API reaches the bars still there, not this one"
    );
    // The compositor tells it of the outputs left: it does not stretch over them.
    part.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
        rect: (1280, 0, 1280, 800),
        scale: 1.0,
    }]);
    assert_eq!(part.placement(), None, "it stays off the other display");
    // The display comes back: the part stands on it again.
    part.set_display(Some(display.clone()), 1.0);
    assert_eq!(part.placement(), Some(display));
    assert!(tilo_session_core::surfaces::Published::offered(&part));
    assert_eq!(
        part.host.widgets.placement().size,
        (1280, 800),
        "its whole screen"
    );
}

/// The person's layout: one strip on the shell, its one place a foreign window's (no
/// record), keyed `p1`.
fn one_window_layout() -> LayoutReading {
    LayoutReading {
        person: "Pat".to_owned(),
        front: String::new(),
        waiting: false,
        hosted_at: String::new(),
        people: Vec::new(),
        queries: Vec::new(),
        recents: Vec::new(),
        workspaces: vec![LayoutWorkspaceReading {
            key: "w1".to_owned(),
            name: "Home".to_owned(),
            current: true,
            home: String::new(),
        }],
        rows: vec![LayoutRowReading {
            key: "r1".to_owned(),
            workspace: "w1".to_owned(),
            name: "Main".to_owned(),
            shell: String::new(),
            current: true,
            ..LayoutRowReading::default()
        }],
        strips: vec![LayoutStripReading {
            key: "s1".to_owned(),
            workspace: "w1".to_owned(),
            row: "r1".to_owned(),
            width: 600,
            placed: true,
            canvas_width: 600,
            canvas_height: 400,
            ..LayoutStripReading::default()
        }],
        places: vec![LayoutPlaceReading {
            key: "p1".to_owned(),
            strip: "s1".to_owned(),
            shows: "Terminal".to_owned(),
            ..LayoutPlaceReading::default()
        }],
    }
}

/// One row of one workspace whose two strips stand on two displays, each showing one window:
/// "Groceries" on display 0 and "Packing list" on display 1.
fn two_display_reading() -> LayoutReading {
    LayoutReading {
        person: "Pat".to_owned(),
        rows: vec![LayoutRowReading {
            key: "r1".to_owned(),
            workspace: "w1".to_owned(),
            name: "Main".to_owned(),
            current: true,
            ..LayoutRowReading::default()
        }],
        workspaces: vec![LayoutWorkspaceReading {
            key: "w1".to_owned(),
            name: "Home".to_owned(),
            current: true,
            ..LayoutWorkspaceReading::default()
        }],
        strips: vec![
            LayoutStripReading {
                key: "s0".to_owned(),
                workspace: "w1".to_owned(),
                row: "r1".to_owned(),
                display: 0,
                width: 500,
                active: "p0".to_owned(),
                ..LayoutStripReading::default()
            },
            LayoutStripReading {
                key: "s1".to_owned(),
                workspace: "w1".to_owned(),
                row: "r1".to_owned(),
                display: 1,
                width: 500,
                active: "p1".to_owned(),
                ..LayoutStripReading::default()
            },
        ],
        places: vec![
            LayoutPlaceReading {
                key: "p0".to_owned(),
                strip: "s0".to_owned(),
                title: "Groceries".to_owned(),
                ..LayoutPlaceReading::default()
            },
            LayoutPlaceReading {
                key: "p1".to_owned(),
                strip: "s1".to_owned(),
                title: "Packing list".to_owned(),
                ..LayoutPlaceReading::default()
            },
        ],
        ..LayoutReading::default()
    }
}

/// Each display's part draws its own display's strips and no other's, and only the display in use
/// carries the whole bar. The part reads the display it stands on as its own (`device.screen`),
/// so the strips it filters by that display are its own, and its bar is the whole one exactly
/// when it is the display in use.
#[test]
fn a_part_draws_its_own_displays_strips_and_no_others() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let reading = two_display_reading();
    let display =
        |id: i64, connector: &str, primary: bool| tilo_session_core::shell::LayoutDisplayReading {
            id,
            connector: connector.to_owned(),
            name: connector.to_owned(),
            width: 1280,
            height: 800,
            scale: 1.0,
            primary,
            ..tilo_session_core::shell::LayoutDisplayReading::default()
        };
    let (mut first, _) = part_with(reading.clone());
    first.set_screen(Some(display(0, "HEADLESS-1", true)));
    for _ in 0..6 {
        first.prepare_frame();
        first.draw();
    }
    assert!(
        first.says("Groceries"),
        "the display in use draws its own window: {:?}",
        first.accessible_labels()
    );
    assert!(
        !first.says("Packing list"),
        "and no other display's: {:?}",
        first.accessible_labels()
    );
    assert!(
        first.says("Notifications"),
        "the display in use carries the whole bar: {:?}",
        first.accessible_labels()
    );
    let (mut second, _) = super::tests_support::part_beside(&first, reading);
    second.set_screen(Some(display(1, "HEADLESS-2", false)));
    for _ in 0..6 {
        second.prepare_frame();
        second.draw();
    }
    assert!(
        second.says("Packing list"),
        "the other display draws its own window: {:?}",
        second.accessible_labels()
    );
    assert!(
        !second.says("Groceries"),
        "and no other display's: {:?}",
        second.accessible_labels()
    );
    assert!(
        !second.says("Notifications"),
        "the other display carries the compact bar, with no bell: {:?}",
        second.accessible_labels()
    );
}

/// Match controls by their own accessible names inside the named window.
/// The title is plain text in both a one-place strip and a canvas frame.
fn window_control(part: &mut ShellPart, window: &str, control: &str) -> bool {
    let Some((x, y, w, h)) = part
        .control_bounds_all(window)
        .into_iter()
        .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
    else {
        return false;
    };
    part.control_bounds_all(control)
        .into_iter()
        .any(|(left, top, width, height)| {
            (x..x + w).contains(&(left + width / 2.0)) && (y..y + h).contains(&(top + height / 2.0))
        })
}

/// A part over the layout of one foreign window, its wells reporting to the handle it
/// returns.
fn showing_one_window() -> (ShellPart, Rc<SessionLink>, ui::widget::Wells) {
    let wells = ui::widget::Wells::new();
    let (mut part, link) = super::tests_support::part_as(reading(), Some(wells.clone()));
    link.publish_layout(one_window_layout());
    for _ in 0..6 {
        part.prepare_frame();
    }
    (part, link, wells)
}

#[test]
fn dismissing_the_share_popover_returns_the_keyboard_to_the_page() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, wells) = showing_one_window();
    let mut page = super::tests_support::window("p1", "At sea", "Browser", "s1");
    page["app_key"] = serde_json::json!("so.tilo.browser");
    page["as_page"] = serde_json::json!(true);
    page["preview"] = serde_json::json!("live");
    page["workspace_key"] = serde_json::json!("w1");
    super::tests_support::publish_windows(&link, &serde_json::json!([page]));
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(!ShellSurface::wants_keyboard(&part));
    click(&mut part, "Share this window");
    let (x, y, w, h) = part
        .control_bounds("Share live with workspace")
        .expect("explicit offer");
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    assert!(wells.well("p1").expect("the page").contains((x, y)));
    assert!(part.below_windows(), "the page stays visible");
    assert!(part.accepts_over_windows(x, y));
    assert!(ShellSurface::wants_keyboard(&part));
    for pressed in [true, false] {
        part.key(&super::tests_support::key(XKB_ESCAPE, pressed));
        part.prepare_frame();
    }
    assert!(part.control_bounds("Share live with workspace").is_none());
    assert!(!part.accepts_over_windows(x, y));
    assert!(
        !ShellSurface::wants_keyboard(&part),
        "Ctrl+L and Enter belong to the page"
    );
    part.set_theme(tilo_ui_base::Theme::dark());
    for _ in 0..4 {
        part.prepare_frame();
    }
    assert!(
        !ShellSurface::wants_keyboard(&part),
        "a new theme must not return the keyboard to Share (captured by {:?}, focused {:?}, pointer capture {})",
        part.cover,
        part.host
            .widgets
            .host()
            .focused_access_node()
            .and_then(|node| node.name),
        part.host
            .widgets
            .host()
            .root_widget()
            .wants_pointer_capture()
    );
}

/// The whole screen shows the person's layout between the bar and the dock, under the
/// preset switch, and a foreign window's place is a well reported to the window policy's
/// handle, on the output under the bar.
///
/// The framed canvas the switch then shows pans under a middle drag, and the window's well goes
/// with it in the frame the drag is drawn in: the window policy reads the well, so a window
/// stands in its frame wherever the person carries the canvas.
#[test]
fn the_screen_shows_the_layout_and_a_canvas_pan_carries_each_windows_well() {
    let (mut part, link, wells) = showing_one_window();
    assert!(part.below_windows(), "the windows stand over the screen");
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    for name in ["Notifications", "Showing Strips"] {
        assert!(
            labels.iter().any(|label| label == name),
            "the screen shows {name}: {labels:?}"
        );
    }
    // The preset switch is the bar's own menu, named by the preset in use: the ways of showing
    // the same layout are its items, offered when the person opens it.
    click(&mut part, "Showing Strips");
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    for name in [CANVAS, "Spaces"] {
        assert!(
            labels.iter().any(|label| label == name),
            "the preset menu offers {name}: {labels:?}"
        );
    }
    let well = wells
        .well("p1")
        .unwrap_or_else(|| panic!("the window's place is a well: {labels:?}"));
    assert!(
        well.width() >= 1.0 && well.height() >= 1.0 && well.x0 >= 0.0 && well.y0 > 0.0,
        "the well stands on the output, under the bar: {well:?}"
    );

    // The foreign window in this strip has no published app menu. The
    // strip can be maximized. Pinning is a control of the canvas instead.
    assert!(
        window_control(&mut part, "Terminal", "Maximize")
            && window_control(&mut part, "Terminal", "Close")
            && !window_control(&mut part, "Terminal", "Pin place"),
        "the windows show their controls: {labels:?}; Terminal names {:?}",
        part.control_bounds_all("Terminal")
    );
    // The preset switch shows the same place on the framed canvas, its well there.
    click(&mut part, CANVAS);
    super::tests_support::publish_styles_choosing(&link, "so.tilo.shell:frames");
    for _ in 0..6 {
        part.prepare_frame();
    }
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    let named = part.control_bounds_all("Terminal");
    assert!(
        !named.is_empty()
            && window_control(&mut part, "Terminal", "This window")
            && window_control(&mut part, "Terminal", "Pin place")
            && window_control(&mut part, "Terminal", "Close")
            && !window_control(&mut part, "Terminal", "Maximize")
            && labels.iter().any(|label| label == CANVAS),
        "the canvas shows: {labels:?}; Terminal names {named:?}; refused {:?}",
        part.refusals()
    );
    assert!(
        wells.well("p1").is_some_and(|well| well.width() >= 1.0),
        "the place is a well on the canvas"
    );

    // The canvas the two presses showed is the one the person now carries with a middle drag.
    for _ in 0..30 {
        part.prepare_frame();
    }
    let before = wells.well("p1").expect("the place is a well on the canvas");
    // A point on the canvas' ground, clear of the place: below and right of its well.
    let (x, y) = (before.x1 + 40.0, before.y1 + 40.0);
    part.pointer_motion(x, y);
    part.prepare_frame();
    part.pointer_button(0x112, true);
    part.prepare_frame();
    let mut seen = Vec::new();
    for step in 1..=5 {
        part.pointer_motion(x - 20.0 * f64::from(step), y - 10.0 * f64::from(step));
        part.prepare_frame();
        seen.push(wells.well("p1"));
    }
    part.pointer_button(0x112, false);
    part.prepare_frame();
    let after = wells.well("p1").expect("the place is still a well");
    assert!(
        (after.x0 - (before.x0 - 100.0)).abs() < 1.0 && (after.y0 - (before.y0 - 50.0)).abs() < 1.0,
        "the well moved with the canvas: {before:?} -> {after:?}, along the way {seen:?}"
    );
}

/// The overview over a window on each of `strips`, the first window's on the first strip. Each
/// strip stands in a row of its own, named as the strip is.
fn overview_with(strips: &[&str]) -> super::tests_support::Staged {
    let mut shell = reading();
    shell.rows = strips
        .iter()
        .enumerate()
        .map(|(at, name)| LayoutRowReading {
            key: format!("r{at}"),
            workspace: "1".to_owned(),
            name: (*name).to_owned(),
            current: at == 0,
            ..LayoutRowReading::default()
        })
        .collect();
    shell.strips = (0..strips.len())
        .map(|at| LayoutStripReading {
            key: format!("g{at}"),
            workspace: "1".to_owned(),
            row: format!("r{at}"),
            placed: true,
            ..LayoutStripReading::default()
        })
        .collect();
    super::tests_support::Staged {
        shell,
        here: "overview".to_owned(),
        revealed: false,
        windows: strips
            .iter()
            .enumerate()
            .map(|(at, strip)| {
                serde_json::json!({
                    "key": (at + 7).to_string(),
                    "group_key": format!("g{at}"),
                    "title": format!("Window {at}"),
                    "origin_app": "so.tilo.notes",
                    "app_key": "so.tilo.notes",
                    "icon": "app_window",
                    "strip": strip,
                    "strip_key": format!("r{at}"),
                    "share": 1.0,
                    "workspace": "Home",
                    "workspace_key": "1",
                    "recency": at,
                    "focused": at == 0,
                    "preview": "none",
                })
            })
            .collect(),
    }
}

#[test]
fn the_window_menu_moves_to_the_chosen_remote_screen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let staged = overview_with(&["Main"]);
    let windows = super::tests_support::rows::<crate::windows::Window>(&staged.windows);
    let (mut part, link) = part_of(&compiled(), staged, (1280, 800));
    let device = "ab".repeat(32);
    link.publish_reading(
        "session:windows",
        "so.tilo.device#Windows",
        serde_json::json!({
            "all": windows,
            "displays": [],
            "other_screens": [
                {"device": device, "output": "DP-1", "label": "Desk on Studio", "reason": null},
                {"device": device, "output": "DP-2", "label": "Projector on Studio", "reason": null}
            ]
        }),
    );
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    press_window_menu(&mut part);
    click(&mut part, "Move to display");
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    click(&mut part, "Projector on Studio");
    let (ask, _) = link.asked.borrow_mut().pop_front().expect("a move");
    assert_eq!(ask.action, "move-tab");
    assert_eq!(ask.arguments["tab"], "7");
    assert_eq!(ask.arguments["to"]["device"], device);
    assert_eq!(ask.arguments["to"]["display"], "DP-2");
}

/// A window's menu runs the item pressed wherever the menu stands: past the end of what the
/// overview lays out (one strip, the menu hanging below it), and over the next strip's window
/// (two strips), which is drawn later and so asked first. Either way the press is the menu's.
#[test]
fn a_press_on_a_window_menus_item_runs_it_wherever_the_menu_hangs() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let packages = compiled();
    for strips in [&["Main"][..], &["Main", "Research"][..]] {
        let (mut part, link) = part_of(&packages, overview_with(strips), (1280, 800));
        for _ in 0..6 {
            part.prepare_frame();
            part.draw();
        }
        click(&mut part, "This window");
        for _ in 0..6 {
            part.prepare_frame();
            part.draw();
        }
        click(&mut part, "Close this window");
        assert_eq!(
            link.asked.borrow().front().map(|(ask, _)| ask.clone()),
            Some(Ask {
                resource: "desktop:chrome".to_owned(),
                action: "close-window".to_owned(),
                arguments: BTreeMap::from([("group".to_owned(), "g0".into())]),
                from: None,
            }),
            "with strips {strips:?}"
        );
        assert!(
            part.control_bounds("Close this window").is_none(),
            "the menu closed with strips {strips:?}"
        );
        the_window_menu_opens_by_its_controls_action(&mut part);
    }
}

/// Press `name` as the compositor hands the person's press of `serial` to the shell: the button
/// going down and coming up are each delivered as that press.
fn click_pressed(part: &mut ShellPart, name: &str, serial: u32) {
    let (x, y, w, h) = part
        .control_bounds(name)
        .unwrap_or_else(|| panic!("the shell shows {name}: {:?}", part.accessible_labels()));
    part.pointer_motion(x + w / 2.0, y + h / 2.0);
    part.prepare_frame();
    for pressed in [true, false] {
        tilo_session_core::surface::handling_press(Some(serial), || {
            part.pointer_button(0x110, pressed);
        });
        part.prepare_frame();
    }
    for _ in 0..6 {
        part.prepare_frame();
    }
}

/// Open the window's menu by the action its own control presses, as an assistive technology, an
/// agent and `tilo-control` do. It is the same route a point aimed at the button takes; pressing
/// the control again closes the menu it opened.
fn press_window_menu(part: &mut ShellPart) {
    tilo_session_core::surfaces::Published::press(part, "This window").unwrap_or_else(|why| {
        panic!(
            "the bar's window menu opens: {why}; showing {:?}",
            tilo_session_core::surfaces::Published::accessible_labels(part)
        )
    });
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
}

/// The window menu opens and closes by the action its control presses, beside the pointer press:
/// a reader, an agent or `tilo-control` reaches the same menu this way.
fn the_window_menu_opens_by_its_controls_action(part: &mut ShellPart) {
    press_window_menu(part);
    let labels = tilo_session_core::surfaces::Published::accessible_labels(part);
    assert!(
        labels.iter().any(|label| label == "Close this window"),
        "the menu opened by its control's action lists its rows: {labels:?}"
    );
    press_window_menu(part);
    let labels = tilo_session_core::surfaces::Published::accessible_labels(part);
    assert!(
        !labels.iter().any(|label| label == "Close this window"),
        "a second press of the same control closes the menu: {labels:?}"
    );
}

/// A person's press on a window menu's item runs the item's call as that press, though the call
/// waits in the shell's queue for the session's next pass: what the call does is the person's own
/// act, so a call it makes in turn does not ask them again. The same item chosen by no press of
/// theirs runs as none, and the press of the first choice is not the second's.
#[test]
fn a_window_menu_item_the_person_pressed_runs_its_call_as_their_press() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let packages = compiled();
    let (mut part, link) = part_of(&packages, overview_with(&["Main"]), (1280, 800));
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let mut served = Vec::new();
    let mut serve = |link: &SessionLink| {
        link.serve(|ask| {
            served.push((
                ask.action.clone(),
                tilo_session_core::surface::handled_press(),
            ));
            Ok(())
        });
    };
    click_pressed(&mut part, "This window", 41);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    click_pressed(&mut part, "Close this window", 42);
    serve(&link);
    // Opened again and chosen by input the compositor attests no press of the person's for.
    click(&mut part, "This window");
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    click(&mut part, "Close this window");
    serve(&link);
    assert_eq!(
        served,
        vec![
            ("close-window".to_owned(), Some(42)),
            ("close-window".to_owned(), None),
        ],
        "refusals {:?}",
        part.refusals()
    );
    the_window_menu_opens_by_its_controls_action(&mut part);
}

/// A press off the card, on the wall the views do not draw: the surface goes, as Escape takes
/// it, and the session is told which one. A press on the card's own field is the field's.
#[test]
fn a_press_off_the_launcher_puts_it_away() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        part_with(super::tests_support::Staged::from(reading()).showing("launcher"));
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    // The display's foot-leading corner, off the card: the panel holds the pointer while it
    // shows, so the press reaches it wherever it lands.
    part.pointer_motion(4.0, 780.0);
    part.prepare_frame();
    part.pointer_button(0x110, true);
    part.prepare_frame();
    part.pointer_button(0x110, false);
    part.prepare_frame();
    let asked = link.asked.borrow_mut().pop_front().map(|(ask, _)| ask);
    let ask = asked.unwrap_or_else(|| panic!("the press asks; refusals {:?}", part.refusals()));
    assert_eq!(
        ask.action, "show-surface",
        "the press off the card closes the surface"
    );
    assert!(
        ask.arguments
            .get("surface")
            .is_some_and(|surface| surface.as_str() == Some("none")),
        "the surface it leaves is none: {:?}",
        ask.arguments
    );

    // A press on the card's field is the field's: it asks nothing of the surface.
    link.asked.borrow_mut().clear();
    click(&mut part, LAUNCHER_SEARCH);
    assert!(
        link.asked
            .borrow()
            .iter()
            .all(|(ask, _)| ask.action != "close-surface"),
        "the field's own press closes nothing"
    );
}

/// The launcher reopened on a search that already answered draws its rows again: a person who
/// leaves the launcher for what a row opened, or switches style, finds the same answer waiting.
#[test]
fn the_launcher_reopened_on_an_answered_search_draws_its_rows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let packages = compiled();
    let search = serde_json::json!({
        "query": "no",
        "open": true,
        "kinds": ["Apps"],
        "groups": [{
            "kind": "Apps",
            "icon": "layout-grid",
            "rows": [{
                "index": 0,
                "key": "applications:so.tilo.notes",
                "title": "Notes",
                "subtitle": "so.tilo.notes",
            }],
        }],
    });
    for (shown, after) in [
        ("so.tilo.shell:strips", "so.tilo.shell:frames"),
        ("so.tilo.shell:frames", "so.tilo.shell:strips"),
    ] {
        let (mut part, link) = part_of(
            &packages,
            super::tests_support::Staged::from(reading()).showing("launcher"),
            (1280, 800),
        );
        if shown != "so.tilo.shell:strips" {
            part.run_action("show_style", vec![serde_json::json!(shown)])
                .unwrap_or_else(|why| panic!("the shell shows {shown}: {why}"));
        }
        for _ in 0..6 {
            part.prepare_frame();
            part.draw();
        }
        click(&mut part, LAUNCHER_SEARCH);
        type_into(&mut part, "no");
        link.publish_reading("session:search", "so.tilo.device#Search", search.clone());
        for _ in 0..8 {
            part.prepare_frame();
            part.draw();
        }
        assert!(
            part.control_bounds("Notes").is_some(),
            "{shown}: the search's row stands first: {:?}",
            part.accessible_labels()
        );
        // The person leaves the launcher, as choosing what it opened does, switches style and
        // comes back: the search's answer is still what the launcher holds.
        super::tests_support::publish_overlays(&link, "none", false);
        for _ in 0..8 {
            part.prepare_frame();
            part.draw();
        }
        part.run_action("show_style", vec![serde_json::json!(after)])
            .unwrap_or_else(|why| panic!("the shell shows {after}: {why}"));
        for _ in 0..8 {
            part.prepare_frame();
            part.draw();
        }
        super::tests_support::publish_overlays(&link, "launcher", false);
        for _ in 0..8 {
            part.prepare_frame();
            part.draw();
        }
        let labels = part.accessible_labels();
        assert!(
            part.control_bounds("Notes").is_some(),
            "{shown} then {after}: the launcher reopened on the answered search draws the row: {labels:?}",
        );
    }
}

#[test]
fn every_letter_typed_into_the_launcher_reaches_its_search() {
    // Once something is typed, the launcher's footer and body change; the panel keeps its
    // header's field through that, so the next letter lands in the same field.
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        part_with(super::tests_support::Staged::from(reading()).showing("launcher"));
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    click(&mut part, LAUNCHER_SEARCH);
    for letter in "quarterly".chars() {
        for pressed in [true, false] {
            let key = tilo_session_core::surface::SurfaceKey {
                keycode: 0,
                at: std::time::Instant::now(),
                pressed,
                repeat: false,
                keysym: u32::from(letter),
                unmodified_keysym: u32::from(letter),
                latin_keysym: u32::from(letter),
                text: pressed.then(|| letter.to_string()),
                modifiers: tilo_session_core::surface::KeyModifiers::default(),
            };
            tilo_session_core::surface::ShellSurface::key(&mut part, &key);
            part.prepare_frame();
        }
    }
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    // Enter on what was typed, with nothing here it names: the platform's search for it.
    for pressed in [true, false] {
        tilo_session_core::surface::ShellSurface::key(
            &mut part,
            &super::tests_support::key(0xff0d, pressed),
        );
        part.prepare_frame();
    }
    // The shell's search follows the field letter by letter, so each letter that reached it is
    // a search for the text so far; Enter then asks for what was typed whole.
    let searched: Vec<Ask> = link
        .asked
        .borrow()
        .iter()
        .map(|(ask, _)| ask.clone())
        .filter(|ask| ask.action == "search")
        .collect();
    let search = |query: &str| Ask {
        resource: "desktop:shell".to_owned(),
        action: "search".to_owned(),
        arguments: BTreeMap::from([("query".to_owned(), query.into())]),
        from: None,
    };
    let typed = "quarterly";
    let expected: Vec<Ask> = (1..=typed.len())
        .map(|letters| search(typed.get(..letters).unwrap_or_default()))
        .chain(std::iter::once(search(typed)))
        .collect();
    assert_eq!(searched, expected);
}

/// A part told its display only after it settled (the session's first frames can run before
/// its output is known) lays its bar out at the display's width: the strip, which a narrow bar
/// gives way, stands on a wide one though nothing of the shell changed since.
#[test]
fn a_part_told_its_display_after_it_settled_lays_out_at_the_displays_width() {
    let packages = crate::shell::part::compile_shell().unwrap_or_else(|why| panic!("{why}"));
    let app = packages.last().unwrap().meta.app.clone();
    let link = Rc::new(SessionLink::default());
    crate::shell::part::tests_support::publish_platform_roots(&link);
    link.publish_layout(reading());
    let mut part = ShellPart::new(
        ShellIdentity {
            app: &app,
            packages,
            person: "Pat",
            link: Rc::clone(&link),
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            seed: true,
            kept_elsewhere: false,
            record_ready: true,
        },
        1.0,
        std::sync::Arc::new(|| {}),
        None,
    );
    // It settles with no display: nothing more is due.
    for _ in 0..8 {
        part.prepare_frame();
    }
    assert!(!part.due(), "the part settled");
    part.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
        rect: (0, 0, 1280, 800),
        scale: 1.0,
    }]);
    part.set_display(Some(("HEADLESS-1".to_owned(), (0, 0, 1280, 800))), 1.0);
    for _ in 0..4 {
        part.prepare_frame();
    }
    assert!(
        part.control_bounds("Main").is_some(),
        "a wide bar names the strip: {:?}",
        tilo_session_core::surfaces::Published::accessible_labels(&mut part)
    );
}

/// The session keeps the shell's record in the person's workspace once its daemon holds it, and
/// makes every part again over that record: a window the layout showed before the record moved
/// stands in the part made over the new one, though the layout did not move since.
#[test]
fn a_window_shown_before_the_record_moved_stands_in_the_record_it_moved_to() {
    let (mut before, link) = part_with(reading());
    link.publish_layout(one_window_layout());
    for _ in 0..6 {
        before.prepare_frame();
    }
    let packages = crate::shell::part::compile_shell().unwrap_or_else(|why| panic!("{why}"));
    let app = packages.last().unwrap().meta.app.clone();
    let wells = ui::widget::Wells::new();
    link.record_replaced();
    let mut after = ShellPart::new(
        ShellIdentity {
            app: &app,
            packages,
            person: "Pat",
            link: Rc::clone(&link),
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            seed: true,
            kept_elsewhere: false,
            record_ready: true,
        },
        1.0,
        std::sync::Arc::new(|| {}),
        Some(wells.clone()),
    );
    after.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
        rect: (0, 0, 1280, 800),
        scale: 1.0,
    }]);
    after.set_display(Some(("HEADLESS-1".to_owned(), (0, 0, 1280, 800))), 1.0);
    for _ in 0..6 {
        after.prepare_frame();
    }
    assert!(
        wells.well("p1").is_some(),
        "the window stands in the moved record: {:?}",
        Published::accessible_labels(&mut after)
    );
}

/// With a surface up the part covers its output, and the shell fills it: the dock rides the
/// output's bottom edge however short the surface is (the notifications with none), on a
/// phone and on a desktop, never right under what the surface holds.
#[test]
fn with_a_short_surface_up_the_dock_rides_the_outputs_bottom_edge() {
    let packages = compiled();
    for (width, height) in [(390, 844), (1280, 800)] {
        let (mut part, _link) = part_of(
            &packages,
            super::tests_support::Staged::from(reading()).showing("centre"),
            (width, height),
        );
        for _ in 0..4 {
            part.prepare_frame();
        }
        assert_eq!(
            part.host.widgets.placement().size,
            (width, height),
            "the surface covers the output"
        );
        let (_, y, _, h) = part
            .control_bounds("Dock")
            .unwrap_or_else(|| panic!("the dock shows at {width}x{height}"));
        let bottom = y + h;
        assert!(
            bottom <= f64::from(height) + 0.5 && bottom >= f64::from(height) - 24.0,
            "at {width}x{height} the dock ends at {bottom}, not at the bottom edge"
        );
    }
}

/// The room a widget rests in is what the chrome the style laid out leaves of the display: the
/// bar's band comes off the top and the dock's off the foot, at whatever height the theme and
/// the person's settings gave them, so a widget placed at the foot stands above the dock rather
/// than under it.
#[test]
fn the_room_a_widget_rests_in_is_what_the_bar_and_dock_left() {
    let (mut part, _link) = part();
    for _ in 0..4 {
        part.prepare_frame();
    }
    let measured = part
        .origin
        .borrow()
        .room
        .borrow()
        .clone()
        .expect("the part measured the room its chrome leaves");
    let room: tilo_device_surfaces::room::Room =
        serde_json::from_value(measured).expect("the room reads");
    assert!(
        room.x.abs() < 0.5,
        "nothing stands at the leading edge: {room:?}"
    );
    assert!(
        (room.width - 1280.0).abs() < 0.5,
        "nothing narrows the room across the display: {room:?}"
    );
    // The start card uses a chrome body too, but it lives inside the
    // workspace. The room must begin exactly where the actual bar ends.
    let bottom = part
        .control_bounds_all("Top bar")
        .into_iter()
        .map(|(_, y, _, height)| y + height)
        .reduce(f64::max)
        .expect("the bar stands across the top");
    assert!(
        (room.y - bottom).abs() < 0.5,
        "empty workspace: {room:?}, bar ends at {bottom}"
    );
    // The dock's body takes the display's foot: the room ends at its top edge.
    let dock = part.control_bounds_all("Dock");
    let docks_top = dock
        .iter()
        .map(|(_, y, _, _)| *y)
        .fold(f64::INFINITY, f64::min);
    assert!(docks_top.is_finite(), "the dock rides the foot");
    assert!(
        (room.y + room.height - docks_top).abs() < 0.5,
        "the dock's band comes off the foot: {room:?}, with the dock at {docks_top}"
    );
}

/// A display wide enough for every part: the bar names the strip and shows the person the
/// session publishes with nothing touching the shell. The part hands the app the space the
/// frame gave its view the moment it is laid out, so the bar is full rather than waiting for
/// the person's first press to hear how much space it has.
#[test]
fn a_wide_bar_shows_the_strip_and_the_person_with_nothing_touched() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, _link) = part();
    for _ in 0..8 {
        part.prepare_frame();
    }
    let labels: Vec<String> = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    assert!(
        labels.iter().any(|label| label == "Main"),
        "the bar names the strip: {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "Pat: open your card"),
        "the bar shows the person: {labels:?}"
    );
}

/// The person's own face is pressed where it is drawn on every width of bar: it stands inside the
/// display, and opens their card directly or through the compact bar's menu.
#[test]
fn the_persons_face_is_pressed_by_the_pointer_on_a_narrow_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let packages = compiled();
    for width in [360, 480, 640, 1280] {
        let (mut part, link) = part_of(&packages, reading(), (width, 800));
        // The widest minute the bar can show, so the test reads the bar's room at its worst
        // whatever time of day it runs at: a bar that holds this face here holds it all day.
        publish_time(&link, "12:58 PM");
        for _ in 0..8 {
            part.prepare_frame();
            part.draw();
        }
        let menu = "Pat: style and workspaces";
        let face = if part.control_bounds(menu).is_some() {
            menu
        } else {
            "Pat: open your card"
        };
        let (x, y, w, h) = part.control_bounds(face).unwrap_or_else(|| {
            panic!(
                "a {width} wide bar shows the face: {:?}",
                part.accessible_labels()
            )
        });
        assert!(
            x >= 0.0 && y >= 0.0 && x + w <= f64::from(width) && y + h <= 800.0,
            "a {width} wide bar draws the face on the display: {:?}",
            (x, y, w, h)
        );
        click(&mut part, face);
        if face == menu {
            click(&mut part, "People");
            click(&mut part, "Your card");
        }
        let asked = link.asked.borrow().front().map(|(ask, _)| ask.clone());
        assert!(
            asked.as_ref().is_some_and(|ask| ask.action == "show-person"
                && ask.arguments.get("person") == Some(&"self".into())),
            "a press on a {width} wide bar's face opens the person's own card: {asked:?}"
        );
    }
}

/// The bar lays its parts where they stand however the minute reads: the clock keeps the room
/// of the widest minute in the person's format and language, so `1:11` and `12:58` hold one
/// width and the clock — and the person's face after it — stand where they stood.
#[test]
fn the_bars_parts_keep_their_places_as_the_clock_ticks() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part_with(reading());
    publish_time(&link, "1:11 PM");
    for _ in 0..8 {
        part.prepare_frame();
        part.draw();
    }
    let narrow_clock = part.control_bounds("1:11 PM");
    let face_before = part.control_bounds("Pat: open your card");
    publish_time(&link, "12:58 PM");
    for _ in 0..8 {
        part.prepare_frame();
        part.draw();
    }
    let wide_clock = part.control_bounds("12:58 PM");
    let face_after = part.control_bounds("Pat: open your card");
    assert!(
        narrow_clock.is_some() && wide_clock.is_some(),
        "the bar shows its clock at both minutes: {narrow_clock:?}, {wide_clock:?}"
    );
    assert!(
        face_before.is_some() && face_after.is_some(),
        "the bar shows the person's face at both minutes: {face_before:?}, {face_after:?}"
    );
    assert_eq!(
        face_before, face_after,
        "nothing beside the clock moves as the minute reads wider"
    );
}

/// The switcher pictures each window it walks: the compositor is told to draw the window's own
/// pixels above the title that names it, and nothing at all for a window that may not be
/// pictured — whose card shows its app's mark instead.
#[test]
fn the_switcher_pictures_each_window_above_its_own_title() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part_with(super::tests_support::reading_with_windows());
    let previews = tilo_ui_window_widgets::Previews::new();
    // What the compositor holds for each window the reading names: every one but "12", whose
    // app the session left out of the pictures.
    part.show_pictures(
        previews.clone(),
        Rc::new(|key: &str| {
            if key == "12" {
                None
            } else {
                key.parse().ok().map(super::Pictured::Client)
            }
        }),
    );
    // Holding Alt+Tab opens the switcher: every window the shell holds, in the walk's order.
    let mut reading = super::tests_support::reading_with_windows();
    for (at, window) in reading
        .windows
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        window["recency"] = serde_json::json!(at + 1);
        window["preview"] = serde_json::json!("live");
    }
    super::tests_support::publish_windows(&link, &reading.windows);
    super::tests_support::publish_overlays(&link, "switcher", true);
    link.publish_layout(reading.shell);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let pictures = tilo_session_core::surface::ShellSurface::window_pictures(&part);
    let picture = pictures
        .first()
        .unwrap_or_else(|| panic!("the switcher pictures the window it may: {pictures:?}"));
    assert_eq!(
        picture.source.client(),
        Some(11),
        "the picture is the compositor's window for the reading's key"
    );
    let (x, y, w, _) = part
        .control_bounds("Release planning")
        .unwrap_or_else(|| panic!("the card names its window: {:?}", part.refusals()));
    let (left, top, wide, high) = picture.rect;
    assert!(
        top + high <= y + 1.0,
        "the picture stands above the title naming its window: picture {:?}, title at {x},{y}",
        picture.rect
    );
    assert!(
        wide > 1.0 && (left - x).abs() <= 2.0 && (left + wide - (x + w)).abs() <= 2.0,
        "the picture spans the card's width: picture {:?}, title at {x} wide {w}",
        picture.rect
    );
    assert!(
        previews.picture("12").is_some(),
        "the card of a window that may not be pictured still stands"
    );
    assert_eq!(
        pictures.len(),
        1,
        "a window that may not be pictured is not drawn over: {pictures:?}"
    );
}

/// The people who come and go in [`the_bars_people_stay_who_is_here_across_a_commit`].
const HERE: [&str; 4] = ["Mia Clayton", "Sam Okafor", "Jo Park", "Ada Byron"];

/// Who is here is exactly who the shell says is here, and stays so across a commit of the
/// shell's own record (a setting changes the bar's body, not the list it drew): with nobody,
/// one, four and one again, the bar names those people and no others.
#[test]
fn the_bars_people_stay_who_is_here_across_a_commit() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part_with(reading());
    let mut now = reading();
    for count in [0_usize, 1, 4, 1] {
        now.people = (0..count)
            .map(|at| LayoutPersonReading {
                key: format!("p{at}"),
                name: HERE[at].to_owned(),
            })
            .collect();
        link.publish_layout(now.clone());
        for _ in 0..4 {
            part.prepare_frame();
        }
        // The bar's body is set: a commit of the shell's own record, as pressing the setting
        // in the shell's settings does.
        part.run_action(
            "set_bar_finish",
            vec![serde_json::json!(if count == 1 {
                "translucent"
            } else {
                "solid"
            })],
        )
        .unwrap_or_else(|why| panic!("the bar takes a finish: {why}"));
        for _ in 0..4 {
            part.prepare_frame();
        }
        let labels = part.accessible_labels();
        let said = |name: &str| labels.iter().any(|label| label.contains(name));
        let expected = match count {
            0 => "People".to_owned(),
            1 => format!("{} is here", HERE[0]),
            2 => format!("{} and {} are here", HERE[0], HERE[1]),
            _ => format!("{} and {} others are here", HERE[0], count - 1),
        };
        assert!(
            labels.iter().any(|label| label.contains(&expected)),
            "the bar says {expected:?}: {labels:?}"
        );
        // Nobody who left is still named: going from four to one names one person, not four.
        for name in &HERE[count..] {
            assert!(
                !said(name),
                "{count} are here: {name} is still said: {labels:?}"
            );
        }
    }
}

/// The overview gives every window the share of its strip it keeps on the shell,
/// and each picture room to show the window: a picture a fraction of a pixel
/// high shows no window at all.
#[test]
fn the_overview_pictures_every_window_of_a_strip_at_its_share() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let windows: serde_json::Value = [(7, 0.5, "wide"), (8, 0.25, "narrow")]
        .into_iter()
        .enumerate()
        .map(|(at, (key, share, title))| {
            serde_json::json!({
                "key": key.to_string(),
                "title": title,
                "origin_app": "so.tilo.notes",
                "app_key": "so.tilo.notes",
                "icon": "app_window",
                "strip": "Main",
                "strip_key": "1",
                "workspace": "Home",
                "workspace_key": "1",
                "group_key": key.to_string(),
                "share": share,
                "place": at,
                "recency": at,
                "focused": at == 0,
                "preview": "live",
            })
        })
        .collect();
    let (mut part, link) = part_with(reading());
    let previews = tilo_ui_window_widgets::Previews::new();
    part.show_pictures(
        previews.clone(),
        std::rc::Rc::new(|key: &str| key.parse::<u64>().ok().map(super::Pictured::Client)),
    );
    super::tests_support::publish_windows(&link, &windows);
    super::tests_support::publish_overlays(&link, "overview", false);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let pictures: Vec<(u64, (f64, f64, f64, f64))> = part
        .window_pictures()
        .into_iter()
        .filter_map(|picture| Some((picture.source.client()?, picture.rect)))
        .collect();
    assert_eq!(
        pictures.len(),
        2,
        "both windows are pictured: {pictures:?} of {:?}",
        previews.pictures()
    );
    for (window, (x, y, width, height)) in &pictures {
        assert!(*height >= 24.0, "window {window} has room: {pictures:?}");
        assert!(*width >= 24.0, "window {window} has room: {pictures:?}");
        assert!(
            *x >= 0.0 && *y >= 0.0 && x + width <= 1280.0 && y + height <= 800.0,
            "window {window} is on the display: {pictures:?}"
        );
    }
    // The window keeping half the strip is given at least the room of the one keeping a
    // quarter, as two windows stand on the shell; a place past the width a page shows it at
    // keeps a window's shape instead of growing taller than the page.
    let width = |window: u64| {
        pictures
            .iter()
            .find(|(key, _)| *key == window)
            .map_or(0.0, |(_, (_, _, width, _))| *width)
    };
    assert!(
        width(7) >= width(8),
        "the wider window takes the wider room: {pictures:?}"
    );
}

/// A window already on the desktop flies into the overview's picture of it: the frames between
/// show it on its way from where it stands to the card it rests in, so the overview's windows
/// move into it rather than appearing.
#[test]
fn the_overviews_pictures_fly_from_where_their_windows_stand() {
    use tilo_ui_base::motion;

    let windows = serde_json::json!([{
        "key": "7",
        "title": "Release planning",
        "origin_app": "so.tilo.notes",
        "app_key": "so.tilo.notes",
        "icon": "app_window",
        "strip": "Main",
        "strip_key": "1",
        "workspace": "Home",
        "workspace_key": "1",
        "group_key": "7",
        "share": 0.5,
        "place": 0,
        "recency": 0,
        "focused": true,
        "preview": "live",
    }]);
    let (mut part, link) = part_with(reading());
    // The person allows motion, and the press that opened the overview was theirs: what a live
    // session opening it from the bar or with the key gives the flight.
    part.set_theme(tilo_ui_base::Theme::dark().with_reduce_motion(false));
    // What the overlays reading publishes: the flight's progress, which a view's own pose reads.
    let flight = std::rc::Rc::new(std::cell::Cell::new(0.0));
    part.share_flight(flight.clone());
    motion::note_pointer(ui::kurbo::Point::new(1000.0, 20.0));
    motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
    let previews = tilo_ui_window_widgets::Previews::new();
    part.show_pictures(
        previews.clone(),
        std::rc::Rc::new(|key: &str| key.parse::<u64>().ok().map(super::Pictured::Client)),
    );
    // Where its window stands on the display, which the session read from the compositor.
    let standing = ui::kurbo::Rect::new(40.0, 60.0, 940.0, 560.0);
    part.set_window_places(&[(7, standing)]);
    super::tests_support::publish_windows(&link, &windows);
    super::tests_support::publish_overlays(&link, "overview", false);
    // The frames that open the overview are the flight's first: they stand at the instant the
    // flight is read from, not at the live clock, which a busy machine moves on between them and
    // the first read.
    let start = std::time::Instant::now();
    let opening = motion::pin_frame_at(start);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let drawn = |part: &super::ShellPart| {
        let pictures = tilo_session_core::surface::ShellSurface::window_pictures(part);
        let picture = pictures
            .first()
            .unwrap_or_else(|| panic!("the overview pictures its window: {pictures:?}"));
        let (x, y, width, height) = picture.rect;
        ui::kurbo::Rect::new(x, y, x + width, y + height)
    };
    // The heart of the motion: the first frame of the flight, partway through it, and where it
    // rests, all read at pinned instants.
    let began = drawn(&part);
    let reveal = tilo_session_core::surface::ShellSurface::window_pictures(&part)
        .into_iter()
        .next()
        .expect("the window is pictured")
        .opacity;
    drop(opening);
    assert!(
        began.x0 <= standing.x0 + 1.0 && began.y0 <= standing.y0 + 1.0,
        "the picture starts where its window stands: {began:?} from {standing:?}"
    );
    assert!(
        (reveal - 1.0).abs() < f32::EPSILON,
        "it flies whole, not fading: opacity {reveal}"
    );
    assert!(
        flight.get() < 0.2,
        "the reading the view poses itself by starts at the flight's: {}",
        flight.get()
    );
    let midway = {
        let _pinned = motion::pin_frame_at(start + std::time::Duration::from_millis(60));
        drawn(&part)
    };
    assert!(
        flight.get() > 0.05 && flight.get() < 1.0,
        "and follows it on the way: {}",
        flight.get()
    );
    assert!(
        midway != began,
        "the frames between show it on its way: {began:?} still at 60ms"
    );
    let rested = {
        let _pinned = motion::pin_frame_at(start + std::time::Duration::from_secs(2));
        drawn(&part)
    };
    assert!(
        (flight.get() - 1.0).abs() < f64::EPSILON,
        "and lands at 1 where the window rests: {}",
        flight.get()
    );
    let target = previews
        .picture("7")
        .expect("the overview places the picture");
    assert!(
        midway != rested
            && (rested.x0 - target.x0).abs() <= 1.0
            && (rested.y0 - target.y0).abs() <= 1.0,
        "it lands in the card the view gives it: {began:?} then {midway:?} then {rested:?}, \
         the card at {target:?}"
    );
}

/// A window with no place on screen (another strip, another display) comes into the overview
/// where its card rests, and under reduced motion every window does: its change is a fade, never
/// a flight.
#[test]
fn a_picture_with_nowhere_to_fly_from_comes_in_where_it_rests() {
    use tilo_ui_base::motion;

    let windows = || {
        serde_json::json!([{
            "key": "7",
            "title": "Release planning",
            "origin_app": "so.tilo.notes",
            "app_key": "so.tilo.notes",
            "icon": "app_window",
            "strip": "Main",
            "strip_key": "1",
            "workspace": "Home",
            "workspace_key": "1",
            "group_key": "7",
            "share": 0.5,
            "place": 0,
            "recency": 0,
            "focused": true,
            "preview": "live",
        }])
    };
    let read = |part: &super::ShellPart| {
        let picture = tilo_session_core::surface::ShellSurface::window_pictures(part)
            .into_iter()
            .next()
            .expect("the overview pictures its window");
        let (x, y, width, height) = picture.rect;
        (
            ui::kurbo::Rect::new(x, y, x + width, y + height),
            picture.opacity,
        )
    };
    // Nowhere to fly from: the window is on no display this part draws.
    let (mut part, link) = part_with(reading());
    part.set_theme(tilo_ui_base::Theme::dark().with_reduce_motion(false));
    let flight = std::rc::Rc::new(std::cell::Cell::new(0.0));
    part.share_flight(flight.clone());
    motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
    part.show_pictures(
        tilo_ui_window_widgets::Previews::new(),
        std::rc::Rc::new(|key: &str| key.parse::<u64>().ok().map(super::Pictured::Client)),
    );
    super::tests_support::publish_windows(&link, &windows());
    super::tests_support::publish_overlays(&link, "overview", false);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    let start = std::time::Instant::now();
    let (began, _) = {
        let _pinned = motion::pin_frame_at(start);
        read(&part)
    };
    let (rested, done) = {
        let _pinned = motion::pin_frame_at(start + std::time::Duration::from_secs(2));
        read(&part)
    };
    assert_eq!(rested, began, "it never leaves the place its card gives it");
    assert!(
        (done - 1.0).abs() < f32::EPSILON,
        "and stands whole once it has come in: {done}"
    );
    assert!(
        (flight.get() - 1.0).abs() < f64::EPSILON,
        "and the reading lands at 1: {}",
        flight.get()
    );
}

/// Under reduced motion a window with a place on screen does not fly there either: its change is
/// a fade where its card rests, and the reading a view poses itself by lands at once.
#[test]
fn a_picture_under_reduced_motion_comes_in_where_it_rests() {
    use tilo_ui_base::motion;

    let windows = serde_json::json!([{
        "key": "7",
        "title": "Release planning",
        "origin_app": "so.tilo.notes",
        "app_key": "so.tilo.notes",
        "icon": "app_window",
        "strip": "Main",
        "strip_key": "1",
        "workspace": "Home",
        "workspace_key": "1",
        "group_key": "7",
        "share": 0.5,
        "place": 0,
        "recency": 0,
        "focused": true,
        "preview": "live",
    }]);
    let read = |part: &super::ShellPart| {
        let picture = tilo_session_core::surface::ShellSurface::window_pictures(part)
            .into_iter()
            .next()
            .expect("the overview pictures its window");
        let (x, y, width, height) = picture.rect;
        (
            ui::kurbo::Rect::new(x, y, x + width, y + height),
            picture.opacity,
        )
    };
    let (mut reduced, link) = part_with(reading());
    reduced.set_theme(tilo_ui_base::Theme::dark().with_reduce_motion(true));
    let landed_flight = std::rc::Rc::new(std::cell::Cell::new(0.0));
    reduced.share_flight(landed_flight.clone());
    motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
    reduced.show_pictures(
        tilo_ui_window_widgets::Previews::new(),
        std::rc::Rc::new(|key: &str| key.parse::<u64>().ok().map(super::Pictured::Client)),
    );
    reduced.set_window_places(&[(7, ui::kurbo::Rect::new(40.0, 60.0, 940.0, 560.0))]);
    super::tests_support::publish_windows(&link, &windows);
    super::tests_support::publish_overlays(&link, "overview", false);
    for _ in 0..6 {
        reduced.prepare_frame();
        reduced.draw();
    }
    let start = std::time::Instant::now();
    let (first, coming) = {
        let _pinned = motion::pin_frame_at(start);
        read(&reduced)
    };
    let (landed, whole) = {
        let _pinned = motion::pin_frame_at(start + std::time::Duration::from_secs(2));
        read(&reduced)
    };
    assert_eq!(
        first, landed,
        "it neither travels nor grows: {first:?} then {landed:?}"
    );
    assert!(
        coming < 0.5 && (whole - 1.0).abs() < f32::EPSILON,
        "it fades in: {coming} then {whole}"
    );
    assert!(
        (landed_flight.get() - 1.0).abs() < f64::EPSILON,
        "and the reading lands at once, never flying: {}",
        landed_flight.get()
    );
    motion::note_source(tilo_ui_base::tokens::MotionSource::Action);
}

/// A part on an output at `scale` draws its whole screen at that scale: a
/// bar on a 2 display paints twice the pixels of a 1 display's, rather than
/// one scale's worth stretched over twice the area (which is what made
/// everything on a `HiDPI` panel grainy).
#[test]
fn a_part_on_a_scaled_output_paints_at_that_scale() {
    let packages = compiled();
    let (mut plain, _link) = part_of(&packages, reading(), (1280, 800));
    plain.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
        rect: (0, 0, 1280, 800),
        scale: 1.0,
    }]);
    plain.set_display(Some(("HEADLESS-1".to_owned(), (0, 0, 1280, 800))), 1.0);
    plain.prepare_frame();
    let one = plain.widgets_mut().placement();

    let (mut twice, _link) = part_of(&packages, reading(), (1280, 800));
    twice.outputs_changed(&[tilo_session_core::surface::SurfaceOutput {
        rect: (0, 0, 1280, 800),
        scale: 2.0,
    }]);
    twice.set_display(Some(("HEADLESS-1".to_owned(), (0, 0, 1280, 800))), 2.0);
    twice.prepare_frame();
    let two = twice.widgets_mut().placement();

    assert_eq!(one.size, two.size, "the same screen in logical pixels");
    assert!(
        (one.scale - 1.0).abs() < f64::EPSILON && (two.scale - 2.0).abs() < f64::EPSILON,
        "each part draws at its own output's scale: {one:?} then {two:?}"
    );
    // The layer is the frame the tree paints: at 2 it is twice as wide, once the frame of that
    // size is drawn on the threads that draw it.
    let width = |part: &mut ShellPart| {
        part.wait_drawn();
        part.layers()[0].frame.size().0
    };
    let plain_width = width(&mut plain);
    let wide_width = width(&mut twice);
    assert_eq!(
        wide_width,
        plain_width * 2,
        "a 2 display's part paints the pixels it shows, not half of them: {plain_width} then {wide_width}"
    );
}

/// The shell's preset reaches the screen: a change of the shell's own record made from outside
/// the shell's views — `apply(windows_desktop)`, as the settings page's card and the REPL run it —
/// runs the boundaries that read it and patches the window, so the shell the person sees is the
/// one the record names.
///
/// The shape that failed it: a shell part over a shell with one local window, its layout
/// published, then the settings' apply. The record changed and the view's own `is_stale` said so,
/// but nothing it ran changed a tree, and the screen stayed on the strips (`stale=true`,
/// `patches=0`) — the record change never marked the boundary that read it.
///
/// The shell's part on another display draws the change in its next frame, not a frame later.
#[test]
fn the_shells_preset_reaches_the_screen() {
    let shell = || super::tests_support::Staged {
        shell: reading(),
        windows: serde_json::json!([{
            "key": "11",
            "title": "Release planning",
            "origin_app": "Notes",
            "app_key": "so.tilo.notes",
            "icon": "notebook",
            "strip": "Main",
            "workspace": "Home",
            "recency": 1,
            "focused": true,
        }]),
        here: "none".to_owned(),
        revealed: false,
    };
    let (mut part, link) = super::tests_support::part_as(shell(), None);
    let (mut beside, beside_link) = super::tests_support::part_beside(&part, shell());
    for (part, link) in [(&mut part, link), (&mut beside, beside_link)] {
        link.publish_layout(one_window_layout());
        for _ in 0..6 {
            part.prepare_frame();
        }
        let labels = tilo_session_core::surfaces::Published::accessible_labels(part);
        assert!(
            labels.iter().any(|l| l == "Showing Strips"),
            "the shell shows the strips: {labels:?}"
        );
    }

    part.run_action("apply", vec![serde_json::json!("windows_desktop")])
        .unwrap_or_else(|why| panic!("apply: {why}"));
    for _ in 0..6 {
        part.prepare_frame();
    }

    beside.prepare_frame();
    for part in [&mut beside, &mut part] {
        let labels = tilo_session_core::surfaces::Published::accessible_labels(part);
        assert!(
            !labels.iter().any(|l| l.starts_with("Showing ")),
            "the traditional desktop's bar carries the window's commands, not the preset \
             switch: {labels:?}"
        );
    }
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    assert!(
        labels.iter().any(|l| l == "Dock"),
        "the desktop's dock rides its foot: {labels:?}"
    );
    let view = part
        .host
        .instance
        .view(tilo_render_protocol::patch::Level::Root)
        .unwrap();
    let stats = view.borrow().stats();
    assert!(
        stats.renders > stats.boundaries as u64,
        "the preset ran the boundaries that read the record: {stats:?}"
    );
}

/// A window that arrives past the canvas' edge is shown: the canvas pans to it, and on every
/// frame of the way each window's well has moved with the canvas, the one that stood there and
/// the one arriving alike, so no window trails its frame.
#[test]
fn the_canvas_pans_to_a_window_arriving_past_its_edge_carrying_every_well() {
    let wells = ui::widget::Wells::new();
    let (mut part, link) = super::tests_support::part_as(reading(), Some(wells.clone()));
    link.publish_layout(one_window_layout());
    choose_style(&mut part, &link, CANVAS, "so.tilo.shell:frames");
    for _ in 0..30 {
        part.prepare_frame();
    }
    let mut layout = one_window_layout();
    let mut far = layout.strips[0].clone();
    far.key = "s2".to_owned();
    far.canvas_x = 1100;
    layout.strips.push(far);
    let mut arriving = layout.places[0].clone();
    arriving.key = "p2".to_owned();
    arriving.strip = "s2".to_owned();
    layout.places.push(arriving);
    link.publish_layout(layout);
    // The frames of the way are drawn 8 ms apart for the two seconds at most the way may take.
    // The way is over once a frame drew nothing and the part has nothing left to turn for
    // (`due`: a reading to take in, a turn that ran out of exchanges, space or input the window
    // owes its views) and names no further frame (`next_deadline`: the camera's glide and every
    // other motion of the tree ask for theirs there). A frame after that would draw nothing
    // either, so every frame that draws is among the ones read.
    let started = std::time::Instant::now();
    let mut frames = Vec::new();
    while started.elapsed() < std::time::Duration::from_secs(2) {
        let drew = part.prepare_frame();
        if let (Some(one), Some(two)) = (wells.well("p1"), wells.well("p2")) {
            frames.push((one, two));
        }
        if !drew && !part.due() && ShellSurface::next_deadline(&part).is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
    let (_, last) = *frames.last().expect("the arriving place is a well");
    assert!(
        last.x0 >= 0.0 && last.x1 <= 1280.0,
        "the window that arrived stands whole on the screen: {last:?}"
    );
    let apart = frames[0].1.x0 - frames[0].0.x0;
    assert!(
        frames
            .iter()
            .all(|(one, two)| ((two.x0 - one.x0) - apart).abs() < 1.0),
        "every well moved with the canvas on every frame: {frames:?}"
    );
}

/// A collection the shell mirrors keeps the session's order: a tab tabbed into another window
/// goes after that window's own tab, so the mirror's places are taken out from the first one out
/// of order and inserted again in the session's order, rather than left where they were inserted.
/// An item is kept once its insert is written, so the next reading inserts it no more.
#[test]
fn the_mirror_follows_the_session_s_order_of_its_items() {
    let root = ResourceRef::root("root-places", "places");
    let ty = OriginType {
        app: "so.tilo.session".to_owned(),
        ty: "place".to_owned(),
        kind: "session.place".to_owned(),
        fields: BTreeMap::from([("key".to_owned(), "key".to_owned())]),
    };
    let mut mirror = Mirror::default();
    let mut sync = |now: &[&str]| {
        let now: Vec<String> = now.iter().map(|key| (*key).to_owned()).collect();
        let writes = mirror.sync(
            &now,
            &root,
            Some("places"),
            Some(&ty),
            Clone::clone,
            |key| vec![("key", Value::Text(key.clone()))],
        );
        let mut made = Vec::new();
        let changes: Vec<String> = writes
            .iter()
            .map(|write| match write {
                OriginWrite::Insert { fields, .. } => {
                    let Value::Text(key) = &fields[0].1 else {
                        panic!("a key")
                    };
                    made.push(Some(root.item(key, "place")));
                    format!("+{key}")
                }
                OriginWrite::Remove { item, .. } => {
                    made.push(None);
                    format!("-{}", item.item.clone().unwrap_or_default())
                }
                OriginWrite::Set { .. } => {
                    made.push(None);
                    "set".to_owned()
                }
            })
            .collect();
        mirror.made(Some(made));
        changes
    };
    assert_eq!(sync(&["a", "b"]), ["+a", "+b"]);
    assert_eq!(sync(&["a", "b", "c"]), ["+c"], "a new one goes last");
    assert!(sync(&["a", "b", "c"]).is_empty(), "nothing moved");
    // `a` moved behind `c`: everything from the first one out of order is inserted again.
    assert_eq!(sync(&["b", "c", "a"]), ["-a", "-b", "-c", "+b", "+c", "+a"]);
    assert!(sync(&["b", "c", "a"]).is_empty(), "the mirror is in order");
    // A new one before the last: it and the one after it go in again.
    assert_eq!(sync(&["b", "d", "c", "a"]), ["-c", "-a", "+d", "+c", "+a"]);
}

/// Where the person's workspace keeps the shell's records, a change of them is the person's call
/// of the shell's action on its root there, handed to the session once, so the choice is the
/// workspace's, the one every device of theirs and their agent read.
#[test]
fn a_choice_of_a_shell_kept_in_the_workspace_is_a_call_of_its_action_there() {
    let packages = crate::shell::part::compile_shell().unwrap_or_else(|why| panic!("{why}"));
    let app = packages.last().unwrap().meta.app.clone();
    let link = Rc::new(SessionLink::default());
    crate::shell::part::tests_support::publish_platform_roots(&link);
    link.publish_layout(reading());
    let mut part = ShellPart::new(
        ShellIdentity {
            app: &app,
            packages,
            person: "Pat",
            link: Rc::clone(&link),
            store: tilolang_tilo::resources::ResourceStore::in_memory(),
            seed: true,
            kept_elsewhere: true,
            record_ready: true,
        },
        1.0,
        std::sync::Arc::new(|| {}),
        None,
    );
    part.prepare_frame();
    part.run_action("set_frames_snap", vec![serde_json::json!(false)])
        .unwrap_or_else(|why| panic!("{why}"));
    part.run_action("dock_on", vec![serde_json::json!("left")])
        .unwrap_or_else(|why| panic!("{why}"));
    let calls = link.take_own_calls();
    let named: Vec<(String, String, serde_json::Value)> = calls
        .into_iter()
        .map(|(address, arguments)| {
            (
                address.resource.clone(),
                address.action,
                serde_json::Value::Object(arguments),
            )
        })
        .collect();
    assert_eq!(named.len(), 2, "both choices are calls: {named:?}");
    assert!(
        named
            .iter()
            .all(|(resource, _, _)| resource.starts_with("tl:so.tilo.shell:root-")),
        "each call is on the shell's root as it publishes it: {named:?}"
    );
    assert_eq!(named[0].1, "set_frames_snap");
    assert_eq!(named[0].2, serde_json::json!({"on": false}));
    assert_eq!(named[1].1, "dock_on");
    assert!(
        named[1].2.get("edge").is_some(),
        "the edge goes by its name: {named:?}"
    );
    for _ in 0..2 {
        part.prepare_frame();
    }
    assert!(link.take_own_calls().is_empty(), "a call is handed once");
}

/// What the shell draws over the windows under a floating window is its card: the cover names the
/// window that floats, at the card's bar and body, and a place still waiting for its window covers
/// nothing of the windows under it.
#[test]
fn a_float_covers_the_windows_under_it_once_its_window_fills_it() {
    use tilo_desktop_model::{FloatCorner, FloatPlace, IdMinter, Tab, TileContent};
    use tilo_session_core::desktop::state::DesktopHandle;

    let mut minter = IdMinter::new(21);
    let mut tab = |tile: TileContent, title: &str| Tab {
        id: minter.mint(),
        title: title.to_owned(),
        tile,
        app_title: None,
        view: String::new(),
        pinned: false,
    };
    let filled = tab(
        TileContent::Foreign {
            app_id: "so.tilo.mail".to_owned(),
            surface_id: 42,
        },
        "Inbox",
    );
    let waiting = tab(
        TileContent::LocalApp {
            app_id: "so.tilo.notes".to_owned(),
            label: "Notes".to_owned(),
            note: String::new(),
        },
        "Notes",
    );
    let tree = tilo_session_core::desktop::seed_tree(
        &mut minter,
        tilo_desktop_model::WorkspaceId::new(),
        "Studio",
        vec![filled, waiting],
    );
    let desktop = DesktopHandle::new(tree, minter.salt());
    desktop.set_viewport_width(1280.0);
    let (strip, groups) = desktop.read(|tree| {
        let workspace = tree.workspaces.first().expect("the shell has a workspace");
        let strip = workspace.strips.first().expect("and a strip");
        (
            strip.id,
            strip
                .window_groups
                .iter()
                .map(|group| group.id)
                .collect::<Vec<_>>(),
        )
    });
    let area = {
        let shared = desktop.shared.borrow();
        tilo_session_core::desktop::state::shown::work_area(&shared, None)
    };
    {
        let mut shared = desktop.shared.borrow_mut();
        // A window opened over the shell stands as a card; one already floating keeps the place
        // the record holds, which no window fills yet.
        let _ = tilo_session_core::desktop::state::floats::open_as_card(
            &mut shared,
            strip,
            groups[0],
            area,
        );
        let corner = FloatPlace::new(FloatCorner::TopLeft, 40, 40, 640, 480);
        if let Some(workspace) = shared.tree.workspaces.first_mut() {
            workspace.layout.set_float(groups[1], Some(corner));
        }
    }
    tilo_session_core::desktop::state::shown::lay_out(&mut desktop.shared.borrow_mut());

    let (mut part, _link) = part();
    part.carry_floats(desktop);
    let covers = part.drawn_over_windows();
    assert_eq!(
        covers.len(),
        1,
        "a place no window fills yet draws nothing over the shell: {covers:?}"
    );
    let cover = covers.first().expect("the window that floats is covered");
    assert_eq!(cover.window, 42, "the cover is of the window that floats");
    // A window an app opens floating stands as a card beside the window it opened next to: the
    // cover is that card alone, so the windows behind show under the shadow it casts.
    assert_eq!(
        (f64::from(cover.rect.2), f64::from(cover.rect.3)),
        ui::floating_layer::FLOAT_CARD_SIZE,
        "the card's bar and body, as the shell draws it: {:?}",
        cover.rect
    );
}

/// The person's bar and dock sizes reach the shell they see: a size chosen through the shell's
/// own settings actions changes the height its bar or its dock is laid out at, and the band the
/// session measures from that layout follows it, so what the session draws under the bar — a
/// popover, the roster, a banner — stands where the bar actually ends. Both the bar and the dock
/// are checked against their own setting, so one choice never moves the other.
#[test]
fn the_bar_and_dock_follow_the_sizes_the_settings_choose() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, _link) = part();
    // The tallest node the body names is the body: the chrome's own ground, not the run it holds.
    let height = |part: &mut ShellPart, name: &str| {
        let tallest = part
            .control_bounds_all(name)
            .into_iter()
            .map(|(_, _, _, height)| height)
            .reduce(f64::max);
        tallest.unwrap_or_else(|| panic!("the shell draws {name}"))
    };
    // The room the chrome `name` takes as it is drawn: its own height and the inset between it
    // and the display edge it rides, which the row it stands in spans. A bar or dock that hides
    // itself leaves the windows that room, so that is the band they avoid.
    let room = |part: &mut ShellPart, name: &str| {
        let (_, y, _, height) = part
            .control_bounds_all(name)
            .into_iter()
            .reduce(|tallest, next| if next.3 > tallest.3 { next } else { tallest })
            .unwrap_or_else(|| panic!("the shell draws {name}"));
        let (_, (_, _, _, display_height)) =
            part.placement().expect("the part stands on a display");
        let above = y;
        let below = f64::from(display_height) - (y + height);
        height + above.min(below).max(0.0)
    };
    let choose = |part: &mut ShellPart, bar: &str, dock: &str| {
        part.run_action("set_bar_size", vec![serde_json::json!(bar)])
            .unwrap_or_else(|why| panic!("set the bar size: {why}"));
        part.run_action("set_dock_size", vec![serde_json::json!(dock)])
            .unwrap_or_else(|why| panic!("set the dock size: {why}"));
        for _ in 0..4 {
            part.prepare_frame();
            part.draw();
        }
    };

    // The default dock is already large. Measure both directions from
    // regular, after the controls have finished their size transitions.
    choose(&mut part, "regular", "regular");
    let bar = height(&mut part, "Top bar");
    let dock = height(&mut part, "Dock");
    let (bar_band, dock_band) = part.bands().expect("the part measured its chrome");
    assert!(
        (f64::from(bar_band) - room(&mut part, "Top bar")).abs() < 1.0,
        "the band the session measures is the bar's room: {bar_band} against {}",
        room(&mut part, "Top bar")
    );
    assert!(
        (f64::from(dock_band) - room(&mut part, "Dock")).abs() < 1.0,
        "the band the session measures is the dock's room, its inset included: {dock_band} against {}",
        room(&mut part, "Dock")
    );

    choose(&mut part, "large", "small");
    let large_bar = height(&mut part, "Top bar");
    let small_dock = height(&mut part, "Dock");
    assert!(
        large_bar > bar + 3.0,
        "a larger bar is taller: {bar} became {large_bar}"
    );
    assert!(
        small_dock < dock - 3.0,
        "a smaller dock is shorter: {dock} became {small_dock}"
    );

    choose(&mut part, "small", "large");
    let small_bar = height(&mut part, "Top bar");
    let large_dock = height(&mut part, "Dock");
    assert!(
        small_bar < bar - 3.0,
        "a smaller bar is shorter: {bar} became {small_bar}"
    );
    assert!(
        large_dock > dock + 3.0,
        "a larger dock is taller: {dock} became {large_dock}"
    );

    let (bar_band, dock_band) = part.bands().expect("the part measured its chrome again");
    assert!(
        (f64::from(bar_band) - room(&mut part, "Top bar")).abs() < 1.0,
        "the measured band follows the bar: {bar_band} against {small_bar}"
    );
    assert!(
        (f64::from(dock_band) - room(&mut part, "Dock")).abs() < 1.0,
        "the measured band follows the dock: {dock_band} against {large_dock}"
    );
}

/// A session in a window of another desktop says where it is hosted, in the
/// workspace menu, and a device that owns its machine says nothing of the kind.
#[test]
fn the_bar_says_where_a_session_in_another_desktop_runs() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = super::tests_support::part_as(reading(), None);
    link.publish_layout(one_window_layout());
    for _ in 0..6 {
        part.prepare_frame();
    }
    click(&mut part, "Home");
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    assert!(
        !labels.iter().any(|label| label.starts_with("Hosted at")),
        "a device of its own names no host: {labels:?}"
    );

    click(&mut part, "Home");
    let mut hosted = one_window_layout();
    "the studio computer".clone_into(&mut hosted.hosted_at);
    link.publish_layout(hosted);
    for _ in 0..6 {
        part.prepare_frame();
    }
    click(&mut part, "Home");
    let labels = tilo_session_core::surfaces::Published::accessible_labels(&mut part);
    assert!(
        labels
            .iter()
            .any(|label| label == "Hosted at the studio computer"),
        "the bar says which desktop hosts the session: {labels:?}"
    );
}

/// A person's row whose person changed something opens in place to their changes on the shell's
/// own disclosure, and each change opens the workspace's history at it. Join keeps its place on
/// rows where nobody has a call of their own, so names do not shift when one starts.
#[test]
fn a_person_row_opens_to_their_changes_and_join_keeps_its_place() {
    use tilo_ui_base::motion;

    let _settled = motion::testing::settled();
    let (mut part, link) = part_with(reading());
    let me = serde_json::json!({
        "key": "self", "name": "Pat", "me": true, "availability": "available",
    });
    let ada = serde_json::json!({
        "key": "a1", "name": "Ada", "colour": "c06060", "availability": "available",
    });
    // Two rows of one long name, one of them in a call: what Join takes on one row, the other
    // must keep, so the name has the same room on both and reads the same.
    let long = "Alexandria Montgomery-Castellanos, Countess of the Far Reaches and Keeper of the Long Name";
    let sam = serde_json::json!({
        "key": "s1", "name": long, "colour": "4060c0", "availability": "available",
    });
    let bo = serde_json::json!({
        "key": "b1", "name": long, "colour": "60a060", "availability": "available",
        "call": "Lounge", "call_channel": "lounge",
    });
    super::tests_support::publish_people(&link, &serde_json::json!([ada, sam, bo]), &me);
    // One change, Ada's, as the workspace's history names it.
    let entry = "00112233445566778899aabbccddeeff";
    super::tests_support::publish_history(&link, "Ada", "Edited Welcome", entry, 1_760_000_000_000);
    super::tests_support::publish_overlays(&link, "people", false);
    for _ in 0..8 {
        part.prepare_frame();
        part.draw();
    }
    // Join's place is kept on the row whose person has no call, since Bo here has one: the long
    // name reads as wide on both rows, so it does not shift when a call starts.
    let mut widths: Vec<f64> = part
        .text_bounds_all(long)
        .into_iter()
        .map(|(_, _, width, _)| width)
        .collect();
    // The row titles are the widest runs: a heading or a fact may repeat the name too.
    widths.sort_by(f64::total_cmp);
    let widths = &widths[widths.len().saturating_sub(2)..];
    assert_eq!(
        widths.len(),
        2,
        "both rows draw the name, failed {:?}",
        part.take_view_failures()
    );
    assert!(
        widths[0] + 1.0 >= widths[1],
        "Join's place is kept where nobody has a call: the name reads {widths:?}"
    );
    // The change stands closed until the row's chevron asks for it.
    assert!(
        !part
            .accessible_labels()
            .iter()
            .any(|label| label.contains("Edited Welcome")),
        "a row's changes are closed until asked for: {:?}",
        part.accessible_labels()
    );
    let chevron = "Their changes for Ada";
    assert!(
        part.control_bounds(chevron).is_some(),
        "the row whose person changed something offers their changes: {:?}",
        part.accessible_labels()
    );
    let before = link.asked.borrow().len();
    // The panel takes the press it is given: waving at a row asks the session to wave.
    click(&mut part, "Wave at Ada");
    assert!(
        link.asked.borrow().len() > before,
        "the panel takes a press on a row's control: {:?}",
        link.asked.borrow()
    );
    let before = link.asked.borrow().len();
    click(&mut part, chevron);
    assert!(
        part.accessible_labels()
            .iter()
            .any(|label| label.contains("Edited Welcome")),
        "the row opens in place to what they changed: {:?}; asked: {:?}",
        part.accessible_labels(),
        link.asked.borrow()
    );
    // The change opens the workspace's history at it, for that person.
    click(&mut part, "Edited Welcome");
    let asked = link
        .asked
        .borrow()
        .iter()
        .skip(before)
        .find(|(ask, _)| ask.action == "activity")
        .map(|(ask, _)| ask.clone());
    let Some(asked) = asked else {
        panic!("a press asks for the history: {:?}", link.asked.borrow());
    };
    assert_eq!(
        asked.arguments.get("author"),
        Some(&serde_json::json!("Ada"))
    );
    assert_eq!(
        asked.arguments.get("entry"),
        Some(&serde_json::json!(entry))
    );
    assert_eq!(
        asked.arguments.get("view"),
        Some(&serde_json::json!("explore"))
    );
}

fn background_question(
    part: &ShellPart,
) -> tilo_action_services::workspace_invocations::Invocation {
    use tilo_action_services::workspace_invocations::{Invocation, InvocationStatus};
    use tilo_actions::remote::asked::{Asked, AskedBy, AskedFacts, Offer, RecordRef};

    let person = match part.host.instance.host().expect("the shell runs").viewer() {
        tilo_actions::Actor::Member(tilo_actions::MemberId::Person(person)) => person.to_string(),
        other => panic!("the shell looks as its person, not {other:?}"),
    };
    let asked = Asked {
        record: RecordRef {
            workspace: "w1".to_owned(),
            record: "3".to_owned(),
            device: None,
        },
        workspace: "w1".to_owned(),
        workspace_name: "Home".to_owned(),
        app: "tilo.session.asks".to_owned(),
        action: "tilo.session.asks#answer".to_owned(),
        asked_at_ms: 1,
        pressed: None,
        offers: vec![Offer::Approve, Offer::Decline],
        facts: AskedFacts {
            name: "Connect to the workspace".to_owned(),
            ..AskedFacts::by(AskedBy::Program {
                name: "Field notes".to_owned(),
                app_id: None,
            })
        },
    };
    Invocation {
        id: Some("3".to_owned()),
        status: InvocationStatus::Waiting,
        started_ms: 1,
        person: Some(person),
        asked: Some(Box::new(asked)),
        ..Default::default()
    }
}

/// A background program has no window on this display. Its choice stands over the open app,
/// but the app keeps the rest of its well. Removing the question returns that exact point.
#[test]
fn a_background_question_paints_and_accepts_a_press_over_an_open_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, wells) = showing_one_window();
    super::tests_support::publish_windows(
        &link,
        &serde_json::json!([super::tests_support::window(
            "p1",
            "Terminal",
            "so.tilo.terminal",
            "s1"
        )]),
    );
    let publish = |items: serde_json::Value| {
        link.publish_reading(
            tilolang_tilo::runtime::foreign::LISTING,
            "tilo.invocations#Invocation",
            serde_json::json!({ "items": items }),
        );
    };
    let purpose = "Encrypt passwords and other secrets for storage on this device";
    let mut question = background_question(&part);
    question
        .asked
        .as_mut()
        .expect("pending question")
        .facts
        .name = purpose.to_owned();
    publish(serde_json::json!([question]));
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(part.says(purpose), "the full request stays visible");
    assert!(
        part.control_bounds("Allow").is_some(),
        "the answer fits on a short button"
    );
    let well = wells.well("p1").expect("the terminal has a well");
    let (x, y, w, h) = part.control_bounds("Don't allow").expect("decline");
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    assert!(
        well.contains((x, y)),
        "the answer overlaps the app: {well:?}"
    );
    assert!(part.below_windows(), "the application is still usable");
    assert!(part.layers().iter().any(|layer| {
        let ((lx, ly), (lw, lh)) = (layer.location, layer.size);
        layer.over_windows
            && (f64::from(lx)..f64::from(lx + lw)).contains(&x)
            && (f64::from(ly)..f64::from(ly + lh)).contains(&y)
    }));
    assert!(part.accepts_over_windows(x, y));
    assert!(!part.accepts_over_windows(well.x0 + 12.0, y));
    part.pressed_elsewhere(well.x0 + 12.0, y);
    // Giving up focus can draw immediately, before the next display poll.
    assert!(part.accepts_over_windows(x, y));
    part.prepare_frame();
    assert!(part.accepts_over_windows(x, y));
    click(&mut part, "Don't allow");
    let answers = link.take_answers();
    let [(_, address, args)] = answers.as_slice() else {
        panic!("the press must answer once: {answers:?}");
    };
    assert_eq!(address.action, "resolve");
    assert_eq!(address.resource, "3");
    assert_eq!(args.get("resolution"), Some(&serde_json::json!("decline")));
    publish(serde_json::json!([]));
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(!part.accepts_over_windows(x, y));
}

/// A timer expires without any pointer motion. The patch that removes its banner
/// can draw before the display poll, and must leave the waiting question above the app.
#[test]
fn a_background_question_stays_raised_when_the_notice_beside_it_expires() {
    use tilo_device_surfaces::notifications::{NotificationsView, view::Notice};

    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, _wells) = showing_one_window();
    let reminder = |up: bool| {
        let reading = NotificationsView {
            count: 1,
            notices: vec![Notice {
                number: 4,
                title: "Timer finished".into(),
                from: "Clocks".into(),
                kind: "info".into(),
                ..Notice::default()
            }],
            banner: up.then_some(4),
            banners: if up { vec![4] } else { Vec::new() },
            ..NotificationsView::default()
        };
        link.publish_reading(
            "session:notifications",
            "so.tilo.device#Notifications",
            tilo_service::reading(&reading),
        );
    };
    reminder(true);
    for _ in 0..4 {
        part.prepare_frame();
    }
    link.publish_reading(
        tilolang_tilo::runtime::foreign::LISTING,
        "tilo.invocations#Invocation",
        serde_json::json!({ "items": [background_question(&part)] }),
    );
    for _ in 0..6 {
        part.prepare_frame();
    }
    let (x, y, w, h) = part.control_bounds("Don't allow").expect("decline");
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    let raised = |part: &ShellPart| part.layers().iter().filter(|l| l.over_windows).count();
    let both = raised(&part);
    assert!(both >= 2 && part.accepts_over_windows(x, y));
    reminder(false);
    for _ in 0..6 {
        part.prepare_frame();
        assert!(
            part.accepts_over_windows(x, y),
            "the card still takes input"
        );
        assert!(raised(&part) > 0, "the card stayed over the window");
    }
    assert_eq!(raised(&part) + 1, both, "only the timed notice left");
}

/// A question a press in a window asked stands over that window: the part covers the windows
/// while it is up, so its card is never drawn under the window it asks about, and goes back
/// under them once it is answered.
#[test]
fn a_question_asked_in_a_window_stands_over_the_windows() {
    use tilo_actions::remote::asked::{
        Asked, AskedBy, AskedFacts, Named, Offer, Pressed, RecordRef,
    };
    let (mut part, link, _wells) = showing_one_window();
    super::tests_support::publish_windows(
        &link,
        &serde_json::json!([super::tests_support::window(
            "p1",
            "Terminal",
            "so.tilo.terminal",
            "s1"
        )]),
    );
    for _ in 0..4 {
        part.prepare_frame();
    }
    assert!(part.below_windows(), "nothing is asked yet");

    let person = match part.host.instance.host().expect("the shell runs").viewer() {
        tilo_actions::Actor::Member(tilo_actions::MemberId::Person(person)) => person.to_string(),
        other => panic!("the shell looks as its person, not {other:?}"),
    };
    let asked = Asked {
        record: RecordRef {
            workspace: "w1".to_owned(),
            record: "invocations/1".to_owned(),
            device: None,
        },
        workspace: "w1".to_owned(),
        workspace_name: "Home".to_owned(),
        app: "so.tilo.terminal".to_owned(),
        action: "so.tilo.terminal#clear".to_owned(),
        asked_at_ms: 1,
        pressed: Some(Pressed {
            device: String::new(),
            app: "so.tilo.terminal".to_owned(),
            instance: "p1".to_owned(),
            resource: String::new(),
            at: None,
            control: None,
        }),
        offers: vec![Offer::Approve, Offer::Decline],
        facts: AskedFacts {
            name: "Clear the terminal".to_owned(),
            ..AskedFacts::by(AskedBy::Agent(Named {
                id: "scout".to_owned(),
                name: "Scout".to_owned(),
            }))
        },
    };
    let waiting = tilo_action_services::workspace_invocations::Invocation {
        id: Some("1".to_owned()),
        status: tilo_action_services::workspace_invocations::InvocationStatus::Waiting,
        started_ms: 1,
        person: Some(person),
        asked: Some(Box::new(asked)),
        ..Default::default()
    };
    let listing = |items: serde_json::Value| {
        link.publish_reading(
            tilolang_tilo::runtime::foreign::LISTING,
            "tilo.invocations#Invocation",
            serde_json::json!({ "items": items }),
        );
    };
    listing(serde_json::json!([waiting]));
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.control_bounds("Clear the terminal").is_some(),
        "the question stands in the window's place: {:?}",
        Published::accessible_labels(&mut part)
    );
    assert!(
        !part.below_windows(),
        "the question stands over the window it asks about"
    );

    listing(serde_json::json!([]));
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.below_windows(),
        "answered, the windows stand over the screen again"
    );
}

/// A question a program below the shell raises — an app's file chooser — stands over the front
/// window of the app that asked, though no press names that window: the person's file chooser is
/// in front of the window they were using, never drawn behind another app's window.
#[test]
fn a_program_s_question_stands_over_the_window_of_the_app_that_asked() {
    use tilo_actions::remote::asked::{
        Asked, AskedBy, AskedFacts, FilesAsked, FilesMode, Offer, RecordRef,
    };
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, _wells) = showing_one_window();
    let windows = serde_json::json!([{
        "key": "p1",
        "title": "Terminal",
        "origin_app": "Terminal",
        "app_key": "so.tilo.terminal",
        "strip": "s1",
        "workspace": "Home",
        "workspace_key": "1",
        "recency": 1,
    }]);
    super::tests_support::publish_windows(&link, &windows);
    for _ in 0..4 {
        part.prepare_frame();
    }
    assert!(part.below_windows(), "nothing is asked yet");

    let person = match part.host.instance.host().expect("the shell runs").viewer() {
        tilo_actions::Actor::Member(tilo_actions::MemberId::Person(person)) => person.to_string(),
        other => panic!("the shell looks as its person, not {other:?}"),
    };
    // The question a file chooser raises: the session asks it for the app, so no press names the
    // window, and its facts say which app asked.
    let asked = Asked {
        record: RecordRef {
            workspace: "w1".to_owned(),
            record: "invocations/2".to_owned(),
            device: None,
        },
        workspace: "w1".to_owned(),
        workspace_name: "Home".to_owned(),
        app: "so.tilo.terminal".to_owned(),
        action: "tilo.session.asks#answer".to_owned(),
        asked_at_ms: 1,
        pressed: None,
        offers: vec![Offer::Approve, Offer::Decline],
        facts: AskedFacts {
            name: "Choose a folder for Import folder".to_owned(),
            files: Some(FilesAsked {
                mode: FilesMode::Folder,
                many: false,
                types: Vec::new(),
                name: None,
                folder: Some("/home/ada".to_owned()),
            }),
            ..AskedFacts::by(AskedBy::Program {
                name: "Terminal".to_owned(),
                app_id: Some("so.tilo.terminal".to_owned()),
            })
        },
    };
    let waiting = tilo_action_services::workspace_invocations::Invocation {
        id: Some("2".to_owned()),
        status: tilo_action_services::workspace_invocations::InvocationStatus::Waiting,
        started_ms: 1,
        person: Some(person),
        asked: Some(Box::new(asked)),
        ..Default::default()
    };
    link.publish_reading(
        tilolang_tilo::runtime::foreign::LISTING,
        "tilo.invocations#Invocation",
        serde_json::json!({ "items": [waiting] }),
    );
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.control_bounds("Choose a folder for Import folder")
            .is_some(),
        "the question stands in the asking app's window: {:?}",
        Published::accessible_labels(&mut part)
    );
    assert!(
        !part.below_windows(),
        "the question stands over the window of the app that asked"
    );
}

/// A program's question whose call runs on another device is answered there: it stands with the
/// banners on this one, never over a window here, whichever app's code asked it.
#[test]
fn a_program_s_question_asked_on_another_device_stands_with_the_banners() {
    use tilo_actions::remote::asked::{
        Asked, AskedBy, AskedFacts, FilesAsked, FilesMode, Offer, RecordRef,
    };
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, _wells) = showing_one_window();
    let windows = serde_json::json!([{
        "key": "p1",
        "title": "Terminal",
        "origin_app": "Terminal",
        "app_key": "so.tilo.terminal",
        "strip": "s1",
        "workspace": "Home",
        "workspace_key": "1",
        "recency": 1,
    }]);
    super::tests_support::publish_windows(&link, &windows);
    // This device, as the person's devices name it: the local one.
    link.publish_reading(
        "session:devices",
        "so.tilo.device#Devices",
        serde_json::json!({ "devices": [{ "id": "laptop", "local": true }] }),
    );
    for _ in 0..4 {
        part.prepare_frame();
    }
    let person = match part.host.instance.host().expect("the shell runs").viewer() {
        tilo_actions::Actor::Member(tilo_actions::MemberId::Person(person)) => person.to_string(),
        other => panic!("the shell looks as its person, not {other:?}"),
    };
    // The same question, asked for an app on the person's other device: it is answered there.
    let asked = Asked {
        record: RecordRef {
            workspace: "w1".to_owned(),
            record: "invocations/2".to_owned(),
            device: Some("phone".to_owned()),
        },
        workspace: "w1".to_owned(),
        workspace_name: "Home".to_owned(),
        app: "so.tilo.terminal".to_owned(),
        action: "tilo.session.asks#answer".to_owned(),
        asked_at_ms: 1,
        pressed: None,
        offers: vec![Offer::Approve, Offer::Decline],
        facts: AskedFacts {
            name: "Choose a folder for Import folder".to_owned(),
            files: Some(FilesAsked {
                mode: FilesMode::Folder,
                many: false,
                types: Vec::new(),
                name: None,
                folder: Some("/home/ada".to_owned()),
            }),
            ..AskedFacts::by(AskedBy::Program {
                name: "Terminal".to_owned(),
                app_id: Some("so.tilo.terminal".to_owned()),
            })
        },
    };
    let waiting = tilo_action_services::workspace_invocations::Invocation {
        id: Some("2".to_owned()),
        status: tilo_action_services::workspace_invocations::InvocationStatus::Waiting,
        started_ms: 1,
        person: Some(person),
        asked: Some(Box::new(asked)),
        ..Default::default()
    };
    link.publish_reading(
        tilolang_tilo::runtime::foreign::LISTING,
        "tilo.invocations#Invocation",
        serde_json::json!({ "items": [waiting] }),
    );
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.below_windows(),
        "the question is answered on the other device, so it stands with the banners here"
    );
    assert!(
        part.control_bounds("Choose a folder for Import folder")
            .is_none(),
        "and it is not drawn over this device's window: {:?}",
        Published::accessible_labels(&mut part)
    );
}

/// A file question's card says the folder the person chose: pressing its "Choose folder" answers
/// the asked record with the folder the session shows, so the app that asked is handed the
/// folder it walks.
#[expect(
    clippy::too_many_lines,
    reason = "one card end to end: the question, the folder the session reads, and the answer"
)]
#[test]
fn a_chosen_folder_answers_the_file_question_with_the_folder() {
    use tilo_actions::remote::asked::{
        Asked, AskedBy, AskedFacts, FilesAsked, FilesMode, Offer, RecordRef,
    };
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link, _wells) = showing_one_window();
    let windows = serde_json::json!([{
        "key": "p1",
        "title": "Photos",
        "origin_app": "Photos",
        "app_key": "so.tilo.photos",
        "strip": "s1",
        "workspace": "Home",
        "workspace_key": "1",
        "recency": 1,
    }]);
    super::tests_support::publish_windows(&link, &windows);
    for _ in 0..4 {
        part.prepare_frame();
    }
    let person = match part.host.instance.host().expect("the shell runs").viewer() {
        tilo_actions::Actor::Member(tilo_actions::MemberId::Person(person)) => person.to_string(),
        other => panic!("the shell looks as its person, not {other:?}"),
    };
    let asked = Asked {
        record: RecordRef {
            workspace: "w1".to_owned(),
            record: "3".to_owned(),
            device: None,
        },
        workspace: "w1".to_owned(),
        workspace_name: "Home".to_owned(),
        app: "so.tilo.photos".to_owned(),
        action: "tilo.session.asks#answer".to_owned(),
        asked_at_ms: 1,
        pressed: None,
        offers: vec![Offer::Approve, Offer::Decline],
        facts: AskedFacts {
            name: "Choose a folder for Import folder".to_owned(),
            files: Some(FilesAsked {
                mode: FilesMode::Folder,
                many: false,
                types: Vec::new(),
                name: None,
                folder: Some("/home/ada".to_owned()),
            }),
            ..AskedFacts::by(AskedBy::Program {
                name: "Photos".to_owned(),
                app_id: Some("so.tilo.photos".to_owned()),
            })
        },
    };
    let waiting = tilo_action_services::workspace_invocations::Invocation {
        id: Some("3".to_owned()),
        status: tilo_action_services::workspace_invocations::InvocationStatus::Waiting,
        started_ms: 1,
        person: Some(person),
        asked: Some(Box::new(asked)),
        ..Default::default()
    };
    link.publish_reading(
        tilolang_tilo::runtime::foreign::LISTING,
        "tilo.invocations#Invocation",
        serde_json::json!({ "items": [waiting] }),
    );
    // The folder the question opened in, as the session reads it for the card.
    let (_, browse_ty) = tilolang_tilo::platform::platform_roots()
        .into_iter()
        .find(|(resource, _)| resource == "desktop:browse")
        .expect("the shell reads the question's folder");
    link.publish_reading(
        "desktop:browse",
        &browse_ty,
        serde_json::json!({
            "question": "w1/3",
            "folder": "/home/ada",
            "root": "/home/ada",
            "home": "/home/ada",
            "entries": [],
            "places": [],
            "notice": "",
        }),
    );
    for _ in 0..6 {
        part.prepare_frame();
    }
    assert!(
        part.control_bounds("Choose folder").is_some(),
        "the card draws the folder the session reads: {:?}",
        Published::accessible_labels(&mut part)
    );

    click(&mut part, "Choose folder");
    let answers = link.take_answers();
    let (workspace, address, arguments) = answers
        .iter()
        .find(|(_, address, _)| address.action == "resolve")
        .unwrap_or_else(|| panic!("Choose folder answers the question: {answers:?}"));
    assert_eq!(workspace, "w1", "the workspace the question waits in");
    assert_eq!(address.resource, "3", "the record the question waits in");
    assert_eq!(
        arguments.get("files"),
        Some(&serde_json::json!(["/home/ada"])),
        "the person's choice is the folder the session showed: {arguments:?}"
    );
}

/// The readout a key raises stands over the windows where the shell lays its pill out: the part
/// draws under every window, so a window filling the screen would hide a pill drawn into it, and
/// the pill is a part of its own the compositor stands above them.
#[test]
fn the_readout_stands_over_the_windows_where_the_shell_lays_it_out() {
    use tilo_session_core::desktop::osd::{Device, DeviceGlyph, Level, Osd, OsdKind};
    use tilo_session_core::surface::ShellSurface as _;
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) = part();
    let readout = crate::shell::osd::readout_of(
        &Osd::from(Level {
            kind: OsdKind::Volume,
            level: 0.45,
            on: true,
            device: Some(Device::new("Speakers", DeviceGlyph::Speaker)),
        }),
        Vec::new(),
    );
    let (_, ty) = tilolang_tilo::platform::platform_roots()
        .into_iter()
        .find(|(resource, _)| resource == crate::shell::osd::RESOURCE)
        .expect("the shell reads the readout");
    link.publish_reading(
        crate::shell::osd::RESOURCE,
        &ty,
        tilo_service::reading(&readout),
    );
    for _ in 0..8 {
        part.prepare_frame();
    }
    let said = part
        .accessible_labels()
        .into_iter()
        .find(|label| label.starts_with("Speakers"))
        .unwrap_or_else(|| panic!("the readout is said: {:?}", part.accessible_labels()));
    let (x, y, w, h) = part.control_bounds(&said).expect("the pill is laid out");
    let over: Vec<_> = part
        .layers()
        .into_iter()
        .filter(|layer| layer.over_windows)
        .map(|layer| (layer.location, layer.size))
        .collect();
    let holds = |&((lx, ly), (lw, lh)): &((i32, i32), (i32, i32))| {
        f64::from(lx) <= x
            && f64::from(ly) <= y
            && x + w <= f64::from(lx + lw)
            && y + h <= f64::from(ly + lh)
    };
    assert!(
        over.iter().any(holds),
        "a layer over the windows holds the pill at ({x}, {y}) {w}x{h}: {over:?}"
    );
}

/// A rectangle on the part's output: `(x, y, width, height)`.
type Bounds = (f64, f64, f64, f64);

/// Every node the part draws labelled `label`, by its role and where it stands on the screen.
fn labelled(part: &mut ShellPart, label: &str) -> Vec<(ui::accesskit::Role, Bounds)> {
    let (ox, oy) = part.host.widgets.placement().origin;
    let host = part.host.widgets.host_mut();
    let ids: std::collections::HashSet<_> = host.a11y_nodes_named(label).into_iter().collect();
    host.a11y_nodes()
        .into_iter()
        .filter(|(id, _)| ids.contains(id))
        .filter_map(|(_, node)| {
            let rect = node.bounds()?;
            let bounds = (
                f64::from(ox) + rect.x0,
                f64::from(oy) + rect.y0,
                rect.width(),
                rect.height(),
            );
            Some((node.role(), bounds))
        })
        .collect()
}

/// The bar of the window the part shows as `name`. The strips name a window's frame for it, and
/// the bar it is lifted and aimed at by, both of them groups: the bar is the smaller.
fn window_bar(part: &mut ShellPart, name: &str) -> Option<Bounds> {
    labelled(part, name)
        .into_iter()
        .filter(|&(role, _)| role == ui::accesskit::Role::Group)
        .map(|(_, bounds)| bounds)
        .min_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
}

/// Where what is labelled `label` stands in the bar of the window `name`, when the bar shows it:
/// a control only, when `control` asks for one, so neither a group nor a text counts.
fn in_window_bar(part: &mut ShellPart, name: &str, label: &str, control: bool) -> Option<Bounds> {
    use ui::accesskit::Role;
    let (bx, by, bw, bh) = window_bar(part, name)?;
    labelled(part, label)
        .into_iter()
        .filter(|&(role, (x, y, w, h))| {
            let (across, down) = (x + w / 2.0, y + h / 2.0);
            (!control || !matches!(role, Role::Group | Role::Label))
                && (bx..=bx + bw).contains(&across)
                && (by..=by + bh).contains(&down)
        })
        .map(|(_, bounds)| bounds)
        .min_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
}

/// Where the menu of the window the part shows as `name` stands: the control in the window's own
/// bar that opens the window's commands. The bar also says the window's name, as text, when no tab
/// stands in it; that title is no menu.
fn window_menu(part: &mut ShellPart, name: &str) -> Option<Bounds> {
    in_window_bar(part, name, "This window", true)
}

/// The menu item labelled `label`, as a window's menu offers it: the control's own bounds, which
/// stand in the menu's overlay rather than in the bar the menu was opened from.
fn menu_item(part: &mut ShellPart, label: &str) -> Bounds {
    labelled(part, label)
        .into_iter()
        .find(|(role, _)| *role == ui::accesskit::Role::MenuItem)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("the menu offers {label}: {:?}", part.accessible_labels()))
}

/// Press the middle of `bounds`, as a person's pointer does.
fn press_at(part: &mut ShellPart, (x, y, w, h): Bounds) {
    part.pointer_motion(x + w / 2.0, y + h / 2.0);
    part.prepare_frame();
    part.pointer_button(0x110, true);
    part.prepare_frame();
    part.pointer_button(0x110, false);
    for _ in 0..6 {
        part.prepare_frame();
    }
}

/// [`one_window_layout`] on an output `size` logical pixels big, its one strip taking the row's
/// whole width as a window alone on a phone does, the terminal the only window there with `more`
/// of its fields.
fn showing_the_terminal_on(
    size: (u32, u32),
    more: serde_json::Value,
) -> (ShellPart, Rc<SessionLink>) {
    let (mut part, link) = super::tests_support::part_on(reading(), size);
    let mut layout = one_window_layout();
    layout.strips[0].width = 1000;
    link.publish_layout(layout);
    let mut terminal = super::tests_support::window("p1", "Terminal", "so.tilo.terminal", "s1");
    terminal["focused"] = serde_json::json!(true);
    if let (Some(fields), serde_json::Value::Object(more)) = (terminal.as_object_mut(), more) {
        fields.extend(more);
    }
    super::tests_support::publish_windows(&link, &serde_json::json!([terminal]));
    for _ in 0..8 {
        part.prepare_frame();
    }
    (part, link)
}

/// [`showing_the_terminal_on`] with a second place in the strip, shown as tabs, the terminal in
/// front with its app stopped answering.
fn showing_a_hung_tab_on(size: (u32, u32)) -> (ShellPart, Rc<SessionLink>) {
    let (mut part, link) = super::tests_support::part_on(reading(), size);
    let mut layout = one_window_layout();
    layout.strips[0].width = 1000;
    layout.places.push(LayoutPlaceReading {
        key: "p2".to_owned(),
        strip: "s1".to_owned(),
        title: "Groceries".to_owned(),
        ..LayoutPlaceReading::default()
    });
    link.publish_layout(layout);
    let mut terminal = super::tests_support::window("p1", "Terminal", "so.tilo.terminal", "s1");
    terminal["focused"] = serde_json::json!(true);
    terminal["not_responding"] = serde_json::json!(true);
    let notes = super::tests_support::window("p2", "Groceries", "so.tilo.notes", "s1");
    super::tests_support::publish_windows(&link, &serde_json::json!([terminal, notes]));
    for _ in 0..8 {
        part.prepare_frame();
    }
    (part, link)
}

/// A window alone in its strip at a phone's width says its app stopped answering, and the two ways
/// out are in its menu: the bar has no room for the answers beside the name and the controls, and
/// the card in the window's place stands under the app's own window, which keeps drawing.
#[test]
fn a_compact_hung_window_says_so_and_answers_it_from_its_menu() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        showing_the_terminal_on((320, 568), serde_json::json!({ "not_responding": true }));
    let labels = part.accessible_labels();
    let warned = in_window_bar(&mut part, "Terminal", "Not responding", false)
        .unwrap_or_else(|| panic!("the hang shows in the window's bar at 320 px: {labels:?}"));
    assert!(
        warned.0 >= 0.0 && warned.0 + warned.2 <= 320.0,
        "the hang's mark stands on the 320 px output: {warned:?}"
    );
    for answer in ["Wait", "Force quit"] {
        assert!(
            in_window_bar(&mut part, "Terminal", answer, true).is_none(),
            "{answer} is not in a bar with no room for it: {labels:?}"
        );
    }
    // The window's own menu stands on the output, and carries both answers at this width.
    let menu = window_menu(&mut part, "Terminal")
        .unwrap_or_else(|| panic!("the window's menu stands in its bar: {labels:?}"));
    assert!(
        menu.0 >= 0.0 && menu.0 + menu.2 <= 320.0,
        "the window's menu stands on the 320 px output: {menu:?}"
    );
    press_at(&mut part, menu);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    for answer in ["Wait", "Force quit"] {
        let bounds = menu_item(&mut part, answer);
        assert!(
            bounds.0 >= 0.0 && bounds.0 + bounds.2 <= 320.0,
            "{answer} stands on the 320 px output: {bounds:?}"
        );
    }
    let wait = menu_item(&mut part, "Wait");
    press_at(&mut part, wait);
    assert!(
        link.asked
            .borrow()
            .iter()
            .any(|(ask, _)| ask.action == "wait-window"),
        "the menu's Wait gives the app another period: {:?}",
        link.asked.borrow()
    );
}

/// A window alone in its strip on a wide output says so in its bar, with the two ways out as the
/// bar's own controls: the badge and both answers stand on one line beside the window's name.
#[test]
fn a_wide_hung_window_shows_its_answers_in_its_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        showing_the_terminal_on((1280, 800), serde_json::json!({ "not_responding": true }));
    let labels = part.accessible_labels();
    for label in ["Not responding", "Force quit"] {
        assert!(
            in_window_bar(&mut part, "Terminal", label, false).is_some(),
            "{label} stands in the window's bar: {labels:?}"
        );
    }
    let wait = in_window_bar(&mut part, "Terminal", "Wait", true)
        .unwrap_or_else(|| panic!("Wait stands in the window's bar: {labels:?}"));
    press_at(&mut part, wait);
    assert!(
        link.asked
            .borrow()
            .iter()
            .any(|(ask, _)| ask.action == "wait-window"),
        "the bar's Wait gives the app another period: {:?}",
        link.asked.borrow()
    );
    let quit = in_window_bar(&mut part, "Terminal", "Force quit", true)
        .unwrap_or_else(|| panic!("Force quit stands in the window's bar: {labels:?}"));
    press_at(&mut part, quit);
    assert!(
        link.asked
            .borrow()
            .iter()
            .any(|(ask, _)| ask.action == "force-quit-app"),
        "the bar's Force quit ends the app: {:?}",
        link.asked.borrow()
    );
    // The answers are the menu's too, so a narrow bar never loses them.
    let menu = window_menu(&mut part, "Terminal")
        .unwrap_or_else(|| panic!("the window's menu stands in its bar: {labels:?}"));
    press_at(&mut part, menu);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    for answer in ["Wait", "Force quit"] {
        let bounds = menu_item(&mut part, answer);
        assert!(
            bounds.0 >= 0.0 && bounds.1 >= 0.0 && bounds.0 + bounds.2 <= 1280.0,
            "the window's menu offers {answer} on the output: {bounds:?}"
        );
    }
}

/// A window that answers again loses the hang from its bar: the badge and both answers leave it,
/// as the session says the app is back.
#[test]
fn a_hung_window_that_answers_again_clears_its_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, link) =
        showing_the_terminal_on((1280, 800), serde_json::json!({ "not_responding": true }));
    let labels = part.accessible_labels();
    assert!(
        in_window_bar(&mut part, "Terminal", "Not responding", false).is_some(),
        "the hang stands in the window's bar: {labels:?}"
    );
    let mut terminal = super::tests_support::window("p1", "Terminal", "so.tilo.terminal", "s1");
    terminal["focused"] = serde_json::json!(true);
    super::tests_support::publish_windows(&link, &serde_json::json!([terminal]));
    for _ in 0..8 {
        part.prepare_frame();
    }
    let labels = part.accessible_labels();
    for label in ["Not responding", "Wait", "Force quit"] {
        assert!(
            in_window_bar(&mut part, "Terminal", label, false).is_none(),
            "{label} leaves the bar once the app answers: {labels:?}"
        );
    }
}

/// A window whose app stopped answering while its strip carries tabs says so on its tab, and the
/// window's menu is where the person answers it.
#[test]
fn a_hung_tab_shows_the_warning_mark_and_answers_it_from_its_menu() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut part, _link) = showing_a_hung_tab_on((1280, 800));
    let labels = part.accessible_labels();
    assert!(
        in_window_bar(&mut part, "Terminal", "Terminal, not responding", false).is_some(),
        "the hung window's tab names the hang: {labels:?}"
    );
    assert!(
        in_window_bar(&mut part, "Terminal", "Groceries", false).is_some(),
        "the strip's other tab still stands beside it: {labels:?}"
    );
    let menu = window_menu(&mut part, "Terminal")
        .unwrap_or_else(|| panic!("the window's menu stands in its bar: {labels:?}"));
    press_at(&mut part, menu);
    for _ in 0..6 {
        part.prepare_frame();
        part.draw();
    }
    for answer in ["Wait", "Force quit"] {
        let _ = menu_item(&mut part, answer);
    }
}
