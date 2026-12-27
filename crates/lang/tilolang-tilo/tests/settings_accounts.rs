//! Adding an account: the form the person typed in stays open when the service refuses the
//! add, with the service's own words over it, so they can fix the server and try again; an add
//! the service takes closes the form as it always did. Choosing another form closes the one that
//! was open: no password typed into it stays behind, and a sign-in it started is cancelled.

use std::cell::{Cell, RefCell};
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
    pane_with(host, &json!([]))
}

/// The Accounts page with `accounts` connected.
fn pane_with(host: &Host, accounts: &serde_json::Value) -> ViewInstance {
    publish_accounts(host, accounts);
    invoke(host, "open_pane", vec![Value::text("accounts")]);
    open_window(host)
}

fn publish_accounts(host: &Host, accounts: &serde_json::Value) {
    set_reading(
        host,
        "accounts",
        &json!({
            "accounts": accounts,
            "connected": [],
            "connections": [],
            "now_ms": 1_700_000_120_000_u64,
        }),
    );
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
    let connect = control(view, "ui.Button", "label", "Email");
    view.press(&connect).expect("Email opens the form");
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
    control(&view, "ui.Button", "label", "Email");
}

/// The accounts service as the forms reach it: a sign-in begins waiting for the person's
/// approval at the provider, answered as the dispatch answers it, and every action called is
/// recorded by name.
#[derive(Clone)]
struct Signing {
    last_account: Rc<RefCell<Option<Value>>>,
    called: Rc<RefCell<Vec<String>>>,
    callees: Rc<Callees>,
    /// The service refuses every cancel, as one it cannot be reached for is.
    refusing: Rc<Cell<bool>>,
    /// None while waiting, then the provider's failure or an empty completed answer.
    ended: Rc<RefCell<Option<String>>>,
}

impl Default for Signing {
    fn default() -> Self {
        let accounts = tilolang_tilo::platform::platform_package("tilo.accounts")
            .expect("the accounts package");
        Self {
            last_account: Rc::default(),
            called: Rc::default(),
            callees: Rc::new(Callees {
                apps: [("tilo.accounts".to_owned(), accounts)]
                    .into_iter()
                    .collect(),
                ..Callees::default()
            }),
            refusing: Rc::default(),
            ended: Rc::default(),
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
        let Invocation::Action { args, .. } = invocation else {
            return Invoked::Done(Value::Unit);
        };
        if name == "begin_sign_in" || name == "review" {
            *self.last_account.borrow_mut() = args
                .iter()
                .find(|(key, _)| key == "account")
                .map(|(_, value)| value.clone());
        }
        // A cancel is recorded with the sign-in it names.
        let named = args.iter().find(|(arg, _)| arg == "signIn").map_or(
            String::new(),
            |(_, id)| match id {
                Value::Text(id) => format!(" {id}"),
                other => panic!("a sign-in is named by its id, not {other:?}"),
            },
        );
        self.called.borrow_mut().push(format!("{name}{named}"));
        let begun = self
            .called
            .borrow()
            .iter()
            .filter(|call| call.starts_with("begin_sign_in"))
            .count();
        match name.as_str() {
            "begin_sign_in" => self.callees.answered(
                invocation,
                Answered::Done(json!({"value": {
                    "id": format!("sign-in-{begun}"),
                    "open": "https://accounts.example/approve",
                    "code": "",
                }})),
            ),
            "check_mail_sign_in" => {
                let ended = self.ended.borrow();
                self.callees.answered(
                    invocation,
                    Answered::Done(json!({"value": {
                        "waiting": ended.is_none(),
                        "failure": ended.as_deref().unwrap_or_default(),
                    }})),
                )
            }
            "cancel_sign_in" if self.refusing.get() => {
                Invoked::Failed("The accounts service is not answering".to_owned())
            }
            _ => Invoked::Done(Value::Unit),
        }
    }
}

impl Signing {
    /// The actions called so far, in order.
    fn calls(&self) -> Vec<String> {
        self.called.borrow().clone()
    }

    fn called(&self, action: &str) -> usize {
        self.called
            .borrow()
            .iter()
            .filter(|name| name.split(' ').next() == Some(action))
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

/// Choose the menu item labelled `label`.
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
    press(&mut view, "Email");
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
    press(&mut view, "Email");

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
    press(&mut view, "Email");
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
        service.calls(),
        ["begin_sign_in", "cancel_sign_in sign-in-1"],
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

/// The email form, with an address typed and a sign-in with Google waiting on it.
fn waiting_on_google(view: &mut ViewInstance) {
    press(view, "Email");
    type_into(
        view,
        "The address, such as you@example.com",
        "lab@story.tilo.test",
    );
    press(view, "Sign in with Google");
    control(view, "ui.Link", "label", "Open the sign-in page");
}

/// Whether the email form is open.
fn email_form_open(view: &ViewInstance) -> bool {
    view.tree()
        .of_kind("ui.TextInput")
        .into_iter()
        .any(|field| {
            field.props.get("placeholder")
                == Some(&Value::text("The address, such as you@example.com"))
        })
}

/// A cancel the service refuses holds no form open: Cancel closes the form, and so does choosing
/// another, which opens once the person chooses it again. (A sign-in the service already ended
/// is cancelled without a refusal; the service tests hold that.)
#[test]
fn a_refused_cancel_holds_no_form_open() {
    let (host, _) = settings();
    let service = Signing::default();
    host.runtime().set_foreign_invoker(service.clone());
    let mut view = pane(&host);

    waiting_on_google(&mut view);
    service.refusing.set(true);
    let cancel = control(&view, "ui.Button", "label", "Cancel");
    let _refused = view.press(&cancel);
    view.poll_patches().expect("what Cancel left draws");
    assert!(
        !email_form_open(&view),
        "Cancel closes the form: {:#?}",
        view.tree()
    );

    service.refusing.set(false);
    waiting_on_google(&mut view);
    service.refusing.set(true);
    let nextcloud = control(&view, "ui.MenuItem", "label", "Nextcloud");
    let _refused = view.fire(&nextcloud, "choose");
    view.poll_patches().expect("what the choice left draws");
    assert!(!email_form_open(&view), "the email form closes");
    choose(&mut view, "Nextcloud");
    control(&view, "ui.TextInput", "placeholder", "Server address");
}

/// A second sign-in begun while one waits cancels the one waiting, and the pane waits on the
/// second.
#[test]
fn a_sign_in_begun_while_one_waits_cancels_it_first() {
    let (host, _) = settings();
    let service = Signing::default();
    host.runtime().set_foreign_invoker(service.clone());
    let mut view = pane(&host);

    waiting_on_google(&mut view);
    press(&mut view, "Sign in with Microsoft");
    let cancel = control(&view, "ui.Button", "label", "Cancel the sign-in");
    view.press(&cancel).expect("the sign-in is cancelled");
    view.poll_patches().expect("what the cancel left draws");
    assert_eq!(
        service.calls(),
        [
            "begin_sign_in",
            "begin_sign_in",
            "cancel_sign_in sign-in-1",
            "cancel_sign_in sign-in-2",
        ],
        "the sign-in waiting is cancelled once the next waits, and Cancel cancels the next"
    );
}

/// Signing in again from an account's menu closes the form that was open, and waits under a
/// heading of its own with the page to open and a way to cancel it.
#[test]
fn signing_in_again_waits_where_the_person_sees_it() {
    let (host, _) = settings();
    let service = Signing::default();
    host.runtime().set_foreign_invoker(service.clone());
    let mut view = pane_with(
        &host,
        &json!([{
            "id": "ada", "kind": "mail", "name": "Ada", "address": "ada@story.tilo.test",
            "username": "ada", "provider": "google", "status": "needs-reconnect", "words": "",
            "devices": [], "enabled": true, "incoming": "", "outgoing": "", "identities": [],
            "calendars": [], "services": {"mail": true, "calendar": false, "files": false},
            "filesMode": "", "paused": false, "service": "imap", "scope": "",
        }]),
    );
    press(&mut view, "Email");
    assert!(email_form_open(&view), "the email form is open");

    choose(&mut view, "Sign in again on Google's page");
    assert!(!email_form_open(&view), "the email form closes");
    assert!(
        texts_of(view.tree())
            .iter()
            .any(|text| text == "Sign in to Ada again"),
        "the sign-in waits under its own heading: {:#?}",
        view.tree()
    );
    control(&view, "ui.Link", "label", "Open the sign-in page");

    press(&mut view, "Cancel the sign-in");
    assert_eq!(
        service.calls(),
        ["begin_sign_in", "cancel_sign_in sign-in-1"],
        "Cancel cancels the sign-in at the service"
    );
    assert!(
        view.tree()
            .of_kind("ui.Link")
            .into_iter()
            .all(|link| link.props.get("label") != Some(&Value::text("Open the sign-in page"))),
        "nothing waits any more"
    );
}

fn migration_page(scenario: &str) -> (Host, Signing, ViewInstance) {
    use crate::common::ada;

    let host = Host::new(ada(), || None).unwrap();
    let app = crate::fixtures::load_migrations(&host);
    publish_accounts(&host, &json!([]));
    let service = Signing::default();
    host.runtime().set_foreign_invoker(service.clone());
    let (view, _) = open_migration(&host, &app, scenario);
    (host, service, view)
}

fn open_migration(
    host: &Host,
    app: &tilolang_tilo::host::Package,
    scenario: &str,
) -> (ViewInstance, Value) {
    use crate::common::ada;
    use tilolang_runtime::InvokeOutcome;

    let scenario = app
        .meta
        .scenarios
        .iter()
        .find(|s| s.name == scenario)
        .unwrap();
    let InvokeOutcome::Done(source) = host
        .runtime()
        .invoke_action(&ada(), (scenario.action.as_str(), vec![]))
        .unwrap()
    else {
        panic!("the migration scenario completes")
    };
    let page = app
        .meta
        .views
        .iter()
        .find(|v| v.name == "migration_page")
        .unwrap();
    let mut view = host
        .runtime()
        .open_view(&ada(), &page.id, vec![source.clone()])
        .unwrap();
    view.set_lazy_rows(false).unwrap();
    view.poll_patches().unwrap();

    (view, source)
}

#[test]
fn migration_opens_copied_items_without_changing_the_active_import() {
    let (host, _, mut view) = migration_page("a migration halfway");
    let sent = Sent::new();
    host.runtime().set_foreign_invoker(sent.clone());
    assert!(view.tree().of_kind("ui.Checkbox").is_empty());
    for (label, app) in [
        ("Contacts", "so.tilo.contacts"),
        ("Calendar events", "so.tilo.calendar"),
    ] {
        let row = control(&view, "ui.ListRow", "title", label);
        view.fire(&row, "activate").unwrap();
        assert_eq!(sent.argument("app"), Value::text(app));
        assert_eq!(sent.take().len(), 1);
    }

    press(&mut view, "Stop");
    assert_eq!(sent.called().1, "stop");
    assert_eq!(sent.argument("source"), Value::text("thunderbird"));
    assert_eq!(sent.take().len(), 1);
}

#[test]
fn migration_receipts_open_the_matching_browser_library() {
    use crate::common::ada;
    use crate::fixtures::{BROWSER_SET, action_id, load_packages};
    use tilolang_runtime::InvokeOutcome;

    for (scenario, row, import) in [
        (
            "browsers signed in to accounts",
            "Bookmarks",
            "import_bookmarks",
        ),
        (
            "A profile from an old drive",
            "Browsing history",
            "import_history",
        ),
    ] {
        let (source, _, view) = migration_page(scenario);
        let sent = Sent::new();
        source.runtime().set_foreign_invoker(sent.clone());
        let key = control(&view, "ui.ListRow", "title", row);
        view.fire(&key, "activate").unwrap();
        assert_eq!(sent.called(), ("so.tilo.session".into(), "open".into()));
        let Value::Ref(target) = sent.argument("resource") else {
            panic!("{:?}", sent.calls());
        };
        let Value::Opt(Some(chosen)) = sent.argument("view") else {
            panic!("{:?}", sent.calls());
        };
        assert_eq!(
            sent.argument("beside"),
            Value::Opt(Some(Box::new(Value::text(target.target.id_string()))))
        );
        let Value::Text(name) = *chosen else {
            panic!("expected a view name")
        };
        assert_eq!(sent.take().len(), 1);

        // Resolve the request in Browser's own host, as a separate package.
        let host = Host::new(ada(), || None).unwrap();
        load_packages(&host, BROWSER_SET);
        let browser = host.package("so.tilo.browser").unwrap();
        let root = host.root_of("so.tilo.browser").unwrap();
        let rt = host.runtime();
        let action = action_id(&browser.meta, import);
        let bundle = Value::text(r#"[{"url":"https://example.org/guide","title":"My guide"}]"#);
        let args = vec![Value::resource(&root), bundle];
        assert!(matches!(
            rt.invoke_action(&ada(), (action.as_str(), args)).unwrap(),
            InvokeOutcome::Done(_)
        ));

        assert_eq!(
            target.target.id_string(),
            tilolang_tilo::naming::resource_id("so.tilo.browser", &root.id_string())
        );
        let id = browser.view_id(&name).unwrap();
        assert_eq!(id, name, "the layout opens published view ids");
        let mut library = rt
            .open_view(&ada(), &id, vec![Value::resource(&root)])
            .unwrap();
        library.set_lazy_rows(false).unwrap();
        library.poll_patches().unwrap();
        control(&library, "ui.ListRow", "title", "My guide");
    }
}

#[test]
fn migration_browser_choices_request_only_the_category_the_person_changed() {
    use crate::common::ada;
    use tilolang_runtime::InvokeOutcome;

    let host = Host::new(ada(), || None).unwrap();
    let app = crate::fixtures::load_migrations(&host);
    let (mut view, source) = open_migration(&host, &app, "Choose browser data");
    let can_start = |view: &ViewInstance| {
        let key = control(view, "ui.Button", "label", "Bring in");
        let tree = view.tree();
        let button = tree
            .of_kind("ui.Button")
            .into_iter()
            .find(|b| b.key == key)
            .unwrap();
        button.props.get("enabled") != Some(&Value::Bool(false))
    };
    assert!(!can_start(&view));
    let choose = crate::fixtures::action_id(&app.meta, "choose_keys");
    for (key, enabled) in [
        ("firefox/default-release", false),
        ("firefox/default-release/bookmarks", true),
    ] {
        let args = vec![
            source.clone(),
            Value::List(vec![Value::text(key)]),
            Value::Bool(true),
            Value::Bool(true),
        ];
        assert!(matches!(
            host.runtime()
                .invoke_action(&ada(), (choose.as_str(), args))
                .unwrap(),
            InvokeOutcome::Done(_)
        ));
        view.poll_patches().unwrap();
        assert_eq!(can_start(&view), enabled);
    }
    let sent = Sent::new();
    host.runtime().set_foreign_invoker(sent.clone());
    assert_eq!(view.tree().of_kind("ui.Checkbox").len(), 4);
    for (label, category, leave_out) in [
        ("Bookmarks", "bookmarks", true),
        ("Browsing history", "history", false),
        ("Passwords", "passwords", false),
        ("Website sign-ins", "sign-ins", false),
    ] {
        let key = control(&view, "ui.Checkbox", "label", label);
        view.fire(&key, "check").unwrap();
        view.poll_patches().unwrap();
        let item = Value::text(format!("firefox/default-release/{category}"));
        assert_browser_choice(&sent, vec![item], "leave_out", leave_out);
    }
}

#[test]
fn migration_profile_shortcuts_distinguish_category_toggles_from_bookmarks_only() {
    let host = Host::new(crate::common::ada(), || None).unwrap();
    let app = crate::fixtures::load_migrations(&host);
    let (mut view, _) = open_migration(&host, &app, "Several browsers");
    let sent = Sent::new();
    host.runtime().set_foreign_invoker(sent.clone());
    for (label, category, leave_out) in [
        ("Deselect all bookmarks", "bookmarks", true),
        ("Select all history", "history", false),
    ] {
        choose(&mut view, label);
        let keys =
            ["Firefox", "Chromium"].map(|profile| Value::text(format!("{profile}/{category}")));
        assert_browser_choice(&sent, keys.into(), "leave_out", leave_out);
    }
    // One exclusive selection leaves no previously selected history or credentials behind.
    choose(&mut view, "Bookmarks only");
    let keys = ["Firefox", "Chromium"].map(|profile| Value::text(format!("{profile}/bookmarks")));
    assert_browser_choice(&sent, keys.into(), "only", true);
}

#[track_caller]
fn assert_browser_choice(sent: &Sent, keys: Vec<Value>, flag: &str, enabled: bool) {
    assert_eq!(sent.called().1, "choose");
    let supplied = |value| Value::Opt(Some(Box::new(value)));
    assert_eq!(sent.argument("items"), supplied(Value::List(keys)));
    assert!(tilolang_runtime::value::same_value(
        &sent.argument(flag),
        &supplied(Value::Bool(enabled))
    ));
    assert_eq!(sent.take().len(), 1);
}

#[test]
fn migration_reviews_only_the_drive_the_person_picks() {
    let (host, service, mut view) = migration_page("a cloud drive");
    assert!(view.tree().of_kind("ui.TextInput").is_empty());
    control(&view, "ui.Button", "label", "Continue in browser");
    let drive = |name: &str, provider: &str, paused: bool| {
        json!({
            "id": name, "kind": "cloud", "name": name, "address": "", "username": "",
            "provider": provider, "status": "connected", "words": "", "devices": [],
            "enabled": true, "incoming": "", "outgoing": "", "identities": [], "calendars": [],
            "services": {"mail": false, "calendar": false, "files": true},
            "filesMode": "sync", "paused": paused, "service": "", "scope": "",
        })
    };
    publish_accounts(
        &host,
        &json!([
            drive("Other provider", "onedrive", false),
            drive("Paused", "google-drive", true),
            drive("Personal", "google-drive", false),
            drive("Work", "google-drive", false),
        ]),
    );
    view.poll_patches().unwrap();
    assert_eq!(view.tree().of_kind("ui.ListRow").len(), 2);
    control(&view, "ui.ListRow", "title", "Personal");
    let row = control(&view, "ui.ListRow", "title", "Work");
    assert!(service.calls().is_empty());
    view.fire(&row, "activate").unwrap();
    view.poll_patches().unwrap();
    assert_eq!(service.calls(), ["review"]);
    assert_eq!(
        *service.last_account.borrow(),
        Some(Value::Opt(Some(Box::new(Value::text("Work")))))
    );
}

fn mail_account() -> serde_json::Value {
    json!({
        "id": "work", "kind": "mail", "name": "Sam", "address": "Sam.Rivera@gmail.com",
        "username": "sam", "provider": "google", "status": "needs-reconnect", "words": "",
        "devices": [], "enabled": true, "incoming": "", "outgoing": "", "identities": [],
        "calendars": [], "services": {"mail": true, "calendar": false, "files": false},
        "filesMode": "", "paused": false, "service": "imap", "scope": "",
    })
}

#[test]
fn migration_connects_mail_without_importing_a_browser_profile() {
    let (_host, service, mut view) = migration_page("a mail account not looked at yet");
    assert!(view.tree().of_kind("ui.TextInput").is_empty());
    control(&view, "ui.Link", "label", "Who has access?");
    for provider in ["Google", "Microsoft"] {
        let row = control(&view, "ui.ListRow", "title", provider);
        view.fire(&row, "activate").unwrap();
        view.poll_patches().unwrap();
        let field = control(&view, "ui.TextInput", "placeholder", "Email address");
        assert_eq!(view.tree().of_kind("ui.TextInput").len(), 1);
        assert_eq!(view.bound_value(&field), Some(Value::text("")));
        type_into(&mut view, "Email address", "sam@work.example");
        press(&mut view, &format!("Sign in with {provider}"));
        control(
            &view,
            "ui.Link",
            "label",
            &format!("Sign in on {provider}'s page"),
        );
        press(&mut view, "Cancel sign-in");
    }
    assert_eq!(
        service.calls(),
        [
            "begin_sign_in",
            "cancel_sign_in sign-in-1",
            "begin_sign_in",
            "cancel_sign_in sign-in-2"
        ]
    );
}

/// A text input writes its binding and sends its change event before the next draw.
fn edit_migration_field(view: &mut ViewInstance, placeholder: &str, text: &str) {
    let field = control(view, "ui.TextInput", "placeholder", placeholder);
    let value = Value::text(text);
    view.edit(&field, &value).unwrap();
    view.fire_with(&field, "changed", Some(&value)).unwrap();
    view.poll_patches().unwrap();
}

#[test]
fn migration_never_reuses_a_secret_for_an_edited_server_or_login() {
    let (host, service, mut view) = migration_page("Connect Nextcloud");
    let server = "https://cloud.example.com";
    let key = "Nextcloud app password";
    let secret = state_of(&view, key);
    type_into(&mut view, server, "https://one.example.org");
    type_into(&mut view, "you", "sam");
    for (field, next) in [(server, "https://two.example.org"), ("you", "ada")] {
        type_into(&mut view, key, "discard");
        assert_eq!(held(&host, &secret), "discard");
        edit_migration_field(&mut view, field, next);
        assert_eq!(held(&host, &secret), "");
        let connect = control(&view, "ui.Button", "label", "Connect");
        let _refused = view.press(&connect);
        view.poll_patches().unwrap();
        assert!(service.calls().is_empty());
    }
    type_into(&mut view, key, "new app password");
    press(&mut view, "Connect");
    assert_eq!(service.calls(), ["connect"]);
    assert_eq!(held(&host, &secret), "");
}

#[test]
fn migration_clears_cancelled_imap_credentials_and_connects_only_on_request() {
    let (host, service, mut view) = migration_page("a mail account not looked at yet");
    let other = control(&view, "ui.ListRow", "title", "Other mail account");
    view.fire(&other, "activate").unwrap();
    view.poll_patches().unwrap();
    type_into(&mut view, "you@example.com", "sam@example.com");
    control(&view, "ui.Link", "label", "People and access");
    let secret = state_of(&view, "Mail password");
    type_into(&mut view, "Mail password", "discard");
    edit_migration_field(&mut view, "you@example.com", "ada@example.org");
    assert_eq!(held(&host, &secret), "");
    type_into(&mut view, "Mail password", "cancel this one");
    press(&mut view, "Cancel");
    view.fire(&other, "activate").unwrap();
    view.poll_patches().unwrap();
    for placeholder in ["you@example.com", "Mail password"] {
        let field = control(&view, "ui.TextInput", "placeholder", placeholder);
        assert_eq!(view.bound_value(&field), Some(Value::text("")));
    }
    type_into(&mut view, "you@example.com", "sam@example.com");
    type_into(&mut view, "Mail password", "example");
    assert!(service.calls().is_empty());
    press(&mut view, "Connect mail");
    assert_eq!(service.calls(), ["connect"]);
    let mut account = mail_account();
    account["address"] = json!("Sam@example.com");
    account["provider"] = json!("imap");
    account["status"] = json!("connected");
    publish_accounts(&host, &json!([account]));
    view.poll_patches().unwrap();
    control(&view, "ui.ListRow", "title", "Open Mail");
    assert_eq!(view.tree().of_kind("ui.TextInput").len(), 1);
    press(&mut view, "Done");
    control(&view, "ui.ListRow", "title", "Other mail account");
}

#[test]
fn migration_requests_browser_approval_but_does_not_start_a_copy() {
    let (_host, service, mut view) = migration_page("a cloud drive");
    assert!(service.calls().is_empty());
    press(&mut view, "Continue in browser");
    assert_eq!(service.calls(), ["connect"]);
}

#[test]
fn migration_keeps_the_reviewed_address_when_sign_in_cannot_start() {
    let (host, service, mut view) = migration_page("browsers signed in to accounts");
    let microsoft = control(&view, "ui.ListRow", "title", "Add Microsoft mail");
    view.fire(&microsoft, "activate").unwrap();
    view.poll_patches().unwrap();
    type_into(&mut view, "Email address", "ada@work.example");

    host.runtime().set_foreign_invoker(Refusing);
    press(&mut view, "Sign in with Microsoft");
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(
        view.bound_value(&address),
        Some(Value::text("ada@work.example"))
    );
    let banner = view.tree().of_kind("ui.Banner")[0];
    assert!(texts_of(banner).iter().any(|text| text == REASON));
    control(&view, "ui.Link", "label", "People and access");

    edit_migration_field(&mut view, "Email address", "ada@new.example");
    assert!(view.tree().of_kind("ui.Banner").is_empty());
    host.runtime().set_foreign_invoker(service.clone());
    press(&mut view, "Sign in with Microsoft");
    control(&view, "ui.Link", "label", "Sign in on Microsoft's page");
    press(&mut view, "Cancel sign-in");
    assert_eq!(
        service.calls(),
        ["begin_sign_in", "cancel_sign_in sign-in-1"]
    );
    view.fire(&microsoft, "activate").unwrap();
    view.poll_patches().unwrap();
    assert!(view.tree().of_kind("ui.Banner").is_empty());
}

#[test]
fn migration_checks_one_approval_and_retries_only_when_asked() {
    let (_host, service, mut view) = migration_page("browsers signed in to accounts");
    let google = control(&view, "ui.ListRow", "title", "Add Google mail");
    view.fire(&google, "activate").unwrap();
    view.poll_patches().unwrap();
    press(&mut view, "Sign in with Google");
    press(&mut view, "Check sign-in");
    control(&view, "ui.Link", "label", "Sign in on Google's page");
    assert!(view.tree().of_kind("ui.Banner").is_empty());
    assert_eq!(
        service.calls(),
        ["begin_sign_in", "check_mail_sign_in sign-in-1"]
    );

    *service.ended.borrow_mut() = Some("You chose a different Google account.".into());
    press(&mut view, "Check sign-in");
    let banner = view.tree().of_kind("ui.Banner")[0];
    assert!(
        texts_of(banner)
            .iter()
            .any(|s| s.contains("different Google account"))
    );
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(
        view.bound_value(&address),
        Some(Value::text("sam.rivera@gmail.com"))
    );
    control(&view, "ui.Link", "label", "People and access");
    assert_eq!(service.calls().last().unwrap(), "cancel_sign_in sign-in-1");
    assert_eq!(service.called("begin_sign_in"), 1);

    press(&mut view, "Sign in with Google");
    assert!(view.tree().of_kind("ui.Banner").is_empty());
    *service.ended.borrow_mut() = Some(String::new());
    press(&mut view, "Check sign-in");
    assert_eq!(
        service.calls().last().unwrap(),
        "check_mail_sign_in sign-in-2"
    );
    let banner = view.tree().of_kind("ui.Banner")[0];
    assert!(texts_of(banner).iter().any(|s| s.contains("sign-in ended")));
    press(&mut view, "Cancel");
    control(&view, "ui.ListRow", "title", "Bookmarks");
}

#[test]
fn migration_changes_the_address_only_after_stopping_the_old_sign_in() {
    let (_host, service, mut view) = migration_page("browsers signed in to accounts");
    let google = control(&view, "ui.ListRow", "title", "Add Google mail");
    view.fire(&google, "activate").unwrap();
    view.poll_patches().unwrap();
    type_into(&mut view, "Email address", "work@example.org");
    press(&mut view, "Sign in with Google");

    service.refusing.set(true);
    let change = control(&view, "ui.Button", "label", "Change address");
    let _refused = view.press(&change);
    view.poll_patches().unwrap();
    control(&view, "ui.Link", "label", "Sign in on Google's page");
    assert!(view.tree().of_kind("ui.TextInput").is_empty());

    service.refusing.set(false);
    press(&mut view, "Change address");
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(
        view.bound_value(&address),
        Some(Value::text("work@example.org"))
    );
    control(&view, "ui.Link", "label", "People and access");
    type_into(&mut view, "Email address", "other@example.org");
    assert_eq!(
        service.calls(),
        [
            "begin_sign_in",
            "cancel_sign_in sign-in-1",
            "cancel_sign_in sign-in-1"
        ]
    );
    press(&mut view, "Sign in with Google");
    press(&mut view, "Cancel sign-in");
    assert_eq!(service.calls().last().unwrap(), "cancel_sign_in sign-in-2");
}

#[test]
fn migration_skipped_items_can_be_reviewed_without_restarting_the_import() {
    let (_host, service, mut view) = migration_page("A partial import");
    control(&view, "ui.ListRow", "title", "Bookmarks");
    assert!(service.calls().is_empty());
    press(&mut view, "Look again");
    assert_eq!(service.calls(), ["review"]);
}

/// Browser profiles suggest several services. Reviewing it starts no sign-in, and
/// connecting one mailbox never gives permission to start the next.
#[test]
fn migration_signs_in_only_the_mailbox_chosen() {
    let (_host, service, mut view) = migration_page("browsers signed in to accounts");
    for title in ["Add Google mail", "Discord"] {
        let rows = view.tree().of_kind("ui.ListRow");
        assert_eq!(
            rows.iter()
                .filter(|row| row.props.get("title") == Some(&Value::text(title)))
                .count(),
            1,
            "{title} should appear once across profiles"
        );
    }
    // A provider with no mailbox hint must not inherit the other provider's address.
    let microsoft = control(&view, "ui.ListRow", "title", "Add Microsoft mail");
    view.fire(&microsoft, "activate").unwrap();
    view.poll_patches().unwrap();
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(view.bound_value(&address), Some(Value::text("")));
    assert_eq!(view.tree().of_kind("ui.TextInput").len(), 1);
    type_into(&mut view, "Email address", "ada@work.example");
    assert!(service.calls().is_empty());
    press(&mut view, "Cancel");

    let google = control(&view, "ui.ListRow", "title", "Add Google mail");
    view.fire(&google, "activate").unwrap();
    view.poll_patches().unwrap();
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(
        view.bound_value(&address),
        Some(Value::text("sam.rivera@gmail.com"))
    );
    press(&mut view, "Cancel");
    assert!(service.calls().is_empty());
    view.fire(&google, "activate").unwrap();
    view.poll_patches().unwrap();
    press(&mut view, "Sign in with Google");
    control(&view, "ui.Link", "label", "Sign in on Google's page");
    assert_eq!(service.calls(), ["begin_sign_in"]);
    // Keep the current approval reachable until the service confirms cancellation.
    assert!(
        view.tree()
            .of_kind("ui.Button")
            .iter()
            .all(|button| { button.props.get("label") != Some(&Value::text("Import details")) })
    );
    assert!(view.tree().of_kind("ui.ListRow").is_empty());
    service.refusing.set(true);
    let cancel = control(&view, "ui.Button", "label", "Cancel sign-in");
    let _refused = view.press(&cancel);
    view.poll_patches().unwrap();
    control(&view, "ui.Link", "label", "Sign in on Google's page");
    assert!(view.tree().of_kind("ui.ListRow").is_empty());

    service.refusing.set(false);
    press(&mut view, "Cancel sign-in");
    let microsoft = control(&view, "ui.ListRow", "title", "Add Microsoft mail");
    view.fire(&microsoft, "activate").unwrap();
    view.poll_patches().unwrap();
    let address = control(&view, "ui.TextInput", "placeholder", "Email address");
    assert_eq!(view.bound_value(&address), Some(Value::text("")));
    assert_eq!(
        service.calls(),
        [
            "begin_sign_in",
            "cancel_sign_in sign-in-1",
            "cancel_sign_in sign-in-1"
        ]
    );
    type_into(&mut view, "Email address", "ada@work.example");
    press(&mut view, "Sign in with Microsoft");
    control(&view, "ui.Link", "label", "Sign in on Microsoft's page");
    press(&mut view, "Cancel sign-in");
    assert_eq!(
        service.calls(),
        [
            "begin_sign_in",
            "cancel_sign_in sign-in-1",
            "cancel_sign_in sign-in-1",
            "begin_sign_in",
            "cancel_sign_in sign-in-2"
        ]
    );
    control(&view, "ui.Button", "label", "Import details");
    control(&view, "ui.ListRow", "title", "Bookmarks");
    control(&view, "ui.ListRow", "title", "Add Microsoft mail");
    control(&view, "ui.ListRow", "title", "Add Google mail");
}

#[test]
fn migration_reconnects_only_the_reviewed_mailbox_and_follows_its_status() {
    let (host, service, mut view) = migration_page("browsers signed in to accounts");
    let mut account = mail_account();
    let show = |view: &mut ViewInstance, account: &serde_json::Value, title: &str| {
        publish_accounts(&host, &json!([account]));
        view.poll_patches().unwrap();
        control(view, "ui.ListRow", "title", title)
    };
    account["services"]["calendar"] = json!(true);
    show(&mut view, &account, "Sign in again in Settings");
    account["services"]["calendar"] = json!(false);
    account["paused"] = json!(true);
    show(&mut view, &account, "Mail sync paused");
    account["paused"] = json!(false);
    let reconnect = show(&mut view, &account, "Reconnect Google mail");
    view.fire(&reconnect, "activate").unwrap();
    view.poll_patches().unwrap();
    control(&view, "ui.Link", "label", "People and access");
    assert!(
        view.tree()
            .of_kind("ui.ListRow")
            .iter()
            .all(|row| row.props.get("title") != Some(&Value::text("Bookmarks")))
    );
    assert!(service.calls().is_empty());
    press(&mut view, "Sign in with Google");
    assert_eq!(service.calls(), ["begin_sign_in"]);
    assert_eq!(
        *service.last_account.borrow(),
        Some(Value::Opt(Some(Box::new(Value::text("work")))))
    );
    control(&view, "ui.Link", "label", "Sign in on Google's page");
    account["status"] = json!("connected");
    account["services"]["mail"] = json!(false);
    show(&mut view, &account, "Mail is turned off");
    account["services"]["mail"] = json!(true);
    show(&mut view, &account, "Open Mail");
    assert!(
        view.tree()
            .of_kind("ui.Link")
            .iter()
            .all(|link| link.props.get("label") != Some(&Value::text("Sign in on Google's page")))
    );
    press(&mut view, "Done");
    control(&view, "ui.ListRow", "title", "Bookmarks");
    account["status"] = json!("error");
    show(&mut view, &account, "Mail couldn’t sync");
    assert_eq!(service.calls(), ["begin_sign_in"]);
}
