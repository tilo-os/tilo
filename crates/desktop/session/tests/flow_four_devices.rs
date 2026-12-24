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

use crate::common::people::{
    Device, Site, seed_the_apps, two_devices_of_one_person_running, waited,
};

/// The app whose notebook the laptop has in front.
const NOTES: &str = "so.tilo.notes";

/// The resource a window of `app` shows on `device`, as its place reads it.
use crate::common::helpers::device_shown_resource as shown_resource;

use crate::common::helpers::root_of_device as root_of;

/// Open `resource` on `device`, as a person opening it from search or Files does.
use crate::common::helpers::device_open_here as open_here;

/// Wait until a window of `app` on `device` shows `resource`.
fn waits_showing(what: &str, site: &Site, device: &Device, app: &str, resource: &str) {
    waited(what, site, &[device], || {
        shown_resource(device, app).as_deref() == Some(resource)
    });
}

/// The tab of the window of `app` on `device` that shows `resource`.
use crate::common::helpers::device_tab_showing as tab_showing;

use crate::common::helpers::targets_ending;

/// A window is resized and then carried onto the phone's screen by its own published actions,
/// and a window the desktop does not hold is refused by name.
#[test]
fn a_window_moves_and_resizes_by_its_own_published_actions() {
    // Both devices open the same new notebook. Neither populates it with sample notes.
    tilo_test_env::pin(
        tilo_session::seeded_apps::SEED_SCENARIO_ENV,
        "an empty notebook",
    );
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

    let publisher = phone.publisher().expect("the phone publishes its presence");
    waited(
        "the laptop sees the phone in Studio",
        &site,
        &[&laptop, &phone],
        || {
            laptop
                .present(&site.workspace)
                .iter()
                .any(|(who, _)| who == &publisher)
        },
    );
    // The laptop learns the phone's screens from the record of the person's devices: until its
    // window menu offers the phone's screen, a move to the phone is kept here with a notice, so
    // the action is held to the same readiness a person's menu is.
    laptop.press("This window");
    tilo_test_env::wait_for("the laptop's menu offers the phone's screen", || {
        targets_ending(&laptop, " on Ada's phone")
            .into_iter()
            .next()
    });
    laptop.press("This window");

    // Each window is a child of the shell, one level below the top-level actions.
    let windows = laptop.children("desktop:shell");
    // The notebook takes a share of its strip by its window's resize action.
    let resize = Device::offered_in(&windows, &window, "resize")
        .unwrap_or_else(|| panic!("{window} does not offer resize"));
    let resized = laptop.act(&resize, &json!({ "permille": 300 }));
    assert!(
        resized.get("error").is_none(),
        "a window is resized by its own action: {resized}"
    );

    // A screen the desktop does not have is refused by name.
    let move_it = Device::offered_in(&windows, &window, "move")
        .unwrap_or_else(|| panic!("{window} does not offer move"));
    let unknown = laptop.act(&move_it, &json!({ "to": { "display": "9999" } }));
    assert!(
        unknown["error"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("Display unavailable")),
        "a display the desktop does not have is refused by name: {unknown}"
    );

    // The notebook is carried onto the phone's screen by its own move action: the phone opens
    // the same notebook there, and the laptop's window closes once it did.
    let phone_key = hex::encode(phone.cert.device_public_key);
    let moved = laptop.act(&move_it, &json!({ "to": { "device": phone_key } }));
    assert!(
        moved.get("error").is_none(),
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
        || {
            let state = laptop.state();
            let notices = &state["state"]["notifications"];
            assert!(
                !notices.as_array().is_some_and(|items| items
                    .iter()
                    .any(|item| item["title"] == "Notes did not move to Ada's phone")),
                "{notices}"
            );
            tab_showing(&laptop, NOTES, &notebook).is_none()
        },
    );

    assert!(
        tab_showing(&phone, NOTES, &notebook).is_some(),
        "the phone keeps the notebook after the laptop closes it"
    );

    // A caller may still hold the action it discovered before the move.
    let refused = laptop.act(&move_it, &json!({ "to": { "device": phone_key } }));
    assert!(
        refused["error"]["message"]
            .as_str()
            .is_some_and(|why| why.contains("not on this desktop")),
        "the closed window {move_it:?} is refused by name: {refused}"
    );
}
