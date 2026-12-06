//! The controls the session lists of a tilolang app's window are the controls of the page it
//! draws now: a press by name, aimed at a control's rect, or made by assistive technology after
//! the window switched page reaches the page on screen, never the one before it.
//!
//! The session is the real one its device's daemon starts, and the app is a real tilolang package
//! in a window process of its own, so what it lists is what the app published of the frame it
//! presented.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test fixtures: a failed step is the assertion, and the device lives until the \
              session ends"
)]

use serde_json::json;

use crate::common::people::{Device, Person};

/// The tilolang apps the walks open, whose windows are pages a sidebar switches.
const CLOCKS: &str = "so.tilo.clocks";
const TASKS: &str = "so.tilo.tasks";

/// Install `app` in `device`'s store, as a device the person installed it on has it: the package
/// this run built, and the runtimes its window starts on.
fn install(device: &Device, app: &str) {
    let built = crate::common::dev_apps::install_named(&device.store(), &[app]);
    assert_eq!(built, [app], "{} installs {app}", device.label);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
}

use crate::common::helpers::target_drawn as drawn;

use crate::common::helpers::device_named as named;

use crate::common::helpers::device_wait_drawn as wait_drawn;

use crate::common::helpers::device_press as press;

use crate::common::helpers::device_click_target as click;

/// Type `text` as the person does, into whatever holds the keyboard.
fn type_text(device: &Device, text: &str) {
    let answer = device.ask(&json!({"op": "type", "text": text}));
    assert!(
        answer.get("error").is_none(),
        "{} types {text:?}: {answer}",
        device.label
    );
}

/// A window that switched page lists the controls of the page it drew, where it drew them, and a
/// press by name reaches the new page's control.
#[test]
fn a_window_that_switched_page_lists_and_presses_the_page_it_drew() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    install(&device, CLOCKS);
    device.start();
    device.open(CLOCKS);
    device.wait_for_window(CLOCKS);

    // The window opens on a page whose sidebar offers the others.
    wait_drawn(&device, "Alarms");
    // The person picks Alarms: the alarm page's own field stands where the timers page's
    // controls did.
    press(&device, "Alarms");
    let field = wait_drawn(&device, "Enter alarm name");
    assert!(
        named(&device, "Tea")
            .into_iter()
            .all(|target| !drawn(&target)),
        "the timers page's start is not listed as drawn on the alarm page: {}\n{}",
        serde_json::to_string(&named(&device, "Tea")).unwrap_or_default(),
        device.diagnostic()
    );

    // The field's rect is of the page on screen: a press aimed there puts the keyboard in it,
    // and what the person types is the alarm's.
    click(&device, &field);
    type_text(&device, "Wake up");
    // A control only the alarm page draws, pressed by name: the press reaches this page's
    // button, and the alarm it added shows in the window it drew next.
    press(&device, "Add alarm");
    wait_drawn(&device, "Wake up");
}

/// A list row is named by its title and answers a press by it: the row's own activate runs, and
/// what it opens stands.
#[test]
fn a_list_row_is_pressed_by_its_title_and_opens_what_it_names() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    install(&device, TASKS);
    device.start();
    device.open(TASKS);
    device.wait_for_window(TASKS);

    // The window opens on the list of today, whose field says what a task added there is for.
    let entry = wait_drawn(&device, "New task for today");
    // The entry's place on the page on screen takes the person's words.
    click(&device, &entry);
    type_text(&device, "Buy milk");
    let answer = device.ask(&json!({"op": "key", "key": "Enter"}));
    assert!(
        answer.get("error").is_none(),
        "{} presses Enter: {answer}",
        device.label
    );

    // The task stands as a row of the list, named by the task's title.
    wait_drawn(&device, "Buy milk");
    // Pressing the row by its title runs the row's activate, which opens the task's page.
    press(&device, "Buy milk");
    wait_drawn(&device, "Add a subtask");
}

/// Settings, whose sidebar offers every pane it shows.
const SETTINGS: &str = "so.tilo.settings";

/// Settings' sidebar offers every pane by name, the rows its window keeps below the edge included:
/// what a screen reader, an agent or a story presses without scrolling to it first.
#[test]
fn the_settings_sidebar_offers_every_pane() {
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    // The device image ships Settings and lists its signer. A user-installed package
    // cannot ask to change every setting, even when it has the same app id.
    let system = device.directory().join("system/tilo-apps");
    let built = crate::common::dev_apps::install_named(&system, &[SETTINGS]);
    assert_eq!(built, [SETTINGS]);
    crate::common::dev_apps::list_as_the_systems_publisher(&system);
    device.env(package_store::layout::SYSTEM_DIR_ENV, system);
    crate::common::dev_apps::install_runtimes(&device.store().join("runtimes"));
    device.start();
    device.open(SETTINGS);
    device.wait_for_window(SETTINGS);
    wait_drawn(&device, "Appearance");

    // Every pane the app shows is a control a caller names, the rows the window keeps below its
    // edge among them: a screen reader, an agent or a keyboard walk finds it without scrolling
    // to it first.
    for pane in [
        "Network",
        "Sound",
        "Diagnostics",
        "Appearance",
        "Keyboard shortcuts",
        "People and access",
        "Accounts",
        "Agent models",
        "Storage",
        "About",
    ] {
        let found = wait_drawn(&device, pane);
        assert_eq!(
            found["name"].as_str(),
            Some(pane),
            "the sidebar names {pane}: {found}\n{}",
            device.diagnostic()
        );
    }

    // Pressing a row the window keeps below its edge brings the pane it stands for into the
    // window.
    press(&device, "Accounts");
    wait_drawn(&device, "Connected accounts");
}
