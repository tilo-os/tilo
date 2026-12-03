//! Remote's connection form: what the person types into it is what it holds, letter after
//! letter, and the window offers the way to it once.

use super::*;

/// The window's text fields: each one's name and the value it shows.
fn fields(session: &mut Session) -> Vec<(Option<String>, Option<String>)> {
    session
        .window
        .a11y()
        .into_iter()
        .filter(|(_, node)| {
            matches!(
                node.role(),
                ui::accesskit::Role::TextInput | ui::accesskit::Role::PasswordInput
            )
        })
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
            matches!(
                node.role(),
                ui::accesskit::Role::TextInput | ui::accesskit::Role::PasswordInput
            ) && node.label().map(str::trim) == Some(name)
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

/// The person's own record of Remote's windows, as the store under `dir` keeps it.
fn kept(dir: &std::path::Path) -> tilolang_tilo::personal::PersonalState {
    tilolang_tilo::personal::read(&*stored_store(dir).port(), "so.tilo.remote", "ada")
        .expect("the record reads")
        .of("ada")
}

/// The id of the state Remote's view `view` declares as `name`.
fn declared_state(session: &Session, view: &str, name: &str) -> String {
    let instance = session.instance().instance();
    let package = instance
        .host()
        .expect("the window runs")
        .package("so.tilo.remote")
        .expect("Remote's package");
    package
        .meta
        .views
        .iter()
        .filter(|declared| declared.name == view)
        .flat_map(|declared| &declared.state)
        .find(|state| state.name == name)
        .map_or_else(
            || panic!("Remote's {view} declares the state {name}"),
            |state| state.id.clone(),
        )
}

/// Whether `state` keeps `word` anywhere.
fn keeps(state: &tilolang_tilo::personal::PersonalState, word: &str) -> bool {
    state
        .slots
        .iter()
        .any(|slot| slot.value == tilolang_tilo::runtime::Value::text(word))
}

/// What the form's password field holds: the draft its view state keeps, which no assistive
/// technology is told.
fn shown_password(session: &Session) -> String {
    let instance = session.instance().instance();
    let root = instance.root_tree().expect("the window's view");
    let key = root
        .of_kind("ui.TextInput")
        .into_iter()
        .filter(|input| {
            input.props.get("secret") == Some(&tilolang_tilo::runtime::Value::Bool(true))
        })
        .find_map(|input| match &input.binding.as_ref()?.target {
            tilolang_tilo::runtime::view::BindTarget::State { key, .. } => Some(key.clone()),
            tilolang_tilo::runtime::view::BindTarget::Field { .. } => None,
        })
        .expect("the form draws its password field, bound to its view state");
    match instance
        .host()
        .expect("the window runs")
        .runtime()
        .view_state(&key)
    {
        Some(tilolang_tilo::runtime::Value::Text(value)) => value,
        None => String::new(),
        other => panic!("the password field holds {other:?}"),
    }
}

/// A password typed into a field that hides it is the window's alone: the person's record keeps
/// the rest of the form for their other windows and devices, never the password, and a password
/// a record kept from before is deleted from its state once a window of the app opens (the
/// record's history keeps the old value until the record is rotated).
#[test]
fn a_password_typed_into_a_form_is_never_kept_in_the_persons_record() {
    let storage =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("hosted-remote-secret-draft");
    let _ = std::fs::remove_dir_all(&storage);
    let open = || Session::in_store("so.tilo.remote", "ada", &storage, Window::live);

    let mut first = open();
    first.window.press_named("Add connection");
    first.settle();
    type_into(&mut first, "Name", "Build box");
    type_into(&mut first, "Password", "hunter2");
    assert_eq!(
        shown_password(&first),
        "hunter2",
        "the field takes what is typed"
    );
    // The state Remote's password field binds: its window view's `secret`.
    let password_state = declared_state(&first, "window", "secret");
    first.close();
    let record = kept(&storage);
    assert!(
        keeps(&record, "Build box"),
        "the form's name is kept as the person's draft: {:?}",
        record.slots
    );
    assert!(
        !keeps(&record, "hunter2"),
        "the password never reaches the record: {:?}",
        record.slots
    );

    // A record written before the rule holds the password beside the name.
    let name = record
        .slots
        .iter()
        .find(|slot| slot.value == tilolang_tilo::runtime::Value::text("Build box"))
        .expect("the name's slot");
    let secret = tilolang_tilo::personal::Keep::View {
        person: "ada".to_owned(),
        window: name.window.clone(),
        state: password_state,
        value: serde_json::json!("hunter2"),
    };
    tilolang_tilo::personal::keep(
        &*stored_store(&storage).port(),
        "so.tilo.remote",
        "ada",
        &[secret],
    )
    .expect("the old record is written");
    assert!(keeps(&kept(&storage), "hunter2"), "the old record holds it");

    let mut again = open();
    assert!(
        fields(&mut again)
            .iter()
            .any(|(name, value)| name.as_deref() == Some("Name")
                && value.as_deref() == Some("Build box")),
        "the window opens on the person's draft: {:?}",
        fields(&mut again)
    );
    assert_eq!(
        shown_password(&again),
        "",
        "the window holds no password the record handed it"
    );
    again.settle();
    again.close();
    let record = kept(&storage);
    assert!(
        !keeps(&record, "hunter2"),
        "the window deleted the password from the record's state: {:?}",
        record.slots
    );
    assert!(
        keeps(&record, "Build box"),
        "and kept the rest of the draft"
    );
}
