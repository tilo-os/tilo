//! The Store reads and retains the catalogue for the workspace that opened it.

#![cfg(unix)]

mod support;

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use support::{WORKSPACE, daemon};
use tilolang_engine::{Asked, Caller, JobSink, Provider as _, State};

#[test]
fn a_window_reads_updates_only_for_its_workspace() {
    let scratch = tempfile::tempdir().expect("a scratch runtime");
    let socket = scratch.path().join("native.sock");
    let app = "org.example.Notes";
    let offer = app_cli::CatalogueApp {
        package_id: app.into(),
        display_name: "Notes".into(),
        version: "2.0.0".into(),
        description: "A notebook".into(),
        ..Default::default()
    };
    let served = daemon(
        &socket,
        vec![
            json!({}),
            json!({}),
            json!({"apps": [{"app": app, "version": "1.0.0", "pinned": true}]}),
            json!({"apps": [offer], "bots": [], "unreachable": []}),
            json!({}),
            json!({"apps": [{"app": app, "version": "2.0.0", "pinned": false}]}),
            json!({"apps": [offer], "bots": [], "unreachable": []}),
        ],
    )
    .expect("the workspace daemon starts");
    tilo_action_line::keep_own(
        app_cli::device::line_at(&socket).expect("the app receives its line"),
    );
    let store = tilo_store_engine::Store;
    // Public links use the upstream case, while both workspace actions
    // address the same canonical key.
    let change = json!({"identity": "org.example.Editor", "kind": "flatpak"});
    for op in ["install", "uninstall"] {
        let (state, detail) = job(op, op, &change).expect("the Flatpak job ends");
        assert!(matches!(state, State::Done), "{detail}");
    }
    let (state, detail) = job("read-apps", "catalogue", &json!({})).expect("the Store job ends");
    assert!(matches!(state, State::Done), "{detail}");
    let read = || store.call("catalogue", "{}");
    let catalogue =
        tilo_action_line::continues(WORKSPACE, None, read).expect("the workspace answers");
    let answer: Value = serde_json::from_str(&catalogue).expect("a catalogue");
    let item: Value = serde_json::from_str(answer["items"][0].as_str().expect("an app row"))
        .expect("a listed app");
    assert_eq!(item["description"], "A notebook");
    assert_eq!(item["installed"], "1.0.0");
    assert_eq!(item["available"], "2.0.0");
    assert_eq!(item["pinned"], true);

    let other = "aa6be082-0ad7-4ab1-9f1e-fe695c69a929";
    assert!(tilo_action_line::continues(other, None, read).is_err());
    assert!(read().is_err());
    let selected = json!({"list": [{
        "identity": app, "kind": "tilo", "version": "2.0.0",
        "publisher": "ab".repeat(32), "root": "cd".repeat(32)
    }]});
    let (state, detail) = job("upgrade", "update-all", &selected).expect("the Store job ends");
    assert!(matches!(state, State::Done), "{detail}");
    let refreshed = tilo_action_line::continues(WORKSPACE, None, read).unwrap();
    let answer: Value = serde_json::from_str(&refreshed).unwrap();
    let item: Value = serde_json::from_str(answer["items"][0].as_str().unwrap()).unwrap();
    assert_eq!(item["installed"], "2.0.0");
    assert_eq!(item["updatable"], false);

    // The daemon refuses a subsequent batch. It must not end as a success.
    let (state, detail) = job("refused", "update-all", &selected).expect("the Store job ends");
    assert!(matches!(state, State::Failed), "{detail}");
    assert!(detail["why"].as_str().unwrap().contains(app));
    let calls = served.asked().expect("the daemon stops");
    let (flatpak, calls) = calls.split_at(2);
    assert_eq!(flatpak[0]["path"], "workspace/apps#install");
    assert_eq!(flatpak[1]["path"], "workspace/apps#uninstall");
    assert_eq!(flatpak[0]["args"]["app"], "org.example.editor");
    assert_eq!(flatpak[1]["args"]["app"], "org.example.editor");
    assert_eq!(flatpak[0]["args"]["version"], "stable");
    assert_eq!(
        flatpak[0]["args"]["flatpak"],
        format!("app/org.example.Editor/{}/stable", std::env::consts::ARCH)
    );
    assert_eq!(calls.len(), 6);
    assert_eq!(calls[2]["path"], "workspace/apps#install");
    assert_eq!(calls[2]["args"]["package"], "cd".repeat(32));
    assert_eq!(calls[2]["args"]["version"], "2.0.0");
    assert_eq!(calls[1]["args"]["catalogue"], true);
}

fn job(id: &str, op: &str, input: &Value) -> Result<(State, Value), String> {
    let store = tilo_store_engine::Store;
    let (send, receive) = mpsc::channel();
    store.start_asked(
        id,
        op,
        &input.to_string(),
        Some(Asked {
            workspace: WORKSPACE,
            invocation: "",
        }),
        Caller::Person,
        JobSink::new(move |state, detail| {
            if matches!(state, State::Done | State::Failed | State::Cancelled) {
                let _ = send.send((state, detail));
            }
        }),
    )?;
    receive
        .recv_timeout(Duration::from_secs(10))
        .map_err(|error| error.to_string())
}
