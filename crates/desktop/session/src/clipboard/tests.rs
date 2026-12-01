//! What the clipboard keeps as the person's records, and what it never does.

#![allow(
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::sync::Arc;

use tilo_compositor::clipboard_history::{PASSWORD_MANAGER_HINT_MIME, SECRET_MIME, TEXT_MIME};

use tilo_lock::MutexRecover as _;

use super::records::tests::Workspace;
use super::*;

/// The clipboard of a device of the person's, keeping its history in `workspace`.
fn clipboard(workspace: &Workspace) -> Clipboard {
    let clipboard = Clipboard::new(Arc::new(|| {}));
    clipboard.attach_records(Arc::new(workspace.clone()), &[0x50; 32], &[0x11; 32]);
    clipboard
}

/// Wait until `done` holds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tilo_test_env::hang_deadline();
    while !done() {
        assert!(Instant::now() < deadline, "{what} never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A copy its source marks secret, by either marker, is never a record and its bytes are never
/// kept: nothing of it reaches the workspace's history or another device. The copy after it is.
#[test]
fn a_copy_marked_secret_is_never_kept_or_synced() {
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let workspace = Workspace::new();
    let clipboard = clipboard(&workspace);
    for marker in [PASSWORD_MANAGER_HINT_MIME, SECRET_MIME] {
        clipboard.take_copy(
            &[TEXT_MIME.to_owned(), marker.to_owned()],
            TEXT_MIME,
            b"hunter2".to_vec(),
        );
    }
    clipboard.take_copy(&[TEXT_MIME.to_owned()], TEXT_MIME, b"a note".to_vec());
    // The writes are made in order: once the last copy is a record, the secrets had their turn.
    until("the note kept", || workspace.records().len() == 1);
    assert_eq!(
        workspace.kept(),
        [b"a note".to_vec()],
        "only the note's bytes are kept"
    );
    until("the history read back", || {
        clipboard.sync_continuity();
        clipboard.copies().len() == 1
    });
    assert_eq!(
        clipboard.copies()[0].text.as_deref(),
        Some("a note"),
        "the history lists the note and nothing of the secrets"
    );
}

/// A copy the workspace would not keep is told to the person as a notice, not only a log line.
#[test]
fn a_copy_the_workspace_refuses_is_a_notice() {
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let workspace = Workspace::new();
    *workspace.refusing.lock_recover() = Some("the device's disk is full".to_owned());
    let clipboard = clipboard(&workspace);
    clipboard.take_copy(&["image/png".to_owned()], "image/png", vec![7; 100 * 1024]);
    let mut notices = Vec::new();
    until("the refusal told", || {
        notices.extend(clipboard.step_files());
        !notices.is_empty()
    });
    let said = format!("{:?}", notices[0]);
    assert!(
        said.contains("the device's disk is full"),
        "the notice says why: {said}"
    );
}

/// With clipboard continuity off, what is copied never leaves this device, and is not forgotten
/// either: the next session on the device lists it again, its bytes whole.
#[test]
fn a_history_that_stays_on_the_device_outlasts_the_session() {
    let _home = tilo_test_env::TestHome::new().expect("a home");
    let state = tempfile::tempdir().expect("the session's state");
    settings_store::register_outside();
    settings_store::update_section(
        settings_store::continuity_privacy::SECTION,
        serde_json::Map::from_iter([("clipboard".to_owned(), serde_json::Value::Bool(false))]),
    )
    .expect("continuity of the clipboard is turned off");
    let workspace = Workspace::new();
    let picture = vec![9; 100 * 1024];
    {
        let clipboard = clipboard(&workspace);
        clipboard.keep_on_device(state.path());
        clipboard.take_copy(&[TEXT_MIME.to_owned()], TEXT_MIME, b"a note".to_vec());
        clipboard.take_copy(&["image/png".to_owned()], "image/png", picture.clone());
        assert!(
            clipboard.pin(&clipboard.copies()[1].key, true),
            "the note is pinned"
        );
    }
    // Nothing of it reached the person's workspace: the records' thread had every chance.
    std::thread::sleep(Duration::from_millis(500));
    assert!(workspace.records().is_empty(), "no copy left the device");
    assert!(workspace.kept().is_empty(), "no bytes left the device");

    let next = clipboard(&workspace);
    next.keep_on_device(state.path());
    let copies = next.copies();
    assert_eq!(copies.len(), 2, "the next session lists both copies");
    assert_eq!(copies[1].text.as_deref(), Some("a note"));
    assert!(copies[1].pinned, "pinned as the person left it");
    assert_eq!(copies[0].mime, "image/png");
    assert_eq!(
        next.history
            .borrow()
            .find(&copies[0].key)
            .map(|copy| copy.bytes.clone()),
        Some(picture),
        "the picture's bytes are whole"
    );
}
