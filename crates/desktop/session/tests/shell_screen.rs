//! The tilolang shell as the whole screen of the native session (headless backend): the shell's
//! layout root stands over every display, its bar, its dock and the person's layout as
//! their preset shows it, every window drawn in its place's well.
//! A note goes onto the canvas through the layout's published `place` , as an agent puts it
//! there. The style changes through the shell's own `show_style`, which every row of the bar's
//! switch runs. What stands on screen is read from what the shell lays out for assistive
//! technology, never from pixels.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tilo_compositor::{InputEvent, OutputConfig};
use tilo_desktop_model::{Layout, Strip, StripId, Workspace, WorkspaceId};
use tilo_session::{Options, Session};
use tilolang_service::ResourceService;
use ui::kurbo::Rect;

use crate::common::switcher;
use crate::common::tree::window;
use crate::common::window::{KEY_A, KEY_ESCAPE};
use crate::common::{
    CANVAS, HEIGHT, NOTE_TITLE, PERSON, TITLES, WIDTH, notebook as notes, on_display, on_screen,
    press, press_where, show_preset, until,
};
use crate::common::{changed, shot};

/// What the strips show of a shell holding no window: their own empty state, which no other surface
/// of the shell shows.
/// The start surface an empty shell draws: the cards a person meets before their first window.
const NO_WINDOW: &str = "Start something";

/// A notebook kept by the notes app, published as the session publishes a workspace's records,
/// and the notes in it titled [`TITLES`], made through the app's own actions: their ids, in order.
fn notebook() -> (ResourceService, Vec<String>) {
    notes(&TITLES)
}

fn session() -> (Session, String) {
    let (session, notes) = session_at(WIDTH, HEIGHT);
    (session, notes.into_iter().next().unwrap())
}

/// The window's own menu in the pill of its bar, as every strip's window names it.
const WINDOW_MENU: &str = "This window";

/// The session with the shell, on one display `width` by `height` , and the notes [`notebook`]
/// keeps.
fn session_at(width: i32, height: i32) -> (Session, Vec<String>) {
    let (notebook, notes) = notebook();
    let session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", width, height)],
        Options {
            person: PERSON.to_owned(),
            collab: false,
            services: vec![Box::new(notebook)],
            ..Options::default()
        },
    );
    (session, notes)
}

/// Place `resource` on the canvas of the workspace in front, through the layout's published
/// `place` .
fn place(session: &mut Session, resource: &str) -> u64 {
    let (workspace, row, strip, place) = {
        let tree = session.handle().read(Clone::clone);
        let workspace = tree.active_workspace().expect("a workspace is in front");
        (
            workspace.id().to_string(),
            workspace.strips.first().expect("a row").id.0,
            session.handle().mint_id(),
            session.handle().mint_id(),
        )
    };
    let arguments: Map<String, Value> = json!({
        "workspace": workspace,
        "row": row,
        "strip": strip,
        "place": place,
        "resource": resource,
        "x": 80,
        "y": 60,
        "width": 480,
        "height": 360,
    })
    .as_object()
    .unwrap()
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
    place
}

/// The whole screen: the bar's controls stand on it, the preset changes what stands there, and a
/// note placed on the canvas stands on it as the notes app draws it.
#[test]
fn the_shell_is_the_screen_and_its_layout_follows_the_published_actions() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, note) = session();

    // The shell is up: its bar's controls stand on screen, over the whole output.
    until(&mut session, "the bar's controls", |session| {
        on_screen(session, "Notifications").is_some()
    });
    let bars = session.shell_parts();
    assert_eq!(
        bars.len(),
        1,
        "one shell part, on the one display: {bars:?}"
    );
    let (_, _, width, height) = bars[0].rect;
    assert_eq!(
        (i64::from(width), i64::from(height)),
        (i64::from(WIDTH), i64::from(HEIGHT)),
        "the shell covers the display"
    );
    // Showing the shell as the framed canvas is the shell's own action, which the preset switch over
    // the layout runs. The canvas's entry (typed text finds something and places it on the
    // canvas) stands on it; the strips have none.
    assert!(
        on_screen(&session, CANVAS).is_none(),
        "the strips stand first, not the canvas"
    );
    show_preset(&mut session, "so.tilo.shell:frames");
    until(&mut session, "the canvas", |session| {
        on_screen(session, CANVAS).is_some()
    });
    let canvas = on_screen(&session, CANVAS).unwrap();

    // A note placed through the layout stands on the canvas, drawn by its app: its title on
    // screen, inside the canvas.
    place(&mut session, &note);
    let shown = crate::common::drawn_name(&session, &note);
    until(&mut session, "the note's title on the canvas", |session| {
        on_screen(session, &shown).is_some()
    });
    let title = on_screen(&session, &shown).unwrap();
    assert!(
        title.0 >= canvas.0
            && title.1 >= canvas.1
            && title.0 + title.2 <= canvas.0 + canvas.2
            && title.1 + title.3 <= canvas.1 + canvas.3,
        "the note stands on the canvas: {title:?} in {canvas:?}"
    );
}

/// The overview, run as the touchpad's pinch, the overview's key and an agent run it (the chrome's
/// published `overview` , through the API), is the shell's own on the shell's screen: its view
/// stands in what the shell lays out, and the same action closes it again.
#[test]
fn the_overview_through_the_api_is_the_shells_own_on_its_screen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    assert!(
        on_screen(&session, OVERVIEW).is_none(),
        "the shell is at rest"
    );

    session
        .invoke(CHROME, "overview", &Map::new())
        .unwrap_or_else(|error| panic!("the overview opens: {error:?}"));
    until(&mut session, "the shell's overview", |session| {
        on_screen(session, OVERVIEW).is_some()
    });
    assert!(
        on_screen(&session, NO_WINDOW).is_none(),
        "the overview stands where the strips stood"
    );

    session
        .invoke(
            CHROME,
            "overview",
            json!({"open": false}).as_object().unwrap(),
        )
        .unwrap_or_else(|error| panic!("the overview closes: {error:?}"));
    until(&mut session, "the strips again", |session| {
        on_screen(session, OVERVIEW).is_none() && on_screen(session, NO_WINDOW).is_some()
    });
}

/// What the chrome and the shell ask for shows on the shell: the bell, the status and the workspace
/// menu are the shell's notice centre, quick settings and workspaces, and the shell's search is the
/// shell's launcher — with what the person asked for, when a query comes with it.
#[test]
fn the_chromes_actions_show_the_shells_surfaces() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    for (action, surface, shown) in [
        ("notifications", "centre", "Notifications"),
        ("quick-settings", "quick-settings", "Quick settings"),
        ("workspace-menu", "workspaces", "Workspaces"),
    ] {
        assert_eq!(here(&session), "none", "the shell is at rest");
        session
            .invoke(CHROME, action, &Map::new())
            .unwrap_or_else(|error| panic!("{action} shows {surface}: {error:?}"));
        until(&mut session, surface, |session| here(session) == surface);
        // The surface is up in the shell's own state; what it draws is read once it has laid itself
        // out, which is the same wait as every other one here.
        until(
            &mut session,
            &format!("{action} drawing {shown}"),
            |session| on_screen(session, shown).is_some(),
        );
        session
            .invoke(CHROME, action, &Map::new())
            .unwrap_or_else(|error| panic!("{action} closes {surface}: {error:?}"));
        until(&mut session, "the shell at rest", |session| {
            here(session) == "none"
        });
    }

    // The shell's search is the shell's launcher.
    session
        .invoke(SHELL_RESOURCE, "search", &Map::new())
        .unwrap_or_else(|error| panic!("search shows the launcher: {error:?}"));
    until(&mut session, "the launcher", |session| {
        here(session) == "launcher"
    });
    // Searching from a chord: the launcher opens on what was asked for.
    assert_eq!(here(&session), "launcher", "the launcher stays up");
    session
        .invoke(
            SHELL_RESOURCE,
            "search",
            json!({"query": NOTE_TITLE}).as_object().unwrap(),
        )
        .unwrap_or_else(|error| panic!("the search carries its query: {error:?}"));
    // The launcher holds what was asked for: its field carries it, as the person typed it.
    until(&mut session, "the launcher's query", |session| {
        session.a11y_windows().iter().any(|(_, _, tree)| {
            tree.nodes
                .iter()
                .any(|(_, node)| node.value() == Some(NOTE_TITLE))
        })
    });
    assert_eq!(
        here(&session),
        "launcher",
        "still the launcher, on the query"
    );
}

/// The chrome's `switch-workspace` shows another workspace on the shell's screen: the one made,
/// through the API, and back by a step; the windows' workspace changes under it.
#[test]
fn switching_workspace_through_the_api_shows_it_on_the_shell() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    let first = active_workspace(&session);
    session
        .invoke(CHROME, "new-workspace", &Map::new())
        .unwrap_or_else(|error| panic!("a workspace is made: {error:?}"));
    until(&mut session, "the workspace made", |session| {
        session.handle().read(|tree| tree.workspaces.len()) == 2
    });
    let made = active_workspace(&session);
    assert_ne!(made, first, "the workspace made stands in front");

    session
        .invoke(
            CHROME,
            "switch-workspace",
            json!({"delta": -1}).as_object().unwrap(),
        )
        .unwrap_or_else(|error| panic!("the workspaces step back one: {error:?}"));
    until(&mut session, "the first workspace again", |session| {
        active_workspace(session) == first
    });

    // By its key, too: the one named, as the workspaces view names it.
    let made_key = session.handle().read(|tree| {
        tree.workspaces
            .iter()
            .find(|workspace| workspace.name == made)
            .map(|workspace| workspace.id().to_string())
    });
    let made_key = made_key.expect("the workspace made is held");
    session
        .invoke(
            CHROME,
            "switch-workspace",
            json!({"workspace": made_key}).as_object().unwrap(),
        )
        .unwrap_or_else(|error| panic!("the workspace by its key: {error:?}"));
    until(&mut session, "the workspace by its key", |session| {
        active_workspace(session) == made
    });
}

/// The name of the workspace in front, as the shell holds it.
fn active_workspace(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.name.clone())
        })
        .expect("a workspace is in front")
}

/// On a laptop's display and a phone's, the bar's switch between the presets and the strips under
/// it stand apart, and every note placed on the shell, one strip each, stands on the display once
/// placed: the shell shows what just arrived on it.
#[test]
fn the_preset_switch_and_the_strips_stand_apart_and_each_placed_note_is_on_screen() {
    for (width, height) in [(WIDTH, HEIGHT), (390, 844)] {
        let _settled = tilo_ui_base::motion::testing::settled();
        let (mut session, notes) = session_at(width, height);
        until(&mut session, "the preset switch", |session| {
            within(session, "Showing Strips", width, height).is_some()
        });
        for (index, (note, title)) in notes.iter().zip(TITLES).enumerate() {
            place(&mut session, note);
            let shown = shown_as(&session, title);
            until(
                &mut session,
                &format!("{shown} on screen at {width}x{height}"),
                |session| within(session, &shown, width, height).is_some(),
            );
            if index > 0 {
                continue;
            }
            // The switch and the first strip under it.
            let first = within(&session, &shown, width, height).unwrap();
            let switch = preset_switch(&session, "Strips");
            assert!(
                !intersects(switch, first),
                "at {width}x{height} the preset switch {switch:?} and the first strip {first:?} stand apart"
            );
        }
        // The framed canvas keeps no switch on its bar: the person's own menu holds the presets,
        // and it and the canvas stand apart too.
        show_preset(&mut session, "so.tilo.shell:frames");
        until(&mut session, "the canvas", |session| {
            within(session, CANVAS, width, height).is_some()
        });
        let canvas = within(&session, CANVAS, width, height).unwrap();
        let menu = crate::common::person_menu(&session)
            .and_then(|menu| within(&session, &menu, width, height))
            .unwrap_or_else(|| {
                panic!(
                    "the person's menu holds the presets: {:?}",
                    session.accessible_labels()
                )
            });
        assert!(
            !intersects(menu, canvas),
            "at {width}x{height} the person's menu {menu:?} and the canvas {canvas:?} stand apart"
        );
    }
}

/// A note that holds no reaction opens its page in the shell: the field the note was made
/// without reads as the empty map its strip draws, in the view the shell composes over the app's
/// reading as the app's own window draws it, so the shell refuses nothing of it.
#[test]
fn a_placed_note_with_no_reactions_opens_its_page() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    place(&mut session, &notes[1]);
    let shown = shown_as(&session, TITLES[1]);
    until(&mut session, &format!("{shown} on screen"), |session| {
        within(session, &shown, WIDTH, HEIGHT).is_some()
    });
}

/// A note placed in the strips preset stands as a window of the shell's height, and the body the
/// notes app draws in it has room of its own: its title field and its running text are laid out a
/// whole line tall, under the window's bar, rather than flat. A view that says `fill` fills the
/// slot it is put in, for a described component's body as for a `stack` 's, so no shell writes a
/// height to make a place's app the window's.
#[test]
fn a_placed_notes_body_stands_at_the_shells_height_under_one_bar() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, note) = session();
    until(&mut session, "the bar's preset menu", |session| {
        on_screen(session, "Showing Strips").is_some()
    });

    place(&mut session, &note);
    let shown = shown_as(&session, NOTE_TITLE);
    until(&mut session, "the placed note's window", |session| {
        on_screen(session, &shown).is_some()
    });
    // The window is the shell's height under the bar and the dock, not a line.
    let window =
        window_within(&session, &shown, WIDTH, HEIGHT).expect("the window is on the display");
    assert!(
        window.3 > f64::from(HEIGHT) / 2.0,
        "the placed window is the shell's height, not a line: {window:?}"
    );

    // The notes app's own body: its title field and the running text under it, each a whole line
    // tall and inside its window.
    let title = until_bounds(&mut session, "Untitled");
    let body = until_bounds(&mut session, "Block text");
    for (what, rect) in [("title", title), ("body", body)] {
        assert!(
            rect.3 >= 19.0,
            "the note's {what} is laid out a whole line tall, not flat: {rect:?}"
        );
        assert!(
            rect.0 >= window.0
                && rect.1 >= window.1
                && rect.0 + rect.2 <= window.0 + window.2 + 1.0
                && rect.1 + rect.3 <= window.1 + window.3 + 1.0,
            "the note's {what} stands inside its window: {rect:?} in {window:?}"
        );
    }
    // Under the window's bar: the bar is its tabs and the controls, and the app's body stands below
    // it rather than on its line, under the window's own menu in its bar.
    let controls = window_menu(&session, &shown).expect("the window's controls stand");
    assert!(
        title.1 >= controls.1 + controls.3,
        "the note's title stands under the window's bar: {title:?} under {controls:?}"
    );
    assert!(
        body.1 > title.1,
        "the note's body follows its title: {body:?} under {title:?}"
    );
    assert!(
        body.1 + body.3 < f64::from(HEIGHT),
        "the note's body stands on the display: {body:?}"
    );
}

/// Where the control or text `name` of the shell stands, once the app showing it has laid it out:
/// where it stands on the display, and how tall it is.
fn until_bounds(session: &mut Session, name: &str) -> (f64, f64, f64, f64) {
    let mut found = None;
    until(session, name, |session| {
        found = session
            .shell_control(name)
            .or_else(|| session.shell_text_bounds(name));
        found.is_some()
    });
    found.expect("the app's control stands in the shell's tree")
}

/// Where the switch between the presets stands: the bar's own menu, which names the preset the shell
/// shows (`showing`).
fn preset_switch(session: &Session, showing: &str) -> (f64, f64, f64, f64) {
    session
        .shell_control(&format!("Showing {showing}"))
        .unwrap_or_else(|| {
            panic!(
                "the bar shows the preset {showing}: {:?}",
                session.accessible_labels()
            )
        })
}

/// The chrome's published resource.
const CHROME: &str = "desktop:chrome";
/// The shell's published resource, which its actions are called on.
const SHELL_RESOURCE: &str = "desktop:shell";
/// The surface up now, as the surface stack's reading names it.
fn here(session: &Session) -> String {
    crate::common::shell_here(session)
}

/// The overview's heading: the overview's own, which no other view of the shell shows.
const OVERVIEW: &str = "Overview";

/// The name the shell shows a window placed under `title` by: the session resolves it once — the
/// window's own title and its app's name — and every surface that names a window takes it from
/// there, so the tests read the name off the same answer they assert on.
fn shown_as(session: &Session, title: &str) -> String {
    let reading = session.layout().borrow().reading();
    reading
        .places
        .iter()
        .find(|place| place.title == title)
        .map_or_else(
            || panic!("the shell holds a place for {title}"),
            |place| place.name.clone(),
        )
}

/// Where the shell's control named `name` stands, when the whole of it is on a display `width` by
/// `height` (not only part of it, as [`on_screen`] asks).
fn within(session: &Session, name: &str, width: i32, height: i32) -> Option<(f64, f64, f64, f64)> {
    session
        .shell_control(name)
        .filter(|&rect| whole_on(rect, width, height))
}

/// Whether the whole of the rectangle `(x, y, w, h)` stands on a display `width` by `height`.
fn whole_on((x, y, w, h): (f64, f64, f64, f64), width: i32, height: i32) -> bool {
    w > 0.0
        && h > 0.0
        && x >= 0.0
        && y >= 0.0
        && x + w <= f64::from(width)
        && y + h <= f64::from(height)
}

/// Where the window the shell shows as `name` stands: its frame. The shell says a window's name
/// more than once — its frame is named for it, and so is the window's own menu in its bar, which
/// lists the commands of the place the window shows — so the first control of that name is not
/// the window. The frame is the one the others stand in: the largest of them.
fn window_frame(session: &Session, name: &str) -> Option<(f64, f64, f64, f64)> {
    session
        .shell_controls(name)
        .into_iter()
        .max_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
}

/// Where the window the shell shows as `name` stands, when the whole of it is on a display `width`
/// by `height`: [`within`] for the window's frame.
fn window_within(
    session: &Session,
    name: &str,
    width: i32,
    height: i32,
) -> Option<(f64, f64, f64, f64)> {
    window_frame(session, name).filter(|&rect| whole_on(rect, width, height))
}

/// Where the menu of the window the shell shows as `name` stands on the standard display: the
/// window's own menu in the pill of its one bar ("This window", `window_controls`). Every strip's
/// window carries one by that name, so it is the one in the window's frame at an icon's
/// size.
fn window_menu(session: &Session, name: &str) -> Option<(f64, f64, f64, f64)> {
    let frame = window_frame(session, name)?;
    session
        .shell_controls(WINDOW_MENU)
        .into_iter()
        .filter(|&(x, y, w, h)| {
            let (across, down) = (x + w / 2.0, y + h / 2.0);
            w * h < frame.2 * frame.3
                && across >= frame.0
                && across <= frame.0 + frame.2
                && down >= frame.1
                && down <= frame.1 + frame.3
        })
        .min_by(|a, b| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
        .filter(|&rect| on_display(rect, WIDTH, HEIGHT))
}

/// Press the menu of the window the shell shows as `name` with the pointer, as the person does.
fn press_window_menu(session: &mut Session, name: &str) {
    press_where(
        session,
        &format!("the menu of the window {name}"),
        |session| window_menu(session, name),
    );
}

/// Whether two rectangles `(x, y, w, h)` share any area.
fn intersects(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

/// The session with the shell on a device whose every id sits above `i64::MAX` : the salt is the
/// top of an id's high bits, so no place, strip or row fits an integer.
fn salted_session() -> (Session, Vec<String>) {
    let (notebook, notes) = notebook();
    let session = crate::common::headless(Options {
        person: PERSON.to_owned(),
        collab: false,
        salt: 0x8000,
        services: vec![Box::new(notebook)],
        ..Options::default()
    });
    (session, notes)
}

/// Place `resource` on the surface in front, as activating a reference in a view does: the shell's
/// own workspace, row, strip and place ids, minted on this device. The place's id.
fn place_here(session: &mut Session, resource: &str) -> u64 {
    let before: Vec<String> = crate::common::places(session)
        .iter()
        .map(|place| place.key.clone())
        .collect();
    let arguments: Map<String, Value> = json!({
        "resource": resource,
        "x": 80,
        "y": 60,
        "width": 480,
        "height": 360,
    })
    .as_object()
    .unwrap()
    .clone();
    session
        .invoke("shell:layout", "place", &arguments)
        .unwrap_or_else(|error| panic!("place {resource}: {error:?}"));
    until(session, "the place is in the record", |session| {
        crate::common::places(session).len() > before.len()
    });
    crate::common::number(
        &crate::common::places(session)
            .iter()
            .map(|place| place.key.clone())
            .find(|key| !before.contains(key))
            .expect("a place the record did not hold before"),
    )
}

/// An empty strip called `name` in the row in front: what the person makes by dragging one out. Its
/// id, which is its row's.
fn add_strip(session: &Session, name: &str) -> u64 {
    let handle = session.handle();
    let mut tree = handle.read(Clone::clone);
    let made = tilo_desktop_model::commands::apply_to_active_workspace(
        &mut tree,
        &tilo_desktop_model::commands::DesktopCommand::CreateStrip { name: name.into() },
        &mut || Ok(handle.mint_id()),
    )
    .expect("a strip is made")
    .expect("the strip has an id");
    handle.replace_tree(tree);
    made.0
}

/// The strip the place `place` stands in, by the record's ids.
fn place_strip(session: &Session, place: u64) -> Option<u64> {
    crate::common::strip_of(session, place).map(|strip| crate::common::number(&strip.key))
}

/// The row the place `place` stands in, by the record's ids.
fn place_row(session: &Session, place: u64) -> Option<u64> {
    crate::common::strip_of(session, place).map(|strip| crate::common::number(&strip.row))
}

/// The width of the strip `strip` , in per-mille of its row.
fn strip_width(session: &Session, strip: u64) -> Option<u32> {
    crate::common::strip(session, strip)
        .map(|strip| u32::try_from(strip.width).expect("a width of per-mille fits its count"))
}

/// The strip and place controls press the place they name, on a device whose every id is above
/// `i64::MAX` : a key read as a number reaches nothing of this session.
#[test]
fn the_arranging_controls_press_the_place_they_name_on_a_salted_device() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = salted_session();
    let note = notes.first().expect("a note").clone();
    until(&mut session, "the bar's controls", |session| {
        on_screen(session, "Notifications").is_some()
    });
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });
    let placed = place_here(&mut session, &note);
    assert!(
        placed > u64::try_from(i64::MAX).unwrap(),
        "the shell's ids do not fit an integer: {placed}"
    );
    // The window's own controls stand in its one bar: its menu, its maximize and its close.
    let shown = shown_as(&session, NOTE_TITLE);
    until(&mut session, "the window's controls", |session| {
        window_menu(session, &shown).is_some() && on_screen(session, "Close").is_some()
    });
    let strip = place_strip(&session, placed).expect("the place stands in a strip");
    assert_ne!(strip_width(&session, strip), Some(1000), "it starts narrow");

    // The window's width menu resizes the window the menu is on.
    press_window_menu(&mut session, &shown);
    until(&mut session, "the width menu", |session| {
        on_screen(session, "Wide").is_some()
    });
    crate::common::shot(&mut session, "layout-window-menu");
    press(&mut session, "Wide");
    until(&mut session, "the window widened", |session| {
        strip_width(session, strip) == Some(1000)
    });

    // The window's pin presses the place the window is on.
    press_window_menu(&mut session, &shown);
    until(&mut session, "the window's menu", |session| {
        on_screen(session, "Pin window").is_some()
    });
    press(&mut session, "Pin window");
    until(&mut session, "the place pinned", |session| {
        crate::common::place(session, placed).is_some_and(|place| place.pinned)
    });

    // A second row on the shell: the window's move names it, by the row's own name.
    let second = add_strip(&session, "Elsewhere");
    until(&mut session, "the second row", |session| {
        crate::common::rows(session)
            .iter()
            .any(|row| crate::common::number(&row.key) == second)
    });
    press_window_menu(&mut session, &shown);
    until(&mut session, "the rows to move to", |session| {
        on_screen(session, "Move to Elsewhere").is_some()
    });
    crate::common::shot(&mut session, "layout-move-to-row-menu");
    press(&mut session, "Move to Elsewhere");
    until(&mut session, "the place moved", |session| {
        place_row(session, placed) == Some(second)
    });

    // Closing presses the place its window holds, never another.
    until(&mut session, "the window's controls", |session| {
        on_screen(session, "Close").is_some()
    });
    press(&mut session, "Close");
    until(&mut session, "the place closed", |session| {
        place_strip(session, placed).is_none()
    });
}

/// Two places in one strip: the strips preset shows a strip of several places as its tab strip
/// (shell.md §2), and every way to make one — a place moved into another strip from the window's
/// menu, a found resource opened into it — is a layout action the person, the REPL and an agent
/// call alike, attributed and undone as one step. Choosing a tab shows its place, and closing a tab
/// takes that place off the strip and nothing else.
#[test]
fn two_places_in_one_strip_are_its_tabs_on_the_shells_screen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });
    let first = notes.first().expect("a note").clone();
    let second = notes.get(1).expect("a second note").clone();

    // Each note starts a window of its own: one place, one strip.
    let one = place(&mut session, &first);
    let two = place(&mut session, &second);
    let strip_of_one = place_strip(&session, one).expect("the first place stands in a strip");
    let strip_of_two = place_strip(&session, two).expect("the second place stands in a strip");
    assert_ne!(
        strip_of_one, strip_of_two,
        "each place was made in a strip of its own"
    );

    // The person moves the first place into the second one's strip from the first window's menu:
    // the layout action's `strip` , which is what a drag onto another strip means. The window in
    // front is the one the person is working in, so its menu is the one that stands.
    let one_name = shown_as(&session, TITLES[0]);
    let two_name = shown_as(&session, TITLES[1]);
    until(&mut session, "the window's controls", |session| {
        window_menu(session, &one_name).is_some()
    });
    let menu = format!("Move into {two_name} as a tab");
    press_window_menu(&mut session, &one_name);
    until(&mut session, "the strips to move into", |session| {
        on_screen(session, &menu).is_some()
    });
    crate::common::shot(&mut session, "tabs-move-into-strip-menu");
    press(&mut session, &menu);
    until(&mut session, "both places in one strip", |session| {
        place_strip(session, one) == Some(strip_of_two)
            && place_strip(session, two) == Some(strip_of_two)
    });
    let strip = crate::common::strip(&session, strip_of_two).expect("the strip reads");
    let placed: Vec<u64> = crate::common::places(&session)
        .iter()
        .filter(|place| place.strip == strip.key)
        .map(|place| crate::common::number(&place.key))
        .collect();
    assert_eq!(placed.len(), 2, "the strip holds both places: {placed:?}");

    // The strip shows its tabs: both titles stand in its one bar, and the place moved in is the one
    // in front.
    until(&mut session, "both tab titles", |session| {
        on_screen(session, &one_name).is_some() && on_screen(session, &two_name).is_some()
    });
    crate::common::shot(&mut session, "tabs-two-in-one-strip");
    assert_eq!(
        strip.active,
        one.to_string(),
        "the place moved in stands in front"
    );

    // Choosing a tab shows its place: the second tab, and the strip's reading follows.
    press(&mut session, &two_name);
    until(&mut session, "the second tab in front", |session| {
        crate::common::strip(session, strip_of_two)
            .is_some_and(|strip| strip.active == two.to_string())
    });

    // And the first one again.
    press(&mut session, &one_name);
    until(&mut session, "the first tab in front", |session| {
        crate::common::strip(session, strip_of_two)
            .is_some_and(|strip| strip.active == one.to_string())
    });

    // Closing a tab takes that place off the strip, and the other stays.
    press(&mut session, "Close");
    until(&mut session, "the first place gone", |session| {
        place_strip(session, one).is_none()
    });
    assert_eq!(
        place_strip(&session, two),
        Some(strip_of_two),
        "the tab that stayed is the second place, in the strip it was in"
    );
    until(&mut session, "one title left in the strip", |session| {
        on_screen(session, &two_name).is_some() && on_screen(session, &one_name).is_none()
    });
}

/// A resource a text finds opens into the strip in front as its tab, through the layout action
/// the launcher's "Open as a tab" runs (`place-found` with the strip named): one step of the
/// person's, the same an agent or the REPL makes.
#[test]
fn a_found_resource_opens_as_a_tab_of_the_strip_in_front() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });
    let note = notes.first().expect("a note").clone();
    let placed = place(&mut session, &note);
    let strip = place_strip(&session, placed).expect("the place stands in a strip");
    let before = crate::common::places(&session).len();

    // The launcher's "Open as a tab" runs the layout action with the strip in front named.
    session
        .invoke(
            "shell:layout",
            "place-found",
            json!({
                "text": TITLES[1],
                "strip": strip.to_string(),
                "x": 80,
                "y": 60,
            })
            .as_object()
            .unwrap(),
        )
        .unwrap_or_else(|error| panic!("the found note opens as a tab: {error:?}"));
    until(&mut session, "the found note in the strip", |session| {
        crate::common::places(session).len() > before
            && crate::common::places(session)
                .iter()
                .any(|place| place.strip == strip.to_string() && place.key != placed.to_string())
    });
    let found = crate::common::places(&session)
        .into_iter()
        .find(|place| place.strip == strip.to_string() && place.key != placed.to_string())
        .expect("the found note joined the strip");
    assert_eq!(
        found.key,
        crate::common::strip(&session, strip)
            .expect("the strip reads")
            .active,
        "the found note stands in front, as a tab arrives"
    );
    let title = shown_as(&session, TITLES[1]);
    until(&mut session, "both titles in the strip", |session| {
        on_screen(session, &shown_as(session, TITLES[0])).is_some()
            && on_screen(session, &title).is_some()
    });
    crate::common::shot(&mut session, "tabs-found-opens-as-a-tab");
}

/// A place arriving on the shell is drawn over the frames between rather than switching in one
/// frame: the shell's windows are components that come in themselves (`motion::Placed` over
/// `WindowMotion::OPEN` ), so what the person sees is the window arriving. The frame-by-frame proof
/// that it reaches its place and then asks for no frames is the component's own
/// (`widget::window_frame`), where "no frames requested" is exact; here the shell screen shows the
/// window changing from one frame to the next as it comes in.
#[test]
fn a_place_arrives_over_the_frames_between() {
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });
    // A note arrives on the shell. The clock is held while it does, so the frame that first shows
    // it is the window at its motion's start however long the machine takes to get there: read
    // at the running clock, a loaded machine could see the window already landed.
    let note = notes.first().expect("a note").clone();
    let held = tilo_ui_base::motion::testing::frozen();
    // The person asks for it with the pointer (a press on the dock, a drop on the canvas): what a
    // hand asks for comes in, where a script's place lands at once (`motion::source`).
    tilo_ui_base::motion::note_source(tilo_ui_base::tokens::MotionSource::Pointer);
    place(&mut session, &note);
    let shown = shown_as(&session, NOTE_TITLE);
    let arriving = crate::common::wait_for(&mut session, "the note on the shell", |session| {
        on_screen(session, &shown)
            .is_some()
            .then(|| crate::common::shot(session, "motion-arriving"))
    });
    drop(held);
    // The frames right after it appears change: the window is on its way in.
    let mut changes = 0;
    let mut before = arriving;
    for _ in 0..3 {
        session
            .step(std::time::Duration::from_millis(16))
            .expect("a frame");
        let after = crate::common::shot(&mut session, "motion-arriving-next");
        changes += crate::common::changed(&before, &after);
        before = after;
    }
    assert!(
        changes > 0,
        "the window comes in over the frames between, so the screen changes as it arrives"
    );
    crate::common::shot(&mut session, "motion-place-arrived");
}

/// An app the shell opens stands on the framed canvas: the canvas draws a window group by the place
/// the layout holds for it, so a group the shell launched with no place of its own is a window
/// the person opened and never sees. The shell gives every group it holds a place, and the opened
/// app's window is on screen.
#[test]
fn an_app_the_shell_opens_stands_on_the_framed_canvas() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _note) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the bar's controls", |session| {
        on_screen(session, "Notifications").is_some()
    });
    show_preset(&mut session, "so.tilo.shell:frames");
    until(&mut session, "the canvas", |session| {
        on_screen(session, CANVAS).is_some()
    });

    // Nothing stands on the canvas yet: a fresh shell holds no window.
    assert!(
        crate::common::places(&session).is_empty(),
        "a fresh shell has nothing placed: {:?}",
        crate::common::places(&session)
    );

    // The person opens an app, as the dock or the launcher does.
    session
        .invoke(
            CHROME,
            "open-app",
            json!({"app": "so.tilo.notes"})
                .as_object()
                .expect("an object"),
        )
        .expect("the app opens on the shell");

    // Every window the shell holds stands on the canvas, and the app's window is on screen.
    until(&mut session, "the opened window on the canvas", |session| {
        !crate::common::places(session).is_empty()
    });
    let drawn = session.handle().read(|tree| {
        tree.active_workspace().is_some_and(|workspace| {
            workspace
                .strips
                .iter()
                .flat_map(|strip| &strip.window_groups)
                .all(|group| workspace.layout.place_of(group.id).is_some())
        })
    });
    assert!(
        drawn,
        "every window the shell holds stands on the canvas: {:?}",
        crate::common::places(&session)
    );
    // And the shell lays the window's frame on the display, not off it: the place's name is what a
    // window's frame is called, and the canvas draws it where its point is.
    let name = crate::common::places(&session)
        .first()
        .map(|place| place.name.clone())
        .expect("the opened window's place");
    until(&mut session, &format!("{name} on the canvas"), |session| {
        on_screen(session, &name).is_some()
    });
    crate::common::shot(&mut session, "frames-opened-app");
}

/// The canvas is one of the styles Settings offers, beside the strips: a person opens the shell's
/// settings from the bar's style menu, presses Frames there, and their shell is the canvas live —
/// the window they had stands where the layout holds it — then a press on Strips there brings the
/// strips back with every window kept. A style is one published action (`show_style` on the
/// person's viewing), so the press and an agent's call switch the same way.
#[test]
fn the_styles_settings_offer_the_canvas_and_a_press_there_shows_it_live() {
    let _settled = tilo_ui_base::motion::testing::settled();
    crate::common::app_store();
    // This computer's daemon: the styles a shell offers are the style packages its daemon lists,
    // so the session starts as its shell.
    let device = crate::common::device_daemon(crate::common::device_home(), None);
    let state = tempfile::tempdir().expect("a state directory");
    let (notebook, _notes) = notebook();
    let mut session = device.session_with(Options {
        state: Some(state.path().to_path_buf()),
        collab: false,
        services: vec![Box::new(notebook)],
        ..Options::default()
    });
    until(&mut session, "the bar's controls", |session| {
        on_screen(session, "Notifications").is_some()
    });
    // A window open in the strips, as the person opening an app makes one.
    session
        .invoke(
            CHROME,
            "open-app",
            json!({"app": "so.tilo.notes"})
                .as_object()
                .expect("an object"),
        )
        .expect("the app opens on the shell");
    let name = crate::common::wait_for(&mut session, "the opened window's place", |session| {
        let places = crate::common::places(session);
        let first = places.first()?;
        on_screen(session, &first.name)
            .is_some()
            .then(|| first.name.clone())
    });
    let kept: Vec<String> = crate::common::places(&session)
        .iter()
        .map(|place| place.key.clone())
        .collect();

    // The bar's switch menu, and the settings it opens: the styles stand at the top of the panel,
    // beside the chosen style's own settings, so Settings offers the canvas like every other style.
    press(&mut session, "Showing Strips");
    press(&mut session, "Settings for Strips");
    until(&mut session, "the settings' style switch", |session| {
        session.shell_control("Strips").is_some() && session.shell_control("Frames").is_some()
    });

    // A press on Frames in Settings shows the canvas, live.
    press(&mut session, "Frames");
    until(&mut session, "the canvas", |session| {
        on_screen(session, CANVAS).is_some()
    });
    // The window kept its place: the layout holds a canvas place for its strip, and its frame
    // stands on the canvas.
    let placed = session.handle().read(|tree| {
        tree.active_workspace().is_some_and(|workspace| {
            workspace.strips.iter().all(|strip| {
                strip
                    .window_groups
                    .iter()
                    .all(|group| workspace.layout.place_of(group.id).is_some())
            })
        })
    });
    assert!(
        placed,
        "the windows the strips held stand on the canvas: {:?}",
        crate::common::places(&session)
    );
    let canvas = on_screen(&session, CANVAS).expect("the canvas on screen");
    let frame = crate::common::wait_for(&mut session, "the window on the canvas", |session| {
        on_screen(session, &name)
    });
    assert!(
        frame.0 >= canvas.0
            && frame.1 >= canvas.1
            && frame.0 + frame.2 <= canvas.0 + canvas.2
            && frame.1 + frame.3 <= canvas.1 + canvas.3,
        "the window stands on the canvas: {frame:?} in {canvas:?}"
    );
    let after: Vec<String> = crate::common::places(&session)
        .iter()
        .map(|place| place.key.clone())
        .collect();
    assert_eq!(after, kept, "the canvas kept the windows the strips held");
    crate::common::shot(&mut session, "styles-settings-canvas");

    // Settings offers the way back: a press on Strips brings the strips, and the window with them.
    press(&mut session, "Strips");
    until(&mut session, "the strips again", |session| {
        on_screen(session, CANVAS).is_none()
    });
    let back: Vec<String> = crate::common::places(&session)
        .iter()
        .map(|place| place.key.clone())
        .collect();
    assert_eq!(back, kept, "the strips kept the windows the canvas held");
    assert!(
        on_screen(&session, &name).is_some(),
        "the window stands in the strips again"
    );
}

/// The shell draws the workspace in front and no other. A shell holds every workspace the person is
/// in — the one it starts from, and one joined through an entry (the dev shell joins the community's
/// Lounge), or one made here — and it shows one. Before this, the strips drew each workspace's rows
/// one under the other, so a shell of two cut every window's room in half: the joined workspace's
/// window stood in the lower half, and the empty workspace above it took the upper half for an
/// empty state. The workspace in front is the one the bar's workspace menu says is current, and its
/// window has the room between the bar and the dock.
///
/// The same shell — a window on one workspace and a second, empty workspace in front — is the one
/// the development shell's shot showed with a bare strip name over each window's band. The shell
/// carries no strip label of its own: the strip a person is in is what the bar's strip pill names,
/// and a label over each window's band was bare text a person could not act on, flush against the
/// shell's edge. Every `Strip 1` the shell says of a strip is the bar's pill now; nothing says it
/// over the windows. It is read here, on that shell, before the person goes back.
#[test]
fn the_shell_draws_the_workspace_in_front_and_no_other_and_carries_no_strip_label() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });

    // The window the person works in, on the workspace they started on.
    let note = notes.first().expect("a note").clone();
    place(&mut session, &note);
    let shown = shown_as(&session, NOTE_TITLE);
    until(&mut session, "the placed note's window", |session| {
        on_screen(session, &shown).is_some()
    });

    // A second workspace, as joining one through an entry leaves it: the shell holds two, and the one
    // made stands in front, holding nothing.
    session
        .invoke(CHROME, "new-workspace", &Map::new())
        .unwrap_or_else(|error| panic!("a workspace is made: {error:?}"));
    until(&mut session, "the workspace made", |session| {
        session.handle().read(|tree| tree.workspaces.len()) == 2
    });
    let made = active_workspace(&session);
    until(&mut session, "the empty shell", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    // The empty workspace has the shell's whole room: its empty state is the shell's height, not the
    // half of it a second workspace's rows would leave it. The workspace behind holds the note, and
    // none of it stands on this session.
    // The empty workspace in front draws its own start surface, and the one behind stands
    // nowhere on this shell: the whole room is the front workspace's.
    assert!(
        on_screen(&session, "Open an app").is_some(),
        "the empty workspace's start cards stand in front"
    );
    assert!(
        on_screen(&session, &shown).is_none(),
        "the workspace behind stands nowhere on this shell: {shown:?} at {:?}",
        on_screen(&session, &shown)
    );

    // Every saying of the strip's name, once the shell has drawn: the bar's pill, and nothing over a
    // window's band.
    // A strip nobody named is called by where it stands, as the strip switcher calls it.
    let mains: Vec<(f64, f64, f64, f64)> = session.shell_text_bounds_all("Strip 1");
    assert!(
        !mains.is_empty(),
        "the bar names the strip: {:?}",
        session.accessible_labels()
    );
    for rect in &mains {
        assert!(
            rect.1 < 40.0,
            "every name the shell says stands in the bar, none over a window's band: {rect:?} \
             (all: {mains:?})"
        );
    }

    // Back to the workspace that holds the note: its window has the shell's room again, and no
    // empty state of the other workspace stands under it.
    session
        .invoke(
            CHROME,
            "switch-workspace",
            json!({"delta": -1}).as_object().unwrap(),
        )
        .unwrap_or_else(|error| panic!("the workspaces step back one: {error:?}"));
    until(&mut session, "the first workspace again", |session| {
        active_workspace(session) != made
    });
    until(&mut session, "the note's window again", |session| {
        on_screen(session, &shown).is_some()
    });
    let window =
        window_within(&session, &shown, WIDTH, HEIGHT).expect("the window is on the display");
    assert!(
        window.3 > f64::from(HEIGHT) / 2.0,
        "the window in front has the shell's room, not half of it: {window:?}"
    );
    assert!(
        on_screen(&session, NO_WINDOW).is_none(),
        "the other workspace's empty state stands nowhere on this shell: {:?}",
        on_screen(&session, NO_WINDOW)
    );
    crate::common::shot(&mut session, "workspace-in-front");
}

/// A window beside a place on the canvas is the window the person's own press reaches: a client's
/// window (a Rust app's, which draws its own surface rather than a tilolang view) stands on the
/// Frames canvas next to a tilolang place, a press inside it focuses it, and the keys typed next
/// reach it. The client hears what the window hears, so the press and the keys are what a real
/// app's window would get.
///
/// The place's frame draws a toolbar whose menu is closed: its menu node stands in the shell's
/// tree, hidden. Counting a hidden menu as an open one stood the shell's part over every window
/// for as long as such a frame was drawn — the part took each press anywhere on its display, and
/// each key — so nothing reached the window beside it.
#[test]
fn a_window_beside_a_place_on_the_canvas_takes_the_press_and_the_keys() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the strips", |session| {
        on_screen(session, "Showing Strips").is_some()
    });
    show_preset(&mut session, "so.tilo.shell:frames");
    until(&mut session, "the canvas", |session| {
        on_screen(session, CANVAS).is_some()
    });

    // A tilolang place stands on the canvas first, as the person's work beside the window does. It
    // is drawn as content, so it goes by its own title.
    let note = notes.first().expect("a note").clone();
    place(&mut session, &note);
    until(&mut session, "the placed note", |session| {
        on_screen(session, NOTE_TITLE).is_some()
    });
    // A frame whose menu is shut is no surface over the windows: nothing of the shell's takes the
    // keyboard, so what the person types is the window in front's.
    assert!(
        !session.compositor().surface_takes_keys(),
        "the shell takes no key while its own menu is shut: {:?}",
        session.compositor().windows()
    );

    // A window of an app this session does not run as a view opens on the shell: a client of its
    // own, as a Rust app's window is.
    let mut client = crate::common::window::Client::connect(session.compositor());
    client.pump(&mut session, |_, seen| {
        seen.wm_base.is_some() && seen.shm.is_some() && seen.seat.is_some()
    });
    client.pump(&mut session, |_, seen| seen.keyboard.is_some());
    client.map_plain(&mut session, "so.tilo.chat", (560, 520));
    let (id, (x, y, w, h)) =
        crate::common::window::window_of(session.compositor(), "so.tilo.chat").expect("mapped");
    assert!(x >= 0 && y >= 0, "the window stands on the screen: {x},{y}");

    // A press lands inside it, as a person's does: the pointer there, then the button down and up.
    let (px, py) = (
        f64::from(x) + f64::from(w) / 2.0,
        f64::from(y) + f64::from(h) / 3.0,
    );
    crate::common::window::click(&mut session, px, py);
    for _ in 0..4 {
        client.exchange();
        session.step(std::time::Duration::from_millis(1)).unwrap();
    }
    assert!(
        client
            .seen
            .buttons
            .contains(&crate::common::window::BTN_LEFT),
        "the press reaches the window: {:?} (the pointer came onto it {} times)",
        client.seen.buttons,
        client.seen.pointer_on_window
    );
    // The window the person pressed is the window in front, as the shell keeps the focus.
    let shell_focused = session.desktop().with_policy(|policy| policy.focused());
    let compositor_focused = session
        .compositor()
        .focused_window()
        .map(|window| window.id);
    assert_eq!(
        shell_focused,
        Some(id),
        "the press focuses the window it landed on: the shell says {shell_focused:?}, the \
         compositor {compositor_focused:?}"
    );
    assert_eq!(
        compositor_focused,
        Some(id),
        "the window in front is the pressed one"
    );

    // The keys the person types next reach it.
    client.tap(&mut session, KEY_A);
    client.pump(&mut session, |_, seen| seen.keys.contains(&(KEY_A, true)));
    assert!(
        client.seen.pressed(KEY_A) > 0,
        "the typed key reaches the window: {:?}",
        client.seen.keys
    );
}

/// The shell's own words are its package's, in the person's language: a German session reads
/// the start surface and the bar's controls in German, and the launcher keeps its name now that
/// no record holds it.
#[test]
fn a_german_shell_reads_its_own_words_in_german() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // Chosen on a device whose session is not running yet, as the CLI chooses it there: the
    // session that follows reads it in the person's language.
    settings_store::register_outside();
    settings_store::outside::set_on_this_device(
        "settings/appearance",
        &settings_store::workspace::verb("language"),
        &json!("de-DE"),
    )
    .expect("the person's language is saved");
    assert_eq!(
        tilo_ui_base::i18n::preferred_language().as_deref(),
        Some("de-DE"),
        "the person's language is the one every window reads"
    );
    let (mut session, _notes) = session_at(WIDTH, HEIGHT);
    until(&mut session, "the shell's words in German", |session| {
        session.shell_says("Etwas anfangen")
    });
    // The start surface an empty shell draws and the bar's own controls: the shell package's
    // words.
    for german in ["Etwas anfangen", "Benachrichtigungen"] {
        assert!(
            session.shell_says(german),
            "a German shell says `{german}`: {:?}",
            session.accessible_labels()
        );
    }
    for english in ["Start something", "Notifications"] {
        assert!(
            !session.shell_says(english),
            "a German shell says no `{english}`: {:?}",
            session.accessible_labels()
        );
    }
    // The launcher keeps the name its package gives it, which the record no longer holds.
    assert!(
        session.shell_says("Launcher"),
        "the dock names the launcher: {:?}",
        session.accessible_labels()
    );
    settings_store::outside::set_on_this_device(
        "settings/appearance",
        &settings_store::workspace::verb("language"),
        &Value::Null,
    )
    .expect("the language is the system's again");
    tilo_ui_base::i18n::I18nManager::set_locale("en-US");
}

/// The person chooses another language while the shell runs: the same words the shell shows read
/// in the language they chose on the next frames, with no session restarted and no window made
/// again.
#[test]
fn choosing_another_language_relabels_the_shell_where_it_stands() {
    let _settled = tilo_ui_base::motion::testing::settled();
    settings_store::register_outside();
    settings_store::outside::set_on_this_device(
        "settings/appearance",
        &settings_store::workspace::verb("language"),
        &json!("de-DE"),
    )
    .expect("the person's language is saved");
    // The person's settings service beside the shell: what their choice of language writes
    // through, as the session runs it in the desktop.
    let (notebook, _notes) = notebook();
    let services: Vec<Box<dyn tilo_service::Service>> = vec![
        Box::new(settings_sections::service::SettingsService::new()),
        Box::new(notebook),
    ];
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        Options {
            person: PERSON.to_owned(),
            collab: false,
            services,
            ..Options::default()
        },
    );
    until(&mut session, "the shell's words in German", |session| {
        session.shell_says("Etwas anfangen")
    });
    // The German shell as a person sees it, in both themes (written where `TL_SHELL_SHOTS` says).
    // The session starts in the dark look, so that frame is the theme's own rather than one the
    // person switched to.
    crate::common::shot(&mut session, "shell-german-dark");
    let mut light = Map::new();
    light.insert("value".to_owned(), json!("light"));
    session
        .invoke("settings/appearance", "set-mode", &light)
        .expect("the person chooses the light theme");
    until(&mut session, "the light theme", |session| {
        session
            .read("settings/appearance")
            .is_some_and(|appearance| appearance.get("mode") == Some(&json!("light")))
    });
    for _ in 0..30 {
        session.step(Duration::from_millis(1)).expect("a turn");
    }
    crate::common::shot(&mut session, "shell-german-light");
    // The launcher open over the shell: the German words a person reads there, longer than the
    // bar's.
    session
        .invoke(SHELL_RESOURCE, "search", &Map::new())
        .expect("the launcher opens");
    until(&mut session, "the launcher", |session| {
        here(session) == "launcher"
    });
    for _ in 0..30 {
        session.step(Duration::from_millis(1)).expect("a turn");
    }
    crate::common::shot(&mut session, "shell-german-launcher");
    session
        .invoke(
            "desktop:overlays",
            "close-surface",
            &Map::from_iter([("part".to_owned(), Value::String("launcher".to_owned()))]),
        )
        .expect("the launcher closes");
    until(&mut session, "the shell at rest", |session| {
        here(session) == "none"
    });

    let mut chosen = Map::new();
    chosen.insert("value".to_owned(), json!("en-US"));
    session
        .invoke("settings/appearance", "set-language", &chosen)
        .expect("the person chooses English");
    until(&mut session, "the shell's words in English", |session| {
        session.shell_says("Start something")
    });
    assert!(
        !session.shell_says("Etwas anfangen"),
        "the shell says no German now: {:?}",
        session.accessible_labels()
    );
    settings_store::outside::set_on_this_device(
        "settings/appearance",
        &settings_store::workspace::verb("language"),
        &Value::Null,
    )
    .expect("the language is the system's again");
    tilo_ui_base::i18n::I18nManager::set_locale("en-US");
}

/// The left Super key and the period, as the keyboard sends them: the emoji picker's chord.
const KEY_LEFT_META: u32 = 125;
const KEY_DOT: u32 = 52;

/// Press (`pressed`) the key `keycode` and let the session take a turn, as the person's keyboard
/// does.
fn press_key(session: &mut Session, keycode: u32, pressed: bool) {
    session
        .compositor()
        .input(InputEvent::Key { keycode, pressed })
        .expect("the key");
    session.step(Duration::from_millis(16)).expect("a turn");
}

/// The emoji chord shows the toolkit's one picker over the windows, with its search and groups, and
/// a pick made there closes it: the shell's own view of the card, driven by the chord a person
/// presses and the action the pick runs.
#[test]
fn the_emoji_chord_shows_the_picker_and_a_pick_closes_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    assert_eq!(here(&session), "none", "the shell is at rest");

    // Super and the period, as the table binds the picker.
    press_key(&mut session, KEY_LEFT_META, true);
    press_key(&mut session, KEY_DOT, true);
    press_key(&mut session, KEY_DOT, false);
    press_key(&mut session, KEY_LEFT_META, false);

    until(&mut session, "the emoji picker", |session| {
        here(session) == "emoji" && session.shell_says("Search emoji")
    });

    // The pick the person makes is written through the picker's published action, which closes
    // the card as the picker's own button does.
    session
        .invoke(
            "desktop:overlays",
            "pick-emoji",
            json!({ "text": "🙂" }).as_object().expect("an object"),
        )
        .expect("the pick is taken");
    until(&mut session, "the picker closed", |session| {
        here(session) == "none" && !session.shell_says("Search emoji")
    });
}

/// Holding Super shows the keys it reaches over the windows, and letting go takes them away: the
/// session says the groups and the shell draws them, taking no key or pointer.
#[test]
fn holding_super_shows_the_keys_on_the_shells_screen() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    // What the shell says before the hold: a key's words the bar already holds ("Strips" in
    // "Showing Strips") would read as the card long after it left.
    let before = session.accessible_labels();

    press_key(&mut session, KEY_LEFT_META, true);
    until(&mut session, "the keys a held Super reaches", |session| {
        session.super_peek().is_up()
    });
    let label = session
        .super_peek()
        .groups()
        .expect("the keys while up")
        .into_iter()
        .flat_map(|(_, hints)| hints)
        .map(|hint| hint.label)
        .find(|label| !label.is_empty() && !before.iter().any(|said| said.contains(label)))
        .expect("a key says what it does, in words the shell said nowhere before the hold");
    until(&mut session, "the key card", |session| {
        session.shell_says(&label)
    });

    press_key(&mut session, KEY_LEFT_META, false);
    until(&mut session, "the card gone", |session| {
        !session.super_peek().is_up() && !session.shell_says(&label)
    });
}

/// The About sheet opens from the chrome's `about` verb over the person's work and closes from the
/// same verb, as the person's menu asks it.
#[test]
fn the_about_sheet_opens_from_the_chromes_verb() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });

    session
        .invoke(CHROME, "about", &Map::new())
        .expect("the About sheet opens");
    until(&mut session, "the About sheet", |session| {
        here(session) == "about" && session.shell_says("About this computer")
    });

    session
        .invoke(
            CHROME,
            "about",
            json!({ "open": false }).as_object().expect("an object"),
        )
        .expect("the About sheet closes");
    until(&mut session, "the sheet gone", |session| {
        here(session) == "none" && !session.shell_says("About this computer")
    });
}

/// A window whose tab runs on another device says which app it is, the device it runs on, and that
/// it opens there, in the place the workspace lists it in.
#[test]
fn a_window_on_another_device_says_where_it_runs_in_its_place() {
    use tilo_desktop_model::{
        Layout, Strip, StripId, Tab, TileContent, WindowGroup, WindowWidth, Workspace, WorkspaceId,
    };
    let _settled = tilo_ui_base::motion::testing::settled();
    let tab = Tab {
        id: 40,
        title: "Launch checklist".into(),
        tile: TileContent::HostedWindow {
            app_id: "so.tilo.notes".into(),
            label: "Launch checklist".into(),
            host: "ab".repeat(32),
            host_label: "Mia's laptop".into(),
        },
        app_title: None,
        view: String::new(),
        pinned: false,
    };
    let group = WindowGroup {
        id: 41,
        active_tab: tab.id,
        tabs: vec![tab],
        width: WindowWidth::Normal,
        maximized: false,
        focus_history: Vec::new(),
    };
    let mut workspace = Workspace::new(WorkspaceId::from_u128(1), "Studio");
    workspace.strips = vec![Strip {
        id: StripId(42),
        name: "Main".into(),
        window_groups: vec![group],
    }];
    let layout = Layout {
        active: workspace.id(),
        workspaces: vec![workspace],
        ..Layout::default()
    };

    let (mut session, _) = session();
    session.handle().replace_tree(layout);
    until(&mut session, "the window elsewhere", |session| {
        session.shell_says("Notes on Mia's laptop")
    });
    assert!(
        session.shell_says("This window runs on that device. Open it there to see it."),
        "the place says why nothing of it stands here: {:?}",
        session.accessible_labels()
    );
}

/// The workspace menu's history opens the system's history view on the workspace in front, as the
/// chrome's `activity` action does: the Activity app's window stands on the shell.
#[test]
fn the_workspace_history_opens_the_systems_history_view() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    let workspace = session.handle().read(|tree| {
        tree.active_workspace()
            .map(|workspace| workspace.id().to_string())
            .expect("a workspace in front")
    });
    session
        .invoke(
            CHROME,
            "activity",
            json!({ "workspace": workspace, "view": "explore" })
                .as_object()
                .expect("an object"),
        )
        .expect("the history opens");
    until(&mut session, "the history's window", |session| {
        crate::common::places(session)
            .iter()
            .any(|place| place.shows == "so.tilo.activity")
    });
}

/// The card under the pointer is chosen on sight, and a press on it goes to that window.
#[test]
fn a_card_under_the_pointer_is_chosen_on_sight_and_a_press_goes_there() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    session
        .step(Duration::from_millis(300))
        .expect("the shell settles");
    switcher::hold_alt_tab(&mut session);
    assert_eq!(
        switcher::cards(&switcher::panel(&session).expect("the panel is up")),
        ["Notes", "Mail", "Budget"]
    );
    switcher::move_to_card(&mut session, 2);
    until(
        &mut session,
        "the card under the pointer is chosen on sight",
        |session| switcher::front(session) == "Budget",
    );
    // The card the walk reached may stand elsewhere: the pointer goes to where it stands now before
    // the press, as the person's would.
    switcher::move_to_card(&mut session, 2);
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: crate::common::BTN_LEFT,
            pressed: true,
        })
        .expect("the press reaches the session");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: crate::common::BTN_LEFT,
            pressed: false,
        })
        .expect("the pointer lets go");
    until(
        &mut session,
        "a press on a card goes to that window",
        |session| switcher::panel(session).is_none() && switcher::front(session) == "Budget",
    );
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
}

/// A press off the panel is no press on the window behind it: the walk ends where it stood.
#[test]
fn a_press_off_the_panel_ends_the_walk_where_it_stood() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    session
        .step(Duration::from_millis(300))
        .expect("the shell settles");
    switcher::hold_alt_tab(&mut session);
    switcher::move_to_card(&mut session, 1);
    until(&mut session, "the walk reached another window", |session| {
        switcher::front(session) == "Mail"
    });
    session
        .compositor()
        .input(InputEvent::PointerMotion { x: 5.0, y: 400.0 })
        .expect("the pointer moves off the panel");
    session
        .compositor()
        .input(InputEvent::PointerButton {
            button: crate::common::BTN_LEFT,
            pressed: true,
        })
        .expect("the press reaches the session");
    until(
        &mut session,
        "a press off the panel takes it down",
        |session| switcher::panel(session).is_none(),
    );
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    assert_eq!(
        switcher::front(&session),
        "Notes",
        "a press outside the panel switches nothing"
    );
}

/// The power menu stands over the person's work from the session's published verb: every row the
/// session offers is drawn in the shell's own words, Escape puts it away, and a row acts as the
/// session's action does.
#[test]
fn the_power_menu_stands_over_the_windows_from_the_sessions_verb() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, _) = session();
    until(&mut session, "the strips", |session| {
        on_screen(session, NO_WINDOW).is_some()
    });
    assert_ne!(here(&session), "power", "the menu is down to begin with");

    session
        .invoke(tilo_session::SESSION_RESOURCE, "power-menu", &Map::new())
        .expect("the power menu opens");
    until(&mut session, "the power menu", |session| {
        here(session) == "power" && on_screen(session, "Log out").is_some()
    });
    // A session whose password cannot be checked offers no locking; every other row stands.
    for row in ["Log out", "Switch user", "Sleep", "Restart", "Shut down"] {
        assert!(
            on_screen(&session, row).is_some(),
            "{row} stands on the menu: {:?}",
            session.accessible_labels()
        );
    }

    // Escape is the menu's: the surface it stands in goes down, as from its own close verb.
    press_key(&mut session, KEY_ESCAPE, true);
    press_key(&mut session, KEY_ESCAPE, false);
    until(&mut session, "the menu gone", |session| {
        here(session) == "none" && on_screen(session, "Log out").is_none()
    });

    // A row acts as the session's action does, and the menu goes down with it.
    session
        .invoke(tilo_session::SESSION_RESOURCE, "power-menu", &Map::new())
        .expect("the power menu opens again");
    until(&mut session, "the power menu again", |session| {
        here(session) == "power" && on_screen(session, "Sleep").is_some()
    });
    press(&mut session, "Sleep");
    until(
        &mut session,
        "the menu down after its row acted",
        |session| here(session) == "none",
    );
}

// Alt+Tab on the tilolang shell, driven by the compositor's own keys: holding Alt over a Tab
// walks the windows of the workspace in front, in the order Alt+Tab walks them, and the walk
// crosses the strips of that workspace and no other. The shell draws the walk once it outlasts a
// flick, as a panel of the windows it crosses in its order: the window the walk reached is the
// lifted card, ringed in the person's accent, with the keys the walk answers to under them.
//
// Shift walks the other way, the key above Tab narrows the walk to the app in front's windows,
// Home and End choose by place, Escape leaves the person where they were, letting Alt go goes to
// the window the walk reached, and a press on a card goes to that window.
//
// A flick shorter than the panel's reveal delay switches windows and flashes nothing: the walk
// is the session's from the press of the chord to the release of Alt.

tilo_test_env::scenario! {
    fn the_switcher_walks_the_workspaces_windows;

    phase letting_alt_go_goes_to_the_window_the_walk_reached;
    // Letting Alt go goes to the window the walk reached, and the panel comes down.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = switcher::session();
        switcher::hold_alt_tab(&mut session);
        assert_eq!(switcher::panel(&session).expect("the panel is up").selected, 1);

        let released = Instant::now();
        switcher::key(&mut session, switcher::KEY_TAB, false);
        switcher::key(&mut session, switcher::KEY_LEFTALT, false);
        until(
            &mut session,
            "Alt let go brings the walk's window front",
            |session| switcher::front(session) == "Mail",
        );
        let settled = released.elapsed();
        assert!(
            switcher::panel(&session).is_none(),
            "the panel is down once Alt is let go"
        );
        assert_eq!(
            crate::common::shell_here(&session),
            "none",
            "the shell is at rest again"
        );
        shot(&mut session, "switcher-after");
        eprintln!("letting Alt go went to Mail {settled:?} later");
    }

    phase a_flick_shows_no_panel_and_switches_windows;
    // A flick shorter than the reveal delay switches windows and flashes nothing.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = switcher::session();
        session
            .step(Duration::from_millis(300))
            .expect("the shell settles");
        let plain = shot(&mut session, "switcher-flick-before");
        switcher::key(&mut session, switcher::KEY_LEFTALT, true);
        switcher::key(&mut session, switcher::KEY_TAB, true);
        assert!(
            switcher::panel(&session).is_none(),
            "a flick shorter than the reveal delay shows no panel"
        );
        let mid_flick = shot(&mut session, "switcher-flick-mid");
        // The shell is the shell: the walk of a flick crosses the windows with no panel over them.
        let moved = changed(&plain, &mid_flick);
        assert!(
            moved < plain.rgba.len() / 4 / 100,
            "a flick draws no panel over the shell: {moved} pixels differ"
        );
        switcher::key(&mut session, switcher::KEY_LEFTALT, false);
        until(
            &mut session,
            "the flick went to the window before the one in front",
            |session| switcher::front(session) == "Mail",
        );
        shot(&mut session, "switcher-flick-after");
        // The window just left stands after the one in front, where a held walk opens.
        let waited = switcher::hold_alt_tab(&mut session);
        assert_eq!(
            switcher::cards(&switcher::panel(&session).expect("the panel is up")),
            ["Mail", "Notes", "Budget"]
        );
        eprintln!("the panel showed {waited:?} after Alt+Tab was pressed");
    }

    phase one_window_opens_no_walk;
    // Alt+Tab with one window open does nothing: there is nowhere to walk, and no panel stands over
    // the shell.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = switcher::session();
        let handle = session.handle().clone();
        let mut tree = handle.read(Clone::clone);
        tree.workspaces = vec![
            tree.active_workspace()
                .expect("a workspace is in front")
                .clone(),
        ];
        let workspace = &mut tree.workspaces[0];
        workspace.strips = vec![Strip {
            id: StripId(2),
            name: "Main".into(),
            window_groups: vec![switcher::group(10, window(20, "Notes", "so.tilo.notes"))],
        }];
        handle.replace_tree(tree);
        session.step(switcher::REFRESH).expect("a turn of the session");
        assert_eq!(crate::common::windows(&session).len(), 1);

        switcher::key(&mut session, switcher::KEY_LEFTALT, true);
        switcher::key(&mut session, switcher::KEY_TAB, true);
        session
            .step(Duration::from_millis(200))
            .expect("a turn of the session");
        assert!(switcher::panel(&session).is_none(), "one window is nowhere to walk");
        assert_eq!(crate::common::shell_here(&session), "none");
        switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    }

    phase holding_alt_tab_shows_the_workspaces_windows_across_its_strips;
    // Holding Alt+Tab shows the panel over the windows of the workspace in front, in the walk's order,
    // across its strips and no other workspace's windows; Shift walks the other way and Escape leaves
    // the person where they were.
    {
        let _settled = tilo_ui_base::motion::testing::settled();
        let mut session = switcher::session();
        switcher::settle(&mut session);
        let plain = shot(&mut session, "switcher-shell");

        let waited = switcher::hold_alt_tab(&mut session);
        let view = switcher::panel(&session).expect("the panel is up while Alt is held");
        assert_eq!(
            switcher::cards(&view),
            ["Notes", "Mail", "Budget"],
            "the walk crosses the workspace in front, its strips in order, from the window in front"
        );
        assert_eq!(
            view.selected, 1,
            "Alt+Tab opens on the window before the one in front"
        );
        assert!(!view.app_scope);
        assert_eq!(
            switcher::front(&session),
            "Mail",
            "the shell lifts the window the walk reached, as the shell's reading always has"
        );
        switcher::until_drawn(&mut session);
        switcher::settle(&mut session);
        let held = shot(&mut session, "switcher-held");
        assert!(
            changed(&plain, &held) > plain.rgba.len() / 4 / 100,
            "the panel shows over the shell: {} pixels differ",
            changed(&plain, &held)
        );

        // Releasing Tab is no answer: the walk stays up.
        switcher::key(&mut session, switcher::KEY_TAB, false);
        assert!(
            switcher::panel(&session).is_some(),
            "Tab released with Alt down leaves the panel up"
        );

        // Shift walks the other way.
        switcher::key(&mut session, switcher::KEY_LEFTSHIFT, true);
        switcher::key(&mut session, switcher::KEY_TAB, true);
        assert_eq!(
            switcher::panel(&session).expect("the panel is up").selected,
            0,
            "Shift+Tab walks back from the window before the one in front, to it"
        );
        switcher::key(&mut session, switcher::KEY_TAB, false);
        switcher::key(&mut session, switcher::KEY_LEFTSHIFT, false);

        // Escape takes it down and leaves the person where they were.
        switcher::key(&mut session, KEY_ESCAPE, true);
        switcher::key(&mut session, KEY_ESCAPE, false);
        until(&mut session, "Escape takes the panel down", |session| {
            switcher::panel(session).is_none()
        });
        switcher::key(&mut session, switcher::KEY_LEFTALT, false);
        assert_eq!(switcher::front(&session), "Notes", "Escape switched nothing");

        eprintln!("the panel showed {waited:?} after Alt+Tab was pressed");
    }
}

/// The key above Tab walks only the windows of the app in front, across strips; Home and End choose
/// the first and last of them by place, and Enter goes to the chosen one.
#[test]
fn alt_grave_walks_only_the_front_apps_windows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    switcher::key(&mut session, switcher::KEY_LEFTALT, true);
    switcher::key(&mut session, switcher::KEY_GRAVE, true);
    until(&mut session, "the app's panel shows", |session| {
        switcher::panel(session).is_some()
    });
    let view = switcher::panel(&session).expect("the panel is up");
    assert_eq!(
        switcher::cards(&view),
        ["Notes", "Budget"],
        "Alt+` crosses the front app's windows, across the strips it holds them on"
    );
    assert!(view.app_scope, "the panel says which walk it shows");
    assert_eq!(view.selected, 1);
    switcher::until_drawn(&mut session);
    switcher::settle(&mut session);
    let app = shot(&mut session, "switcher-app-scope");

    // Home chooses the window in front, End the last of them.
    switcher::key(&mut session, switcher::KEY_HOME, true);
    switcher::key(&mut session, switcher::KEY_HOME, false);
    assert_eq!(
        switcher::panel(&session).expect("up").selected,
        0,
        "Home chooses the first"
    );
    switcher::until_drawn(&mut session);
    switcher::settle(&mut session);
    let chosen = shot(&mut session, "switcher-app-scope-first");
    let moved = changed(&app, &chosen);
    assert!(moved > 0, "moving the walk draws another card");
    eprintln!("the walk moving drew {moved} pixels");
    switcher::key(&mut session, switcher::KEY_END, true);
    switcher::key(&mut session, switcher::KEY_END, false);
    assert_eq!(
        switcher::panel(&session).expect("up").selected,
        1,
        "End chooses the last"
    );

    switcher::key(&mut session, switcher::KEY_ENTER, true);
    switcher::key(&mut session, switcher::KEY_ENTER, false);
    until(
        &mut session,
        "Enter goes to the last of the app's windows",
        |session| switcher::front(session) == "Budget",
    );
    assert!(switcher::panel(&session).is_none());
}

/// A workspace holding more windows than the display holds cards shows the page the walk has
/// reached, so the card the walk stands on is always on screen.
#[test]
fn a_workspace_too_full_for_cards_shows_the_page_the_walk_reached() {
    const SMALL: (i32, i32) = (640, 400);
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session_on(SMALL.0, SMALL.1);
    let handle = session.handle().clone();
    let mut tree = handle.read(Clone::clone);
    let mut workspace = tree.workspaces[0].clone();
    workspace.strips = vec![Strip {
        id: StripId(5),
        name: "Many".into(),
        window_groups: (0..14)
            .map(|at| {
                let id = 100 + at;
                switcher::group(
                    id,
                    window(id + 100, &format!("Window {at}"), "so.tilo.notes"),
                )
            })
            .collect(),
    }];
    // This workspace alone: the walk never crosses another's windows, so another workspace here
    // would only be a window the page could not show.
    tree.workspaces = vec![workspace];
    tree.active_strip
        .insert(WorkspaceId::from_u128(1), StripId(5));
    tree.active_group.insert(StripId(5), 100);
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert_eq!(crate::common::windows(&session).len(), 14);

    switcher::hold_alt_tab(&mut session);
    let page = switcher::drawn_cards(&mut session);
    assert!(
        page.len() < 14,
        "a page holds fewer cards than the workspace has windows: {} cards",
        page.len()
    );
    assert!(
        page.iter().any(|(at, _)| *at == 0),
        "the walk opens on the window before the one in front, on its page"
    );
    let (screen_w, screen_h) = (f64::from(SMALL.0), f64::from(SMALL.1));
    for (at, card) in &page {
        assert!(
            card.x0 >= 0.0 && card.y0 >= 0.0,
            "card {at} stands on the display: {card:?}"
        );
        assert!(
            card.x1 <= screen_w && card.y1 <= screen_h,
            "card {at} stays inside the display: {card:?}"
        );
    }

    // End walks to the last window: the page turns with it.
    switcher::key(&mut session, switcher::KEY_END, true);
    switcher::key(&mut session, switcher::KEY_END, false);
    assert_eq!(
        switcher::panel(&session).expect("up").selected,
        13,
        "End chose the last"
    );
    let last = switcher::drawn_cards(&mut session);
    assert!(
        last.iter().any(|(at, _)| *at == 13),
        "the page turned to the window the walk reached: {last:?}"
    );
    assert_ne!(
        page.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        last.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
        "the last window's page is another page"
    );
    switcher::settle(&mut session);
    shot(&mut session, "switcher-last-page");
    switcher::key(&mut session, switcher::KEY_ENTER, true);
    switcher::key(&mut session, switcher::KEY_ENTER, false);
    until(&mut session, "Enter goes to the last window", |session| {
        switcher::front(session) == "Window 13"
    });
}

/// The keys the walk answers to stand under the cards, in the person's own words, and a reader
/// hears them after the windows: the same hints the panel draws.
#[test]
fn the_panels_keys_are_read_under_its_windows() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    switcher::hold_alt_tab(&mut session);
    switcher::until_drawn(&mut session);
    let read: Vec<String> = switcher::laid_out(&session)
        .into_iter()
        .filter(|node| node.role == "Label")
        .filter_map(|node| node.label)
        .collect();
    assert!(
        read.iter()
            .any(|said| said == "Alt + Tab: Walk, Enter: Go there, Esc: Stay"),
        "the walk's keys, in the person's words, are read under its windows: {read:?}"
    );
}

/// The card the walk reached wears the person's colour at its edge, and the cards it passed do not:
/// which window Alt+Tab would go to reads at a glance, whatever the theme.
#[test]
fn the_walked_card_wears_the_accent_at_its_edge() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    switcher::hold_alt_tab(&mut session);
    switcher::until_drawn(&mut session);
    switcher::settle(&mut session);
    let view = switcher::panel(&session).expect("the panel is up");
    // The cards where the shell drew them, and the frame it drew: the same pass, so a card's
    // bounds are where its edge's pixels are.
    let cards = switcher::page_of(&session);
    let frame = shot(&mut session, "switcher-ring");
    // The shell draws the reached card's edge in the accent of the theme it draws with: Tilo dark,
    // as the headless runner's inputs say, worn in the colour of the person at this machine. They
    // chose none, so it is the one their identity derives.
    let person = Options::default().person;
    let ring = tilo_ui_base::theme::Theme::dark()
        .with_your_colour(tilo_ui_base::tokens::PresenceHue::of_identity(&person))
        .tokens
        .colors
        .intent
        .accent
        .to_rgba8();
    let ring = [ring.r, ring.g, ring.b];
    let chosen = cards
        .iter()
        .find(|(at, _)| *at == view.selected)
        .expect("the reached card is drawn");
    let nearest = |card: Rect| switcher::nearest_edge_pixel(&frame, card, ring);
    assert!(
        nearest(chosen.1) <= 24,
        "the reached card's edge is the person's colour: {ring:?} against {}",
        nearest(chosen.1)
    );
    for (at, card) in &cards {
        if *at == view.selected {
            continue;
        }
        assert!(
            nearest(*card) > 60,
            "card {at} the walk passed is not ringed: {} from {ring:?}",
            nearest(*card)
        );
    }
}

/// Alt+Tab in an empty active workspace opens nothing and never selects a window in another
/// workspace, even when another workspace holds two or more windows.
#[test]
fn an_empty_active_workspace_never_walks_to_another_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let empty_id = WorkspaceId::from_u128(1);
    let elsewhere_id = WorkspaceId::from_u128(2);

    for with_empty_strip in [false, true] {
        let mut empty = Workspace::new(empty_id, "Empty");
        if with_empty_strip {
            empty.strips = vec![Strip {
                id: StripId(2),
                name: "Main".into(),
                window_groups: Vec::new(),
            }];
        }
        let mut elsewhere = Workspace::new(elsewhere_id, "Elsewhere");
        elsewhere.strips = vec![Strip {
            id: StripId(4),
            name: "Main".into(),
            window_groups: vec![
                switcher::group(13, window(23, "Away", "so.tilo.mail")),
                switcher::group(14, window(24, "Far", "so.tilo.notes")),
            ],
        }];
        let mut tree = Layout {
            active: empty_id,
            workspaces: vec![empty, elsewhere],
            ..Default::default()
        };
        if with_empty_strip {
            tree.active_strip.insert(empty_id, StripId(2));
        }
        handle.replace_tree(tree);
        session
            .step(switcher::REFRESH)
            .expect("a turn of the session");
        assert_eq!(crate::common::windows(&session).len(), 2);

        switcher::key(&mut session, switcher::KEY_LEFTALT, true);
        switcher::key(&mut session, switcher::KEY_TAB, true);
        session
            .step(Duration::from_millis(200))
            .expect("a turn of the session");
        assert!(
            switcher::panel(&session).is_none(),
            "with_empty_strip={with_empty_strip}: an empty active workspace opens no panel"
        );
        assert_eq!(
            crate::common::shell_here(&session),
            "none",
            "with_empty_strip={with_empty_strip}: an empty active workspace starts no walk"
        );
        switcher::key(&mut session, switcher::KEY_TAB, false);
        switcher::key(&mut session, switcher::KEY_LEFTALT, false);
        session
            .step(switcher::REFRESH)
            .expect("a turn of the session");
        assert_eq!(
            handle.read(|tree| tree.active),
            empty_id,
            "with_empty_strip={with_empty_strip}: Alt+Tab never leaves an empty active workspace"
        );
    }
}

/// A workspace whose recorded strip no longer exists falls back to its first strip for focus and
/// stays inside that workspace when Alt+Tab walks its windows.
#[test]
fn a_stale_recorded_strip_keeps_the_walk_inside_its_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let mut tree = switcher::layout_tree();
    // Record a strip that no longer exists in Work while Work still holds its strips and
    // Elsewhere holds another window.
    tree.active_strip.insert(work_id, StripId(99));
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");

    assert_eq!(
        handle.read(|tree| tree.active_strip.get(&work_id).copied()),
        Some(StripId(99)),
        "the stale recorded strip is still in the layout when the walk begins"
    );
    assert_eq!(
        switcher::front(&session),
        "Notes",
        "a stale recorded strip falls back to the workspace's first strip for focus"
    );

    switcher::hold_alt_tab(&mut session);
    let view = switcher::panel(&session).expect("the panel is up while Alt is held");
    assert_eq!(
        switcher::cards(&view),
        ["Notes", "Mail", "Budget"],
        "the walk stays inside the active workspace and omits other workspaces' windows"
    );
    assert_eq!(
        view.selected, 1,
        "Alt+Tab opens on the window after the fallback strip's focused window"
    );

    switcher::key(&mut session, switcher::KEY_END, true);
    switcher::key(&mut session, switcher::KEY_END, false);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        2,
        "End reaches the active workspace's last window, never another workspace's"
    );
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    until(
        &mut session,
        "letting Alt go lands on the active workspace's last window",
        |session| switcher::front(session) == "Budget",
    );
    assert_eq!(
        handle.read(|tree| tree.active),
        work_id,
        "Alt+Tab stayed in the active workspace"
    );
}

/// With two windows in the active workspace and none in front (for example when the active strip
/// is empty and the windows live on another strip), the first Alt+Tab reaches the first window
/// rather than skipping it, and subsequent steps walk on from there.
#[test]
fn alt_tab_with_two_windows_and_none_in_front_reaches_the_first() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let elsewhere_id = WorkspaceId::from_u128(2);
    let mut work = Workspace::new(work_id, "Work");
    work.strips = vec![
        Strip {
            id: StripId(2),
            name: "Main".into(),
            window_groups: Vec::new(),
        },
        Strip {
            id: StripId(3),
            name: "Side".into(),
            window_groups: vec![
                switcher::group(10, window(20, "Notes", "so.tilo.notes")),
                switcher::group(11, window(21, "Mail", "so.tilo.mail")),
            ],
        },
    ];
    let mut elsewhere = Workspace::new(elsewhere_id, "Elsewhere");
    elsewhere.strips = vec![Strip {
        id: StripId(4),
        name: "Main".into(),
        window_groups: vec![switcher::group(13, window(23, "Away", "so.tilo.mail"))],
    }];
    let mut tree = Layout {
        active: work_id,
        workspaces: vec![work, elsewhere],
        ..Default::default()
    };
    tree.active_strip.insert(work_id, StripId(2));
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert!(
        crate::common::windows(&session)
            .iter()
            .all(|window| !window.focused),
        "no window is in front on the empty active strip"
    );

    switcher::hold_alt_tab(&mut session);
    let view = switcher::panel(&session).expect("the panel is up while Alt is held");
    assert_eq!(switcher::cards(&view), ["Notes", "Mail"]);
    assert_eq!(
        view.selected, 0,
        "with no window in front the first Alt+Tab lands on the first window"
    );
    assert_eq!(switcher::front(&session), "Notes");

    // Stepping on reaches the second window; Home and End choose by place.
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_TAB, true);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        1
    );
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_HOME, true);
    switcher::key(&mut session, switcher::KEY_HOME, false);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        0
    );
    switcher::key(&mut session, switcher::KEY_END, true);
    switcher::key(&mut session, switcher::KEY_END, false);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        1
    );
    switcher::key(&mut session, switcher::KEY_LEFTSHIFT, true);
    switcher::key(&mut session, switcher::KEY_TAB, true);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        0
    );
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_LEFTSHIFT, false);
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    until(
        &mut session,
        "letting Alt go brings the first window to the front",
        |session| switcher::front(session) == "Notes",
    );
    assert_eq!(handle.read(|tree| tree.active), work_id);
}

/// With windows in the active workspace and none in front, the first Alt+Shift+Tab lands on the
/// last window of the walk rather than skipping it, and stepping backward walks from there.
#[test]
fn alt_shift_tab_with_none_in_front_reaches_the_last_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let elsewhere_id = WorkspaceId::from_u128(2);
    let mut work = Workspace::new(work_id, "Work");
    work.strips = vec![
        Strip {
            id: StripId(2),
            name: "Main".into(),
            window_groups: Vec::new(),
        },
        Strip {
            id: StripId(3),
            name: "Side".into(),
            window_groups: vec![
                switcher::group(10, window(20, "Notes", "so.tilo.notes")),
                switcher::group(11, window(21, "Mail", "so.tilo.mail")),
                switcher::group(12, window(22, "Budget", "so.tilo.notes")),
            ],
        },
    ];
    let mut elsewhere = Workspace::new(elsewhere_id, "Elsewhere");
    elsewhere.strips = vec![Strip {
        id: StripId(4),
        name: "Main".into(),
        window_groups: vec![switcher::group(13, window(23, "Away", "so.tilo.mail"))],
    }];
    let mut tree = Layout {
        active: work_id,
        workspaces: vec![work, elsewhere],
        ..Default::default()
    };
    tree.active_strip.insert(work_id, StripId(2));
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert!(
        crate::common::windows(&session)
            .iter()
            .all(|window| !window.focused),
        "no window is in front on the empty active strip"
    );

    switcher::key(&mut session, switcher::KEY_LEFTALT, true);
    switcher::key(&mut session, switcher::KEY_LEFTSHIFT, true);
    switcher::key(&mut session, switcher::KEY_TAB, true);
    until(
        &mut session,
        "the panel shows while Alt+Shift+Tab is held",
        |session| switcher::panel(session).is_some(),
    );
    let view = switcher::panel(&session).expect("the panel is up while Alt is held");
    assert_eq!(switcher::cards(&view), ["Notes", "Mail", "Budget"]);
    assert_eq!(
        view.selected, 2,
        "with no window in front the first Alt+Shift+Tab lands on the last window"
    );
    assert_eq!(switcher::front(&session), "Budget");

    // A second backward step walks to the second-to-last window.
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_TAB, true);
    assert_eq!(
        switcher::panel(&session).expect("the panel is up").selected,
        1
    );
    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_LEFTSHIFT, false);
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    until(
        &mut session,
        "letting Alt go brings the reached window to the front",
        |session| switcher::front(session) == "Mail",
    );
    assert_eq!(handle.read(|tree| tree.active), work_id);
}

/// With a lone window in the active workspace that is not in front (for example on another strip
/// while the active strip is empty), Alt+Tab opens and reaches that window.
#[test]
fn alt_tab_with_one_window_and_none_in_front_reaches_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let elsewhere_id = WorkspaceId::from_u128(2);
    let mut work = Workspace::new(work_id, "Work");
    work.strips = vec![
        Strip {
            id: StripId(2),
            name: "Main".into(),
            window_groups: Vec::new(),
        },
        Strip {
            id: StripId(3),
            name: "Side".into(),
            window_groups: vec![switcher::group(12, window(22, "Budget", "so.tilo.notes"))],
        },
    ];
    let mut elsewhere = Workspace::new(elsewhere_id, "Elsewhere");
    elsewhere.strips = vec![Strip {
        id: StripId(4),
        name: "Main".into(),
        window_groups: vec![switcher::group(13, window(23, "Away", "so.tilo.mail"))],
    }];
    let mut tree = Layout {
        active: work_id,
        workspaces: vec![work, elsewhere],
        ..Default::default()
    };
    tree.active_strip.insert(work_id, StripId(2));
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert!(
        crate::common::windows(&session)
            .iter()
            .all(|window| !window.focused),
        "the lone window on the other strip is not in front"
    );

    switcher::hold_alt_tab(&mut session);
    let view = switcher::panel(&session).expect("the panel is up while Alt is held");
    assert_eq!(switcher::cards(&view), ["Budget"]);
    assert_eq!(view.selected, 0);

    switcher::key(&mut session, switcher::KEY_TAB, false);
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
    until(
        &mut session,
        "letting Alt go focuses the lone window",
        |session| switcher::front(session) == "Budget",
    );
    assert_eq!(handle.read(|tree| tree.active), work_id);
}

/// Invoking `show-surface` or `open-surface` for `switcher` in an empty active workspace leaves the
/// switcher down, shows no panel and holds no keys.
#[test]
fn show_surface_switcher_does_not_open_on_an_empty_workspace() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let empty_id = WorkspaceId::from_u128(1);
    let elsewhere_id = WorkspaceId::from_u128(2);
    let empty = Workspace::new(empty_id, "Empty");
    let mut elsewhere = Workspace::new(elsewhere_id, "Elsewhere");
    elsewhere.strips = vec![Strip {
        id: StripId(4),
        name: "Main".into(),
        window_groups: vec![
            switcher::group(13, window(23, "Away", "so.tilo.mail")),
            switcher::group(14, window(24, "Far", "so.tilo.notes")),
        ],
    }];
    handle.replace_tree(Layout {
        active: empty_id,
        workspaces: vec![empty, elsewhere],
        ..Default::default()
    });
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");

    let show_args = serde_json::Map::from_iter([(
        "surface".to_owned(),
        serde_json::Value::String("switcher".to_owned()),
    )]);
    session
        .invoke("desktop:overlays", "show-surface", &show_args)
        .expect("show-surface succeeds");
    session
        .step(Duration::from_millis(200))
        .expect("a turn of the session");
    assert_eq!(
        crate::common::shell_here(&session),
        "none",
        "show-surface must not leave the switcher up on an empty workspace"
    );
    assert!(switcher::panel(&session).is_none());

    let open_args = serde_json::Map::from_iter([(
        "part".to_owned(),
        serde_json::Value::String("switcher".to_owned()),
    )]);
    session
        .invoke("desktop:overlays", "open-surface", &open_args)
        .expect("open-surface succeeds");
    session
        .step(Duration::from_millis(200))
        .expect("a turn of the session");
    assert_eq!(
        crate::common::shell_here(&session),
        "none",
        "open-surface must not leave the switcher up on an empty workspace"
    );
    assert!(switcher::panel(&session).is_none());
    assert_eq!(handle.read(|tree| tree.active), empty_id);
}

/// Invoking `show-surface` or `open-surface` for `switcher` when the active workspace holds one
/// focused window opens the switcher with that one card: only an empty walk is refused.
#[test]
fn show_surface_switcher_opens_with_one_focused_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let mut work = Workspace::new(work_id, "Work");
    work.strips = vec![Strip {
        id: StripId(2),
        name: "Main".into(),
        window_groups: vec![switcher::group(10, window(20, "Notes", "so.tilo.notes"))],
    }];
    let mut tree = Layout {
        active: work_id,
        workspaces: vec![work],
        ..Default::default()
    };
    tree.active_strip.insert(work_id, StripId(2));
    tree.active_group.insert(StripId(2), 10);
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert_eq!(switcher::front(&session), "Notes");

    let show_args = serde_json::Map::from_iter([(
        "surface".to_owned(),
        serde_json::Value::String("switcher".to_owned()),
    )]);
    session
        .invoke("desktop:overlays", "show-surface", &show_args)
        .expect("show-surface succeeds");
    until(
        &mut session,
        "show-surface opens the switcher on a lone focused window",
        |session| switcher::panel(session).is_some(),
    );
    assert_eq!(crate::common::shell_here(&session), "switcher");
    let view = switcher::panel(&session).expect("the panel is up");
    assert_eq!(switcher::cards(&view), ["Notes"]);
    assert_eq!(view.selected, 0);

    // Toggling show-surface again takes the switcher back down.
    session
        .invoke("desktop:overlays", "show-surface", &show_args)
        .expect("show-surface toggles off");
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert_eq!(crate::common::shell_here(&session), "none");
    assert!(switcher::panel(&session).is_none());

    // open-surface behaves the same way on a lone focused window.
    let open_args = serde_json::Map::from_iter([(
        "part".to_owned(),
        serde_json::Value::String("switcher".to_owned()),
    )]);
    session
        .invoke("desktop:overlays", "open-surface", &open_args)
        .expect("open-surface succeeds");
    until(
        &mut session,
        "open-surface opens the switcher on a lone focused window",
        |session| switcher::panel(session).is_some(),
    );
    assert_eq!(crate::common::shell_here(&session), "switcher");
    let view = switcher::panel(&session).expect("the panel is up");
    assert_eq!(switcher::cards(&view), ["Notes"]);
    assert_eq!(view.selected, 0);
}

/// Switching an open workspace walk to `app` scope via `walk-switcher` when no window is in front
/// produces an empty walk and takes the switcher down immediately instead of holding the keyboard.
#[test]
fn walk_switcher_in_app_scope_closes_when_no_window_is_in_front() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    let handle = session.handle().clone();
    let work_id = WorkspaceId::from_u128(1);
    let mut work = Workspace::new(work_id, "Work");
    work.strips = vec![
        Strip {
            id: StripId(2),
            name: "Main".into(),
            window_groups: Vec::new(),
        },
        Strip {
            id: StripId(3),
            name: "Side".into(),
            window_groups: vec![
                switcher::group(10, window(20, "Notes", "so.tilo.notes")),
                switcher::group(11, window(21, "Mail", "so.tilo.mail")),
            ],
        },
    ];
    let mut tree = Layout {
        active: work_id,
        workspaces: vec![work],
        ..Default::default()
    };
    tree.active_strip.insert(work_id, StripId(2));
    handle.replace_tree(tree);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");

    let walk_args = |scope: &str| {
        serde_json::Map::from_iter([
            ("steps".to_owned(), serde_json::Value::from(1)),
            (
                "scope".to_owned(),
                serde_json::Value::String(scope.to_owned()),
            ),
        ])
    };
    session
        .invoke("desktop:overlays", "walk-switcher", &walk_args("workspace"))
        .expect("workspace walk opens");
    until(&mut session, "workspace walk panel reveals", |session| {
        switcher::panel(session).is_some()
    });
    assert_eq!(crate::common::shell_here(&session), "switcher");

    session
        .invoke("desktop:overlays", "walk-switcher", &walk_args("app"))
        .expect("app-scope walk runs");
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert_eq!(
        crate::common::shell_here(&session),
        "none",
        "an empty app-scope walk closes the switcher"
    );
    assert!(switcher::panel(&session).is_none());
    // Keys are no longer held by the switcher: pressing Enter commits no window.
    switcher::key(&mut session, switcher::KEY_ENTER, true);
    switcher::key(&mut session, switcher::KEY_ENTER, false);
    assert!(
        crate::common::windows(&session)
            .iter()
            .all(|window| !window.focused),
        "Enter after the switcher closed does not commit a window"
    );

    // An open walk whose workspace empties even before the reveal delay elapses closes on the
    // next pass and does not stay up holding keys.
    session
        .invoke("desktop:overlays", "walk-switcher", &walk_args("workspace"))
        .expect("workspace walk opens before reveal");
    assert_eq!(crate::common::shell_here(&session), "switcher");
    assert!(
        switcher::panel(&session).is_none(),
        "panel has not revealed yet"
    );
    let mut emptied = handle.read(Clone::clone);
    for strip in &mut emptied.workspaces[0].strips {
        strip.window_groups.clear();
    }
    handle.replace_tree(emptied);
    session
        .step(switcher::REFRESH)
        .expect("a turn of the session");
    assert_eq!(
        crate::common::shell_here(&session),
        "none",
        "an emptied walk closes immediately even before the reveal delay"
    );
    assert!(switcher::panel(&session).is_none());
}

/// The switcher's dialog as assistive technology reads it: what it is named, and the line after
/// that name.
fn switcher_dialog(session: &Session) -> Option<(String, String)> {
    for (_, _, tree) in session.a11y_windows() {
        for (_, node) in tree.nodes {
            if node.role() == ui::accesskit::Role::Dialog {
                return Some((
                    node.label().unwrap_or_default().to_owned(),
                    node.description().unwrap_or_default().to_owned(),
                ));
            }
        }
    }
    None
}

/// The switcher is a dialog a screen reader hears: named for what the walk crosses, with the keys
/// it answers to said after that name — the workspace's walk with Tab and the arrow keys, the app's
/// with — never an unnamed panel over the windows.
#[test]
fn the_switcher_is_a_named_dialog_a_screen_reader_hears() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = switcher::session();
    switcher::hold_alt_tab(&mut session);
    until(&mut session, "the panel's dialog", |session| {
        switcher_dialog(session).is_some()
    });
    let (name, description) = switcher_dialog(&session).expect("the panel reads as a dialog");
    assert_eq!(
        name, "Switch windows",
        "the walk over this workspace is named"
    );
    assert_eq!(
        description,
        "Windows in this workspace, most recently used first. Hold Alt and press Tab or the \
         arrow keys to move, release Alt to switch, or press Escape to stay.",
        "the keys the walk answers to are said after its name"
    );

    // Alt+` walks the app in front's windows, and the dialog says so.
    switcher::key(&mut session, switcher::KEY_GRAVE, true);
    switcher::key(&mut session, switcher::KEY_GRAVE, false);
    until(&mut session, "the app-scope dialog", |session| {
        switcher_dialog(session).is_some_and(|(name, _)| name == "Switch windows of this app")
    });
    let (_, app_description) = switcher_dialog(&session).expect("the app's panel reads");
    assert!(
        app_description.contains("press ` to move"),
        "the app's walk says the key that walks it: {app_description:?}"
    );
    switcher::key(&mut session, switcher::KEY_LEFTALT, false);
}
