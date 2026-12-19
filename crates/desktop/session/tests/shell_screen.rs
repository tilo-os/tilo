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

use std::time::Duration;

use serde_json::{Map, Value, json};
use tilo_compositor::{InputEvent, OutputConfig};
use tilo_desktop_model::{Layout, Strip, StripId, Workspace, WorkspaceId};
use tilo_session::{Options, Session};
use tilo_session_core::layout::PlaceReading;
use tilolang_service::ResourceService;
use ui::kurbo::Rect;

use crate::common::shot;
use crate::common::switcher;
use crate::common::tree::window;
use crate::common::window::{KEY_A, KEY_ESCAPE};
use crate::common::{
    CANVAS, HEIGHT, NOTE_TITLE, PERSON, TITLES, WIDTH, notebook as notes, on_display, on_screen,
    press, press_where, show_preset, until,
};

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
use crate::common::helpers::place_note as place;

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

/// The chrome's published resource.
const CHROME: &str = "desktop:chrome";
/// The shell's published resource, which its actions are called on.
const SHELL_RESOURCE: &str = "desktop:shell";
/// The surface up now, as the surface stack's reading names it.
fn here(session: &Session) -> String {
    crate::common::shell_here(session)
}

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

use crate::common::helpers::add_strip;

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
    switch_and_close(2);
    switch_and_close(1);
}

fn switch_and_close(switches: usize) {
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
    assert_eq!(one_name, "Groceries — Notes");
    assert_eq!(two_name, "Packing list — Notes");
    until(&mut session, "the window's controls", |session| {
        window_menu(session, &one_name).is_some()
    });
    let menu = format!("Move into {two_name} as a tab");
    press_window_menu(&mut session, &one_name);
    until(&mut session, "the strips to move into", |session| {
        on_screen(session, &menu).is_some()
    });
    if switches == 2 {
        crate::common::shot(&mut session, "tabs-move-into-strip-menu");
    }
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

    assert_eq!(
        strip.active,
        one.to_string(),
        "the place moved in stands in front"
    );
    let mut shown = crate::common::place(&session, one).expect("the moved note");
    let mut other = crate::common::place(&session, two).expect("the original note");
    assert_eq!(shown.resource, first);
    assert_eq!(other.resource, second);
    assert_eq!(shown.name, one_name);
    assert_eq!(other.name, two_name);
    assert_eq!(shown.title, TITLES[0]);
    assert_eq!(other.title, TITLES[1]);
    // The old frame remains in the reading while it leaves. Its departure
    // changes the row, so take the tab identities from the settled bar.
    until(
        &mut session,
        "the moved note's former frame to leave",
        |s| crate::common::strip(s, strip_of_one).is_none(),
    );
    crate::common::helpers::until_at_rest(&mut session, 2);
    let mut ids =
        crate::common::wait_for(&mut session, "both tabs in the first note's frame", |s| {
            note_tabs(s, &shown, &other).map(|tabs| tabs.ids)
        });
    if switches == 2 {
        crate::common::shot(&mut session, "tabs-two-in-one-strip");
    }

    // Choose the second tab, then the first again. In the other session close
    // the second tab instead, so both close controls must reach the right note.
    for _ in 0..switches {
        press_where(&mut session, &other.name, |s| {
            let tabs = note_tabs(s, &shown, &other)?;
            assert_eq!(tabs.ids, ids, "the two tabs before switching");
            Some(tabs.switch)
        });
        std::mem::swap(&mut shown, &mut other);
        ids.swap(0, 1);
        let chosen =
            crate::common::wait_for(&mut session, format!("{} in front", shown.name), |s| {
                note_tabs(s, &shown, &other)
            });
        assert_eq!(chosen.ids, ids, "the same tabs changed selection");
    }

    press_where(&mut session, &format!("Close {}", shown.name), |s| {
        let tabs = note_tabs(s, &shown, &other)?;
        assert_eq!(tabs.ids, ids, "the two tabs before closing");
        Some(tabs.close)
    });
    until(
        &mut session,
        "only the other note in its original strip",
        |s| only_note_left(s, &other, &shown),
    );
}

fn only_note_left(session: &Session, kept: &PlaceReading, closed: &PlaceReading) -> bool {
    let layout = crate::common::layout(session);
    layout.places.as_slice() == std::slice::from_ref(kept)
        && layout.front == kept.strip
        && layout
            .strips
            .iter()
            .any(|s| s.key == kept.strip && s.active == kept.key)
        && on_screen(session, &kept.name).is_some()
        && on_screen(session, &closed.name).is_none()
        && session.a11y_windows().iter().any(|(_, name, tree)| {
            name == "Desktop shell"
                && tree
                    .nodes
                    .iter()
                    .all(|(_, n)| n.role() != ui::accesskit::Role::TabList)
        })
}

// The frame names the active document and its app. The pills name the documents
// alone. Remember their published identities across changes of selection.
struct NoteTabs {
    ids: [String; 2],
    switch: (f64, f64, f64, f64),
    close: (f64, f64, f64, f64),
}

fn note_tabs(session: &Session, shown: &PlaceReading, other: &PlaceReading) -> Option<NoteTabs> {
    use ui::accesskit::{Action, Node, Role};

    fn only<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
        let item = matches.next()?;
        matches.next().is_none().then_some(item)
    }

    let layout = crate::common::layout(session);
    let strip = layout.strips.iter().find(|s| s.key == shown.strip)?;
    if strip.active != shown.key
        || layout.front != strip.key
        || !layout.places.contains(shown)
        || !layout.places.contains(other)
    {
        return None;
    }
    let (_, _, tree) = only(
        session
            .a11y_windows()
            .into_iter()
            .filter(|(_, name, _)| name == "Desktop shell"),
    )?;
    let (bar_id, bar) = only(tree.nodes.iter().filter(|(_, n)| n.role() == Role::TabList))?;
    let (_, frame) = only(
        tree.nodes
            .iter()
            .filter(|(_, n)| n.children().contains(bar_id)),
    )?;
    if frame.is_disabled()
        || bar.is_disabled()
        || frame.role() != Role::Group
        || frame.label() != Some(shown.name.as_str())
        || frame.is_hidden()
        || bar.is_hidden()
        || bar.value() != Some(shown.title.as_str())
    {
        return None;
    }
    let bounds = |node: &Node| {
        let b = node.bounds()?;
        let rect = (b.x0, b.y0, b.width(), b.height());
        whole_on(rect, WIDTH, HEIGHT).then_some(rect)
    };
    let clickable =
        |n: &Node| !n.is_hidden() && !n.is_disabled() && n.supports_action(Action::Click);
    let tabs = tree
        .nodes
        .iter()
        .filter(|(id, n)| bar.children().contains(id) && n.role() == Role::Tab);
    if tabs.clone().count() != 2 {
        return None;
    }
    let tab = |place: &PlaceReading| {
        let (_, pill) = only(
            tabs.clone()
                .filter(|(_, n)| n.label() == Some(place.title.as_str())),
        )?;
        let name = format!("Close {}", place.title);
        let (_, close) =
            only(tree.nodes.iter().filter(|(id, n)| {
                pill.children().contains(id) && n.label() == Some(name.as_str())
            }))?;
        if !clickable(pill)
            || pill.is_selected() != Some(place.key == strip.active)
            || close.role() != Role::Button
            || !clickable(close)
        {
            return None;
        }
        let identity = pill.author_id().filter(|id| !id.is_empty())?.to_owned();
        Some((identity, bounds(pill)?, close))
    };
    // Only the active pill has to show its close chip before a hover.
    let (active, _, close) = tab(shown)?;
    let (inactive, switch, _) = tab(other)?;
    (active != inactive).then_some(NoteTabs {
        ids: [active, inactive],
        switch,
        close: bounds(close)?,
    })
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
