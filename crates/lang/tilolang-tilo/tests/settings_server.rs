//! Settings' This device's server pane: the web page it serves browsers, read off the server
//! settings the daemon publishes — no domain name means the certificate is one only the person's
//! devices trust, and one that browsers outside the workspace warn about; a domain name replaces
//! that with the name browsers reach it by.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use crate::fixtures::texts;
use serde_json::{Value as Json, json};
use tilolang_runtime::{ResourceRef, ViewInstance};
use tilolang_tilo::host::Host;
use tilolang_tilo::platform::platform_roots;

const APP: &str = "so.tilo.settings";

/// What the session publishes of this device's server settings, as the pane's view names it.
fn publish(host: &Host, fields: &Json) {
    let (published, ty) = platform_roots()
        .into_iter()
        .find(|(_, root)| root == "so.tilo.device#Server")
        .unwrap_or_else(|| panic!("the server settings are one of the platform's resources"));
    let reference = ResourceRef::parse_id(&published, ty).expect("a resource id");
    host.runtime()
        .set_reading(&reference, &fields.to_string())
        .expect("the reading is handed in");
}

/// This device's server settings with the web page `web`.
fn server_settings(web: Json) -> Json {
    json!({
        "configured": true,
        "problem": null,
        "state-root": "/var/lib/tilo-server",
        "web": web,
        "work": {
            "from": "nobody",
            "when": {"charging-only": false, "free-cpu-percent": 0, "free-memory-percent": 0},
        },
        "services": { "app-serving": true },
    })
}

/// The pane the window shows, opened on its own with this device's server settings.
fn pane(web: Json) -> ViewInstance {
    let (host, _compiled) = crate::fixtures::settings_host();
    pane_on(&host, web)
}

/// The pane `host` shows with this device's server settings.
fn pane_on(host: &Host, web: Json) -> ViewInstance {
    publish(host, &server_settings(web));
    let id = host
        .package(APP)
        .expect("the app is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == "device_server_pane")
        .expect("the server pane is declared")
        .id
        .clone();
    let mut view = host
        .runtime()
        .open_view(
            &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
            &id,
            Vec::new(),
        )
        .expect("the pane opens");
    // A view that reads a resource of another app draws its waiting skeleton first: the read
    // lands on the next draw.
    for _ in 0..4 {
        view.poll_patches().expect("the pane draws");
        if view.tree().kind != "ui.Skeleton" {
            return view;
        }
    }
    panic!(
        "the pane draws, not its waiting skeleton: {:?}",
        view.tree()
    );
}

/// The line saying a browser outside the workspace warns about the certificate.
const WARNING: &str =
    "Browsers outside your workspace will warn that this server's certificate is not trusted.";

#[test]
fn a_server_with_no_domain_name_says_browsers_outside_its_workspace_warn() {
    let shown = texts(&pane(json!({ "domain": null })));
    assert!(
        shown.iter().any(|text| text == WARNING),
        "the pane warns about the certificate: {shown:?}"
    );
}

/// The launch-speed switch: the pane reads whether this device keeps a process ready, says what it
/// costs, and pressing it asks the device's own action to do the other.
#[test]
fn the_pane_keeps_a_process_ready_for_apps_as_the_device_does() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use tilolang_runtime::delegate::Invocation;

    use crate::fixtures::Sent;
    use crate::fixtures::control_under;
    use crate::fixtures::invoker::Answered as _;

    let (host, _compiled) = crate::fixtures::settings_host();
    let (published, ty) = platform_roots()
        .into_iter()
        .find(|(_, root)| root == "so.tilo.device#Spares")
        .expect("the spare processes are one of the platform's resources");
    let spares = ResourceRef::parse_id(&published, ty).expect("a resource id");
    host.runtime()
        .set_reading(&spares, &json!({ "keeping": true }).to_string())
        .expect("the reading is handed in");
    let view = pane_on(&host, json!({ "domain": null }));
    let shown = texts(&view);
    assert!(
        shown
            .iter()
            .any(|text| text.starts_with("This device then keeps one spare process")),
        "the pane says what a spare costs: {shown:?}"
    );

    let sent = Rc::new(RefCell::new(Vec::new()));
    host.runtime().set_invoker(Sent(Rc::clone(&sent)));
    view.press_answering(
        &host,
        &tilolang_runtime::Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        &control_under(
            view.tree(),
            "Keep a process ready to open apps",
            "ui.Button",
        ),
    )
    .expect("keeping is turned off");
    let sent = sent.borrow().clone();
    let [
        Invocation::Action {
            app, name, args, ..
        },
    ] = sent.as_slice()
    else {
        panic!("one verb of the device: {sent:?}");
    };
    assert_eq!((app.as_str(), name.as_str()), ("so.tilo.device", "keep"));
    assert!(
        args.iter()
            .any(|(named, value)| named == "on"
                && *value == tilolang_tilo::runtime::Value::Bool(false)),
        "the switch that showed it on turns it off: {args:?}"
    );
}

#[test]
fn a_server_with_a_domain_name_says_the_name_instead() {
    let shown = texts(&pane(json!({ "domain": "home.example.org" })));
    assert!(
        shown.iter().any(|text| text == "home.example.org"),
        "the pane names the domain browsers reach it by: {shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text == WARNING),
        "a certificate browsers can verify leaves nothing to warn about: {shown:?}"
    );
}
