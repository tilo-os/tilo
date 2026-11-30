//! A fresh signed-in desktop starts on one strip: the row a window opens in, and the place the
//! shell names "Strip 1" until the person names it. A workspace whose layout nobody wrote yet is
//! founded with that strip, so a start never shows a workspace with nothing to put a window on.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and a session lives for its whole test"
)]

use crate::common::people::Person;

/// The strips of the workspace in front on `device`, as its session's state reads them.
fn strips_in_front(device: &crate::common::people::Device) -> Vec<serde_json::Value> {
    let state = device.state();
    let tree = &state["state"]["workspace_tree"];
    let active = tree["active"].as_str().unwrap_or_default();
    tree["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|workspace| workspace["id"].as_str() == Some(active))
        .and_then(|workspace| workspace["strips"].as_array())
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_fresh_signed_in_desktop_starts_on_one_strip() {
    let ada = Person::new("Ada");
    let mut laptop = ada.device("Ada's laptop");
    laptop.start();
    // The person's own workspace, which their device's daemon founds, is the one in front.
    let theirs = tilo_test_env::wait_for("the daemon naming the person's own workspace", || {
        let named = laptop.daemon_workspace();
        (!named.is_empty()).then_some(named)
    });
    laptop.wait_holding(&theirs);
    let strips = tilo_test_env::wait_for("the shell to hold the row it starts on", || {
        let strips = strips_in_front(&laptop);
        (!strips.is_empty()).then_some(strips)
    });
    assert_eq!(
        strips.len(),
        1,
        "a fresh desktop starts on one strip: {strips:?}\n{}",
        laptop.diagnostic()
    );
    let row = &strips[0];
    assert!(
        row["id"].is_number() || row["id"].as_str().is_some(),
        "the strip is the workspace's own row: {row:?}"
    );
}
