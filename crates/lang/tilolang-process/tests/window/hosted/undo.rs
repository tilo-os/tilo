//! The window's system Edit actions: its instance says whether Undo and Redo would take back or
//! bring back a step of the person's, and the window offers them as it says.

use super::*;

/// Whether the window's host commands offer `action` (`undo`, `redo`) of the system Edit
/// resource as available: what an agent or a script calls at `tilo.host:edit`.
fn edit_available(session: &mut Session, action: &str) -> Option<bool> {
    session
        .window
        .app()
        .host_commands(false)
        .into_iter()
        .find(|command| {
            let address = command.binding.address();
            address.resource == "tilo.host:edit" && address.action == action
        })
        .map(|command| command.enabled)
}

#[test]
fn a_note_window_offers_the_undo_its_instance_can_take_back() {
    let _settled = ui::motion::testing::settled();
    let mut session = Session::live_notes();
    // The notebook's root was made when the window opened, which is no step of the person's: the
    // window offers Undo, and it has nothing of hers to take back.
    assert_eq!(
        edit_available(&mut session, "undo"),
        Some(false),
        "a window just opened offers Undo with nothing of the person's to take back"
    );
    assert_eq!(
        edit_available(&mut session, "redo"),
        Some(false),
        "and nothing to bring back"
    );
    // The person makes a note and types its title: their step, which their Undo takes back.
    let plus = session.control(&session.doing("Notebook", "new_note"));
    session.window.click_at(plus.0, plus.1);
    session.settle();
    session.window.type_text("Groceries");
    session.settle();
    assert_eq!(
        edit_available(&mut session, "undo"),
        Some(true),
        "what the person typed is a step their Undo takes back"
    );
    assert_eq!(
        edit_available(&mut session, "redo"),
        Some(false),
        "and nothing stands to bring back"
    );
}
