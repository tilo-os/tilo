//! Adding an account: the form the person typed in stays open when the service refuses the
//! add, with the service's own words over it, so they can fix the server and try again; an add
//! the service takes closes the form as it always did.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use serde_json::json;
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::{Value, ViewInstance};
use tilolang_tilo::host::Host;

use crate::fixtures::{Sent, set_reading, texts_of};
use crate::settings_panes::{invoke, open_window, settings};

/// What the service says when it refuses the add: the words the person has to read to know what
/// to fix.
const REASON: &str =
    "No mail server was found for story.tilo.test: say the name of its incoming (IMAP) server";

/// A service that refuses the add, in its own words.
struct Refusing;

impl Invoker for Refusing {
    fn invoke(&self, _invocation: &Invocation) -> Invoked {
        Invoked::Failed(REASON.to_owned())
    }
}

/// The settings window as a person opens it on its Accounts page, with the workspace's accounts
/// in it.
fn pane(host: &Host) -> ViewInstance {
    set_reading(
        host,
        "accounts",
        &json!({
            "accounts": [],
            "connected": [],
            "connections": [],
            "now_ms": 1_700_000_120_000_u64,
        }),
    );
    invoke(host, "open_pane", vec![Value::text("accounts")]);
    open_window(host)
}

/// The key of a control `kind` whose `prop` says `text`.
#[track_caller]
fn control(view: &ViewInstance, kind: &str, prop: &str, text: &str) -> String {
    view.tree()
        .of_kind(kind)
        .into_iter()
        .find(|node| node.props.get(prop) == Some(&Value::text(text)))
        .unwrap_or_else(|| panic!("a {kind} whose {prop} is {text:?}: {:#?}", view.tree()))
        .key
        .clone()
}

/// The form opened and filled as the walk fills it: an address and a password, with its servers
/// left to be found from the address.
fn filled(view: &mut ViewInstance) {
    let connect = control(view, "ui.Button", "label", "Connect");
    view.press(&connect).expect("Connect opens the form");
    view.poll_patches().expect("the form draws");
    for (placeholder, text) in [
        (
            "The address, such as you@example.com",
            "lab@story.tilo.test",
        ),
        ("Its password or app password", "walks-stand-in"),
    ] {
        let field = control(view, "ui.TextInput", "placeholder", placeholder);
        view.edit(&field, &Value::text(text))
            .unwrap_or_else(|why| panic!("the form takes {text:?}: {why}"));
    }
    view.poll_patches().expect("what was typed draws");
}

#[test]
fn a_failed_add_keeps_the_form_and_says_why() {
    let (host, _) = settings();
    host.runtime().set_foreign_invoker(Refusing);
    let mut view = pane(&host);
    filled(&mut view);

    let add = control(&view, "ui.Button", "label", "Add the account");
    view.press(&add).expect("the add runs");
    view.poll_patches().expect("what the add left draws");

    let banner = view
        .tree()
        .of_kind("ui.Banner")
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("the refusal stands over the form: {:#?}", view.tree()));
    let said = texts_of(banner);
    assert!(
        said.iter().any(|text| text == "The account was not added"),
        "the banner says the account was not added: {said:?}"
    );
    assert!(
        said.iter().any(|text| text.contains(REASON)),
        "the banner says why, in the service's own words: {said:?}"
    );

    // The form is still the person's: the address typed stands, and the add can be pressed
    // again once the server is named.
    let address = control(
        &view,
        "ui.TextInput",
        "placeholder",
        "The address, such as you@example.com",
    );
    assert_eq!(
        view.bound_value(&address),
        Some(Value::text("lab@story.tilo.test")),
        "the address typed stays in the form"
    );
    assert!(
        !view
            .tree()
            .of_kind("ui.Button")
            .into_iter()
            .all(|button| button.props.get("label") != Some(&Value::text("Add the account"))),
        "the form offers the add again"
    );
}

#[test]
fn an_add_the_service_takes_closes_the_form() {
    let (host, _) = settings();
    host.runtime().set_foreign_invoker(Sent::new());
    let mut view = pane(&host);
    filled(&mut view);

    let add = control(&view, "ui.Button", "label", "Add the account");
    view.press(&add).expect("the add runs");
    view.poll_patches().expect("what the add left draws");

    assert!(
        view.tree().of_kind("ui.Banner").is_empty(),
        "an add the service takes says nothing against the person: {:#?}",
        view.tree()
    );
    assert!(
        view.tree()
            .of_kind("ui.TextInput")
            .into_iter()
            .all(|field| field.props.get("placeholder")
                != Some(&Value::text("The address, such as you@example.com"))),
        "the form closes once the account is added"
    );
    control(&view, "ui.Button", "label", "Connect");
}
