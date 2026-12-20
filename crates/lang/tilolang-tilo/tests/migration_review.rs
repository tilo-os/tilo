//! The device reports a new review to the same migration page, even after an import.

use crate::common::ada;
use crate::fixtures::{Replica, Workspace, compiled_package, fleet_published, texts_of};
use tilolang_runtime::{InvokeOutcome, Value};

const APP: &str = "so.tilo.migrate";

fn migrations() -> Replica {
    let (device, _) = Replica::new("ada", Workspace::new(), &[]);
    let app = compiled_package("migrate", fleet_published());
    device.host.load_compiled(&app).unwrap();
    tilolang_tilo::platform::load(device.host.runtime(), &app.meta.uses);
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
