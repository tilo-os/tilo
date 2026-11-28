//! The apps the workspaces this device holds run, as their hosts publish them: what
//! `session:apps` adds to this computer's packages, so an app that runs no version yet waits.

use std::sync::{Arc, OnceLock};

use tilo_runtime::in_process::{App, app_rows};
use tilo_session_client::workspace_view::WorkspaceView;

/// The workspaces this session lists the apps of, once the daemon's view is open.
static VIEW: OnceLock<Arc<WorkspaceView>> = OnceLock::new();

pub(crate) fn lend(view: Arc<WorkspaceView>) {
    let _ = VIEW.set(view);
}

/// The apps the workspaces hold now, each with why it runs none yet.
pub(crate) fn current() -> Vec<App> {
    let Some(view) = VIEW.get() else {
        return Vec::new();
    };
    app_rows(
        view.workspaces()
            .into_iter()
            .flat_map(|workspace| view.apps(workspace)),
    )
}
