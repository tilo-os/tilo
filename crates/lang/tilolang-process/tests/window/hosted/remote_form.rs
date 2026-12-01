//! Remote's connection form: what the person types into it is what it holds, letter after
//! letter, and the window offers the way to it once.

use super::*;

/// The window's text fields: each one's name and the value it shows.
fn fields(session: &mut Session) -> Vec<(Option<String>, Option<String>)> {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| node.role() == ui::accesskit::Role::TextInput)
        .map(|(_, node)| {
            (
                node.label().map(str::to_owned),
                node.value().map(str::to_owned),
            )
        })
        .collect()
}

/// Press the text field named `name` where it stands, so the keyboard types into it.
fn press_field(session: &mut Session, name: &str) {
    let shown = fields(session);
    let rect = session
        .window
        .a11y()
        .into_iter()
        .find(|(_, node)| {
            node.role() == ui::accesskit::Role::TextInput
                && node.label().map(str::trim) == Some(name)
                && node.bounds().is_some()
        })
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("the window draws no field named {name:?}: {shown:?}"));
    session.window.click_at(
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    );
    session.settle();
}

/// Type `word` into the field named `name`, as a person does: press it, then type.
fn type_into(session: &mut Session, name: &str, word: &str) {
    press_field(session, name);
    session.window.type_text(word);
    session.settle();
}

#[test]
fn a_name_typed_into_the_tilo_device_form_is_kept_whole() {
    let mut session = Session::open("so.tilo.remote", "ada", Window::live);
    // A first connection, so the window's own bar offers the next one.
    session.window.press_named("Add connection");
    session.settle();
    type_into(&mut session, "Name", "Build box");
    type_into(&mut session, "Host", "build.lan");
    type_into(&mut session, "User", "ada");
    session.window.press_named("Save");
    session.settle();

    session.window.press_named("Add connection");
    session.settle();
    session.window.press_named("Tilo device");
    session.settle();
    // As a person and the walk do: press what is named "Name", then type.
    session.window.press_named("Name");
    session.settle();
    session.window.type_text("Studio");
    session.settle();
    let shown = fields(&mut session);
    assert!(
        shown
            .iter()
            .any(|(_, value)| value.as_deref() == Some("Studio")),
        "the name field holds every letter typed: {shown:?}"
    );
}

/// The buttons named `name` the window draws.
fn buttons(session: &mut Session, name: &str) -> usize {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| {
            node.role() == ui::accesskit::Role::Button
                && node.label().map(str::trim) == Some(name)
                && node.bounds().is_some()
        })
        .count()
}

/// An app whose own bar draws its "new" control on the primary action's key has one command
/// there: the bar does not place the primary beside it again, the palette lists the primary
/// once on that key, and the key opens the app's own form.
#[test]
fn the_apps_new_control_is_its_primary_once_in_the_bar_the_palette_and_on_its_key() {
    let mut session = Session::open("so.tilo.remote", "ada", Window::live);
    session.window.press_named("Add connection");
    session.settle();
    type_into(&mut session, "Name", "Build box");
    type_into(&mut session, "Host", "build.lan");
    type_into(&mut session, "User", "ada");
    session.window.press_named("Save");
    session.settle();

    // The app's own control is the primary: one button by its one label, and none beside it.
    assert_eq!(buttons(&mut session, "Add connection"), 1);
    assert_eq!(
        buttons(&mut session, "Add connection…"),
        0,
        "the bar places the primary beside the app's own control"
    );
    // What a person's palette lists: the package's own row of the same action is the one an
    // agent or a script names.
    let on_new: Vec<String> = session
        .hosted()
        .view()
        .expect("the window is connected")
        .actions()
        .into_iter()
        .filter(|action| action.contract.audience() != ui::tilo_actions::Audience::Agents)
        .filter(|action| {
            (action.state.shortcut.as_deref()).is_some_and(|key| key.eq_ignore_ascii_case("ctrl+n"))
        })
        .map(|action| action.action_label)
        .collect();
    assert_eq!(
        on_new,
        ["Add connection…"],
        "the palette lists one command on the key, marked as the form it opens"
    );

    session.window.chord(&["ctrl"], "n");
    session.settle();
    assert!(
        fields(&mut session)
            .iter()
            .any(
                |(name, value)| name.as_deref().map(str::trim) == Some("Name")
                    && value.as_deref() == Some("")
            ),
        "the key opens the app's own form, empty: {:?}",
        fields(&mut session)
    );
}
