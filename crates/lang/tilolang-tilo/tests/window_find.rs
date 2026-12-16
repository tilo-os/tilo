//! A window's find in the shell's bar: what the window's app found reaches the field from the
//! person's own record, and every act — stepping, an option, replacing, widening — is a call of
//! the app's own find at its settled address, so a press, a key and an agent move the same
//! search.
//!
//! The bar's controls are `ui.FindControls`, the described component over the window's own find:
//! the shell draws them and the app remains the one search.

#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value as Json, json};
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::{UiNode, Value};
use tilolang_tilo::host::Host;

use crate::fixtures::given;
use crate::shell_staged::{desktop, staged};

/// What the window's app last answered: five matches of "Ship", the second current, matching
/// case.
fn found() -> Json {
    json!({
        "query": "Ship",
        "options": { "case": true, "whole": false },
        "acts_on": "document",
        "current": 2,
        "total": 5,
        "replaces": true,
        "regex": false,
        "hex": false,
        "matches": [
            { "block": 0, "start": 0, "end": 4, "snippet": "Ship the boat" },
            { "block": 0, "start": 10, "end": 14, "snippet": "Ship the crew" },
        ],
    })
}

/// Every call the bar made of the app's own find: the settled address and the arguments.
type Calls = Rc<RefCell<Vec<(String, Json)>>>;

/// The app's line as the shell reaches it: what a window's find state holds, and every call the
/// bar makes of the app's own find.
#[derive(Clone)]
struct AppLine {
    saved: Option<Json>,
    calls: Calls,
}

impl Invoker for AppLine {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        // The shell's own actions run in its runtime; what it asks of the session (its system
        // search) is answered as done, which the bar does not read.
        let _ = invocation;
        Invoked::Done(Value::none())
    }

    fn call(&self, address: &str, arguments: &Json) -> Invoked {
        self.calls
            .borrow_mut()
            .push((address.to_owned(), arguments.clone()));
        Invoked::Done(Value::Json(Box::new(json!({}))))
    }

    fn state_shown(&self, _: &str, _: &str) -> Result<Option<Json>, String> {
        Ok(self.saved.clone())
    }
}

fn shell() -> (Host, Calls) {
    with_find("a window found in", Some(found()))
}

fn with_find(scenario: &str, saved: Option<Json>) -> (Host, Calls) {
    let (host, _) = staged(scenario);
    let calls = Rc::new(RefCell::new(Vec::new()));
    host.runtime().set_foreign_invoker(AppLine {
        saved,
        calls: Rc::clone(&calls),
    });
    (host, calls)
}

/// The bar's find controls, as the shell composed them.
fn controls(desktop: &tilolang_runtime::ViewInstance) -> &UiNode {
    let tree = desktop.tree();
    let found = tree.of_kind("ui.FindControls");
    assert_eq!(found.len(), 1, "the bar holds one find");
    found[0]
}

/// Every call the bar made of the app's own find, by the verb the settled address ends with.
fn calls(calls: &Calls) -> Vec<(String, Json)> {
    calls
        .borrow()
        .iter()
        .map(|(address, arguments)| {
            let verb = address.rsplit('#').next().unwrap_or_default().to_owned();
            (verb, arguments.clone())
        })
        .collect()
}

tilo_test_env::scenario! {
    fn a_windows_find_in_the_bar_reads_the_state_and_calls_the_apps_find;

    phase a_first_query_reaches_the_list_before_any_search_has_been_saved;
    {
        let (host, called) = with_find("a list found in", None);
        let shown = desktop(&host);
        let key = controls(&shown).key.clone();
        shown
            .fire_with(&key, "changed", Some(&Value::Text("plan".into())))
            .expect("search this list");
        let sent = calls(&called);
        assert_eq!(sent[0].0, "find");
        assert_eq!(sent[0].1["query"], "plan");
        assert_eq!(sent[0].1["window"], "p1");
    }

    phase the_field_shows_the_match_of_how_many_the_app_found;
    {
        let (host, _) = shell();
        let shown = desktop(&host);
        let bar = controls(&shown);
        assert_eq!(given(bar.props.get("current")), Some(&Value::Int(2)));
        assert_eq!(given(bar.props.get("total")), Some(&Value::Int(5)));
        assert_eq!(
            given(bar.props.get("acts_on")),
            Some(&Value::Text("document".into())),
            "a document's matches are stepped"
        );
        assert_eq!(
            given(bar.props.get("replaces")),
            Some(&Value::Bool(true)),
            "the note replaces, and the bar offers what it does"
        );
        assert_eq!(
            given(bar.props.get("match_case")),
            Some(&Value::Bool(true)),
            "the app runs its find as the person last left it"
        );
        assert_eq!(
            given(bar.props.get("match_whole_word")),
            Some(&Value::Bool(false)),
            "whole words as the person left them"
        );
        assert_eq!(
            given(bar.props.get("match_regex")),
            Some(&Value::Bool(false)),
            "a choice the app cannot do is absent, so the menu does not offer it"
        );
        assert_eq!(
            given(bar.props.get("match_hex")),
            Some(&Value::Bool(false)),
            "nor bytes searched in hex"
        );
    }

    phase every_act_is_a_call_of_the_apps_own_find;
    {
        let (host, calls_so_far) = shell();
        let shown = desktop(&host);
        let key = controls(&shown).key.clone();
        shown
            .fire_with(&key, "changed", Some(&Value::Text("Ship".into())))
            .expect("what is typed");
        shown
            .fire_with(&key, "step", Some(&Value::Bool(true)))
            .expect("the next match");
        shown
            .fire_with(&key, "option", Some(&Value::Text("whole".into())))
            .expect("whole words");
        shown
            .fire_with(&key, "replace_all", Some(&Value::Text("Launch".into())))
            .expect("replace all");
        shown.fire(&key, "close").expect("the escape");
        let made = calls(&calls_so_far);
        let named = |name: &str| {
            made.iter()
                .filter(|(verb, _)| verb == name)
                .map(|(_, arguments)| arguments.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            named("find").len(),
            2,
            "what is typed, then the option chosen again with it: {made:?}"
        );
        let typed = &named("find")[0];
        assert_eq!(typed["query"], "Ship");
        assert_eq!(typed["window"], "p1");
        assert_eq!(
            typed["options"],
            "{\"case\":true,\"whole\":false}",
            "the options the person last left"
        );
        let rechosen = &named("find")[1];
        assert_eq!(
            rechosen["options"],
            "{\"case\":true,\"whole\":true}",
            "whole words, the choice the person just made"
        );
        assert_eq!(named("find_step").len(), 1, "{made:?}");
        assert_eq!(named("find_step")[0]["forward"], true);
        assert_eq!(named("find_step")[0]["window"], "p1");
        assert_eq!(named("replace_all").len(), 1, "{made:?}");
        assert_eq!(named("replace_all")[0]["with"], "Launch");
        assert_eq!(named("find_close").len(), 1, "the escape closes it: {made:?}");
        assert_eq!(
            made[0].0, "find",
            "each call names the verb of the settled address: {made:?}"
        );
    }

    phase widening_hands_the_query_to_the_system_search_and_closes_the_bar;
    {
        let (host, calls_so_far) = shell();
        let shown = desktop(&host);
        let key = controls(&shown).key.clone();
        shown
            .fire_with(&key, "changed", Some(&Value::Text("Ship".into())))
            .expect("what is typed");
        shown
            .fire_with(&key, "widen", Some(&Value::Text("app".into())))
            .expect("the app's search");
        assert!(
            calls(&calls_so_far)
                .iter()
                .any(|(verb, _)| verb == "find_close"),
            "the bar's field closes with the search"
        );
    }
}
