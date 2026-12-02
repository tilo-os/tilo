//! A press that needs the person's yes in a window on a device that proves no press there (a
//! phone's own): the call waits as their asked record, which their computer's shell shows, and
//! the window says where to answer it there. Their answer runs the press, and the window shows
//! what it did.

use super::*;
use crate::change_marks::settle;

const ASKING: &str = "so.tilo.lang.asking";
const ANSWER: &str = "Answer this on a computer.";

/// Whether the window says `text` anywhere.
fn says(session: &mut Session, text: &str) -> bool {
    session
        .window
        .a11y()
        .into_iter()
        .any(|(_, node)| node.label().is_some_and(|label| label.trim() == text))
}

/// Whether the window says where the question is answered: on its bar's notice, standing in the
/// desktop's bar, or in the window itself.
fn says_to_answer_elsewhere(session: &mut Session) -> bool {
    ui::window_toolbar::notice().is_some_and(|notice| notice.text == ANSWER)
        || says(session, ANSWER)
}

// USER REQUIREMENT: on a phone, a press of what confirms does not run there: the window says to
// answer on a computer, and the call waits as the person's asked record until they do.
#[test]
fn a_question_a_phone_cannot_ask_says_where_to_answer_it() {
    let mut session = Session::answering_elsewhere(ASKING, "ada");
    session.window.harness().present_in_window_bar();
    assert!(says(&mut session, "Page"), "the desk is drawn");
    session.window.press_named("Shred");
    settle(&mut session);
    assert!(
        !says(&mut session, "Page Shredded"),
        "nothing is shredded without the yes"
    );
    if !says_to_answer_elsewhere(&mut session) {
        let labels: Vec<String> = session
            .window
            .a11y()
            .into_iter()
            .filter_map(|(_, node)| node.label().map(str::to_owned))
            .collect();
        panic!(
            "the window says where to answer the question: labels {labels:?}, toolbar {:?}, asks {}",
            ui::window_toolbar::notice().map(|notice| notice.text),
            session.asks.len()
        );
    }
    assert_eq!(
        session.allow_asked(),
        1,
        "the question waits as the person's asked record"
    );
    settle(&mut session);
    assert!(
        says(&mut session, "Page Shredded"),
        "their answer, made elsewhere, ran the press"
    );
}
