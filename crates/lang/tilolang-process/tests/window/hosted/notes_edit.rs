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
    session.a11y_labels()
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

/// A screen reader's double tap on New sub-note is the person's own touch, for that activation
/// only: the app activating the item itself afterwards asks, and so does a second time.
#[test]
fn a_screen_reader_double_tap_makes_a_sub_note_and_names_no_later_activation() {
    use ui::winit::event::TouchPhase::{Ended, Moved, Started};
    let _settled = ui::motion::testing::settled();
    let mut session = Session::open(NOTES, "ada", Window::live);
    let new_note = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(new_note.0, new_note.1);
    session.settle();
    session.window.press_named("File");
    session.settle();
    let reader = tilo_ui_base::screen_reader::ScreenReader::new();
    session.window.app().set_screen_reader(Some(reader));
    // A finger explores onto the item, then two quick taps activate it; with `key`, the person
    // presses a key before the second tap lifts.
    let zero = tilo_process_services::time::now();
    let double_tap = |session: &mut Session, from: u64, key: bool| {
        let rect = session.window.menu_item("New sub-note").unwrap().1;
        let rect = rect.bounds().unwrap();
        let x = f64::midpoint(rect.x0, rect.x1);
        let y = f64::midpoint(rect.y0, rect.y1);
        let at = |ms| zero + std::time::Duration::from_millis(from + ms);
        let explore = [(1, Started, 0), (1, Moved, 400), (1, Ended, 450)];
        let taps = [(2, Started, 900), (2, Ended, 950), (3, Started, 1_050)];
        for (finger, phase, ms) in explore.into_iter().chain(taps) {
            let dx = if phase == Moved { 20.0 } else { 0.0 };
            session.window.touch((finger, phase), (x + dx, y), at(ms));
        }
        if key {
            session
                .window
                .press_key(ui::winit::keyboard::NamedKey::Shift);
        }
        session.window.touch((3, Ended), (x, y), at(1_100));
        session.settle();
    };
    double_tap(&mut session, 0, false);
    assert_eq!(
        tilo_ui_base::press::current(),
        None,
        "the touch names nothing later"
    );
    assert!(session.asked().is_empty(), "asked: {:?}", session.asked());
    assert_eq!(session.titles().len(), 2, "made: {:?}", session.titles());
    for asks in 1..=2 {
        let file = session.window.node_named("File").expect("the File menu").0;
        session
            .window
            .a11y_action(file, &ui::a11y::Action::Activate);
        session.settle();
        let app = session.window.app();
        app.refresh_semantic_tree();
        let id = app
            .semantic_tree()
            .iter()
            .find(|node| {
                node.role == ui::a11y::Role::MenuItem
                    && node.bounds.is_some()
                    && node.answers_to("New sub-note")
            })
            .map(|node| node.id.clone());
        let id = id.expect("File shows New sub-note");
        app.invoke_semantic_action(&id, "activate", None)
            .expect("the activation runs");
        session.settle();
        assert_eq!(session.asked().len(), asks, "the app's activation asks");
    }
    // A key between the taps: the double tap names neither press, and asks.
    let file = session.window.node_named("File").expect("the File menu").0;
    session
        .window
        .a11y_action(file, &ui::a11y::Action::Activate);
    session.settle();
    double_tap(&mut session, 10_000, true);
    assert_eq!(
        session.titles().len(),
        2,
        "the interrupted tap cannot create a note"
    );
    assert_eq!(session.asked().len(), 3, "the double tap after a key asks");
    let asks = session.asked();
    assert!(asks.iter().all(|action| action == &asks[0]));
    assert_eq!(tilo_ui_base::press::current(), None);
}
