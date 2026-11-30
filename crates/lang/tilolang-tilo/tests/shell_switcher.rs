//! The window switcher as a person meets it over the shell: a named dialog a screen reader hears,
//! named for the walk it shows and the keys it answers to said after that name, and the windows it
//! walks drawn as cards under them. The scenarios stage the walk; nothing here starts a session.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "test assertions"
)]

use tilo_ui_base::a11y::{AccessNode, Role};

use crate::shell_staged::StagedWindow;

/// The shell staged as its scenario `scenario`, at rest.
fn staged(scenario: &str) -> StagedWindow {
    let mut theme = tilo_ui_base::Theme::light();
    theme.reduce_motion = true;
    StagedWindow::staged(scenario, (1280, 800), theme)
}

/// The switcher's dialog, as a screen reader reads it: what it is named and the line after it.
fn dialog(shell: &StagedWindow) -> Option<(String, String)> {
    shell
        .accessible()
        .into_iter()
        .find(|node| {
            node.role == Role::Dialog
                && node
                    .name
                    .as_deref()
                    .is_some_and(|name| name.starts_with("Switch windows"))
        })
        .map(|node| {
            (
                node.name.unwrap_or_default(),
                node.description.unwrap_or_default(),
            )
        })
}

/// The words the walk's keys read as, under the cards they answer to.
fn keys(shell: &StagedWindow) -> Vec<String> {
    shell
        .accessible()
        .into_iter()
        .filter(|node| node.role == Role::Label)
        .filter_map(|node: AccessNode| node.name)
        .collect()
}

/// The walk over the workspace is a dialog named for what it crosses, with the keys it answers to
/// said after that name, and its cards' own keys read under them: never an unnamed panel over the
/// windows.
#[test]
fn the_switcher_is_a_named_dialog_and_reads_its_keys_under_its_windows() {
    let shell = staged("the switcher, two windows");
    let (name, description) = dialog(&shell).expect("the switcher reads as a dialog");
    assert_eq!(
        name, "Switch windows",
        "the walk over this workspace is named"
    );
    assert_eq!(
        description,
        "Windows in this workspace, most recently used first. Hold Alt and press Tab or the \
         arrow keys to move, release Alt to switch, or press Escape to stay.",
        "the keys the walk answers to are said after its name"
    );

    let read = keys(&shell);
    assert!(
        read.iter()
            .any(|said| said == "Alt + Tab: Walk, Enter: Go there, Esc: Stay"),
        "the walk's keys are read under its windows: {read:?}"
    );

    // The app's walk says it crosses this app's windows, and names the key that walks it.
    let shell = staged("the switcher, this app's windows");
    let (name, description) = dialog(&shell).expect("the app's walk reads as a dialog");
    assert_eq!(name, "Switch windows of this app");
    assert!(
        description.contains("press ` to move"),
        "the app's walk says the key that walks it: {description:?}"
    );
}
