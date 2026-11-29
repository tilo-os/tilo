//! The device's own view, published by the package that publishes the device's resources: one
//! view an app draws a device's facts with, compact where it stands in a list and whole where the
//! device is opened on its own. Both places show the facts the device's record decides, and the
//! one control writes the record through its own action.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use std::cell::RefCell;
use std::rc::Rc;

use crate::fixtures::invoker::Answered as _;
use crate::fixtures::{labelled, texts};
use tilolang_runtime::delegate::Invocation;
use tilolang_runtime::{Actor, ResourceRef, Value, ViewInstance};
use tilolang_tilo::host::Host;
use tilolang_tilo::platform;

/// The desktop's other computer, by its key.
const DESKTOP: &str = "0202020202020202020202020202020202020202020202020202020202020202";

fn me() -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada"))
}

fn devices() -> ResourceRef {
    ResourceRef::parse_id("session:devices", "so.tilo.device#Devices").expect("a resource id")
}

/// The devices resource as the session publishes it: this computer and the person's desktop,
/// which keeps their Studio workspace and runs their work.
fn devices_reading() -> String {
    let key = |id: &str, label: &str, runs_work: bool, offers_compute: bool| {
        serde_json::json!({
            "id": id,
            "label": label,
            "kind": "device",
            "agent": "",
            "current": false,
            "revoked": false,
            "online": true,
            "nearby": false,
            "fingerprint": "AA BB CC DD EE FF",
            "issued_ms": 1_760_000_000_000_i64,
            "expires_ms": null,
            "last_active_ms": 1_760_003_600_000_i64,
            "workspace": "",
            "runs_work": runs_work,
            "offers_compute": offers_compute,
            "keeps": ["Studio"],
        })
    };
    serde_json::json!({
        "devices": [
            {"id": "01".repeat(32), "label": "Ada's laptop", "online": true, "nearby": false,
             "local": true, "display": true, "wakeable": false, "audio_output": true,
             "seen_ms": 1_760_003_600_000_i64, "storage": []},
            {"id": DESKTOP, "label": "Ada's desktop", "online": true, "nearby": false,
             "local": false, "display": true, "wakeable": true, "audio_output": false,
             "seen_ms": 1_760_003_000_000_i64, "storage": [],
             "displays": [
                 {"output": "HDMI-1", "name": "Studio display", "builtin": false, "x": 0, "y": 0,
                  "width": 2560, "height": 1440, "connected": true, "enabled": true},
             ]},
        ],
        "access": [
            key("01".repeat(32).as_str(), "Ada's laptop", true, false),
            key(DESKTOP, "Ada's desktop", true, true),
        ],
        "signed_in": true,
    })
    .to_string()
}

/// A window of an app that draws the device's view both ways: the row a list of devices stands
/// in, and the page one device opens on.
const CALLER: &str = r#"app test.deviceview "One view"

use so.tilo.device as device

view device_here(d: device.Devices, key: Text, place: Text) {
    device.device_view(d, key: key, place: place)
}
"#;

/// A host running the caller, with the devices resource staged and the row drawn.
fn window(place: &str) -> (Host, ViewInstance) {
    let metas = platform::platform_packages().expect("the platform's packages read");
    let compiled = tilolang::compile_package(CALLER, &tilolang::IdsLock::new(), &metas)
        .unwrap_or_else(|diagnostics| panic!("the caller compiles: {diagnostics:#?}"));
    let host = Host::new(me(), || None).expect("a host");
    host.load_compiled(&compiled).expect("the caller loads");
    platform::load(host.runtime(), &compiled.meta.uses);
    host.runtime()
        .set_reading(&devices(), &devices_reading())
        .expect("the devices reading is set");
    let id = host
        .package(&compiled.meta.app)
        .expect("the caller is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == "device_here")
        .expect("the view is declared")
        .id
        .clone();
    let mut view = host
        .runtime()
        .open_view(
            &me(),
            &id,
            vec![
                Value::resource(&devices()),
                Value::text(DESKTOP),
                Value::text(place),
            ],
        )
        .expect("the view opens");
    for _ in 0..4 {
        view.poll_patches().expect("the view draws");
        if view.tree().kind != "ui.Skeleton" {
            return (host, view);
        }
    }
    panic!(
        "the view draws, not its waiting skeleton: {:?}",
        view.tree()
    );
}

/// What both places show of a device: what it keeps, and whether it runs the person's work.
fn facts(view: &ViewInstance) -> Vec<String> {
    let shown = texts(view);
    let read = |label: &str| {
        shown
            .iter()
            .find(|line| line.starts_with(label))
            .cloned()
            .unwrap_or_else(|| panic!("{label}: {shown:?}"))
    };
    vec![
        read("Workspaces it keeps"),
        read("Your shortcuts"),
        read("Your agents' turns"),
        read("Offloaded work"),
        read("Your work here"),
    ]
}

/// The row a list of devices stands in and the page one device opens on are one view: both read
/// the same device's record, and say the same of what it does for the person.
#[test]
fn the_device_row_and_page_show_the_same_facts() {
    let (_held, row) = window("row");
    let (_held, page) = window("page");
    assert_eq!(
        facts(&row),
        facts(&page),
        "one view draws both places, so the facts read the same"
    );
    let shown = texts(&page);
    assert!(
        shown.iter().any(|line| line == "Workspaces it keeps")
            && shown.iter().any(|line| line.contains("Studio")),
        "the page says what the device keeps: {shown:?}"
    );
    assert!(
        shown.iter().any(|line| line == "Takes them"),
        "a device offering its compute takes the person's agents' turns: {shown:?}"
    );
}

/// The page says what the device is and where it is; the row, standing on a list that already
/// names the device, says only what it does.
#[test]
fn the_page_names_the_device_and_where_it_is() {
    let (_held, page) = window("page");
    let shown = texts(&page);
    for word in [
        "Name",
        "Ada's desktop",
        "Here now",
        "Over the internet",
        "Screens",
    ] {
        assert!(shown.iter().any(|line| *line == word), "{word}: {shown:?}");
    }
    assert!(
        !shown.iter().any(|line| line == "This device"),
        "the page's title names the device, so no heading repeats it: {shown:?}"
    );
    let (_held, row) = window("row");
    let shown = texts(&row);
    assert!(
        !shown.iter().any(|line| line == "Ada's desktop"),
        "the row says nothing the list around it says: {shown:?}"
    );
}

/// A device the person's record does not hold is nobody's: the page says so rather than drawing
/// no facts at all.
#[test]
fn a_page_of_a_device_that_is_not_the_persons_says_so() {
    let metas = platform::platform_packages().expect("the platform's packages read");
    let compiled = tilolang::compile_package(CALLER, &tilolang::IdsLock::new(), &metas)
        .expect("the caller compiles");
    let host = Host::new(me(), || None).expect("a host");
    host.load_compiled(&compiled).expect("the caller loads");
    platform::load(host.runtime(), &compiled.meta.uses);
    host.runtime()
        .set_reading(&devices(), &devices_reading())
        .expect("the devices reading is set");
    let id = host
        .package(&compiled.meta.app)
        .expect("the caller is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == "device_here")
        .expect("the view is declared")
        .id
        .clone();
    let mut view = host
        .runtime()
        .open_view(
            &me(),
            &id,
            vec![
                Value::resource(&devices()),
                Value::text("ff".repeat(32).as_str()),
                Value::text("page"),
            ],
        )
        .expect("the view opens");
    view.poll_patches().expect("the view draws");
    let shown = texts(&view);
    assert!(
        shown
            .iter()
            .any(|line| line == "This device isn't one of yours"),
        "{shown:?}"
    );
}

/// The one control stops the person's work on the device, asking the record that decides it:
/// the device's own action, with the device and what the control changes it to.
#[test]
fn stopping_the_work_asks_the_devices_record() {
    let (host, view) = window("row");
    let seen = Rc::new(RefCell::new(Vec::new()));
    host.runtime()
        .set_invoker(crate::fixtures::Sent(Rc::clone(&seen)));
    let stop = labelled(view.tree(), "ui.Button", "Stop my work here");
    view.press_answering(&host, &me(), &stop)
        .expect("the work is stopped");
    let asked = seen.borrow().clone();
    let args = asked
        .iter()
        .find_map(|invocation| match invocation {
            Invocation::Action {
                app, name, args, ..
            } if app.as_str() == "so.tilo.device" && name == "run-work" => Some(args.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("so.tilo.device#run-work: {asked:?}"));
    assert!(
        args.iter()
            .any(|(named, value)| named == "device" && *value == Value::text(DESKTOP)),
        "the record is written for the device the row stands for: {args:?}"
    );
    assert!(
        args.iter()
            .any(|(named, value)| named == "runs" && *value == Value::Bool(false)),
        "the control stops the person's work there: {args:?}"
    );
}

/// Remote draws the device's page with the view the device publishes, not a copy of its own: the
/// words of that one view are the app's own once it compiles, and the view it draws it through is
/// the device package's.
#[test]
fn remote_draws_the_device_through_the_devices_own_view() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/remote");
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    let metas = platform::platform_packages().expect("the platform's packages read");
    let compiled = tilolang::compile_package_source(&source, &ids, &metas)
        .expect("Remote compiles against the platform");
    let words: Vec<&str> = compiled
        .meta
        .words
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    for word in [
        "Here now",
        "Workspaces it keeps",
        "Your work here",
        "Stop my work here",
    ] {
        assert!(
            words.contains(&word),
            "Remote draws the device's own view, its words included: {word} in {words:?}"
        );
    }
}
