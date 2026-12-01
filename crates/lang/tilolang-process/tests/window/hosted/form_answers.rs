//! A question a press raises takes the keyboard in its field: what the person types right after
//! the press, before the field holds the keyboard, is that field's, never the one the keyboard was
//! in.

use super::*;

/// The text the window's form field `name` shows, when it draws one.
fn field_value(session: &mut Session, name: &str) -> Option<String> {
    session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| {
            node.role() == ui::accesskit::Role::TextInput
                && node.label().map(str::trim) == Some(name)
        })
        .and_then(|(_, node)| node.value().map(str::to_owned))
}

/// Whether the control the window's keyboard is in is the one named `name`.
fn keyboard_is_on(session: &mut Session, name: &str) -> bool {
    let focused = match &mut session.window {
        Window::Harness(window) => window.a11y_focus(),
        Window::Live(app) => {
            let update = app.build_a11y_tree_update(1.0);
            let focus = update.focus;
            update.nodes.into_iter().find(|(id, _)| *id == focus)
        }
    };
    focused.is_some_and(|(_, node)| node.label().map(str::trim) == Some(name))
}

/// The person presses a task's "Pick date…", which asks until when, and types the day at once —
/// faster than the question's field takes the keyboard. Every key is the question's field's.
fn typed_into_the_question(session: &mut Session) {
    let surface = package(package_of(TASKS))
        .surface()
        .expect("the package has a surface");
    collab_types::app_surface::register_package(TASKS, &surface);
    session.settle();
    // A task in the list, and its menu open on the row.
    choose(session, "New task");
    session.window.type_text("Water the plants");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    session.window.show_context_menu("Water the plants");
    session.settle();
    session.window.press_named("Plan");
    session.settle();
    // The press that asks until when, and the answer typed at once.
    session.window.press_named("Pick date…");
    session.window.type_text("tomorrow");
    session.settle();
    assert_eq!(
        field_value(session, "Due").as_deref(),
        Some("tomorrow"),
        "every key typed after the press landed in the question's field: {:?}",
        session
            .window
            .a11y()
            .into_iter()
            .map(|(_, node)| format!("{:?} {:?} {:?}", node.role(), node.label(), node.value()))
            .collect::<Vec<_>>()
    );
    assert!(
        keyboard_is_on(session, "Due"),
        "the question's field holds the keyboard"
    );
}

#[test]
fn keys_typed_right_after_a_press_that_asks_a_question_land_in_its_field() {
    let _settled = ui::motion::testing::settled();
    typed_into_the_question(&mut Session::tasks());
}

#[test]
fn keys_typed_right_after_a_press_that_asks_a_question_land_in_its_field_in_the_live_window() {
    let _settled = ui::motion::testing::settled();
    typed_into_the_question(&mut Session::live_tasks());
}
