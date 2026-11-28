//! What a person does in the moment before their own workspace's copy arrives on this device: the
//! shell already shows that workspace, which no device here holds yet. An open and a look at the
//! history in that moment wait for the copy, and act and read there.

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

/// The workspace the shell shows, as the shell keeps it: the person's own, held here or not.
fn shown(session: &Session) -> String {
    session
        .handle()
        .read(|tree| {
            tree.active_workspace()
                .map(|workspace| workspace.id().to_string())
        })
        .expect("a workspace is in front")
}

/// The workspace the place of `app` stands in, as the shell publishes its layout: the window the
/// open made, whether its app has started in it yet or its place still says what is coming. The
/// shell names a place by its app once one runs and by the app's name while one comes.
fn place_in(session: &Session, app: &str, name: &str) -> Option<String> {
    let place = crate::common::places(session)
        .into_iter()
        .find(|place| place.shows == app || place.name == name)?;
    crate::common::strip(session, place.strip.parse().ok()?).map(|strip| strip.workspace)
}

/// An app the person opens before their own workspace's copy arrives is held in its tab until a
/// device holds that workspace, and its window stands there: the workspace they pressed in.
#[test]
fn an_app_opened_before_the_persons_workspace_arrives_opens_in_it() {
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
    assert_eq!(
        pressed_in, held,
        "the app opens in the workspace the person pressed in"
    );
    let notes =
        crate::common::wait_for(&mut session, "Notes' window in that workspace", |session| {
            place_in(session, NOTES, "Notes").filter(|workspace| *workspace == held)
        });
    assert_eq!(notes, held);
}

/// The history opened before the person's own workspace's copy arrives reads it once a device
/// holds it: the view stays open, and its reading is a workspace's history, never nothing.
#[test]
fn a_history_opened_before_the_persons_workspace_arrives_reads_it_after() {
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
    assert_eq!(
        pressed_in, held,
        "the history reads the workspace it was opened in"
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
    // The view a person sees stands in the person's own workspace, as its reading is that
    // workspace's history.
    let history =
        crate::common::wait_for(&mut session, "the history in that workspace", |session| {
            place_in(session, ACTIVITY_APP, "Activity").filter(|workspace| *workspace == held)
        });
    assert_eq!(history, held);
}
