//! The launcher's field is the session's spotlight, not a copy of it: a query the shell's search
//! action sets after the person typed another shows in the field at once, with the rows the
//! search found, and each edit of the field records the query through the device's own action.
//!
//! A staged host runs the shell without a session, so the reads a search action publishes are
//! what the test sets: the spotlight it records and the rows it found are the two readings
//! `desktop:shell#search` answers with.

#![cfg(target_os = "linux")]

use serde_json::json;
use tilolang_runtime::{UiNode, Value};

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
        let (host, _) = staged("the launcher, mail typed");
        let mut view = desktop(&host);
        let key = field(&view).key.clone();
        view.fire_with(&key, "change", Some(&Value::Text("Settings".into())))
            .expect("the person typed a query first");
        // `desktop:shell#search { query: "Term" }`: it records the spotlight it ran and publishes
        // the rows it found.
        set_reading(
            &host,
            "desktop:overlays",
            &json!({
                "here": "launcher",
                "overview_flight": 1.0,
                "switcher_revealed": false,
                "switcher_scope": "workspace",
                "spotlight": "Term",
                "history_app": "",
                "history_kind": "",
                "ask": "",
                "ask_detail": "",
                "ask_answer": "",
                "ask_open": false,
                "about": false,
                "emoji": false,
                "peek": null,
                "about_sheet": null,
                "strips_open": false,
                "place": null,
            }),
        );
        set_reading(
            &host,
            "session:search",
            &json!({
                "query": "Term",
                "open": true,
                "scope": "everywhere",
                "searching": false,
                "expecting": false,
                "kinds": ["Apps"],
                "chosen": [],
                "selected": "",
                "groups": [{
                    "kind": "Apps",
                    "icon": "app-window",
                    "rows": [{
                        "index": 0,
                        "key": "apps:terminal",
                        "title": "Terminal",
                        "subtitle": "so.tilo.terminal",
                        "facts": [],
                    }],
                }],
            }),
        );
        view.poll_patches()
            .expect("the search's answer reaches the launcher");
        assert_eq!(
            shows(&view),
            "Term",
            "the field shows the query the search action set, not the one typed before"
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
