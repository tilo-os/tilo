//! Flow 2 of `docs/architecture/flows.md`, its window step: a window is carried onto a screen of
//! another of the person's devices, and a window is resized, each by the window's own published
//! action — the same action a person's drag, an agent and a script ask.
//!
//! Two real sessions of one person, each on its own device's daemon and reaching the workspace
//! through a real site, as a deployed device runs: the move is the one published action, and what
//! each device's windows show is how the step is read.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "test fixtures: a failed step is the assertion, and the devices live until their \
              sessions end"
)]

use serde_json::json;
use tilo_actions::ActionAddress;
use tilo_actions::remote::{CatalogueRow, RemoteActionTarget};

use crate::common::people::{
    Device, Site, seed_the_apps, two_devices_of_one_person_running, waited,
};

/// The app whose notebook the laptop has in front.
const NOTES: &str = "so.tilo.notes";

/// The resource a window of `app` shows on `device`, as its place reads it.
fn shown_resource(device: &Device, app: &str) -> Option<String> {
    let windows = device.ask(&json!({"op": "windows"}));
    windows["answer"]["windows"]
        .as_array()?
        .iter()
        .find(|row| row["app_id"] == app && row["resource"].is_string())
        .and_then(|row| row["resource"].as_str())
        .map(str::to_owned)
}

/// The root record of `app`, as the session publishes it.
fn root_of(device: &Device, app: &str) -> String {
    let wanted = format!("tl:{app}:root-");
    tilo_test_env::wait_for(format!("{}'s list of {app}'s roots", device.label), || {
        device
            .actions()
            .into_iter()
            .map(|row: CatalogueRow| row.resource.id)
            .find(|id| id.starts_with(&wanted))
    })
}

/// Open `resource` on `device`, as a person opening it from search or Files does.
fn open_here(device: &Device, resource: &str) {
    let open = device
        .offered("shell:layout", "open")
        .unwrap_or_else(|| panic!("{} publishes the layout's open", device.label));
    tilo_test_env::wait_for(format!("{} to open {resource}", device.label), || {
        let opened = device.act(&open, &json!({ "resource": resource }));
        opened.get("err").is_none().then_some(())
    });
}

/// Wait until a window of `app` on `device` shows `resource`.
fn waits_showing(what: &str, site: &Site, device: &Device, app: &str, resource: &str) {
    waited(what, site, &[device], || {
        shown_resource(device, app).as_deref() == Some(resource)
    });
}

/// The tab of the window of `app` on `device` that shows `resource`.
fn tab_showing(device: &Device, app: &str, resource: &str) -> Option<String> {
    let windows = device.ask(&json!({"op": "windows"}));
    windows["answer"]["windows"]
        .as_array()?
        .iter()
        .find(|row| row["app_id"] == app && row["resource"] == resource)
        .map(|row| row["tab"].to_string())
}

/// The named controls on `device`'s shell whose name ends with `suffix`.
fn targets_ending(device: &Device, suffix: &str) -> Vec<String> {
    let listed = device.ask(&json!({"op": "list_targets"}));
    listed["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|target| target["name"].as_str())
        .filter(|name| name.ends_with(suffix))
        .map(str::to_owned)
        .collect()
}

/// A window is resized and then carried onto the phone's screen by its own published actions,
/// and a window the desktop does not hold is refused by name.
#[test]
fn a_window_moves_and_resizes_by_its_own_published_actions() {
    seed_the_apps();
    let (site, _ada, laptop, phone) = two_devices_of_one_person_running(&[NOTES]);

    // The laptop's window shows the notebook, and the window resource it publishes is the one
    // both actions act on.
    let notebook = root_of(&laptop, NOTES);
    open_here(&laptop, &notebook);
    waits_showing(
        "the laptop shows its notebook",
        &site,
        &laptop,
        NOTES,
        &notebook,
    );
    let tab = tab_showing(&laptop, NOTES, &notebook).expect("the notebook's window");
    let window = format!("desktop:tab:{tab}");

    // The laptop learns the phone's screens from the record of the person's devices: until its
    // window menu offers the phone's screen, a move to the phone is kept here with a notice, so
    // the action is held to the same readiness a person's menu is.
    let menu = laptop
        .offered("desktop:window-menu", "open")
        .expect("the laptop publishes the window menu");
    tilo_test_env::wait_for("the laptop's menu offers the phone's screen", || {
        let opened = laptop.act(&menu, &json!({ "tab": tab }));
        assert!(opened.get("err").is_none(), "the menu opens: {opened}");
        if targets_ending(&laptop, "Move to display").is_empty() {
            return None;
        }
        laptop.press("Move to display");
        targets_ending(&laptop, " on Ada's phone")
            .into_iter()
            .next()
    });

    // The notebook takes a share of its strip by its window's resize action.
    let resize = laptop
        .offered(&window, "resize")
        .unwrap_or_else(|| panic!("the laptop publishes a window's resize"));
    let resized = laptop.act(&resize, &json!({ "permille": 300 }));
    assert!(
        resized.get("err").is_none(),
        "a window is resized by its own action: {resized}"
    );

    // A screen the desktop does not have is refused by name.
    let move_it = laptop
        .offered(&window, "move")
        .unwrap_or_else(|| panic!("the laptop publishes a window's move"));
    let unknown = laptop.act(&move_it, &json!({ "to": { "display": "9999" } }));
    assert!(
        unknown["err"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("Display unavailable")),
        "a display the desktop does not have is refused by name: {unknown}"
    );

    // The notebook is carried onto the phone's screen by its own move action: the phone opens
    // the same notebook there, and the laptop's window closes once it did.
    let phone_key = hex::encode(phone.cert.device_public_key);
    let moved = laptop.act(&move_it, &json!({ "to": { "device": phone_key } }));
    assert!(
        moved.get("err").is_none(),
        "a window is moved onto another device's screen by its own action: {moved}"
    );
    waits_showing(
        "the phone shows the notebook moved to it",
        &site,
        &phone,
        NOTES,
        &notebook,
    );
    waited(
        "the laptop's notebook window closes once the phone shows it",
        &site,
        &[&laptop, &phone],
        || tab_showing(&laptop, NOTES, &notebook).is_none(),
    );

    // A window the desktop does not hold is refused by name.
    let missing = RemoteActionTarget {
        provider: "so.tilo.session".into(),
        address: ActionAddress::new("desktop:tab:999999", "move"),
    };
    let refused = laptop.act(&missing, &json!({ "to": { "device": phone_key } }));
    assert!(
        refused["err"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("not on this desktop")),
        "a window the desktop does not hold is refused by name: {refused}"
    );
}
