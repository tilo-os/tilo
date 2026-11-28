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
