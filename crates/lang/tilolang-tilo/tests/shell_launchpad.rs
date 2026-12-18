//! The launcher's choice of a raw query: Enter after a keystroke acts on what the person typed,
//! resolved against the search's current query and never against a query it answered before it.
//! A row that stood selected for an earlier query is not what a query typed since opens.

use serde_json::json;
use tilolang_runtime::Actor;
use tilolang_tilo::host::Host;

use crate::fixtures::invoker::Sent;

use crate::common::ada as me;

/// The shell as a session runs it: its package loaded over the platform packages it uses, and
/// what the session publishes of the device read where its views read it.
fn shell() -> Host {
    let compiled = tilolang_tilo::shell::compile().expect("the shell compiles");
    let host = Host::new(me(), || None).expect("a host");
    let shell = compiled
        .iter()
        .find(|package| package.meta.app == "so.tilo.shell")
        .expect("the shell's package");
    tilolang_tilo::platform::load(host.runtime(), &shell.meta.uses);
    for package in &compiled {
        host.load_compiled(package).expect("the package loads");
    }
    host
}

/// The apps this device has, as the shell lists them.
fn installed(host: &Host) {
    crate::fixtures::reading_at(
        host,
        "session:apps",
        "so.tilo.device#Apps",
        json!({
            "installed": [
                { "key": "so.tilo.chat", "name": "Chat", "icon": "message-circle", "category": "talk", "pending": null },
                { "key": "so.tilo.notes", "name": "Notes", "icon": "file-text", "category": "write", "pending": null },
            ],
        }),
    );
}

/// The search as it answered `query`, with the row that stands selected.
fn answered(host: &Host, query: &str, app: &str) {
    crate::fixtures::reading_at(
        host,
        "session:search",
        "so.tilo.device#Search",
        json!({
            "open": true,
            "query": query,
            "searching": false,
            "kinds": ["Apps"],
            "chosen": [],
            "selected": "",
            "groups": [{
                "kind": "Apps",
                "icon": "app-window",
                "rows": [{
                    "key": format!("applications:{app}"),
                    "icon": "app-window",
                    "resource": "",
                    "title": app.rsplit('.').next().unwrap_or(app),
                    "subtitle": "",
                    "facts": [],
                    "index": 0,
                }],
            }],
        }),
    );
}

/// The launcher's own `choose_launcher_row`, as a press of Enter calls it.
fn choose(host: &Host, sent: &Sent, choice: &str, current: bool) {
    let id = {
        let meta = &host.package("so.tilo.shell").expect("the shell").meta;
        meta.actions
            .iter()
            .find(|action| action.name == "choose_launcher_row")
            .expect("the launcher's choice")
            .id
            .clone()
    };
    host.runtime().set_invoker(sent.clone());
    host.runtime()
        .invoke_action(
            &me(),
            (
                id.as_str(),
                vec![
                    tilolang_runtime::Value::text(choice),
                    tilolang_runtime::Value::Bool(current),
                ],
            ),
        )
        .expect("the choice runs");
}

/// The invocation `name` was called, with its arguments: the action the shell sent.
fn called(sent: &Sent, name: &str) -> Option<Vec<(String, tilolang_runtime::Value)>> {
    sent.calls()
        .into_iter()
        .find(|(called, _)| called == name)
        .map(|(_, arguments)| arguments)
}

#[test]
fn a_query_typed_since_the_search_answered_opens_the_app_it_names() {
    let host = shell();
    installed(&host);
    // The search answered "chat": its first row is Chat, and the field's Enter passes the choice
    // the frame before the keystroke holds (`current` true for that query).
    answered(&host, "chat", "so.tilo.chat");
    let sent = Sent::new();
    choose(&host, &sent, "notes", true);
    assert!(
        called(&sent, "choose-search-row").is_none(),
        "the row the search found for an earlier query is not what was typed: {:?}",
        sent.calls()
    );
    let opened = called(&sent, "open-app").expect("the app the query names opens");
    let app = opened
        .iter()
        .find(|(name, _)| name == "app")
        .map(|(_, value)| value.clone());
    assert_eq!(
        app,
        Some(tilolang_runtime::Value::text("so.tilo.notes")),
        "Enter opens Notes, the app the typed query names"
    );
}

#[test]
fn the_searchs_first_row_opens_when_it_answered_what_was_typed() {
    let host = shell();
    installed(&host);
    answered(&host, "notes", "so.tilo.notes");
    let sent = Sent::new();
    choose(&host, &sent, "notes", true);
    let chosen = called(&sent, "choose-search-row").expect("the search's own first row is taken");
    assert_eq!(
        sent.arg("choose-search-row", "key"),
        Some(tilolang_runtime::Value::some(
            tilolang_runtime::Value::text("applications:so.tilo.notes")
        ))
    );
    let row = chosen
        .iter()
        .find(|(name, _)| name == "row")
        .map(|(_, value)| value.clone());
    assert_eq!(
        row,
        Some(tilolang_runtime::Value::Int(0)),
        "the row is the search's own first for this query"
    );
}

#[test]
fn an_app_pressed_before_results_changed_still_opens_by_identity() {
    let host = shell();
    installed(&host);
    answered(&host, "t", "so.tilo.chat");
    let sent = Sent::new();
    choose(&host, &sent, "row:applications:so.tilo.notes", true);
    assert_eq!(
        sent.arg("open-app", "app"),
        Some(tilolang_runtime::Value::text("so.tilo.notes"))
    );
    assert!(called(&sent, "choose-search-row").is_none());
}
