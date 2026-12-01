//! A row a person adds to a contact is drawn at once and takes the keyboard, so what they type
//! next goes into it rather than into the field they were in before.

use super::*;

/// What a mailbox's address field is named: the field of the mailbox it edits.
const MAILBOX: &str = "Value";

/// The window's text fields, each its accessible name or placeholder and the value it shows,
/// and which one holds the keyboard.
fn fields(session: &mut Session) -> (Vec<(String, String)>, Option<String>) {
    let Window::Live(app) = &mut session.window else {
        panic!("the contact's card is read from a live window");
    };
    let update = app.build_a11y_tree_update(1.0);
    let mut focused = None;
    let mut shown = Vec::new();
    for (id, node) in &update.nodes {
        if node.role() != ui::accesskit::Role::TextInput {
            continue;
        }
        let name = node.label().unwrap_or_default().trim().to_owned();
        let value = node.value().unwrap_or_default().to_owned();
        if *id == update.focus {
            focused = Some(name.clone());
        }
        shown.push((name, value));
    }
    (shown, focused)
}

/// Press where the window draws the control named `name` (of `role`, when one is named).
fn press_drawn(session: &mut Session, name: &str, role: Option<ui::accesskit::Role>) {
    let nodes = session.window.a11y();
    let rect = nodes
        .iter()
        .filter(|(_, node)| {
            (node.label().map(str::trim) == Some(name)
                || node.placeholder().map(str::trim) == Some(name))
                && role.is_none_or(|role| node.role() == role)
        })
        .find_map(|(_, node)| node.bounds())
        .unwrap_or_else(|| {
            let shown: Vec<_> = nodes
                .iter()
                .filter_map(|(_, node)| {
                    Some((node.role(), node.label()?.to_owned(), node.bounds()))
                })
                .collect();
            panic!("the window draws no {name:?}: {shown:?}")
        });
    session.window.click_at(
        f64::midpoint(rect.x0, rect.x1),
        f64::midpoint(rect.y0, rect.y1),
    );
    session.settle();
}

// USER REQUIREMENT: pressing Add email on a contact shows the new mailbox's field and puts the
// keyboard in it: the address typed next is the mailbox's, never more letters of the name.
#[test]
fn an_added_mailbox_takes_the_keyboard_and_what_is_typed_next() {
    let mut session = Session::open("so.tilo.contacts", "ada", Window::live);
    // The list's own field that names a new contact, as the walk types into it.
    press_drawn(
        &mut session,
        "New contact",
        Some(ui::accesskit::Role::TextInput),
    );
    session.settle();
    session.window.type_text("Ada Lovelace");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    press_drawn(&mut session, "Ada Lovelace", None);
    session.settle();
    let (before, _) = fields(&mut session);
    let mailboxes =
        |shown: &[(String, String)]| shown.iter().filter(|(name, _)| name == MAILBOX).count();

    press_drawn(&mut session, "Add email", None);
    session.settle();
    let (shown, focused) = fields(&mut session);
    assert_eq!(
        mailboxes(&shown),
        mailboxes(&before) + 1,
        "the new mailbox's field is drawn once the press ran: {shown:?}"
    );
    assert_eq!(
        focused.as_deref(),
        Some(MAILBOX),
        "the new mailbox's field holds the keyboard: {shown:?}"
    );

    session.window.type_text("ada@example.org");
    session.settle();
    let (shown, _) = fields(&mut session);
    assert!(
        shown
            .iter()
            .any(|(name, value)| name == MAILBOX && value == "ada@example.org"),
        "the address is the new mailbox's: {shown:?}"
    );
    assert!(
        !shown.iter().any(|(_, value)| value.contains("Lovelaceada")),
        "no letter of the address went into the name: {shown:?}"
    );

    // The person goes on to the next field, as the walk does: the keyboard follows their click,
    // and the new mailbox keeps only its address.
    press_drawn(
        &mut session,
        "Organization",
        Some(ui::accesskit::Role::TextInput),
    );
    session.window.type_text("Analytical Engines");
    session.settle();
    let (shown, focused) = fields(&mut session);
    assert!(
        shown
            .iter()
            .any(|(name, value)| name == MAILBOX && value == "ada@example.org"),
        "the mailbox keeps only its address once the person clicked on: {shown:?} ({focused:?})"
    );
    assert!(
        shown
            .iter()
            .any(|(name, value)| name != MAILBOX && value == "Analytical Engines"),
        "what is typed after the click is the field clicked: {shown:?} ({focused:?})"
    );
}

/// The shell presses the control `name` of `role` in the window's content, as it presses the one a
/// walk names: over the window's own host connection.
fn press_from_the_shell(session: &mut Session, name: &str, role: ui::accesskit::Role) {
    let message: ui::floating_surface::FloatingSurfaceHostMessage =
        serde_json::from_value(serde_json::json!({
            "type": "press_target",
            "name": name,
            "role": format!("{role:?}"),
            "action": "activate",
        }))
        .expect("a press the shell sends");
    match &mut session.window {
        Window::Harness(window) => window.app_mut().test_deliver_host_message(message),
        Window::Live(app) => app.test_deliver_host_message(message),
    }
    session.settle();
}

/// The names the window's list rows go by.
fn rows(session: &mut Session) -> Vec<String> {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| node.role() == ui::accesskit::Role::ListItem)
        .filter_map(|(_, node)| Some(node.label()?.trim().to_owned()))
        .collect()
}

// USER REQUIREMENT: a contact the person makes a favorite is listed under Favorites.
#[test]
fn a_favorite_is_listed_under_favorites() {
    let mut session = Session::open("so.tilo.contacts", "ada", Window::live);
    press_drawn(
        &mut session,
        "New contact",
        Some(ui::accesskit::Role::TextInput),
    );
    session.window.type_text("Ada Lovelace");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    press_drawn(&mut session, "Ada Lovelace", None);
    press_from_the_shell(&mut session, "Favorite", ui::accesskit::Role::Button);
    press_from_the_shell(&mut session, "Favorites", ui::accesskit::Role::ListItem);
    let listed = rows(&mut session);
    assert!(
        listed.iter().any(|row| row == "Ada Lovelace"),
        "the favorite is listed under Favorites: {listed:?}"
    );
}
