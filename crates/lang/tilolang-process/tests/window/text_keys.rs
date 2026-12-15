//! A field the keyboard is in takes its own editing keys — select all, copy, cut, paste, undo —
//! before a command the view declares on the same chord: a menu row's key names what its command
//! does, it does not take the chord from the field. The command still answers the key when no
//! field has the keyboard.

use crate::change_marks::TestApp;
use crate::change_marks::at_rest as settle;

const DESKTOP: (u32, u32) = (1280, 800);

fn staged(scenario: &str) -> TestApp {
    crate::change_marks::staged("text_keys", scenario, DESKTOP)
}

fn said(app: &mut TestApp) -> Vec<String> {
    crate::change_marks::said(app)
}

/// A person renames what the field holds: Ctrl+A selects the name in the field, though the view's
/// menu declares the same chord for its own Select all, and typing replaces the selection.
#[test]
fn ctrl_a_selects_the_fields_text_though_the_views_menu_declares_it() {
    let mut app = staged("naming");
    assert!(
        said(&mut app).iter().any(|text| text == "Projects"),
        "the field opens holding the name"
    );
    app.harness().key("Ctrl+A");
    settle(&mut app);
    app.harness().type_text("Archive");
    settle(&mut app);
    let after = said(&mut app);
    assert!(
        after.iter().any(|text| text == "Archive"),
        "Ctrl+A selected the name in the field, so typing replaced it: {after:?}"
    );
    assert!(
        !after.iter().any(|text| text == "Selected all"),
        "the menu's Select all did not run on the field's key: {after:?}"
    );
}

/// The menu's command still answers its key where no field has the keyboard.
#[test]
fn the_menu_key_still_runs_when_no_field_has_the_keyboard() {
    let mut app = staged("plain");
    app.harness().key("Ctrl+A");
    settle(&mut app);
    assert!(
        said(&mut app).iter().any(|text| text == "Selected all"),
        "the menu's Select all ran: {:?}",
        said(&mut app)
    );
}
