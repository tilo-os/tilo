//! What assistive technology reads of a surface the session's own loop draws: the sheet a display
//! change puts up is exported over the semantic tree the toolkit builds, and its button is one a
//! screen reader presses.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::Duration;

use settings_store::hardware::{
    DisplayConfig, DisplaySet, DisplayTransaction, DisplayTransactionState, OutputConfig,
};
use tilo_compositor::OutputConfig as CompositorOutput;
use tilo_session::Options;
use tilo_ui_base::a11y::Action;
use ui::accesskit::{Node, NodeId, Role, TreeUpdate};

const REFRESH: Duration = Duration::from_millis(16);

/// The window `name` and the place it publishes at, as the exporter hands them over.
fn window(windows: &[(usize, String, TreeUpdate)], name: &str) -> (usize, TreeUpdate) {
    named_window(windows, name).unwrap_or_else(|| {
        let names: Vec<&str> = windows
            .iter()
            .map(|(_, window, _)| window.as_str())
            .collect();
        panic!("no window named {name:?}; the session publishes {names:?}")
    })
}

/// [`window`] when the session publishes it, for a caller that waits for it.
fn named_window(
    windows: &[(usize, String, TreeUpdate)],
    name: &str,
) -> Option<(usize, TreeUpdate)> {
    windows
        .iter()
        .find(|(_, window, _)| window == name)
        .map(|(place, _, tree)| (*place, tree.clone()))
}

/// The node labelled `label` a screen reader reaches: not one of the copies a mirror hides.
fn reached(tree: &TreeUpdate, label: &str) -> (NodeId, Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label) && !node.is_hidden())
        .cloned()
        .unwrap_or_else(|| {
            let names: Vec<&str> = tree
                .nodes
                .iter()
                .filter_map(|(_, node)| node.label())
                .collect();
            panic!("no node named {label:?} that a reader reaches; the window says {names:?}")
        })
}

#[test]
fn an_app_the_session_hosts_is_exported_with_working_controls() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let home = tilo_test_env::TestHome::new().unwrap();
    let mut session = crate::common::headless_on(
        &[
            CompositorOutput::new("HEADLESS-1", 1280, 800),
            CompositorOutput::new("HEADLESS-2", 1280, 800).at(1280, 0),
        ],
        Options {
            collab: false,
            state: Some(home.state().to_path_buf()),
            ..Options::default()
        },
    );
    session.step(REFRESH).expect("a turn of the session");

    // The question about a display change: the session stages a change that could leave the person
    // with a dark screen, and asks about it before keeping it. It is drawn by the session's loop,
    // so only the export a screen reader gets carries it.
    let snapshot = session
        .compositor()
        .display_snapshot()
        .cloned()
        .expect("the displays are published");
    let descriptors: Vec<_> = snapshot
        .outputs
        .iter()
        .map(|output| output.descriptor.clone())
        .collect();
    let set = DisplaySet::of_descriptors(&descriptors);
    let (left, right) = (&descriptors[0].connector, &descriptors[1].connector);
    let mut candidate = DisplayConfig::default();
    candidate.outputs.insert(
        left.clone(),
        OutputConfig {
            x: 0,
            y: 0,
            ..OutputConfig::default()
        },
    );
    candidate.outputs.insert(
        right.clone(),
        OutputConfig {
            enabled: false,
            ..OutputConfig::default()
        },
    );
    DisplayTransaction::request(set, candidate).expect("a change staged");

    // The sheet's first frame shows Keep before its device answered whether the person may press
    // it, as any window does; the answer comes with the next. The button a screen reader reads
    // is then one it can press.
    let (place, keep) = crate::common::wait_for(
        &mut session,
        "the display question's export, with a Keep a screen reader can press",
        |session| {
            session.step(REFRESH).expect("a turn of the session");
            let (place, tree) = named_window(&session.a11y_windows(), "Display change")?;
            let keep = tree
                .nodes
                .iter()
                .find(|(_, node)| {
                    node.label() == Some("Keep")
                        && !node.is_hidden()
                        && node.supports_action(ui::accesskit::Action::Click)
                })
                .map(|(id, _)| *id)?;
            Some((place, keep))
        },
    );
    let (_, sheet) = window(&session.a11y_windows(), "Display change");
    let (_, node) = reached(&sheet, "Keep");
    assert_eq!(node.role(), Role::Button, "a button, as the app draws it");

    assert!(
        session.a11y_perform(place, keep, &Action::Activate),
        "the app took the press on its button"
    );
    // The answer the client pressed is the one the session records: keeping the change, as a press
    // on the sheet with the pointer does.
    let confirmed = crate::common::wait_maybe(&mut session, |session| {
        session.step(REFRESH).expect("a turn of the session");
        (DisplayTransaction::load().map(|transaction| transaction.state)
            == Some(DisplayTransactionState::Confirmed))
        .then_some(())
    });
    if confirmed.is_some() {
        return;
    }
    let (_, sheet) = window(&session.a11y_windows(), "Display change");
    let names: Vec<&str> = sheet
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label())
        .collect();
    panic!(
        "the app did not answer from the button assistive technology pressed; showing {names:?}"
    );
}
