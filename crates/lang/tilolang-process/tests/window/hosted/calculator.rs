//! The Calculator's pane of earlier calculations at a window a person presses quickly: the keys of
//! calculations pressed one after another, faster than the window's frames, as a hand or a tool
//! presses them. Each calculation a key worked out stands in the pane once the window settles,
//! whatever the presses that came after it in the same go.

use super::{Session, Window};

const CALCULATOR: &str = "so.tilo.calculator";

/// The centre of the control the window draws named `name`.
fn centre(session: &mut Session, name: &str) -> (f64, f64) {
    let (_, node) = session
        .window
        .node_named(name)
        .unwrap_or_else(|| panic!("the window draws no {name:?}"));
    let rect = node.bounds().expect("the key is laid out");
    (
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    )
}

/// Whether the window draws `name` with room on the window.
fn drawn(session: &mut Session, name: &str) -> bool {
    session
        .window
        .node_named(name)
        .and_then(|(_, node)| node.bounds())
        .is_some_and(|b| b.x1 > b.x0 && b.y1 > b.y0)
}

/// The keys `keys` clicked one after another with no frame between them, then the window
/// settled.
fn clicked(session: &mut Session, keys: &[&str]) {
    let at: Vec<(f64, f64)> = keys.iter().map(|key| centre(session, key)).collect();
    for (x, y) in at {
        session.window.click_at(x, y);
    }
    session.settle();
}

/// The key of the button labelled `label` in what the window shows.
fn button(session: &mut Session, label: &str) -> String {
    let tree = session
        .hosted()
        .view()
        .and_then(tilo_app_window::AppWindow::root_tree)
        .expect("the window shows the calculator");
    super::find(&tree, &|node| {
        node.kind == "ui.Button"
            && node
                .props
                .get("label")
                .map(tilo_app_window::reconcile::display)
                .as_deref()
                == Some(label)
    })
    .unwrap_or_else(|| panic!("the window shows no button {label:?}"))
    .key
    .clone()
}

/// The presses of `keys` the window hands the instance in one go, as it does for a hand quicker
/// than its frames, then the window settled.
fn burst(session: &mut Session, keys: &[&str]) {
    let keys: Vec<String> = keys.iter().map(|key| button(session, key)).collect();
    let view = session.hosted().view().expect("the window is connected");
    for key in keys {
        view.act(tilo_app_window::reconcile::UiEvent::Fire(
            key,
            "press".to_owned(),
            None,
            None,
        ));
    }
    session.settle();
}

/// The Calculator walk's calculations at the live window: each `=` clicked together with the keys
/// of the next calculation, before the window drew what it worked out.
#[test]
fn keys_clicked_faster_than_frames_fill_the_pane_of_earlier_calculations() {
    let mut session = Session::open(CALCULATOR, "ada", Window::live);
    // `=` is drawn enabled once what is typed is a calculation, so the window has drawn the last
    // key before it is pressed; what follows it goes in the same go.
    clicked(&mut session, &["AC", "7", "×", "8"]);
    clicked(&mut session, &["=", "AC", "sin", "π", "÷", "6", ")"]);
    clicked(&mut session, &["=", "AC", "5", "!"]);
    clicked(&mut session, &["="]);
    for row in ["7*8", "sin(pi/6)", "5!"] {
        assert!(
            drawn(&mut session, row),
            "{row} stands in the pane of earlier calculations"
        );
    }
}

/// Two calculations' presses handed to the instance in one go: the pane lists both.
#[test]
fn one_go_of_presses_fills_the_pane_of_earlier_calculations() {
    let mut session = Session::new(CALCULATOR, "ada");
    burst(
        &mut session,
        &["AC", "7", "×", "8", "=", "AC", "5", "!", "="],
    );
    assert!(drawn(&mut session, "7*8"), "the first calculation stands");
    assert!(drawn(&mut session, "5!"), "the second joins it");
    burst(&mut session, &["AC", "9", "−", "4", "="]);
    for row in ["7*8", "5!", "9-4"] {
        assert!(drawn(&mut session, row), "{row} stands in the pane");
    }
}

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

/// What the window's expression field holds, as assistive technology reads it: the field the
/// person types in, named by the hint it shows while it holds nothing.
fn expression(session: &mut Session) -> String {
    session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| {
            [node.label(), node.description()]
                .into_iter()
                .flatten()
                .any(|said| said.trim() == "Type a calculation")
        })
        .and_then(|(_, node)| node.value().map(str::to_owned))
        .unwrap_or_default()
}

/// A person presses Clear and then 7 on the calculator's keys in that order, and the 7 lands
/// after the Clear: the field holds 7*8 once × and 8 follow, never a calculation missing its
/// first digit because the window had not drawn what Clear left when 7 arrived.
#[test]
fn a_key_pressed_right_after_clear_lands_after_it() {
    let mut session = Session::new(CALCULATOR, "ada");
    session.settle();
    // 9 stands in the field, so Clear changes what the window shows.
    press_from_the_shell(&mut session, "9");
    session.settle();
    assert_eq!(
        expression(&mut session),
        "9",
        "the field holds the key pressed"
    );

    // Clear is pressed and the app runs it while the window has not drawn what it left; the
    // keys after it are pressed at the tree the window last drew, as a hand faster than frames.
    press_from_the_shell(&mut session, "AC");
    session.window.frame();
    session.settle_host();
    press_from_the_shell(&mut session, "7");
    session.window.frame();
    session.settle_host();
    press_from_the_shell(&mut session, "×");
    session.window.frame();
    session.settle_host();
    press_from_the_shell(&mut session, "8");
    session.settle();

    assert_eq!(
        expression(&mut session),
        "7*8",
        "the field holds the calculation the keys make, in the order they were pressed"
    );
}
