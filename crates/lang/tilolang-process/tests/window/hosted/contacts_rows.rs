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

/// Start with a name in the empty address book, as in the app walk.
fn new_contact() -> Session {
    let mut session = Session::open("so.tilo.contacts", "ada", Window::live);
    press_drawn(
        &mut session,
        "Contact name",
        Some(ui::accesskit::Role::TextInput),
    );
    session.window.type_text("Ada Lovelace");
    session
        .window
        .press_key(ui::winit::keyboard::NamedKey::Enter);
    session.settle();
    press_drawn(&mut session, "Ada Lovelace", None);
    session.settle();
    session
}

// USER REQUIREMENT: pressing Add email on a contact shows the new mailbox's field and puts the
// keyboard in it: the address typed next is the mailbox's, never more letters of the name.
#[test]
fn an_added_mailbox_takes_the_keyboard_and_what_is_typed_next() {
    let mut session = new_contact();
    press_drawn(&mut session, "Edit", Some(ui::accesskit::Role::Button));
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
    session.deliver_host_message(
        ui::floating_surface::FloatingSurfaceHostMessage::PressTarget {
            name: name.to_owned(),
            role: format!("{role:?}"),
            identity: None,
            action: ui::window_targets::TargetAction::Activate,
            after_input: None,
            press: None,
        },
    );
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
    let mut session = new_contact();
    press_from_the_shell(&mut session, "Favorite", ui::accesskit::Role::Button);
    press_from_the_shell(&mut session, "Favorites", ui::accesskit::Role::ListItem);
    let listed = rows(&mut session);
    assert!(
        listed.iter().any(|row| row == "Ada Lovelace"),
        "the favorite is listed under Favorites: {listed:?}"
    );
}

/// A batch changes the book and its job together. The next frame must not draw the previous
/// batch's progress over the new rows, even when the host is following the job too.
#[test]
fn the_window_follows_a_growing_book() {
    use std::fmt::Write as _;
    use tilolang_runtime::Value;

    let _motion = ui::motion::testing::settled();
    let content = tilolang_process::hosted::memory_content();
    Session::keeping_files_in(&content);
    let app = "so.tilo.contacts";
    let mut session = Session::in_window(app, "ada", (1080, 740));
    let address = format!("tl:{app}:{}", root_id(&session, app));
    let mut cards = String::new();
    for n in 0..768 {
        let name = match n {
            500 => "Ada",
            _ if n % 2 == 0 => "Åsa",
            _ => "bernard",
        };
        write!(
            cards,
            "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:{name} {n:04}\r\nEMAIL;TYPE=work:person{n}@example.org\r\nEND:VCARD\r\n"
        ).unwrap();
    }
    let hash = content.put(cards.as_bytes()).unwrap();
    let args = serde_json::json!({"file": {"hash": hash, "name": "Many.vcf"}});
    let actor = ui::tilo_actions::Acting::person("ada".to_owned());
    let invoker = ui::tilo_actions::ActionInvoker::admitted(&actor);
    session.queue_invocation(
        &actor.by,
        address.clone(),
        "import_vcard".to_owned(),
        Some(format!("{}{args}", ui::tilo_actions::ARGUMENTS_JSON_PREFIX)),
        Some(ui::tilo_actions::ActionContext::default().with_invoker(invoker)),
    );
    session.host.turn();
    session.window.frame();
    let host = session.instance_host();
    let root = session
        .instance()
        .instance()
        .view(tilo_render_protocol::patch::Level::Root)
        .unwrap();
    let mut previous = 0;
    let mut measured = false;
    while previous < 600 {
        let before = root.borrow().stats().root_runs;
        let ((), costs) = ui::tilo_actions::profiling::observe(|| {
            session.host.turn();
            session.window.frame();
        });
        let view = root.borrow();
        let tree = view.tree();
        let Some(Value::Int(count)) = tree
            .first_of_kind("ui.NavShell")
            .and_then(|n| n.props.get("overview_count"))
        else {
            panic!("the book shows its count")
        };
        assert!(*count > previous);
        // The visible rows stay put until Ada arrives. Once the book spans
        // several pages an append should only query the tail and the counts.
        if previous >= 400 && *count <= 500 {
            let queries: usize = costs
                .iter()
                .filter(|s| s.phase == "store.ask.query")
                .map(|s| s.calls)
                .sum();
            assert!(
                queries <= 3,
                "{queries} queries growing from {previous} to {count}"
            );
            measured = true;
        }
        previous = *count;
        let progress = tree
            .first_of_kind("ui.ProgressBar")
            .and_then(|n| n.props.get("label"));
        assert_eq!(progress, Some(&Value::text(format!("{count} cards"))));
        assert_eq!(
            view.stats().root_runs - before,
            1,
            "each batch reaches the window once"
        );
    }
    assert!(measured);
    // The window asks for a newly visible row when it gets its place.
    // Subsequent batches must show the answer even while the job runs.
    let listed = rows(&mut session);
    assert_eq!(listed.first().map(String::as_str), Some("Ada 0500"));
    assert_eq!(listed.get(1).map(String::as_str), Some("bernard 0001"));

    // The queued stop follows the batch already running. No later batch starts.
    assert!(host.runtime().step_jobs_waiting());
    session
        .invoke(None, None, &address, "stop_import", &serde_json::Map::new())
        .unwrap();
    assert!(!host.runtime().step_jobs_waiting());
    let view = root.borrow();
    assert!(view.tree().first_of_kind("ui.ProgressBar").is_none());
    let count = view
        .tree()
        .first_of_kind("ui.NavShell")
        .unwrap()
        .props
        .get("overview_count");
    assert!(matches!(count, Some(Value::Int(n)) if *n >= previous && *n < 768));
}
