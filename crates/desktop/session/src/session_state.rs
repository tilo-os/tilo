//! What the session's states offer the shell: the workspace's settings, the invite sheet, the
//! workspace directory and the keys a held Super reaches.
//!
//! The sheets these read are drawn by the shell's tilolang views (`apps/tl/shell`); the state
//! behind each is the session's, published here so the shell's part reads it and the
//! session's own tools and tests reach it by name.

impl crate::Session {
    /// Ask the person whether to uninstall `app` , by its entry's id in the downloaded programs'
    /// registry or by the name they know it by.
    pub fn ask_uninstall(&self, app: &str) {
        self.shared.ask_uninstall(app);
    }

    /// Workspace settings' state: what it shows, kept current by whoever knows the workspace.
    #[must_use]
    pub fn workspace_settings(&self) -> Option<&crate::workspace_settings::WorkspaceSettingsState> {
        self.shared.workspace_settings.as_ref()
    }

    /// The invite sheet's state: the link into the workspace in front, kept current while it is up.
    #[must_use]
    pub fn invite_sheet(&self) -> Option<&crate::invite::Sheet> {
        self.shared.invite.as_deref()
    }

    /// The workspace directory's state: the workspaces this computer may join or open, shown when
    /// the person asks for them.
    #[must_use]
    pub fn workspace_directory(&self) -> Option<&crate::directory::Sheet> {
        self.shared.directory.as_deref()
    }

    /// The keys a held Super reaches, as the chrome draws them over the shell.
    #[must_use]
    pub fn super_peek(&self) -> &tilo_session_core::desktop::super_peek::SuperPeek {
        &self.shared.super_peek
    }

    /// How the workspace in front stands as this device's to delete, as the device's daemon
    /// publishes it: `Some(Ok(()))` when it is, `Some(Err(why))` when it is not, and `None` while
    /// the daemon has said nothing of that workspace yet. The shell answers deleting on this
    /// standing, so a person's ask reaches them once it is here, never before.
    #[cfg(target_os = "linux")]
    #[must_use]
    pub fn workspace_deletable(&self) -> Option<Result<(), crate::workspace_view::NotDeletable>> {
        let workspace = self.shared.handle.read(|tree| {
            tree.active_workspace()
                .map(tilo_desktop_model::Workspace::id)
        })?;
        self.shared
            .view
            .as_ref()
            .map(|view| view.not_deletable(workspace).map_or(Ok(()), Err))
    }
}
