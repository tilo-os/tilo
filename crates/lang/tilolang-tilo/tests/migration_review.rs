//! The device reports a new review to the same migration page, even after an import.

use crate::common::ada;
use crate::fixtures::{Replica, Workspace, load_migrations, texts_of};
use tilolang_runtime::{InvokeOutcome, Value};

const APP: &str = "so.tilo.migrate";

fn migrations() -> Replica {
    let (device, _) = Replica::new("ada", Workspace::new(), &[]);
    load_migrations(&device.host);
    device
}

fn review(device: &Replica, source: &str, id: &str, home: &str) -> Value {
    device.call(
        APP,
        "reviewed",
        vec![
            Value::resource(&device.root(APP)),
            Value::text(source),
            Value::text("Local browsers"),
            Value::text(id),
            Value::text(home),
        ],
    )
}

#[test]
fn a_second_home_with_the_same_browser_key_starts_with_its_own_choice() {
    let device = migrations();
    let chosen = |home, selected| {
        let migration = review(&device, "disk", "local", home);
        let Value::Ref(item) = device.call(
            APP,
            "review_item",
            vec![
                migration,
                Value::text("browsers:firefox/default-release/sign-ins"),
                Value::text("sign-ins"),
                Value::text("Firefox sign-ins"),
                Value::Int(3),
                Value::text("sites"),
                Value::text(""),
                Value::text(""),
                Value::Bool(selected),
            ],
        ) else {
            panic!("the review returns the item");
        };
        device.read(&item.target, "chosen")
    };
    assert_eq!(chosen("/home/sam", true), Value::Bool(true));
    assert_eq!(chosen("/home/robin", false), Value::Bool(false));
}

#[test]
fn looking_again_after_import_reopens_the_choices_on_the_same_page() {
    let device = migrations();
    let meta = device.host.package(APP).unwrap().meta;
    let scenario = meta
        .scenarios
        .iter()
        .find(|s| s.name == "browsers signed in to accounts")
        .unwrap();
    let runtime = device.host.runtime();
    let InvokeOutcome::Done(source) = runtime
        .invoke_action(&ada(), (scenario.action.as_str(), vec![]))
        .unwrap()
    else {
        panic!("the browser import completes");
    };
    let mut page = runtime
        .open_view(&ada(), &device.view_id(APP, "migration_page"), vec![source])
        .unwrap();
    page.set_lazy_rows(false).unwrap();
    page.poll_patches().unwrap();
    assert!(texts_of(page.tree()).iter().any(|s| s == "Import complete"));

    review(&device, "browsers", "5b0e9c41d2a7f3e8", "/home/sam");
    page.poll_patches().unwrap();
    assert!(!page.tree().of_kind("ui.Checkbox").is_empty());
}

#[test]
fn first_import_offers_files_and_accounts_before_scanning() {
    use crate::fixtures::{Sent, invoker::press, reading_at};
    use serde_json::{Value as Json, json};

    let device = migrations();
    let sent = Sent::new();
    let rt = device.host.runtime();
    rt.set_foreign_invoker(sent.clone());
    let mut access: Json =
        serde_json::from_str(include_str!("fixtures/workspace-access.json")).unwrap();
    let publish = |value: &Json| {
        reading_at(
            &device.host,
            "workspace/access",
            "tilo.workspace#Access",
            value.clone(),
        );
    };
    publish(&access);
    let mut page = rt
        .open_view(
            &ada(),
            &device.view_id(APP, "migrations"),
            vec![Value::resource(&device.root(APP))],
        )
        .unwrap();
    page.set_lazy_rows(false).unwrap();
    page.poll_patches().unwrap();
    assert!(
        texts_of(page.tree())
            .iter()
            .any(|line| line.contains("Harbour"))
    );
    access["governance"]["sole_member"] = json!(true);
    publish(&access);
    page.poll_patches().unwrap();
    assert!(
        texts_of(page.tree())
            .iter()
            .any(|line| line.contains("only member"))
    );
    access["known"] = json!(false);
    publish(&access);
    page.poll_patches().unwrap();
    assert!(
        !texts_of(page.tree())
            .iter()
            .any(|line| line.contains("Harbour"))
    );
    assert!(sent.all().is_empty());
    press(&page, "ListRow", "Open a drive in Files");
    assert_eq!(sent.argument("app"), Value::text("so.tilo.file-explorer"));
    press(&page, "ListRow", "Connect an account");
    assert_eq!(sent.argument("link"), Value::text("settings://accounts"));
    assert_eq!(sent.take().len(), 2);
}

#[test]
fn profile_choices_stay_on_the_scanning_device_until_review() {
    use crate::fixtures::{Sent, invoker::press};

    let base = Workspace::new();
    let (first, _) = Replica::on_device("ada", "laptop", base.fork(), &[]);
    let (peer, _) = Replica::on_device("ada", "desktop", base.fork(), &[]);
    let app = load_migrations(&first.host);
    load_migrations(&peer.host);
    first.root(APP);
    peer.root(APP);
    let scenario = app
        .meta
        .scenarios
        .iter()
        .find(|s| s.name == "Choose a home")
        .unwrap();
    let InvokeOutcome::Done(source) = first
        .host
        .runtime()
        .invoke_action(&ada(), (scenario.action.as_str(), vec![]))
        .unwrap()
    else {
        panic!("the drive picker opens")
    };
    first.commit();
    first.send_to(&peer);
    let open = |device: &Replica| {
        let sent = Sent::new();
        let rt = device.host.runtime();
        rt.set_foreign_invoker(sent.clone());
        let mut page = rt
            .open_view(
                &ada(),
                &device.view_id(APP, "migration_page"),
                vec![source.clone()],
            )
            .unwrap();
        page.set_lazy_rows(false).unwrap();
        page.poll_patches().unwrap();
        assert!(sent.all().is_empty());
        (page, sent)
    };
    let (remote, calls) = open(&peer);
    assert!(remote.tree().of_kind("ui.ListRow").is_empty());
    press(&remote, "Button", "Open Files");
    assert_eq!(calls.argument("app"), Value::text("so.tilo.file-explorer"));
    assert_eq!(calls.take().len(), 1);
    let (local, calls) = open(&first);
    press(&local, "ListRow", "Robin");
    assert_eq!(calls.called().1, "review");
    assert_eq!(
        calls.argument("profile"),
        Value::some(Value::text("/media/Windows/Users/Robin"))
    );
    assert_eq!(calls.take().len(), 1);
}
