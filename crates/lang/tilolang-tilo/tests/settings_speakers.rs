//! The speakers page's set-up flow as actions: beginning a set, picking the outputs, and forming
//! the set across the person's devices, as the page, a script and an agent ask for them.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use serde_json::json;
use tilolang_runtime::Value;

use crate::fixtures::{Sent, set_reading, texts};
use crate::settings_panes::{invoke, open_window, settings};
use tilolang_tilo::host::Host;

/// This laptop's own output and the phone's, as the session publishes the person's speakers.
fn speakers(host: &Host) {
    set_reading(
        host,
        "session:speakers",
        &json!({
            "media_enabled": true,
            "devices": [
                {"id": "lap", "label": "laptop", "online": true, "local": true,
                 "can_join": true, "microphones": [],
                 "outputs": [{"selector": "out", "label": "Session output",
                              "is_default": true}]},
                {"id": "ph", "label": "phone", "online": true, "local": false,
                 "can_join": true, "microphones": [],
                 "outputs": [{"selector": "out", "label": "Session output",
                              "is_default": true}]}
            ],
            "groups": [],
            "calibrations": []
        }),
    );
}

/// The person's speakers as a session lists them, and the calls this app sends on it.
fn ready() -> (Host, Sent) {
    let (host, _) = settings();
    speakers(&host);
    let sent = Sent::new();
    host.runtime().set_foreign_invoker(sent.clone());
    (host, sent)
}

/// Every word the window draws.
fn words(host: &Host) -> Vec<String> {
    let window = open_window(host);
    texts(&window)
}

#[test]
fn a_set_begins_on_the_page_and_names_the_output_of_a_nearby_device() {
    let (host, _) = ready();
    invoke(&host, "open_pane", vec![Value::text("speakers")]);
    assert!(
        words(&host).iter().any(|word| word == "Set up speakers"),
        "the page offers to make a set",
    );
    invoke(&host, "begin_speaker_setup", vec![]);
    invoke(&host, "sync_speakers", vec![]);
    let drawn = words(&host);
    assert!(
        drawn
            .iter()
            .any(|word| word == "Use phone (Session output)"),
        "the phone's output is offered beside the laptop's: {drawn:?}",
    );
}

#[test]
fn the_set_is_formed_across_the_devices_the_person_picked() {
    let (host, sent) = ready();
    invoke(&host, "open_pane", vec![Value::text("speakers")]);
    invoke(&host, "begin_speaker_setup", vec![]);
    invoke(&host, "sync_speakers", vec![]);
    let mut window = open_window(&host);
    for output in ["Use laptop (Session output)", "Use phone (Session output)"] {
        let use_it = window
            .tree()
            .of_kind("ui.Button")
            .into_iter()
            .find(|button| button.props.get("label") == Some(&Value::text(output)))
            .unwrap_or_else(|| panic!("the page offers {output:?}: {:?}", window.tree()))
            .key
            .clone();
        window.fire(&use_it, "press").expect("the output joins");
    }
    invoke(&host, "create_speaker_set", vec![]);
    let calls = sent.calls();
    let grouped = calls
        .iter()
        .find(|(name, _)| name == "create-group")
        .unwrap_or_else(|| panic!("the set is formed on the device: {calls:?}"));
    let arguments = format!("{:?}", grouped.1);
    for named in ["lap", "ph", "left", "right", "Stereo pair"] {
        assert!(
            arguments.contains(named),
            "the set names {named}: {arguments}",
        );
    }
}

#[test]
fn the_actions_the_page_and_an_agent_ask_for_are_published_under_settings() {
    let (host, _) = ready();
    let meta = &host.package("so.tilo.settings").expect("the app").meta;
    for name in [
        "begin_speaker_setup",
        "create_speaker_set",
        "pick_speaker",
        "unpick_speaker",
        "save_speaker_set",
    ] {
        assert!(
            meta.actions.iter().any(|action| action.name == name),
            "the app publishes `{name}`",
        );
    }
}
