//! Backups' setup sheet, as the walk reads it: the apps the device lists are offered to choose
//! from, and Next stands on the step that asks where the backup is kept.

use std::path::Path;

use tilolang_runtime::{Actor, ViewInstance};
use tilolang_tilo::host::Host;

const APP: &str = "so.tilo.backups";

/// The app as it ships, its window drawn: a host with no session publishes nothing else.
fn window() -> (Host, ViewInstance) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/backups");
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    let metas = crate::fixtures::settings_packages().expect("the platform's packages read");
    let compiled =
        tilolang::compile_package_source(&source, &ids, &metas).expect("the package compiles");
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .expect("a host");
    host.load_compiled(&compiled).expect("the package loads");
    tilolang_tilo::platform::load(host.runtime(), &compiled.meta.uses);
    host.root_of(APP).expect("the backups exist");
    let view = host.open_main(APP).expect("the window opens");
    (host, view)
}

/// Every text the window draws.
fn texts(view: &ViewInstance) -> Vec<String> {
    crate::fixtures::nodes(view.tree())
        .into_iter()
        .flat_map(|node| node.props.values())
        .filter_map(|value| match value {
            tilolang_runtime::Value::Text(text) => Some(text.clone()),
            tilolang_runtime::Value::Rich(rich) => Some(rich.written_text()),
            _ => None,
        })
        .collect()
}

/// The apps this device lists, as `session:apps` reads them.
fn device_apps(apps: &[(&str, &str)]) -> serde_json::Value {
    serde_json::json!({
        "installed": apps
            .iter()
            .map(|(key, name)| serde_json::json!({
                "key": key,
                "name": name,
                "icon": "",
                "category": "",
            }))
            .collect::<Vec<_>>(),
    })
}

/// The sheet, opened from the page that offers it.
fn opened_sheet(view: &mut ViewInstance) {
    for _ in 0..4 {
        view.poll_patches().expect("the window draws");
    }
    let set_up = view
        .tree()
        .first_of_kind("ui.EmptyState")
        .expect("the page offers to set a backup up")
        .key
        .clone();
    view.fire(&set_up, "act").expect("the sheet opens");
    for _ in 0..8 {
        view.poll_patches().expect("the window draws");
    }
}

/// The sheet offers the apps the device lists, and takes up the ones it lists after it opened: a
/// list that fills in while a person reads it shows the apps as they arrive.
#[test]
fn the_setup_sheet_offers_the_apps_the_device_lists_and_takes_up_more() {
    let (host, mut view) = window();
    crate::fixtures::set_reading(
        &host,
        "session:apps",
        &device_apps(&[("so.tilo.calendar", "Calendar"), ("so.tilo.chat", "Chat")]),
    );
    opened_sheet(&mut view);
    let shown = texts(&view);
    for app in ["Calendar", "Chat"] {
        assert!(
            shown.iter().any(|line| line == app),
            "the sheet offers {app}: {shown:?}"
        );
    }
    crate::fixtures::set_reading(
        &host,
        "session:apps",
        &device_apps(&[
            ("so.tilo.calendar", "Calendar"),
            ("so.tilo.chat", "Chat"),
            ("so.tilo.notes", "Notes"),
            ("so.tilo.tasks", "Tasks"),
        ]),
    );
    for _ in 0..8 {
        view.poll_patches().expect("the window draws");
    }
    let shown = texts(&view);
    for app in ["Notes", "Tasks"] {
        assert!(
            shown.iter().any(|line| line == app),
            "the open sheet takes up {app} as the device lists it: {shown:?}"
        );
    }
}

/// What a backup never holds is the first thing read on the step that chooses what it keeps: a
/// device that lists many apps makes a long list, and a note under it is met only by scrolling
/// the sheet to its end.
#[test]
fn the_reassurance_stands_over_the_apps_a_backup_can_keep() {
    let (host, mut view) = window();
    crate::fixtures::set_reading(
        &host,
        "session:apps",
        &device_apps(&[
            ("so.tilo.activity", "Activity"),
            ("so.tilo.api-tester", "Api Tester"),
            ("so.tilo.assistant", "Assistant"),
            ("so.tilo.browser", "Browser"),
            ("so.tilo.calendar", "Calendar"),
            ("so.tilo.chat", "Chat"),
            ("so.tilo.notes", "Notes"),
            ("so.tilo.tasks", "Tasks"),
        ]),
    );
    opened_sheet(&mut view);
    let shown = texts(&view);
    let keys = shown
        .iter()
        .position(|line| line == "No keys of devices or people are ever in a backup.")
        .unwrap_or_else(|| panic!("the sheet says no keys are in a backup: {shown:?}"));
    let options = shown
        .iter()
        .position(|line| line.starts_with("Everything in "))
        .unwrap_or_else(|| panic!("the sheet offers everything: {shown:?}"));
    assert!(
        keys < options,
        "the reassurance is read before the list of apps: {shown:?}"
    );
}

/// Next stands on where the backup is kept: the sheet asks for the place, and says there is
/// none until a person connects an account, plugs a drive in or picks a folder.
#[test]
fn next_shows_where_the_backup_is_kept() {
    let (host, mut view) = window();
    crate::fixtures::set_reading(
        &host,
        "session:apps",
        &device_apps(&[("so.tilo.calendar", "Calendar")]),
    );
    opened_sheet(&mut view);
    let dialog = view
        .tree()
        .first_of_kind("ui.ModalDialog")
        .expect("the sheet stands")
        .key
        .clone();
    view.fire(&dialog, "act_primary")
        .expect("the sheet goes on");
    for _ in 0..8 {
        view.poll_patches().expect("the window draws");
    }
    let shown = texts(&view);
    for said in [
        "No storage connected yet",
        "Connect an account",
        "No drive plugged in",
        "Choose a folder",
    ] {
        assert!(
            shown.iter().any(|line| line == said),
            "the where step shows {said:?}: {shown:?}"
        );
    }
}

#[test]
fn returning_from_storage_keeps_the_apps_chosen_for_backup() {
    use tilolang_runtime::Value;

    let (host, mut view) = window();
    crate::fixtures::set_reading(
        &host,
        "session:apps",
        &device_apps(&[("so.tilo.calendar", "Calendar"), ("so.tilo.tasks", "Tasks")]),
    );
    opened_sheet(&mut view);
    for (kind, event) in [
        ("ui.ListRow", "activate"),
        ("ui.ModalDialog", "act_primary"),
        ("ui.ModalDialog", "act_tertiary"),
    ] {
        let node = view
            .tree()
            .of_kind(kind)
            .into_iter()
            .find(|row| {
                kind != "ui.ListRow" || row.props.get("title") == Some(&Value::text("Tasks"))
            })
            .expect("the control stands");
        if event == "act_tertiary" {
            assert_eq!(node.props.get("primary_enabled"), Some(&Value::Bool(false)));
            assert!(texts(&view).iter().any(|word| word == "Back"));
        }
        let key = node.key.clone();
        view.fire(&key, event).expect("the setup control answers");
        for _ in 0..8 {
            view.poll_patches().expect("the window draws");
        }
    }
    for (name, checked) in [("Calendar", false), ("Tasks", true)] {
        let row = view
            .tree()
            .of_kind("ui.ListRow")
            .into_iter()
            .find(|row| row.props.get("title") == Some(&Value::text(name)))
            .expect("the app is back");
        let value = match row.props.get("choice") {
            Some(Value::Opt(Some(value))) => &**value,
            Some(value) => value,
            None => panic!("the app has no choice"),
        };
        assert_eq!(value, &Value::Bool(checked));
    }
}
