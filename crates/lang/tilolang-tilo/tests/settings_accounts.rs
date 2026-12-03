//! Adding an account: the form the person typed in stays open when the service refuses the
//! add, with the service's own words over it, so they can fix the server and try again; an add
//! the service takes closes the form as it always did. Choosing another form closes the one that
//! was open: no password typed into it stays behind, and a sign-in it started is cancelled.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::view_state::StateKey;
use tilolang_runtime::{BindTarget, Value, ViewInstance};
use tilolang_tilo::call::Callees;
use tilolang_tilo::host::Host;
use tilolang_tilo::task::Answered;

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

/// The accounts service as the forms reach it: a sign-in begins waiting for the person's
/// approval at the provider, answered as the dispatch answers it, and every action called is
/// recorded by name.
#[derive(Clone)]
struct Signing {
    called: Rc<RefCell<Vec<String>>>,
    callees: Rc<Callees>,
}

impl Default for Signing {
    fn default() -> Self {
        let accounts = tilolang_tilo::platform::platform_package("tilo.accounts")
            .expect("the accounts package");
        Self {
            called: Rc::default(),
            callees: Rc::new(Callees {
                apps: [("tilo.accounts".to_owned(), accounts)]
                    .into_iter()
                    .collect(),
                ..Callees::default()
            }),
        }
    }
}

impl Invoker for Signing {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        let Invocation::Action { name, .. } = invocation else {
            return Invoked::Done(Value::Unit);
        };
        // The service's verbs are named with dashes (`begin-sign-in`), the code's with underscores.
        let name = name.replace('-', "_");
        self.called.borrow_mut().push(name.clone());
        match name.as_str() {
            "begin_sign_in" => self.callees.answered(
                invocation,
                Answered::Done(json!({"value": {
                    "id": "sign-in-1",
                    "open": "https://accounts.example/approve",
                    "code": "",
                }})),
            ),
            _ => Invoked::Done(Value::Unit),
        }
    }
}

impl Signing {
    fn called(&self, action: &str) -> usize {
        self.called
            .borrow()
            .iter()
            .filter(|name| *name == action)
            .count()
    }
}

/// Type `text` into the field whose placeholder is `placeholder`.
#[track_caller]
fn type_into(view: &mut ViewInstance, placeholder: &str, text: &str) {
    let field = control(view, "ui.TextInput", "placeholder", placeholder);
    view.edit(&field, &Value::text(text))
        .unwrap_or_else(|why| panic!("{placeholder:?} takes {text:?}: {why}"));
    view.poll_patches().expect("what was typed draws");
}

/// Press the button labelled `label`.
#[track_caller]
fn press(view: &mut ViewInstance, label: &str) {
    let button = control(view, "ui.Button", "label", label);
    view.press(&button)
        .unwrap_or_else(|why| panic!("{label:?} runs: {why}"));
    view.poll_patches().expect("what the press left draws");
}

/// Choose the item labelled `label` of the add-an-account menu.
#[track_caller]
fn choose(view: &mut ViewInstance, label: &str) {
    let item = control(view, "ui.MenuItem", "label", label);
    view.fire(&item, "choose")
        .unwrap_or_else(|why| panic!("{label:?} runs: {why}"));
    view.poll_patches().expect("what the choice left draws");
}

/// The state the field whose placeholder is `placeholder` types into.
#[track_caller]
fn state_of(view: &ViewInstance, placeholder: &str) -> StateKey {
    let field = control(view, "ui.TextInput", "placeholder", placeholder);
    let node = view
        .tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .find(|node| node.key == field)
        .cloned()
        .unwrap_or_else(|| panic!("the field {placeholder:?}"));
    match node.binding.map(|binding| binding.target) {
        Some(BindTarget::State { key, .. }) => key,
        other => panic!("{placeholder:?} types into a state of the pane, not {other:?}"),
    }
}

/// What the pane holds in `state`, as text: the empty text when nothing is.
#[track_caller]
fn held(host: &Host, state: &StateKey) -> String {
    match host.runtime().view_state(state) {
        None => String::new(),
        Some(Value::Text(text)) => text,
        Some(other) => panic!("{state:?} holds text, not {other:?}"),
    }
}

/// The passwords typed into the email form and the calendar server's form are both gone once
/// the person turns to iCloud: neither form keeps what was typed into it.
#[test]
fn choosing_icloud_forgets_the_passwords_typed_before() {
    let (host, _) = settings();
    host.runtime().set_foreign_invoker(Signing::default());
    let mut view = pane(&host);
    press(&mut view, "Connect");
    type_into(&mut view, "Its password or app password", "mail-secret");
    let password = state_of(&view, "Its password or app password");
    assert_eq!(
        held(&host, &password),
        "mail-secret",
        "the pane holds what was typed"
    );
    choose(&mut view, "Calendar server (CalDAV)");
    type_into(&mut view, "Its password or app password", "dav-secret");
    let cloud_password = state_of(&view, "Its password or app password");
    assert_ne!(
        password, cloud_password,
        "each form has a password of its own"
    );
    assert_eq!(held(&host, &cloud_password), "dav-secret");
    press(&mut view, "iCloud");

    assert_eq!(
        state_of(&view, "App-specific password"),
        password,
        "iCloud's form types into the email form's password"
    );
    assert_eq!(
        held(&host, &password),
        "",
        "the email form's password is gone"
    );
    assert_eq!(
        held(&host, &cloud_password),
        "",
        "the calendar server's password is gone"
    );
}

/// A calendar server's password typed and left: the email form the person opens next starts
/// with no password of the other form's behind it.
#[test]
fn opening_the_email_form_forgets_a_calendar_servers_password() {
    let (host, _) = settings();
    host.runtime().set_foreign_invoker(Signing::default());
    let mut view = pane(&host);
    choose(&mut view, "Calendar server (CalDAV)");
    type_into(&mut view, "Its password or app password", "dav-secret");
    let cloud_password = state_of(&view, "Its password or app password");
    assert_eq!(
        held(&host, &cloud_password),
        "dav-secret",
        "the pane holds what was typed"
    );
    press(&mut view, "Connect");

    control(
        &view,
        "ui.TextInput",
        "placeholder",
        "The address, such as you@example.com",
    );
    assert_eq!(
        held(&host, &cloud_password),
        "",
        "the calendar server's password is gone"
    );
}

/// A mail sign-in waiting at the provider when the person turns to Nextcloud is cancelled at
/// the service: nothing it began stays open there.
#[test]
fn choosing_another_form_cancels_a_waiting_sign_in() {
    let (host, _) = settings();
    let service = Signing::default();
    host.runtime().set_foreign_invoker(service.clone());
    let mut view = pane(&host);
    press(&mut view, "Connect");
    type_into(
        &mut view,
        "The address, such as you@example.com",
        "lab@story.tilo.test",
    );
    press(&mut view, "Sign in with Google");
    assert_eq!(service.called("begin_sign_in"), 1, "the sign-in began");
    control(&view, "ui.Link", "label", "Open the sign-in page");

    choose(&mut view, "Nextcloud");
    assert_eq!(
        service.called("cancel_sign_in"),
        1,
        "the waiting sign-in is cancelled at the service"
    );
    assert!(
        view.tree()
            .of_kind("ui.Link")
            .into_iter()
            .all(|link| link.props.get("label") != Some(&Value::text("Open the sign-in page"))),
        "the pane waits on it no more"
    );
    control(&view, "ui.TextInput", "placeholder", "Server address");
}
