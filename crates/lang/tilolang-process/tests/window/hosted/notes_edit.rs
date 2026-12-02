//! A note an agent edits through the action that changes one paragraph: the window draws the
//! note as the record stands, so the heading the agent wrote is the one the person reads.

use super::{Session, Window};

use super::NOTES;

/// The note the person wrote in, as the notebook holds it now.
fn the_note(session: &Session) -> tilolang_tilo::runtime::ResourceRef {
    let host = session.instance_host();
    let notebook = host.root_of(NOTES).expect("the notebook");
    let notes = host.runtime().read(&notebook, "notes").expect("the notes");
    let tilolang_tilo::runtime::Value::List(notes) = notes else {
        panic!("the notebook lists its notes: {notes:?}");
    };
    notes
        .into_iter()
        .rev()
        .find_map(|note| match note {
            tilolang_tilo::runtime::Value::Ref(note) => {
                Some(std::rc::Rc::unwrap_or_clone(note.target))
            }
            _ => None,
        })
        .expect("the note the person started")
}

/// Every label the window's tree says to a reader.
fn said(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect()
}

#[test]
fn a_notes_paragraph_an_agent_edits_is_drawn_again() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(NOTES, "ada", Window::in_harness);
    session.window.press_named("New note");
    session.settle();
    let title = session.field("title");
    session.window.click_at(title.0, title.1);
    session.settle();
    session.window.type_text("Trip to Lisbon");
    session.settle();
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session.window.type_text("Packing");
    session.settle();
    // The note's address as it is published: what an agent names it by.
    let note = the_note(&session);
    let address = tilolang_tilo::naming::resource_id(NOTES, &note.id_string());
    // The agent edits the note's first paragraph, outside the window: the action that changes
    // one paragraph, as the walk's call puts it.
    let agent = ui::tilo_actions::ActionInvoker::agent("task-1", "ada").acting_for("ada");
    let arguments = serde_json::json!({
        "block": format!("{address}#body.0"),
        "text": "## Packing list",
    });
    session
        .invoke(
            Some(agent),
            None,
            &address,
            "edit-block",
            arguments.as_object().expect("the edit's arguments"),
        )
        .expect("the agent's paragraph edit runs");
    session.settle();
    let said = said(&mut session);
    assert!(
        said.iter().any(|label| label == "Packing list"),
        "the window draws the paragraph the agent wrote: {said:?}"
    );
}

/// A person opens File and clicks New sub-note: the click is theirs, so the sub-note is made with
/// nothing asked, as any press of theirs runs the action at once.
#[test]
fn a_sub_note_clicked_in_the_file_menu_is_made_without_asking() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(NOTES, "ada", Window::live);
    let new_note = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(new_note.0, new_note.1);
    session.settle();
    session.window.press_named("File");
    session.settle();
    session.window.press_named("New sub-note");
    session.settle();
    assert!(
        session.asked().is_empty(),
        "the person's click asks nothing: {:?}",
        session.asked()
    );
    assert_eq!(
        session.titles().len(),
        2,
        "the sub-note stands beside its parent: {:?}",
        session.titles()
    );
}
