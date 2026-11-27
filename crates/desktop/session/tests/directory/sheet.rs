//! The sheet takes the person's input, whatever window is focused: its field is typed into rather
//! than the window behind it, Escape and a click outside close it, a click inside reaches its own
//! controls, and a sheet the session closed stops being drawn.

use std::time::Duration;

use tilo_session::Session;

use super::{
    CLUB_WORKSPACE, ask_to_join, club_entry, community_entry, community_site, joining_site, now_ms,
    open_directory, page_of, session, site, this_computer,
};
use crate::common::window::{Client, KEY_ESCAPE, click, tap_key};

/// What the sheet's search field is named, as assistive technology reads it.
const SEARCH: &str = "Search public workspaces, or paste a link or code";

/// The session with the directory's sheet up, and a client window focused behind it.
fn sheet_over_a_window() -> (Session, Client) {
    let mut env = tilo_test_env::ScopedEnv::new();
    let (responder, page) = site();
    let _config = community_site(&mut env, &responder.url());
    *page.lock().expect("the page") =
        page_of(vec![community_entry(34, now_ms()), club_entry(now_ms())]);
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    let mut client = Client::connect(session.compositor());
    client.pump(&mut session, |_, seen| {
        seen.wm_base.is_some() && seen.shm.is_some() && seen.seat.is_some()
    });
    client.map_plain(&mut session, "org.example.Terminal", (640, 400));
    client.pump(&mut session, |_, seen| seen.keyboard_focused);
    open_directory(&mut session);
    (session, client)
}

/// With a client window focused behind it, typing reaches the sheet's search field and never the
/// window: the list narrows to what was typed.
#[test]
fn typing_reaches_the_sheets_field_and_not_the_window_behind_it() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, mut client) = sheet_over_a_window();
    let seen_before = client.seen.keys.clone();
    // "salon" is on no listing, so the list says nothing matches.
    for keycode in [31u32, 30, 38, 24, 49] {
        tap_key(&mut session, keycode);
        client.exchange();
    }
    crate::common::until(
        &mut session,
        "the search field to hold the typing",
        |session| {
            client.exchange();
            session.step(Duration::from_millis(2)).expect("step");
            client.exchange();
            session
                .accessible_labels()
                .iter()
                .any(|label| label.contains("Nothing matches") && label.contains("salon"))
        },
    );
    assert_eq!(
        client.seen.keys, seen_before,
        "the window behind the sheet saw none of what was typed"
    );
    assert!(
        session
            .accessible_labels()
            .iter()
            .any(|label| label.contains("salon")),
        "the sheet says what was typed finds nothing: {:?}",
        session.accessible_labels()
    );
}

/// Escape closes the sheet while a client window is focused behind it, and the window never sees
/// the key.
#[test]
fn escape_closes_the_sheet_and_never_reaches_the_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, mut client) = sheet_over_a_window();
    assert!(
        session
            .workspace_directory()
            .is_some_and(tilo_session::directory::Sheet::is_open),
        "the sheet is up to begin with"
    );
    let seen_before = client.seen.keys.clone();
    tap_key(&mut session, KEY_ESCAPE);
    crate::common::until(&mut session, "the sheet to close on Escape", |session| {
        client.exchange();
        session.step(Duration::from_millis(2)).expect("step");
        client.exchange();
        session
            .workspace_directory()
            .is_some_and(|state| !state.is_open())
    });
    assert_eq!(
        client.seen.keys, seen_before,
        "the window behind the sheet saw none of the Escape"
    );
    assert!(client.seen.keyboard_focused, "the window kept the state");
}

/// A press outside the sheet's card is the sheet's, not the window's behind it: it closes the sheet
/// and the window sees no button.
#[test]
fn a_click_outside_the_sheet_never_reaches_the_window() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, mut client) = sheet_over_a_window();
    let buttons_before = client.seen.buttons.clone();
    // The card is drawn before a press is decided against it: its layout is what the press lands
    // on, and the sheet's frames are what draw it.
    for _ in 0..8 {
        session.step(Duration::from_millis(16)).expect("step");
    }
    // The sheet is modal over the whole display: a press beside its card is the sheet's and closes
    // it.
    click(&mut session, 1.0, 1.0);
    let closed = crate::common::wait_maybe(&mut session, |session| {
        client.exchange();
        session.step(Duration::from_millis(2)).expect("step");
        client.exchange();
        session
            .workspace_directory()
            .is_some_and(|state| !state.is_open())
            .then_some(())
    });
    assert!(
        closed.is_some(),
        "the press beside the card closed the sheet; it stays {} and the window saw {:?}",
        session
            .workspace_directory()
            .is_some_and(tilo_session::directory::Sheet::is_open),
        client.seen.buttons
    );
    assert_eq!(
        client.seen.buttons, buttons_before,
        "the window behind the sheet saw none of the press"
    );
}

/// A press inside the sheet's card reaches its controls: the search field takes the caret, and
/// typing after it narrows the list.
#[test]
fn a_click_inside_the_sheet_reaches_its_controls() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let (mut session, mut client) = sheet_over_a_window();
    // The sheet publishes its field as the screen reader reads it: the shared search field, named
    // by the words it stands for.
    let field = crate::common::wait_for(&mut session, "the sheet's search field", |session| {
        session
            .step(Duration::from_millis(16))
            .expect("a turn of the session");
        sheet_control(session, SEARCH)
    });
    let buttons_before = client.seen.buttons.clone();
    click(
        &mut session,
        field.0 + field.2 / 2.0,
        field.1 + field.3 / 2.0,
    );
    // "q" is in no listing's name, what it is or its host: the list says nothing matches it.
    tap_key(&mut session, 16);
    client.exchange();
    crate::common::until(
        &mut session,
        "the field to take the typed letter",
        |session| {
            client.exchange();
            session.step(Duration::from_millis(2)).expect("step");
            client.exchange();
            session
                .accessible_labels()
                .iter()
                .any(|label| label.contains("Nothing matches") && label.contains('q'))
        },
    );
    assert_eq!(
        client.seen.buttons, buttons_before,
        "the press inside the card was the sheet's"
    );
}

/// Where the sheet's control named `name` stands, as the session's own export publishes it: the
/// window the sheet's app is on, and the node it names there, in logical pixels.
fn sheet_control(session: &Session, name: &str) -> Option<(f64, f64, f64, f64)> {
    for (_, _, tree) in session.a11y_windows() {
        let found = tree.nodes.iter().find_map(|(_, node)| {
            let node_name = node.label()?;
            (node_name == name).then(|| node.bounds()).flatten()
        });
        if let Some(bounds) = found {
            return Some((
                bounds.x0,
                bounds.y0,
                bounds.x1 - bounds.x0,
                bounds.y1 - bounds.y0,
            ));
        }
    }
    None
}

/// Choosing Join on a listing joins it through the open entry its site publishes, as a pasted link
/// does: the sheet is done with it, and the person lands in the workspace.
#[test]
fn choosing_join_joins_through_the_listings_entry() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut env = tilo_test_env::ScopedEnv::new();
    let (_identity, _person) = this_computer(&mut env);
    let responder = joining_site(vec![community_entry(34, now_ms()), club_entry(now_ms())]);
    let _config = community_site(&mut env, &responder.url());
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    open_directory(&mut session);
    ask_to_join(&mut session, CLUB_WORKSPACE);
    crate::common::until(
        &mut session,
        "the person to land in the joined workspace",
        |session| {
            session.step(Duration::from_millis(2)).expect("step");
            session.handle().read(|tree| {
                tree.active_workspace()
                    .is_some_and(|workspace| workspace.id().to_string() == CLUB_WORKSPACE)
            })
        },
    );
    assert!(
        session
            .workspace_directory()
            .is_none_or(|state| !state.is_open()),
        "the sheet is done once the join started"
    );
}

/// A sheet the session closed stops being drawn: nothing is left on screen taking no input.
#[test]
fn a_sheet_the_session_closed_stops_being_drawn() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut env = tilo_test_env::ScopedEnv::new();
    let _config = community_site(&mut env, "http://127.0.0.1:1/");
    let mut session = session();
    session.step(Duration::from_millis(1)).unwrap();
    open_directory(&mut session);
    crate::common::until(&mut session, "the shell to draw the sheet", |session| {
        session.step(Duration::from_millis(16)).expect("step");
        sheet_control(session, SEARCH).is_some()
    });
    session
        .invoke(
            tilo_session::directory::WORKSPACE_DIRECTORY,
            "done",
            &serde_json::Map::new(),
        )
        .expect("the session closes the sheet");
    crate::common::until(
        &mut session,
        "the closed sheet to stop being drawn",
        |session| {
            session.step(Duration::from_millis(16)).expect("step");
            sheet_control(session, SEARCH).is_none()
        },
    );
}
