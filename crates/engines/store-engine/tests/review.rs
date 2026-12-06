//! Review uses the file a window was handed. Only the install job asks its workspace.

#![cfg(unix)]

#[path = "support/package.rs"]
mod package;
mod support;

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use support::{WORKSPACE, daemon};
use tilo_store_engine::Store;
use tilolang_engine::{Asked, Caller, JobSink, Provider as _, State};

fn install(input: &str, press: &str) -> Result<(State, Value), String> {
    let (send, receive) = mpsc::channel();
    Store.start_asked(
        press,
        "install",
        input,
        Some(Asked {
            workspace: WORKSPACE,
            invocation: press,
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

fn refused(input: &Value, press: &str, reason: &str) -> Result<(), String> {
    let (state, detail) = install(&input.to_string(), press)?;
    let why = detail.get("why").and_then(Value::as_str);
    if state == State::Failed && why.is_some_and(|why| why.contains(reason)) {
        Ok(())
    } else {
        Err(format!(
            "expected refusal {reason:?}, got {state:?} with {detail}"
        ))
    }
}

#[test]
fn a_file_reviews_on_the_app_line_and_only_a_checked_press_uploads_it() {
    let scratch = tempfile::tempdir().expect("a scratch runtime");
    let bytes = package::reviewed_package(scratch.path()).expect("the signed file");
    let meta =
        tilo_app_package::tapp::read(bytes.as_slice(), &mut tilo_app_package::blobs::DiscardBlobs)
            .expect("the signed file reads")
            .meta;
    let publisher = hex::encode(meta.root.publisher_identity);
    let window = tilo_actions::content::register_for_resources();
    let _here = window.enter();
    let content = tilo_content::ContentStore::memory().for_one_workspace();
    let file = format!(
        "tilo.content:{}",
        content.put(&bytes).expect("the file is kept")
    );
    tilo_resource::content::register(&window.handle(), content);

    let socket = scratch.path().join("native.sock");
    let served = daemon(
        &socket,
        vec![
            json!({"attestors": [], "revoked": [{"pubkey_hex": publisher}]}),
            json!({"attestors": []}),
            json!({"attestors": [], "revoked": []}),
            json!({"kept": true}),
            json!({}),
        ],
    )
    .expect("the daemon starts");
    tilo_action_line::keep_own(app_cli::device::line_at(&socket).expect("the app's line"));
    let answer = tilo_action_line::continues(WORKSPACE, None, || {
        Store.call("review", &json!({"file": file}).to_string())
    })
    .expect("the local review");
    let review: Value = serde_json::from_str(&answer).expect("a review");
    assert_eq!(review["trouble"], "");
    assert_eq!(review["root"], hex::encode(meta.id.0));
    let item: Value = serde_json::from_str(review["item"].as_str().expect("an item")).unwrap();
    assert_eq!(item["trust"], "unverified");
    assert_eq!(
        item["key"],
        tilo_app_package::trust::short_fingerprint(&publisher)
    );
    assert_eq!(item["publisher"], publisher);
    assert_eq!(item["digest"], blake3::hash(&bytes).to_hex().to_string());
    let input = json!({
        "kind": "local", "identity": item["identity"], "root": review["root"],
        "publisher": publisher, "version": item["available"], "file": file,
    });
    let press = || tilo_actions::InvocationId::new().to_string();
    for field in ["identity", "root", "publisher", "version"] {
        let mut stale = input.clone();
        stale[field] = json!("changed");
        refused(&stale, &press(), "Review it again").expect(field);
    }
    refused(&input, "", "Install reviewed package").expect("no invocation");
    refused(&input, &press(), "refuses this publisher").expect("revoked publisher");
    refused(&input, &press(), "trust list").expect("incomplete trust list");
    let accepted = press();
    let (state, answer) = install(&input.to_string(), &accepted).expect("the job answers");
    assert!(matches!(state, State::Done), "{answer}");
    refused(&input, &press(), "no answer left").expect("the workspace refuses the read");

    let calls = served.asked().expect("the daemon stops");
    let paths: Vec<_> = calls
        .iter()
        .map(|call| call["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "workspace/trust#list",
            "workspace/trust#list",
            "workspace/trust#list",
            "workspace/apps#upload",
            "workspace/apps#install",
            "workspace/trust#list",
        ]
    );
    assert!(calls.iter().all(|call| call["serving"].is_string()));
    for call in &calls[2..5] {
        assert_eq!(call["serving"], accepted);
    }
    assert_eq!(calls[3]["args"]["data"], hex::encode(&bytes));
    assert_eq!(calls[4]["args"]["package"], review["root"]);
}
