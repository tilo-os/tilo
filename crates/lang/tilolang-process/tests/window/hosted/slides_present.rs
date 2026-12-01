//! A deck presented full screen, stepped through and blanked, as a person presenting it does: the
//! presentation's toolbar is built again under the full screen as each press changes what it
//! offers, and the window keeps drawing it.

use super::{Session, Window};

const SLIDES: &str = "so.tilo.slides";

/// The shell presses the control `name` of the window's content, as the session presses the
/// control a walk names: over the window's own host connection, never through its pointer.
fn press_from_the_shell(session: &mut Session, name: &str) {
    let message = ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
        name: name.to_owned(),
        role: format!("{:?}", ui::accesskit::Role::Button),
        identity: None,
        action: ui::window_targets::TargetAction::Activate,
        after_input: None,
        // The serial the compositor issues the window for the person's press, as the session
        // names it with every press it makes for them.
        press: Some(1),
    };
    match &mut session.window {
        Window::Harness(window) => window.app_mut().test_deliver_host_message(message),
        Window::Live(app) => app.test_deliver_host_message(message),
    }
    session.settle();
}

/// Whether the window draws a control named `name`.
fn shows(session: &mut Session, name: &str) -> bool {
    session
        .window
        .a11y()
        .into_iter()
        .any(|(_, node)| node.label().map(str::trim) == Some(name))
}

/// Present, step on and back, blank the screen and bring it back, and show the presenter's view:
/// each press builds the presentation's toolbar again under the full screen.
#[test]
fn a_presented_deck_steps_and_blanks_under_its_full_screen() {
    let mut session = Session::open(SLIDES, "ada", Window::live);
    session.settle();
    press_from_the_shell(&mut session, "Add slide");
    press_from_the_shell(&mut session, "Present");
    assert!(shows(&mut session, "Next"), "the deck is presented");
    for press in ["Next", "Previous", "Black", "Black", "Presenter"] {
        press_from_the_shell(&mut session, press);
        session.window.frame();
    }
    assert!(
        shows(&mut session, "Next"),
        "the presentation still stands after it was blanked and shown again"
    );
}
