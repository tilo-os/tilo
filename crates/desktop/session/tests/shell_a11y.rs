//! What assistive technology reads of the tilolang shell: the screen's own window, its bar's
//! controls and its windows as nodes with the actions a screen reader presses — the same export a
//! Rust-drawn shell carried, read the way a screen reader gets it and driven through it.
//!
//! The shell draws this device's whole screen, so it is the session's own surface and carries no
//! application window: the session exports it over the semantic tree the toolkit builds, one
//! window per display. These tests read that export, never a parallel description of it.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use std::time::Duration;

use tilo_compositor::OutputConfig;
use tilo_session::{Options, Session};
use ui::accesskit::{Node, NodeId, Role, TreeUpdate};

use tilo_ui_base::accesskit_bridge::SCREEN_ROLE;

use crate::common::{HEIGHT, PERSON, WIDTH, notebook as notes, until};

/// The window a display's part of the shell publishes as, as the shell names it.
const SHELL_WINDOW: &str = "Desktop shell";

fn options() -> Options {
    crate::common::helpers::shell_fixture_options(PERSON)
}

/// A session on the displays `places` name, each [`WIDTH`] by [`HEIGHT`] .
fn session(places: &[(i32, i32)]) -> Session {
    let outputs: Vec<OutputConfig> = places
        .iter()
        .enumerate()
        .map(|(index, place)| {
            OutputConfig::new(format!("HEADLESS-{}", index + 1), WIDTH, HEIGHT).at(place.0, place.1)
        })
        .collect();
    let mut session = crate::common::headless_on(&outputs, options());
    session.step(Duration::from_millis(1)).unwrap();
    session
}

/// A session that takes part in the app wire too, for what presence arrives over it.
fn collaborating(places: &[(i32, i32)]) -> Session {
    let outputs: Vec<OutputConfig> = places
        .iter()
        .enumerate()
        .map(|(index, place)| {
            OutputConfig::new(format!("HEADLESS-{}", index + 1), WIDTH, HEIGHT).at(place.0, place.1)
        })
        .collect();
    let mut session = crate::common::headless_on(
        &outputs,
        Options {
            collab: true,
            sync: Some(crate::common::untethered(PERSON)),
            ..options()
        },
    );
    session.step(Duration::from_millis(1)).unwrap();
    session
}

use crate::common::helpers::place_note;

/// Every window the session exports, by the place it publishes at: its name and its tree.
fn windows(session: &Session) -> Vec<(usize, String, TreeUpdate)> {
    session.a11y_windows()
}

/// The shell's windows, one per display that draws it.
fn shell_windows(session: &Session) -> Vec<(usize, TreeUpdate)> {
    windows(session)
        .into_iter()
        .filter(|(_, name, _)| name == SHELL_WINDOW)
        .map(|(place, _, tree)| (place, tree))
        .collect()
}

/// The root node of `tree` , as a screen reader finds the window's own.
fn root(tree: &TreeUpdate) -> &Node {
    let root = tree.tree.as_ref().expect("a window names its root").root;
    tree.nodes
        .iter()
        .find(|(id, _)| *id == root)
        .map_or_else(|| panic!("the window exports its root"), |(_, node)| node)
}

/// The node labelled `label` , as a screen reader finds it: by the name it says.
fn labelled(tree: &TreeUpdate, label: &str) -> (NodeId, Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .cloned()
        .unwrap_or_else(|| {
            let names: Vec<&str> = tree
                .nodes
                .iter()
                .filter_map(|(_, node)| node.label())
                .collect();
            panic!("no node named {label:?}; the shell says {names:?}")
        })
}

/// The node whose label holds `words` , with the node itself.
fn holding(tree: &TreeUpdate, words: &str) -> Option<(NodeId, Node)> {
    tree.nodes
        .iter()
        .find(|(_, node)| node.label().is_some_and(|label| label.contains(words)))
        .cloned()
}

#[test]
fn the_shell_is_a_screen_whose_bar_and_windows_a_screen_reader_reads() {
    let _settled = tilo_ui_base::motion::testing::settled();
    // This computer's identity is named for the account it was provisioned under, as a
    // person who has not named themselves yet has: the bar must say the name the session
    // knows them by, never the account's.
    let _account = tilo_test_env::lock();
    ::collaboration::local_identity::install_source(Some(std::sync::Arc::new(
        ::collaboration::local_identity::FixedIdentity(
            ::collaboration::local_identity::LocalIdentity {
                group_public_key: [7; 32],
                display_name: "job".to_owned(),
                avatar_color: [40, 80, 120],
                device_public_key: None,
            },
        ),
    )));
    let (notebook, titles) = notes(&crate::common::TITLES[..1]);
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", WIDTH, HEIGHT)],
        Options {
            services: vec![Box::new(notebook)],
            ..options()
        },
    );
    // The bar stands: its bell is up, so the shell has drawn itself.
    until(&mut session, "the bar's bell", |session| {
        session.shell_control("Notifications").is_some()
    });

    let shell = shell_windows(&session);
    assert_eq!(
        shell.len(),
        1,
        "one display draws one window of the shell: {:?}",
        windows(&session)
            .into_iter()
            .map(|(_, name, _)| name)
            .collect::<Vec<_>>()
    );
    let (_, tree) = shell.into_iter().next().expect("the shell's window");
    assert_eq!(
        root(&tree).role(),
        SCREEN_ROLE,
        "the shell fills the display, so its surface reads as a screen, not a window"
    );
    assert_eq!(
        root(&tree).label(),
        Some(SHELL_WINDOW),
        "the screen is named as the shell's view names it"
    );
    assert!(
        tree.nodes.len() > 1,
        "the window carries the screen it draws, not the window alone"
    );
    // The bar's controls are nodes a screen reader reads and presses: the bell, and the person's
    // own face.
    let (_, bell) = labelled(&tree, "Notifications");
    assert_eq!(bell.role(), Role::Button, "the bell is a button");
    assert!(
        bell.supports_action(ui::accesskit::Action::Click),
        "the button a screen reader reads is one it can press"
    );
    // The shell names a control by whose it is and what pressing it opens — "Pat: open your
    // card" — so the face is found by the person's name leading its label, and it is a button a
    // screen reader presses like any other.
    let named = tree
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label())
        .collect::<Vec<_>>();
    let (_, own) = tree
        .nodes
        .iter()
        .find(|(_, node)| {
            node.label()
                .is_some_and(|label| label.starts_with(&format!("{PERSON}: ")))
        })
        .cloned()
        .unwrap_or_else(|| {
            panic!("the person's own face is named for assistive technology: {named:?}")
        });
    assert_eq!(
        own.role(),
        Role::Button,
        "the person's own face is a button"
    );
    assert!(
        own.supports_action(ui::accesskit::Action::Click),
        "the face a screen reader reads is one it can press"
    );

    // A window placed on the shell reads as a node of it, by what it shows.
    let resource = &titles[0];
    place_note(&mut session, resource);
    until(&mut session, "the placed window in the layout", |session| {
        crate::common::places(session)
            .iter()
            .any(|place| place.resource == *resource)
    });
    let shown = crate::common::drawn_name(&session, resource);
    until(
        &mut session,
        "the window's name in the shell's tree",
        |session| {
            shell_windows(session)
                .first()
                .is_some_and(|(_, tree)| holding(tree, &shown).is_some())
        },
    );
    let (_, tree) = shell_windows(&session).remove(0);
    let (_, node) = holding(&tree, &shown).expect("the window is named in the shell's tree");
    assert!(
        !node.is_hidden(),
        "the window the shell draws is a node a screen reader reaches"
    );
    ::collaboration::local_identity::install_source(None);
}

/// A control the export names is one a screen reader presses: activating the bar's bell through
/// the tree opens the notification centre, exactly as a press on it does.
#[test]
fn a_control_pressed_through_the_export_acts_on_the_shell() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(&[(0, 0)]);
    until(&mut session, "the bar's bell", |session| {
        session.shell_control("Notifications").is_some()
    });
    until(&mut session, "the centre is down", |session| {
        !session.shell_says("Nothing to catch up on")
    });
    let (place, tree) = shell_windows(&session).remove(0);
    let (bell, _) = labelled(&tree, "Notifications");
    assert!(
        session.a11y_perform(place, bell, &tilo_ui_base::a11y::Action::Activate),
        "the export takes the activation"
    );
    until(&mut session, "the centre up", |session| {
        session.shell_says("Nothing to catch up on")
    });
}

#[test]
fn every_display_draws_a_window_of_the_shell_of_its_own() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(&[(0, 0), (WIDTH, 0)]);
    until(&mut session, "two parts of the shell", |session| {
        session.shell_parts().len() == 2
    });
    until(&mut session, "both parts' export", |session| {
        shell_windows(session).len() == 2
    });
    let shell = shell_windows(&session);
    let mut places: Vec<usize> = shell.iter().map(|(place, _)| *place).collect();
    places.sort_unstable();
    places.dedup();
    assert_eq!(
        places.len(),
        2,
        "each display publishes a window of its own"
    );
    for (place, tree) in &shell {
        assert_eq!(
            root(tree).role(),
            SCREEN_ROLE,
            "the display at {place} exports a screen, not a window"
        );
        assert!(
            tree.nodes.iter().any(|(_, node)| node.label().is_some()),
            "the display at {place} carries its own controls"
        );
    }
}

/// A notice that arrives is a live region a screen reader announces politely: the banner the
/// shell raises for it carries the words it says, marked polite.
#[test]
fn a_notice_that_arrives_is_announced_politely() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(&[(0, 0)]);
    until(&mut session, "the bar's bell", |session| {
        session.shell_control("Notifications").is_some()
    });
    session.notices().post(
        tilo_notifications_service::centre::Notification::new("Backup finished", "12 GB safe")
            .with_app_name("Settings"),
    );
    until(&mut session, "the banner's words", |session| {
        shell_windows(session)
            .first()
            .is_some_and(|(_, tree)| holding(tree, "Backup finished").is_some())
    });
    let (_, tree) = shell_windows(&session).remove(0);
    let (_, node) = labelled(&tree, "Backup finished");
    assert_eq!(
        node.live(),
        Some(ui::accesskit::Live::Polite),
        "a notice that passes is announced politely, not interruptively"
    );
    assert!(
        node.description()
            .is_some_and(|said| said.contains("12 GB safe")),
        "the announcement carries what the notice says: {:?}",
        node.description()
    );
}

/// The people list names each person here and says what they are doing: a reader who cannot see
/// the rows is told the same line the row draws under the name.
#[test]
fn the_people_list_names_each_person_and_what_they_are_doing() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = collaborating(&[(0, 0)]);
    until(&mut session, "the people button", |session| {
        session.shell_control("People").is_some()
    });
    let activity = "Editing the release plan";
    let here: Vec<tilo_session_core::desktop::here::LiveMember> =
        vec![tilo_session_core::desktop::here::LiveMember {
            publisher: "01".repeat(32),
            kind: "person".to_owned(),
            label: "Mia Clayton".to_owned(),
            activity: Some(activity.to_owned()),
            ..tilo_session_core::desktop::here::LiveMember::default()
        }];
    session
        .sync()
        .expect("the session takes part in the app wire")
        .here()
        .borrow_mut()
        .set_members(None, Some(here));
    until(&mut session, "the face of the person here", |session| {
        session.shell_control("Mia Clayton is here").is_some()
    });
    crate::common::press(&mut session, "Mia Clayton is here");

    // The roster is drawn in the shell's own window, and each person is a row of it with what
    // they are doing: her row, not the bar's face of her — both say her name, only the row is a
    // list item — so the wait is for the row itself.
    let tree = crate::common::wait_for(&mut session, "the roster's rows", |session| {
        shell_windows(session)
            .into_iter()
            .map(|(_, tree)| tree)
            .find(|tree| {
                tree.nodes.iter().any(|(_, node)| {
                    node.role() == Role::ListItem && node.label() == Some("Mia Clayton")
                })
            })
    });
    let (_, node) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Mia Clayton") && node.role() == Role::ListItem)
        .expect("the person's row in the list");
    assert_eq!(node.role(), Role::ListItem, "the person is a row");
    assert!(
        node.description()
            .is_some_and(|said| said.contains(activity)),
        "the row says what they are doing, as the row draws it: {:?}",
        node.description()
    );
}

#[test]
fn open_an_app_leads_to_an_editable_search_field() {
    check_launcher_search("Open an app");
}

/// The installed desktop's AT-SPI client uses the dock even on an empty desktop.
#[test]
fn dock_launcher_leads_to_an_editable_search_field() {
    check_launcher_search("Launcher");
}

fn check_launcher_search(button: &str) {
    use tilo_ui_base::a11y::Action;
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut session = session(&[(0, 0)]);
    let target = |session: &Session, name: &str, action| {
        windows(session).into_iter().find_map(|(place, _, tree)| {
            tree.nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some(name) && !node.is_hidden() && node.supports_action(action)
                })
                .map(|(id, _)| (place, *id))
        })
    };
    let (place, opener) = crate::common::steps_within(&mut session, Duration::from_secs(10), |s| {
        target(s, button, ui::accesskit::Action::Click)
    })
    .expect("an accessible launcher button");
    assert!(session.a11y_perform(place, opener, &Action::Activate));
    let (place, field) = crate::common::steps_within(&mut session, Duration::from_secs(10), |s| {
        target(
            s,
            crate::common::LAUNCHER_SEARCH,
            ui::accesskit::Action::SetValue,
        )
    })
    .unwrap_or_else(|| panic!("no editable search: {:?}", session.accessible_labels()));
    assert!(session.a11y_perform(place, field, &Action::SetValue("Files".into())));
    until(&mut session, "the launcher shows the typed query", |s| {
        crate::common::helpers::editable_field(s, "Files").is_some()
    });
}
