//! An edit of a placed record through the tree assistive technology reads commits to the record
//! and shows on the place: the shell's own places are drawn by the shell, so the field a screen
//! reader sets is the one the place shows, and the record it edits is the app's.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use tilo_session::Session;

use crate::common::{Api, private_home, seeded_session, until};

/// The published id of the seeded note titled `title` .
fn seeded_note(session: &Session, title: &str) -> String {
    fn find(resources: &[tilo_actions::ResourceSpec], title: &str) -> Option<String> {
        resources.iter().find_map(|resource| {
            if resource.label == title && resource.kind.ends_with(".Note") {
                Some(resource.id.as_str().to_owned())
            } else {
                find(&resource.children, title)
            }
        })
    }
    find(&session.resources(), title).unwrap_or_else(|| panic!("the seeded note {title:?}"))
}

/// The window place and node of the field holding `value` , as assistive technology reads it: an
/// editable text field (the shell's own places are drawn by the shell, so its window is the one
/// that carries them).
fn title_field(session: &Session, value: &str) -> Option<(usize, ui::accesskit::NodeId)> {
    for (place, _, tree) in session.a11y_windows() {
        for (id, node) in tree.nodes {
            if matches!(
                node.role(),
                ui::accesskit::Role::TextInput | ui::accesskit::Role::MultilineTextInput
            ) && node.value() == Some(value)
            {
                return Some((place, id));
            }
        }
    }
    None
}

/// A person places a note on the canvas and edits its title through the field the place offers:
/// the record the notes app keeps changes, as its owner committed it, and the place draws the new
/// title.
#[test]
fn an_inline_edit_of_a_placed_record_commits() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = private_home();
    let mut session = seeded_session(root.path());
    let note = seeded_note(&session, "Groceries");
    let mut repl = Api::open(&mut session, root.path());

    let (answer, failed) = repl.run(
        &mut session,
        "session.place_found(text: \"Groceries\", view: .none, x: .some(80), y: .some(60))",
    );
    assert!(!failed, "the program ran: {answer}");
    until(&mut session, "the note's editor on the canvas", |session| {
        session.shell_says("Groceries")
    });

    // The editor's title field, as assistive technology reads it: the one showing the title.
    let (place, field) = title_field(&session, "Groceries").unwrap_or_else(|| {
        panic!(
            "the placed note's title field stands: {:?}",
            session.accessible_labels()
        )
    });
    let edited = "Groceries and lemons";
    assert!(
        session.a11y_perform(
            place,
            field,
            &tilo_ui_base::a11y::Action::SetValue(edited.to_owned())
        ),
        "the place takes the edit its field offers"
    );

    // The record the notes app keeps changed, as its owner committed it.
    until(&mut session, "the note's title read back", |session| {
        session
            .read(&note)
            .is_some_and(|reading| reading.to_string().contains(edited))
    });
    until(&mut session, "the place draws the new title", |session| {
        session.shell_says(edited)
    });
}
