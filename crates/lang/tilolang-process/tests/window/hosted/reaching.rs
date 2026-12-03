//! Which of an app's actions a person's click reaches, in a live window: the control the click
//! lands on, and only that one. A row of an open menu, a choice of an open list and a row of a
//! right-click menu stand outside the control that opened them, and a click on one runs its action
//! as the person's own, asking nothing. A click on a menu's button, between its rows, on a
//! separator, on a label or on a row's title reaches none of the actions around it.

use super::*;

const REACHING: &str = "so.tilo.lang.reaching";

/// The names of the actions a press at `(x, y)` reaches in the window, across its presentations,
/// as its input routing reads them: `Some` with none where a control that runs nothing of its
/// own stands (and hides what is drawn under it), `None` where no control does.
fn reached(session: &mut Session, (x, y): (f64, f64)) -> Option<Vec<String>> {
    session
        .window
        .app()
        .actions_at(ui::kurbo::Point::new(x, y))
        .map(|actions| actions.into_iter().map(|address| address.action).collect())
}

/// `names` as what [`reached`] answers, inside `Some`, for a control that runs them.
fn runs(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// The centre of what the window draws for `node`.
fn centre(node: &ui::accesskit::Node) -> (f64, f64) {
    let rect = node.bounds().expect("the node is laid out");
    (
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    )
}

/// The centre of the node named `name` the window draws.
fn drawn(session: &mut Session, name: &str) -> (f64, f64) {
    session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| node.label().map(str::trim) == Some(name) && node.bounds().is_some())
        .map_or_else(
            || panic!("the window draws no {name:?}"),
            |(_, node)| centre(&node),
        )
}

/// Whether the window says `text` anywhere.
fn says(session: &mut Session, text: &str) -> bool {
    session.window.node_named(text).is_some()
}

/// The open menu's row named `name`, where it is drawn.
fn row(session: &mut Session, name: &str) -> ui::accesskit::Node {
    session
        .window
        .menu_item(name)
        .unwrap_or_else(|| panic!("the open menu has no row {name:?}"))
        .1
}

/// A menu button: its own press reaches none of its rows' actions, a row reaches its own action
/// and runs it as the person's press, and the gap between two rows (the separator) runs nothing
/// and hides what stands under the menu.
#[test]
fn a_menu_buttons_rows_are_reached_only_where_each_stands() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(REACHING, "ada", Window::live);
    let caption = drawn(&mut session, "Cut to");
    assert_eq!(
        reached(&mut session, caption),
        None,
        "a label reaches none of the controls around it"
    );
    let button = drawn(&mut session, "Desk");
    assert_eq!(
        reached(&mut session, button),
        Some(runs(&[])),
        "the shut menu's button runs none of its rows, and hides what stands under it"
    );
    session.window.click_at(button.0, button.1);
    session.settle();
    assert_eq!(
        reached(&mut session, button),
        Some(runs(&[])),
        "nor does it while its menu is open"
    );
    let mark = row(&mut session, "Mark");
    let clear = row(&mut session, "Clear");
    assert_eq!(reached(&mut session, centre(&mark)), Some(runs(&["mark"])));
    assert_eq!(
        reached(&mut session, centre(&clear)),
        Some(runs(&["clear"]))
    );
    let between = (
        centre(&mark).0,
        f64::midpoint(
            mark.bounds().expect("laid out").y1,
            clear.bounds().expect("laid out").y0,
        ),
    );
    assert_eq!(
        reached(&mut session, between),
        Some(runs(&[])),
        "the separator between the rows runs nothing, and hides what stands under the menu"
    );
    let (x, y) = centre(&mark);
    session.window.click_at(x, y);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's click asks nothing: {:?}",
        session.asked()
    );
    assert!(says(&mut session, "Marked"), "the row ran its action");
}

/// A dropdown whose change runs an action: a click on a choice of its open list is the person's
/// choice, and the action runs with nothing asked. The window hands the change to its app with the
/// press it handles, whatever the choice's place.
#[test]
fn a_dropdowns_choice_clicked_runs_its_change_without_asking() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(REACHING, "ada", Window::live);
    session.window.press_named("Size");
    session.settle();
    let at = drawn(&mut session, "Large");
    session.window.click_at(at.0, at.1);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's choice asks nothing: {:?}",
        session.asked()
    );
    assert!(
        says(&mut session, "Cut to Large"),
        "the change ran its action"
    );
}

/// A row's right-click menu: its row, clicked, runs as the person's press.
#[test]
fn a_right_click_menus_row_clicked_runs_without_asking() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(REACHING, "ada", Window::live);
    let row_at = drawn(&mut session, "The desk");
    assert_eq!(
        reached(&mut session, row_at),
        None,
        "the row's title reaches none of its menu's rows"
    );
    session.window.right_click_at(row_at.0, row_at.1);
    session.settle();
    let mark = centre(&row(&mut session, "Mark it"));
    assert_eq!(reached(&mut session, mark), Some(runs(&["mark"])));
    session.window.click_at(mark.0, mark.1);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's click asks nothing: {:?}",
        session.asked()
    );
    assert!(says(&mut session, "Marked"), "the row ran its action");
}

/// A board's card, which has a menu of its own: a click on the card reaches none of its menu's
/// actions nor the board's around it, and opens the card as the person's own click, asking
/// nothing (the window hands the card's opening to its app with the press it handles).
#[test]
fn a_board_card_with_a_menu_is_reached_where_it_stands() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open("so.tilo.lang.board", "ada", Window::live);
    session.window.press_named("New column");
    session.settle();
    session.window.press_named("New column");
    session.settle();
    let entry = drawn(&mut session, "New card");
    session.window.click_at(entry.0, entry.1);
    session.window.type_text("Paint the fence");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let card = drawn(&mut session, "Paint the fence");
    assert_eq!(
        reached(&mut session, card),
        None,
        "the card's click reaches none of its menu's moves, nor the board around it"
    );
    session.window.click_at(card.0, card.1);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's click asks nothing: {:?}",
        session.asked()
    );
}

/// The keyboard on `name` (a list's row, a button a view draws), as a tool or a screen reader
/// moves it there.
fn keyboard_on(session: &mut Session, name: &str) {
    let node = session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| node.label().map(str::trim) == Some(name))
        .unwrap_or_else(|| panic!("the window shows no {name:?}"))
        .0;
    session.window.a11y_action(node, &ui::a11y::Action::Focus);
    session.settle();
}

/// Enter on a list's row that opens through an action of its own runs that action as the
/// person's press, asking nothing, and never the action of the row beside it.
#[test]
fn enter_on_a_lists_row_runs_its_own_action_without_asking() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(REACHING, "ada", Window::live);
    keyboard_on(&mut session, "Second shelf");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's Enter asks nothing: {:?}",
        session.asked()
    );
    assert!(says(&mut session, "Marked"), "the row ran its own action");
    assert!(
        !says(&mut session, "Cleared"),
        "the row beside it ran nothing"
    );
}

/// Enter on an empty place's button runs its action as the person's press, asking nothing, and
/// never the hint's route beside it.
#[test]
fn enter_on_an_empty_places_button_runs_its_action_without_asking() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(REACHING, "ada", Window::live);
    keyboard_on(&mut session, "Mark the desk");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's Enter asks nothing: {:?}",
        session.asked()
    );
    assert!(says(&mut session, "Marked"), "the button ran its action");
    assert!(!says(&mut session, "Cleared"), "the hint ran nothing");
}
