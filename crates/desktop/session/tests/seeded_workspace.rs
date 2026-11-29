//! What a person does in the moment before their daemon names the workspace they start in: the
//! shell shows a workspace of its own until then, which no device holds. An open and a look at the
//! history in that moment wait for the person's own workspace to take its place, and act and read
//! there.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use serde_json::json;
use tilo_desktop_model::TileContent;
use tilo_session::{Options, Session};
use tilo_session_core::desktop::state::ACTIVITY_APP;
use tilo_session_core::desktop::verbs::CHROME_RESOURCE;

use crate::common::{HEIGHT, NOTES, WIDTH};

/// A headless session on its own device's daemon, Notes installed on that device: what a person
/// sees when they sit down at their computer.
fn session(root: &std::path::Path) -> Session {
    crate::common::on_its_daemon_with_apps(
        &[tilo_compositor::OutputConfig::new(
            "HEADLESS-1",
            WIDTH,
            HEIGHT,
        )],
        &[NOTES],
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

/// The workspace the shell shows, as the shell keeps it: the workspace it started with until the
/// daemon names the person's own.
fn shown(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front")
}

/// The workspace the place of `app` (or a place a person reads as `label`) stands in: the window
/// the open made, whether its app has started in it yet or its place still says what is coming.
fn place_in(session: &Session, app: &str, label: &str) -> Option<String> {
    session.handle().read(|tree| {
        tree.workspaces.iter().find_map(|workspace| {
            let stands = workspace.tabs().any(|tab| match &tab.tile {
                TileContent::Foreign { app_id, .. }
                | TileContent::LocalApp { app_id, .. }
                | TileContent::HostedWindow { app_id, .. } => app_id == app,
                TileContent::AppPlaceholder { label: shown, .. }
                | TileContent::Stub { label: shown, .. } => shown == label,
            });
            stands.then(|| workspace.id().to_string())
        })
    })
}

/// An app the person opens before their daemon names the workspace they start in is held in its
/// tab until the person's own workspace takes the place of the one the shell started with, and its
/// window stands there: never in the workspace no device holds.
#[test]
fn an_app_opened_before_the_daemon_names_the_workspace_opens_in_the_one_it_holds() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let root = crate::common::private_home();
    let mut session = session(root.path());
    let pressed_in = shown(&session);
    session
        .invoke(
            CHROME_RESOURCE,
            "open-app",
            json!({ "app": NOTES }).as_object().expect("an object"),
        )
        .expect("the launcher opens Notes");
    let held = crate::common::wait_for(&mut session, "the workspace a device holds", |session| {
        session.workspace_in_front()
    });
    assert_ne!(
        pressed_in, held,
        "the press came before the daemon named the workspace"
    );
    let notes =
        crate::common::wait_for(&mut session, "Notes' window in that workspace", |session| {
            place_in(session, NOTES, "Notes").filter(|workspace| *workspace == held)
        });
    assert_eq!(notes, held);
}

/// The history opened before the daemon names the workspace the person starts in reads it once the
/// person's own workspace takes the place of the one the shell started with: the view stays open,
/// and its reading is a workspace's history, never nothing.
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
    // The view a person sees stands in the workspace that took the shell's own place, as its
    // reading is that workspace's history.
    let history =
        crate::common::wait_for(&mut session, "the history in that workspace", |session| {
            place_in(session, ACTIVITY_APP, "Activity").filter(|workspace| *workspace == held)
        });
    assert_eq!(history, held);
}
