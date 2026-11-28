//! The session's render broker ([`tilo_render_service::host`]): the person's private workspaces,
//! read from the seat's shell, draw in one service.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use tilo_render_service::host;
use tilo_session_core::desktop::state::DesktopHandle;

/// The workspaces of `tree` nobody but `person` may read, by their id: their apps draw in the
/// private service.
fn private_workspaces(tree: &tilo_desktop_model::Layout, person: &str) -> BTreeSet<String> {
    let now = tilo_clock::unix_now();
    tree.workspaces
        .iter()
        .filter(|workspace| {
            workspace
                .policy
                .readers_at(now)
                .iter()
                .all(|(user, _)| user == person)
        })
        .map(|workspace| workspace.id().to_string())
        .collect()
}

/// The broker; serves until dropped with the session.
pub(crate) struct Broker {
    served: host::Broker,
    person: String,
    /// The shell revision the private workspaces were last decided at.
    checked: AtomicU64,
}

impl Broker {
    /// Serve the broker for the seat's shell `handle`. `node` is the render node the compositor
    /// composites on ([`tilo_compositor::Compositor::render_node`]); a session with no GPU
    /// draws in software. `program` is the session program a service runs as
    /// ([`crate::Options::render_service`]): this process's own when none is named.
    ///
    /// # Errors
    ///
    /// When the socket cannot be bound or the acceptor cannot start.
    pub(crate) fn start(
        handle: &DesktopHandle,
        person: String,
        node: Option<PathBuf>,
        program: Option<PathBuf>,
    ) -> Result<Self, String> {
        let exe = match program {
            Some(program) => program,
            None => std::env::current_exe()
                .map_err(|error| format!("render broker: the session's own binary: {error}"))?,
        };
        let private = handle.read(|tree| private_workspaces(tree, &person));
        Ok(Self {
            served: host::Broker::start(private, node, exe)?,
            person,
            checked: AtomicU64::new(handle.revision()),
        })
    }

    /// Decide again which workspaces of the seat's shell `handle` draw privately. Cheap when the
    /// shell did not change: call every pass, on the loop.
    pub(crate) fn sync_workspaces(&self, handle: &DesktopHandle) {
        let revision = handle.revision();
        if self.checked.swap(revision, Ordering::AcqRel) == revision {
            return;
        }
        self.served
            .set_private(handle.read(|tree| private_workspaces(tree, &self.person)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_render_service::host::{PRIVATE, render_key};

    #[test]
    fn workspaces_render_in_the_private_service_only_while_nobody_else_is_in_them() {
        let person = "person-at-this-device";
        let mut tree = tilo_desktop_model::Layout::default();
        let mut workspace =
            tilo_desktop_model::Workspace::new(tilo_desktop_model::WorkspaceId::new(), "Notes");
        workspace.policy.set_owner(person.to_owned());
        let workspace_id = workspace.id().to_string();
        tree.workspaces.push(workspace);

        assert_eq!(
            render_key(&private_workspaces(&tree, person), Some(&workspace_id)),
            PRIVATE,
            "the person's own workspace"
        );
        assert_eq!(
            render_key(&private_workspaces(&tree, person), None),
            PRIVATE,
            "a launch outside any workspace"
        );
        assert_eq!(
            render_key(&private_workspaces(&tree, person), Some("elsewhere")),
            "workspace:elsewhere"
        );

        for workspace in &mut tree.workspaces {
            workspace
                .policy
                .add_member("ada", tilo_action_policy::Role::Editor);
        }
        assert_eq!(
            render_key(&private_workspaces(&tree, person), Some(&workspace_id)),
            format!("workspace:{workspace_id}"),
            "a workspace someone else is in"
        );
    }
}
