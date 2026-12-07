//! The profiles a window opens on outside a person's session: a private one thrown away with the
//! process (`--private`, a capture, a test), and an explicit `--data-dir` one.

use std::rc::Rc;

use ui_app::launch::LaunchError;

/// A fresh directory for a test's or a capture's private profile, removed with it.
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

/// A private profile directory, removed when dropped.
pub(crate) struct Kept {
    directory: tempfile::TempDir,
}

impl Kept {
    pub(crate) fn fresh() -> Result<Rc<Self>, LaunchError> {
        Ok(Rc::new(Self {
            directory: profile_directory().map_err(operation)?,
        }))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        self.directory.path()
    }
}

pub(crate) fn data_dir_root(directory: &std::path::Path) -> std::path::PathBuf {
    std::path::absolute(directory).unwrap_or_else(|_| directory.to_path_buf())
}

/// The content store of a profile the launch keeps in `directory`: the bytes it names live with
/// it, and go with it.
pub(crate) fn profile_content(directory: &std::path::Path) -> tilo_content::ContentStore {
    tilo_content::ContentStore::in_dir(directory.join("content"))
}

/// The instance a `--data-dir` profile mounts.
pub(crate) const DATA_DIR_INSTANCE: u64 = 0;

/// The workspace a `--data-dir` profile keeps its records in.
pub const DATA_DIR_WORKSPACE: &str = "a7d3e1f4-6b28-4c05-9e3a-71f2b8c4d590";

/// A launch that failed for `error`.
pub(crate) fn operation(error: impl std::fmt::Display) -> LaunchError {
    LaunchError::Operation(error.to_string())
}
