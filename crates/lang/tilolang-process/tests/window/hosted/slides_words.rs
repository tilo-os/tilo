//! The words' menu a slide's text opens from the keyboard, at the live window a walk drives: the
//! chord pressed straight after the shell pressed the text control reaches the box that press
//! made.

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
}

/// The labels of the menu items the window publishes to assistive technology.
fn menu_items(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| node.role() == ui::accesskit::Role::MenuItem)
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect()
}

/// A person presses Text from the shell and the chord at once, before the window drew the box
/// the press made: the chord reaches the box, and the words' menu opens inside the window.
#[test]
fn a_chord_pressed_straight_after_the_shells_press_opens_the_words_menu() {
    let mut session = Session::open(SLIDES, "ada", Window::live);
    session.settle();
    press_from_the_shell(&mut session, "Add slide");
    session.settle();
    press_from_the_shell(&mut session, "Text");
    // The box the press made stands and takes the keyboard; the chord lands in it.
    session.settle();
    session
        .window
        .press_key_shifted(ui::winit::keyboard::NamedKey::F10);
    session.settle();

    for row in ["Bold", "Italic", "Bulleted list", "Numbered list"] {
        let shown = session.window.menu_item(row);
        let bounds = shown
            .as_ref()
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| {
                panic!(
                    "{row:?} stands in the words' menu, which holds {:?}",
                    menu_items(&mut session)
                )
            });
        // What the session's shell lists is the part of the row the window draws: a row wholly
        // outside the window stands nowhere.
        assert!(
            bounds.x0 >= 0.0 && bounds.y0 >= 0.0 && bounds.x1 <= 1280.0 && bounds.y1 <= 800.0,
            "{row:?} stands where the window shows it: {bounds:?}"
        );
    }
}

/// The controls the window publishes to assistive technology, by name.
fn shown_names(session: &mut Session) -> Vec<String> {
    let mut names: Vec<String> = session
        .window
        .a11y()
        .into_iter()
        .filter_map(|(_, node)| node.label().map(|label| label.trim().to_owned()))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Pressing Present from the shell opens the presenter's view in the window it stands in: the
/// slide, the next one, and the toolbar that moves through the deck, which the walk reaches the
/// deck's next slide by.
#[test]
fn pressing_present_shows_the_presenters_toolbar_with_next() {
    let mut session = Session::open(SLIDES, "ada", Window::live);
    session.settle();
    press_from_the_shell(&mut session, "Present");
    session.settle();

    assert!(
        session.window.node_named("Next").is_some(),
        "the presenter's view offers Next: {:?}",
        shown_names(&mut session)
    );
    assert!(
        session.window.node_named("Previous").is_some(),
        "the presenter's view offers Previous: {:?}",
        shown_names(&mut session)
    );
}

/// The reference's own close shuts it and the deck stands as it was: the window the reference is
/// read in never goes with it, though the window's own Close goes by the same words.
#[test]
fn the_references_close_shuts_it_and_the_deck_stays() {
    use ui::accesskit::Role;
    let mut session = Session::open(SLIDES, "ada", Window::live);
    session.settle();
    press_from_the_shell(&mut session, "Help");
    session.settle();
    assert!(
        session
            .window
            .a11y()
            .iter()
            .any(|(_, node)| node.role() == Role::Dialog),
        "the reference opens: {:?}",
        shown_names(&mut session)
    );
    // The close the reference's footer shows: the open dialog's control answers a press by the
    // words before any chrome behind it that goes by the same ones.
    press_from_the_shell(&mut session, "Close");
    session.settle();
    assert!(
        !session
            .window
            .a11y()
            .iter()
            .any(|(_, node)| node.role() == Role::Dialog),
        "the reference's close shuts it: {:?}",
        shown_names(&mut session)
    );
    assert!(
        session.window.node_named("Add slide").is_some(),
        "the deck stands as it was: {:?}",
        shown_names(&mut session)
    );
}

/// Blanking the screen to black and back keeps the window standing: the speaker's toolbar does
/// not hold a layout node the blanked view took away.
#[test]
fn blanking_the_presentation_keeps_the_window_standing() {
    let mut session = Session::open(SLIDES, "ada", Window::live);
    session.settle();
    press_from_the_shell(&mut session, "Present");
    session.settle();
    press_from_the_shell(&mut session, "Black");
    session.settle();
    assert!(
        session.window.node_named("End").is_some(),
        "the speaker's controls stand while the screen is black: {:?}",
        shown_names(&mut session)
    );
    press_from_the_shell(&mut session, "Black");
    session.settle();
    assert!(
        session.window.node_named("Next").is_some(),
        "the deck stands again once the screen is back: {:?}",
        shown_names(&mut session)
    );
}
