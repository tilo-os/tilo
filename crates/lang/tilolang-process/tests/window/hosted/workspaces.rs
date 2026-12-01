//! Until the window has synced with its workspace's host, a tilolang app says so where it would
//! say the workspace is empty, exactly as a native app does: the platform's empty state follows what
//! the shell tells the window (`ui::workspace_sync`), and the app's own sentence shows only once the
//! workspace has synced.

use crate::change_marks::{said, settle};
use ui::workspace_sync::{WorkspaceSync, WorkspaceSyncState};

/// What the shell tells a window in the workspace "Lounge" about its state.
fn told(state: WorkspaceSyncState) -> WorkspaceSync {
    WorkspaceSync {
        state,
        workspace: "Lounge".into(),
        unsynced_writes: 0,
        cannot_keep_writes: false,
    }
}

/// The window of the installed Notes package over a workspace with nothing in it yet.
fn empty_notebook() -> super::Session {
    let mut app = super::Session::new("so.tilo.notes", "ada");
    settle(&mut app);
    app
}

#[test]
fn an_unsynced_workspace_says_it_is_connecting_and_a_synced_empty_workspace_says_it_is_empty() {
    let mut app = empty_notebook();
    let connecting_to_lounge =
        |said: &[String]| said.iter().filter(|said| said.contains("Lounge")).count();

    ui::workspace_sync::set(Some(told(WorkspaceSyncState::Connecting)));
    let connecting = said(&mut app);
    assert!(
        !connecting
            .iter()
            .any(|said| said == "Start your first note"),
        "before the first sync nothing claims the notebook is empty: {connecting:?}"
    );
    assert!(
        connecting_to_lounge(&connecting) >= 1,
        "the list, which is the whole window until a note opens, says the workspace is connecting: {connecting:?}"
    );

    ui::workspace_sync::set(Some(told(WorkspaceSyncState::HostNeedsUpdate)));
    let behind = said(&mut app);
    assert!(
        !behind
            .iter()
            .any(|said| said == "Start your first note" || said.contains("Lounge")),
        "nor while the host has to update first, which says so instead: {behind:?}"
    );

    ui::workspace_sync::set(Some(told(WorkspaceSyncState::Synced)));
    let synced = said(&mut app);
    assert!(
        synced.iter().any(|said| said == "Start your first note")
            && connecting_to_lounge(&synced) == 0,
        "once the workspace synced, its emptiness is the app's to say: {synced:?}"
    );

    ui::workspace_sync::set(None);
    assert!(
        said(&mut app)
            .iter()
            .any(|said| said == "Start your first note"),
        "and in a workspace that syncs with no host"
    );
}
