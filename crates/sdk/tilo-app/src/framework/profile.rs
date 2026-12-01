//! The profiles a window opens on outside a person's session: a private one
//! thrown away with the process (`--private`, a capture, a test), and an
//! explicit `--data-dir` one. Each keeps its settings, files, content and
//! records in the profile, never in the person's.

#![allow(dead_code, reason = "kept for the parts that read it next")]
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use tilo_lock::MutexRecover as _;
use tilo_ui_base::{permissions::MemberId, permissions::SharedPermissions};
use ui_app::application::{ApplicationOwner, PreparedComponentInputs, ProcessContext};
use ui_app::launch::LaunchError;
use ui_app::resource::{DocumentPort, MemoryWorkspace};

/// A fresh directory for a test's or a capture's private profile, removed
/// with it. It is in memory where the system has one
/// ([`tilo_paths::memory_temp_dir`], `/dev/shm` on Linux):
/// the store still syncs every write as it does for a person, but a sync of
/// a profile that is deleted moments later then costs nothing, where on a
/// shared disk it waits for every other writer's data to reach it, and a
/// capture syncs on each staged edit. Elsewhere it is the system's
/// temporary directory.
pub(crate) fn profile_directory() -> std::io::Result<tempfile::TempDir> {
    if let Some(memory) = tilo_paths::memory_temp_dir()
        && let Ok(directory) = tempfile::Builder::new()
            .prefix("tilo-profile-")
            .tempdir_in(memory)
    {
        return Ok(directory);
    }
    tempfile::tempdir()
}

/// A private profile: its directory, removed with it, and the workspace's store its records are
/// kept in, which every launch on the profile reads and writes, so a launch after another finds
/// what that one wrote.
pub(crate) struct Kept {
    directory: tempfile::TempDir,
    records: MemoryWorkspace,
}

impl Kept {
    /// A fresh private profile, holding nothing.
    pub(crate) fn fresh() -> Result<Rc<Self>, LaunchError> {
        Ok(Rc::new(Self {
            directory: profile_directory().map_err(operation)?,
            records: MemoryWorkspace::default(),
        }))
    }

    /// The profile's directory.
    pub(crate) fn path(&self) -> &std::path::Path {
        self.directory.path()
    }

    /// The workspace's store the profile's records are kept in. A store reading through it holds
    /// the profile, whose directory then stays while the store does.
    pub(crate) fn records(self: &Rc<Self>) -> Rc<dyn DocumentPort> {
        Rc::clone(self) as Rc<dyn DocumentPort>
    }
}

impl DocumentPort for Kept {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<ui_app::resource::DocumentRead, String> {
        self.records.read(workspace, app, resource, since)
    }

    fn read_many(
        &self,
        app: &str,
        workspace: &str,
        reads: Option<Vec<ui_app::resource::DocumentAsk>>,
    ) -> Result<Vec<(String, ui_app::resource::DocumentRead)>, String> {
        self.records.read_many(app, workspace, reads)
    }

    fn listing(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        self.records.listing(workspace)
    }

    fn workspaces(&self) -> Vec<String> {
        self.records.workspaces()
    }

    fn member_changes(
        &self,
        workspace: &str,
    ) -> Result<Vec<collab_types::document_read::MemberChange>, String> {
        self.records.member_changes(workspace)
    }

    fn when_answered(&self, wake: ui_app::resource::ReadyWake) -> bool {
        self.records.when_answered(wake)
    }

    fn write_record(
        &self,
        app: &str,
        workspace: &str,
        id: &str,
        kind: &str,
        changes: Vec<u8>,
    ) -> ui_app::resource::Written {
        self.records.write_record(app, workspace, id, kind, changes)
    }
}

/// A component prepared on a private or explicit profile at `root` keeps
/// its settings and its files in that profile too, never in the person's
/// session document or file areas.
pub(crate) fn in_profile(
    mut prepared: PreparedComponentInputs,
    root: &std::path::Path,
    app_id: &str,
) -> PreparedComponentInputs {
    prepared
        .context
        .provide_settings(ui_app::storage::SettingsDocument::Profile(
            root.to_path_buf(),
        ));
    prepared
        .context
        .provide_files(ui_app::storage::AppFiles::at(
            ui_app::storage::AppPaths::under(root.join("files"), app_id),
        ));
    prepared
}

pub(crate) fn data_dir_root(directory: &std::path::Path) -> std::path::PathBuf {
    std::path::absolute(directory).unwrap_or_else(|_| directory.to_path_buf())
}

pub(crate) fn data_dir_content(directory: &std::path::Path) -> tilo_content::ContentStore {
    profile_content(&data_dir_root(directory))
}

/// The content store of a profile the launch keeps in `directory`: the bytes it names live with
/// it, and go with it.
pub(crate) fn profile_content(directory: &std::path::Path) -> tilo_content::ContentStore {
    tilo_content::ContentStore::in_dir(directory.join("content"))
}

/// The instance a `--data-dir` profile mounts.
pub(crate) const DATA_DIR_INSTANCE: u64 = 0;
/// The workspace a `--data-dir` profile keeps its records in. A workspace is
/// named by a UUID, so the records kept in it have a route to travel on.
pub const DATA_DIR_WORKSPACE: &str = "a7d3e1f4-6b28-4c05-9e3a-71f2b8c4d590";

thread_local! {
    /// The records of each `--data-dir` profile this thread opened. A window outside every
    /// workspace keeps its records in memory only: a second window or a relaunch on the same
    /// profile finds them while the process runs, and none of them outlives it. Records that must
    /// outlive the process belong to a workspace, which the device's daemon keeps.
    static DATA_DIR_RECORDS: std::cell::RefCell<HashMap<PathBuf, Rc<MemoryWorkspace>>> =
        std::cell::RefCell::default();
}

/// The host of `app`'s window on an explicit `--data-dir` profile: one personal workspace for that
/// directory, whose records this process holds ([`DATA_DIR_RECORDS`]). Nothing else writes them,
/// so the window writes its own. Tools that seed or inspect such a profile open it the same way
/// the app does.
pub(crate) fn data_dir_host(
    directory: &std::path::Path,
    app: &str,
    author: &MemberId,
    permissions: SharedPermissions,
) -> Result<ApplicationOwner, LaunchError> {
    let records = DATA_DIR_RECORDS.with_borrow_mut(|profiles| {
        Rc::clone(profiles.entry(data_dir_root(directory)).or_default())
    });
    ApplicationOwner::with_port(
        Some((records as Rc<dyn DocumentPort>, true)),
        app,
        "local-device".into(),
        DATA_DIR_WORKSPACE,
        author.clone(),
        permissions,
        tilo_actions::ActionContext::default(),
    )
}

/// Hold `workspace`'s content secret on the route of `context`'s record, as a
/// host that keeps the workspace itself does: what the window stores is then
/// sealed once for that workspace, so the same bytes stored twice are one item
/// under one reference. A workspace whose keys come from the collaboration
/// peer network holds its members' secret instead, once they arrive
/// (`collaboration::broker_key_fetch`).
///
/// # Errors
/// A record with no route.
pub(crate) fn hold_workspace_keys(
    context: &ProcessContext,
    workspace: &str,
) -> Result<(), LaunchError> {
    let route = context
        .records()
        .wire_route(&context.record().id)
        .map_err(|error| {
            LaunchError::Operation(format!(
                "{} has no workspace on this device to keep its records in ({error})",
                context.app_id()
            ))
        })?;
    ::collaboration::document_content::ContentLink::of(&route)
        .hold_secret(workspace_secret(workspace));
    Ok(())
}

/// The content secret of `workspace`'s members, which every window of it in
/// this process holds: a workspace this device keeps itself — a profile of its
/// own, a launch outside every workspace — has no other member to take one
/// from.
fn workspace_secret(workspace: &str) -> Option<tilo_seal::SymmetricKey> {
    static SECRETS: OnceLock<Mutex<HashMap<String, tilo_seal::SymmetricKey>>> = OnceLock::new();
    let generated = tilo_seal::SymmetricKey::generate().ok()?;
    Some(
        SECRETS
            .get_or_init(Mutex::default)
            .lock_recover()
            .entry(workspace.to_owned())
            .or_insert(generated)
            .clone(),
    )
}

/// The content store of the temporary profile `directory`, as a window of it
/// holds it: one workspace's, named by plain address.
pub(crate) fn window_content(directory: &std::path::Path) -> tilo_content::ContentStore {
    profile_content(directory).for_one_workspace()
}

/// A launch that failed for `error`.
pub(crate) fn operation(error: impl std::fmt::Display) -> LaunchError {
    LaunchError::Operation(error.to_string())
}
