//! The find a document editor contributes: the app's own process answers it, the window it
//! names keeps it, and a replacement is one change of the document, taken back in one undo.

use super::*;

/// What an invocation answered, as the data the action returned.
fn answered_json(update: ui::tilo_actions::InvocationUpdate) -> serde_json::Value {
    let said = format!("{update:?}");
    let ui::tilo_actions::InvocationUpdate::Succeeded { output, .. } = update else {
        panic!("the action answered: {said}");
    };
    let Some(value) = output.value else {
        panic!("the action answered nothing: {said}");
    };
    match value {
        serde_json::Value::String(text) => serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("the find's answer reads: {error}: {text}")),
        other => other,
    }
}

impl Session {
    /// The note the window shows, by the resource its published find is on.
    fn shown_note(&self) -> String {
        let identity = self.identity_doing("Note", "find");
        ui::tilo_actions::ActionAddress::parse(&identity)
            .unwrap_or_else(|| panic!("{identity} names a resource and an action"))
            .resource
    }

    /// The find's answer to `action` on the note the window shows, kept in `window`'s find.
    fn find_answer(
        &mut self,
        note: &str,
        action: &str,
        arguments: &serde_json::Value,
    ) -> serde_json::Value {
        let address = ui::tilo_actions::ActionAddress::new(note, action).encode();
        answered_json(self.invoke_doing(&address, arguments))
    }
}

/// Find in an open note counts its matches and steps through them; replacing all of them is one
/// change, one step to undo.
#[test]
fn replace_all_is_one_change_and_one_undo() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    super::new_note(&mut session, "Cargo");
    session
        .window
        .type_text("Ship the boat. Ship the crew. Ship the cargo.");
    session.settle();
    assert_eq!(
        super::body_text(&mut session),
        "Ship the boat. Ship the crew. Ship the cargo."
    );
    let note = session.shown_note();
    let found = session.find_answer(
        &note,
        "find",
        &serde_json::json!({ "query": "Ship", "window": "w1" }),
    );
    assert_eq!(found["total"], 3, "the note holds three: {found}");
    assert_eq!(found["current"], 1, "the first is the one it stands on");
    assert_eq!(found["acts_on"], "document", "{found}");
    let stepped = session.find_answer(
        &note,
        "find_step",
        &serde_json::json!({ "forward": true, "window": "w1" }),
    );
    assert_eq!(stepped["current"], 2, "the next match: {stepped}");

    let replaced = session.find_answer(
        &note,
        "replace_all",
        &serde_json::json!({ "with": "Launch", "window": "w1" }),
    );
    assert_eq!(replaced["total"], 0, "nothing matches after it: {replaced}");
    session.settle();
    assert_eq!(
        super::body_text(&mut session),
        "Launch the boat. Launch the crew. Launch the cargo.",
        "every match replaced"
    );
    // The replacement is one step: one undo takes every match back.
    session.window.chord(&["ctrl"], "z");
    session.settle();
    assert_eq!(
        super::body_text(&mut session),
        "Ship the boat. Ship the crew. Ship the cargo.",
        "one undo takes the whole replacement back"
    );
}

/// Two windows of one note find independently: what one typed, and the match it stands on, is
/// not the other's.
#[test]
fn two_windows_of_one_note_find_independently() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::notes();
    super::new_note(&mut session, "Cargo");
    session
        .window
        .type_text("Ship the boat. Ship the crew. Ship the cargo.");
    session.settle();
    let note = session.shown_note();
    let first = session.find_answer(
        &note,
        "find",
        &serde_json::json!({ "query": "Ship", "window": "w1" }),
    );
    assert_eq!(first["total"], 3, "{first}");
    let second = session.find_answer(
        &note,
        "find",
        &serde_json::json!({ "query": "boat", "window": "w2" }),
    );
    assert_eq!(second["total"], 1, "the other window's words: {second}");

    // The first window's find is still its own: its words and its match.
    let step = session.find_answer(
        &note,
        "find_step",
        &serde_json::json!({ "forward": true, "window": "w1" }),
    );
    assert_eq!(step["total"], 3, "the first window's words: {step}");
    assert_eq!(step["current"], 2, "and its own match: {step}");
    // And the second's is its own too, one match, which a step keeps.
    let step = session.find_answer(
        &note,
        "find_step",
        &serde_json::json!({ "forward": true, "window": "w2" }),
    );
    assert_eq!(step["total"], 1, "{step}");
    assert_eq!(step["current"], 1, "{step}");

    // Closing one window's find leaves the other's alone.
    session.find_answer(&note, "find_close", &serde_json::json!({ "window": "w2" }));
    let step = session.find_answer(
        &note,
        "find_step",
        &serde_json::json!({ "forward": true, "window": "w1" }),
    );
    assert_eq!(step["total"], 3, "the first window still finds: {step}");
}
