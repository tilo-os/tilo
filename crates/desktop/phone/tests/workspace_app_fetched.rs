//! A phone runs an app its APK does not carry: one a person installed into their workspace from
//! a `.tapp` (or from the Store, which installs the same way). The workspace's record names the
//! package and its file; the phone's device follows that record as every device of the person's
//! does, fetches the package from the workspace's host, verifies it, and opens it in its own
//! process. A tilolang package is wasm, so nothing about it is built for the phone: the package
//! made for a laptop is the one the phone runs, on the runtimes its APK carries.
//!
//! The daemon reads its places from the process's environment, so this is one process and one
//! binary, as `workspace_apps.rs` is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

#[path = "common/carried.rs"]
mod carried;
mod server;
mod support;

use server::Joined;
use ui::widget::Widget as _;

/// An app the APK does not carry (its `tilolang` list names Notes, Chat, Files and the shell).
const COUNTER: &str = "so.tilo.lang.counter";

#[test]
fn a_phone_fetches_and_runs_an_app_its_workspace_installed_from_a_file() {
    let (_home, server) = server::for_phone();
    server::serving_tilolang(&server);
    let scratch = tempfile::tempdir().unwrap();
    // Built as `tilolang build` builds any package: it names the runtime releases, not this
    // phone's exact builds, and nothing of it is compiled for the phone.
    let counter = server::built("counter", scratch.path()).tapp;
    server.install(&counter);
    carried::declare();
    assert!(
        tilo_runtime::device::package_runs::verified_payload(COUNTER).is_err(),
        "the phone holds no copy of the app before it follows its workspace"
    );

    let Joined { laptop, phone, .. } = server::joined(&server);
    support::until("the phone lists the app its workspace installed", || {
        let apps = phone
            .apps(&server.workspace)
            .map_err(|error| format!("{error:#}"))?;
        apps.iter()
            .any(|app| app.key == COUNTER)
            .then_some(())
            .ok_or_else(|| format!("the phone lists {apps:?}"))
    });

    // The phone's device fetched the package from the workspace's host and installed it; the
    // window opens from that install, verified as a launch verifies it.
    let mut window = support::until("the phone opens the app it fetched", || {
        let connection = phone
            .window_connection(COUNTER, &server.workspace)
            .map_err(|error| format!("{error:#}"))?;
        tilo_phone::view::open(
            COUNTER,
            &server.workspace,
            tilo_phone::view::Records::Workspace(connection),
        )
    });
    assert_eq!(
        window.app(),
        Some(COUNTER),
        "the window runs the fetched app"
    );
    support::until("the window shows the app", || {
        window.update(&(), &());
        let view = window.view().ok_or("the window is not connected")?;
        view.title()
            .map(drop)
            .ok_or_else(|| "the app is starting".to_owned())
    });
    server::press("the app offers its own action", &mut window, "increment");

    drop(window);
    phone.stop().expect("the phone's daemon stops");
    drop(laptop);
}
