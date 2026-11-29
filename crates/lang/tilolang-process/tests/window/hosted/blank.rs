//! A contact the book takes in after the window opened: the list draws the new row.

use super::*;

#[test]
fn a_contact_added_to_an_empty_book_draws_its_row() {
    let mut session = Session::open("so.tilo.contacts", "ada", Window::live);
    session.window.chord(&["ctrl"], "n");
    session.settle();
    session.window.type_text("Ada Lovelace");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    let Window::Live(app) = &mut session.window else {
        panic!("the live window");
    };
    assert!(
        app.window_controls()
            .into_iter()
            .any(|control| control.name.contains("Ada Lovelace")),
        "the new contact's row draws in the live window"
    );
}

/// A Writer window composes: the formatting toolbar the app puts in its bar stands in the row, and
/// the window settles rather than asking for another layout pass on every frame.
#[test]
fn the_writer_window_composes_with_its_toolbar_in_the_bar() {
    let mut session = Session::open("so.tilo.word-processor", "ada", Window::live);
    session.settle();
    let Window::Live(app) = &mut session.window else {
        panic!("the live window");
    };
    let controls = app.window_controls();
    assert!(
        controls.iter().any(|control| control.name == "Bold"),
        "the Writer's formatting stands in its bar: {:?}",
        controls
            .iter()
            .map(|control| &control.name)
            .collect::<Vec<_>>()
    );
    assert!(
        controls.iter().any(|control| control.name == "File"),
        "the bar keeps its own menus beside the toolbar"
    );
}
