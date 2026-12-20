//! The launcher's field is the session's spotlight, not a copy of it: a query the shell's search
//! action sets after the person typed another shows in the field at once, with the rows the
//! search found, and each edit of the field records the query through the device's own action.
//!
//! A staged host runs the shell without a session, so the reads a search action publishes are
//! what the test sets: the spotlight it records and the rows it found are the two readings
//! `desktop:shell#search` answers with.

#![cfg(target_os = "linux")]

use serde_json::json;
use tilolang_runtime::{ResourceRef, UiNode, Value};

use crate::fixtures::{given, set_reading};
use crate::shell_staged::{Called, desktop, staged};

/// The launcher's field: the one autocomplete the shell draws.
fn field(view: &tilolang_runtime::ViewInstance) -> &UiNode {
    let found = view.tree().of_kind("ui.Autocomplete");
    assert_eq!(found.len(), 1, "the launcher draws one field");
    found[0]
}

/// What the field shows, as the view gives it to the control.
fn shows(view: &tilolang_runtime::ViewInstance) -> String {
    match given(field(view).props.get("value")) {
        Some(Value::Text(text)) => text.clone(),
        other => panic!("the field shows the query: {other:?}"),
    }
}

/// The labels of the rows under the field, in the order they stand.
fn rows(view: &tilolang_runtime::ViewInstance) -> Vec<String> {
    view.tree()
        .of_kind("ui.Suggestion")
        .into_iter()
        .filter_map(|row| match given(row.props.get("label")) {
            Some(Value::Text(label)) => Some(label.clone()),
            _ => None,
        })
        .collect()
}

/// What the view last asked the session's search for.
fn search_asked(called: &Called) -> String {
    let (app, name) = called.called();
    assert_eq!(
        app, "so.tilo.session",
        "the shell asks the session's search"
    );
    assert_eq!(name, "search");
    match given(Some(&called.argument("query"))) {
        Some(Value::Text(query)) => query.clone(),
        other => panic!("the search takes the query: {other:?}"),
    }
}

tilo_test_env::scenario! {
    fn the_launcher_field_is_the_sessions_spotlight;

    phase what_is_typed_is_the_query_the_search_asks_for;
    {
        let (host, called) = staged("the launcher, mail typed");
        let view = desktop(&host);
        assert_eq!(
            shows(&view),
            "mai",
            "the scenario left the person's last query in the field"
        );
        let key = field(&view).key.clone();
        view.fire_with(&key, "change", Some(&Value::Text("Settings".into())))
            .expect("the field reports what is typed");
        assert_eq!(
            search_asked(&called),
            "Settings",
            "typing asks the search for the words in the field"
        );
    }

    phase an_empty_field_clears_the_spotlight;
    {
        let (host, called) = staged("the launcher, mail typed");
        let view = desktop(&host);
        let key = field(&view).key.clone();
        view.fire_with(&key, "change", Some(&Value::Text(String::new())))
            .expect("the field reports the cleared text");
        assert_eq!(
            called.called(),
            ("so.tilo.device".to_owned(), "set-spotlight".to_owned()),
            "clearing the field is the device's own action on the spotlight"
        );
        assert_eq!(
            given(Some(&called.argument("query"))),
            Some(&Value::Text(String::new())),
            "the spotlight is emptied, so the field stays empty"
        );
    }

    phase a_search_after_a_typed_query_shows_its_query_and_rows;
    {
        let (host, _) = staged("the launcher, an action typed");
        let mut view = desktop(&host);
        let key = field(&view).key.clone();
        view.fire_with(&key, "change", Some(&Value::Text("Settings".into())))
            .expect("the person typed a query first");
        // `desktop:shell#search { query: "Term" }`: it records the spotlight it ran and publishes
        // the rows it found.
        // Start with complete device readings, including the preview and
        // icon fields used when the launcher renders a native result.
        let reading = |address, ty| {
            let at = ResourceRef::parse_id(address, ty).unwrap();
            host.runtime().reading(&at).expect("staged reading").0
        };
        let mut overlays = reading("desktop:overlays", "so.tilo.device#Overlays");
        overlays["spotlight"] = json!("Term");
        set_reading(&host, "desktop:overlays", &overlays);
        set_reading(
            &host,
            "session:apps",
            &json!({"installed": [{
                "key": "so.tilo.terminal", "name": "Terminal", "icon": "terminal", "category": ""
            }]}),
        );
        view.poll_patches().expect("the installed app shows immediately");
        let terminal = |view: &tilolang_runtime::ViewInstance| {
            view.tree()
                .of_kind("ui.Suggestion")
                .into_iter()
                .find(|row| given(row.props.get("label")) == Some(&Value::text("Terminal")))
                .and_then(|row| given(row.props.get("value")))
                .expect("the Terminal suggestion is actionable")
                .clone()
        };
        let pressed = terminal(&view);
        let mut search = reading("session:search", "so.tilo.device#Search");
        search["query"] = json!("Term");
        search["kinds"] = json!(["Apps"]);
        let mut group = search["groups"][0].clone();
        group["kind"] = json!("Apps");
        group["icon"] = json!("app-window");
        let row = &mut group["rows"][0];
        row["key"] = json!("applications:so.tilo.terminal");
        row["title"] = json!("Terminal");
        row["subtitle"] = json!("so.tilo.terminal");
        search["groups"] = json!([group]);
        set_reading(&host, "session:search", &search);
        view.poll_patches()
            .expect("the search's answer reaches the launcher");
        assert_eq!(
            shows(&view),
            "Term",
            "the field shows the query the search action set, not the one typed before"
        );
        assert_eq!(
            terminal(&view),
            pressed,
            "a press begun on the local result still reaches it when search answers"
        );
        let shown = rows(&view);
        assert!(
            shown.iter().any(|label| label == "Terminal"),
            "the rows the search found stand under the field: {shown:?}"
        );
        assert!(
            !shown.iter().any(|label| label == "Settings"),
            "the rows of the query typed before are gone: {shown:?}"
        );
    }
}

#[test]
fn web_launcher_only_offers_supported_keys() {
    use tilo_ui_base::i18n::I18nManager;
    I18nManager::install("en-US", "en-US", &[("en-US", "")]).unwrap();
    let (host, called) =
        crate::shell_staged::staged_with_host("the launcher, mail typed", |host| {
            host.set_words(crate::common::ToolkitWords);
        });
    let hints = |style: &str| {
        set_reading(&host, "tilo.styles", &json!({"current":style,"offered":[]}));
        let view = desktop(&host);
        let _ = field(&view);
        view.tree()
            .of_kind("ui.KeyHint")
            .into_iter()
            .filter_map(|hint| match given(hint.props.get("label")) {
                Some(Value::Text(label)) => Some(label.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for (locale, open, more, beside, tab) in [
        (
            "en-US",
            "Open",
            "More actions",
            "Open beside",
            "Open as a tab",
        ),
        (
            "de-DE",
            "Öffnen",
            "Weitere Aktionen",
            "Daneben öffnen",
            "Als Tab öffnen",
        ),
    ] {
        I18nManager::set_locale(locale);
        let native = hints("so.tilo.shell:strips");
        let web = hints("so.tilo.shell:web");
        assert!(web.iter().any(|label| label == open));
        for action in [more, beside, tab] {
            assert!(native.iter().any(|label| label == action));
            assert!(!web.iter().any(|label| label == action));
        }
        let view = desktop(&host);
        let _ = called.take();
        view.fire(&field(&view).key, "cancel").unwrap();
        assert_eq!(called.names().len(), 1);
        assert_eq!(called.called().1, "show-surface");
        assert_eq!(
            given(Some(&called.argument("surface"))),
            Some(&Value::Text("none".into()))
        );
    }
}
