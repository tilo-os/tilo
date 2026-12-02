//! A window on a device with no workspace, as a phone nobody signed in to runs it, decides its
//! calls as its person's own workspace would: a press the compositor proves is the person's,
//! what it confirms waits for their yes, and with nothing to ask them through it does not run
//! and the window says how to go on. A call no press proves is its caller's, never theirs.

use super::*;
use crate::change_marks::settle;

const ASKING: &str = "so.tilo.lang.asking";
const SIGN_IN: &str = "This needs your OK. Sign in to allow it.";

/// Whether the window says `text` anywhere.
fn says(session: &mut Session, text: &str) -> bool {
    session
        .window
        .a11y()
        .into_iter()
        .any(|(_, node)| node.label().is_some_and(|label| label.trim() == text))
}

/// Whether the window tells the person how to allow what did not run: on its bar's notice,
/// standing in the desktop's bar, or in the window itself.
fn says_to_sign_in(session: &mut Session) -> bool {
    ui::window_toolbar::notice().is_some_and(|notice| notice.text == SIGN_IN)
        || says(session, SIGN_IN)
}

// USER REQUIREMENT: on a phone nobody signed in to, the person's own press of what confirms
// (a shredding that copies out first, which nothing takes back) does not run: the window says
// how to allow it, and nothing goes to a dispatch that is not there.
#[test]
fn a_press_that_confirms_says_to_sign_in_and_runs_nothing() {
    let mut session = Session::local(ASKING, "ada");
    session.window.harness().present_in_window_bar();
    assert!(says(&mut session, "Page"), "the desk is drawn");
    session.window.press_named("Shred");
    settle(&mut session);
    assert!(
        !says(&mut session, "Page Shredded"),
        "nothing is shredded without the yes"
    );
    assert!(
        says_to_sign_in(&mut session),
        "the window says how to go on"
    );
    assert!(
        session.sent.borrow().is_empty(),
        "nothing went to a dispatch that is not there"
    );
}

// USER REQUIREMENT: the same press in a workspace is kept as the person's asked record, and
// runs once they say yes.
#[test]
fn the_same_press_in_a_workspace_asks_and_runs_on_the_yes() {
    let mut session = Session::new(ASKING, "ada");
    session.window.press_named("Shred");
    settle(&mut session);
    assert!(
        !says(&mut session, "Page Shredded"),
        "nothing is shredded before the yes"
    );
    assert_eq!(session.allow_asked(), 1, "the press is asked");
    settle(&mut session);
    assert!(says(&mut session, "Page Shredded"), "the yes ran the press");
}

// USER REQUIREMENT: the person's own press of what reaches outside but takes nothing away is
// their yes, with no workspace as in one: it runs at once.
#[test]
fn a_press_that_reaches_outside_runs_as_in_a_workspace() {
    for mut session in [Session::local(ASKING, "ada"), Session::new(ASKING, "ada")] {
        session.window.press_named("Copy out");
        settle(&mut session);
        assert!(says(&mut session, "Page Copied"), "the press ran");
        assert_eq!(session.allow_asked(), 0, "nothing was asked");
    }
}

// USER REQUIREMENT: a call no press of the person's proves (a screen reader's, a program's act
// on the window) is not theirs: on a window with no workspace, what reaches outside does not run
// on it, though it takes nothing away and their own press would run it.
#[test]
fn an_unproven_call_that_reaches_outside_runs_nothing() {
    let mut session = Session::local(ASKING, "ada");
    session.window.harness().present_in_window_bar();
    // A screen reader's activation carries no compositor serial: the call is no press.
    let node = session
        .window
        .node_named("Copy out")
        .expect("the window draws Copy out")
        .0;
    session
        .window
        .a11y_action(node, &ui::a11y::Action::Activate);
    settle(&mut session);
    assert!(
        !says(&mut session, "Page Copied"),
        "nothing went out on a call no press proves"
    );
    assert!(
        says_to_sign_in(&mut session),
        "the window says how to go on"
    );
    assert!(session.sent.borrow().is_empty());
}
