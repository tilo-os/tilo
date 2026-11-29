//! What a person does in the moment before their daemon names the workspace they start in: the
//! shell shows a workspace of its own until then, which no device holds. An open and a look at the
//! history in that moment wait for the person's own workspace to take its place, and
//! act and read there.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use serde_json::json;
use tilo_session::{Options, Session};
use tilo_session_core::desktop::state::ACTIVITY_APP;
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;

use crate::common::{HEIGHT, NOTES, WIDTH};

/// A headless session on its own device's daemon, the person's apps installed there: what a person
/// sees when they sit down at their computer.
fn session(root: &std::path::Path) -> Session {
    crate::common::on_its_daemon_with(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        |device| Options {
            collab: false,
            state: Some(root.join("state")),
            asks: Some(crate::common::person_asked()),
            services: crate::common::seeded_apps_of(device),
            app_socket: tilo_session::AppSocket::At(root.join("app_wire.sock")),
            ..Options::default()
        },
    )
}

/// The workspace the shell shows, as the shell keeps it: the workspace it started with until the daemon names the
/// person's own.
fn shown(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front")
}

/// Open `app` through the shell's own action, as the launcher's row does.
fn open(session: &mut Session, app: &str) {
    session
        .invoke(
            CHROME_RESOURCE,
            "open-app",
            json!({ "app": app }).as_object().expect("an object"),
        )
        .expect("the launcher opens the app");
}

/// An app the person opens before their daemon names the workspace they start in is held in its
/// tab until the person's own workspace takes its place, and opens there: never in the
/// workspace no device holds.
#[test]
fn an_app_opened_before_the_daemon_names_the_workspace_opens_in_the_one_it_holds() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = session(root.path());
    let pressed_in = shown(&session);
    open(&mut session, NOTES);
    let held = crate::common::wait_for(&mut session, "the workspace a device holds", |session| {
        session.workspace_in_front()
    });
    assert_ne!(
        pressed_in, held,
        "the press came before the daemon named the workspace"
    );
    let notes = crate::common::wait_for(&mut session, "Notes' window", |session| {
        crate::common::windows(session)
            .into_iter()
            .find(|window| window.app_key == NOTES)
    });
    assert_eq!(
        notes.workspace_key, held,
        "Notes opened in the workspace a device holds, not the one the shell started with"
    );
}

/// The history opened before the daemon names the workspace the person starts in reads it once the
/// person's own workspace takes its place: the view stays open, and its first reading is
/// the held workspace's, never a workspace nothing keeps.
#[test]
fn a_history_opened_before_the_daemon_names_the_workspace_reads_it_after() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = session(root.path());
    let pressed_in = shown(&session);
    session
        .invoke(
            CHROME_RESOURCE,
            "activity",
            json!({ "workspace": pressed_in, "view": "catch-up" })
                .as_object()
                .expect("an object"),
        )
        .expect("the history opens");
    let held = crate::common::wait_for(&mut session, "the workspace a device holds", |session| {
        session.workspace_in_front()
    });
    assert_ne!(
        pressed_in, held,
        "the history opened before the daemon named the workspace"
    );
    let read = crate::common::wait_for(&mut session, "the history to read", |session| {
        session.settle_services();
        session
            .read("workspace.activity")
            .filter(|read| read.get("feed").is_some_and(|feed| !feed.is_null()))
    });
    assert!(
        read["feed"]["total"].is_number(),
        "the history reads the workspace's changes: {read}"
    );
    let activity = crate::common::wait_for(&mut session, "the history's window", |session| {
        crate::common::windows(session)
            .into_iter()
            .find(|window| window.app_key == ACTIVITY_APP)
    });
    assert_eq!(
        activity.workspace_key, held,
        "the history's window stands in the workspace a device holds"
    );
}
