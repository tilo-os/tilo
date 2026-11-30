//! What this device is still waiting for, and from which device, as its daemon publishes it for
//! its person's shell: the reading the Devices list and Settings show beside what has arrived, so
//! a list a copy cannot open all of yet reads as one still arriving rather than as complete.
//!
//! The reading is the workspace service's ([`Workspaces::still_arriving`]), which this daemon
//! holds, and moves as it does.
//!
//! [`Workspaces::still_arriving`]: tilo_workspace_service::workspaces::Workspaces::still_arriving

use std::sync::Arc;

use super::reading::{Changes, Read, Served};

pub use tilo_workspace_service::workspaces::still_arriving::STILL_ARRIVING as RESOURCE;

/// What this device still waits for, published to the person's shell.
#[must_use]
pub(crate) fn published(workspaces: &Arc<crate::device::workspaces::ServiceWorkspaces>) -> Served {
    let reading = Arc::clone(workspaces);
    let changing = Arc::clone(workspaces);
    let read: Arc<Read> = Arc::new(move |_caller: &tilo_app_host::services::Caller| {
        serde_json::to_value(reading.copies().still_arriving()).unwrap_or_default()
    });
    let changes: Arc<Changes> = Arc::new(move || changing.copies().still_arriving_changed());
    Served::new(RESOURCE, read, changes)
}
