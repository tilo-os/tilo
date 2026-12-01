//! The clipboard history kept on this device alone, while it does not leave it: clipboard
//! continuity is off, or the device holds no workspace of the person's to keep it in. It survives
//! the session ending, as the records do, and is never synced: it is a directory of the session's
//! own state, each copy's bytes a file named by the copy, beside a list of the copies.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tilo_compositor::clipboard_history::Copy;

/// The list of the copies, newest first.
const INDEX: &str = "copies.json";

/// One copy as the list names it: its bytes are the file named by its key.
#[derive(Serialize, Deserialize)]
struct Listed {
    key: String,
    mime: String,
    created_ms: u64,
    pinned: bool,
}

/// Where this device keeps the history.
pub(super) struct OnDevice {
    dir: PathBuf,
}

impl OnDevice {
    /// The history kept under `state`, the session's own state directory.
    pub(super) fn under(state: &Path) -> Self {
        Self {
            dir: state.join("clipboard"),
        }
    }

    /// The copies kept here, newest first: none when nothing was kept yet. A copy whose bytes
    /// are gone, or no longer the copy, is left out.
    pub(super) fn read(&self) -> Result<Vec<Copy>, String> {
        let listed = match std::fs::read(self.dir.join(INDEX)) {
            Ok(listed) => listed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(format!("the clipboard history was not read: {error}")),
        };
        let listed: Vec<Listed> = serde_json::from_slice(&listed)
            .map_err(|error| format!("the clipboard history does not read: {error}"))?;
        Ok(listed
            .into_iter()
            .filter_map(|listed| {
                let bytes = std::fs::read(self.dir.join(&listed.key)).ok()?;
                let mut copy = Copy::new(&listed.mime, bytes, listed.created_ms);
                copy.pinned = listed.pinned;
                (copy.key() == listed.key).then_some(copy)
            })
            .collect())
    }

    /// Keep `copies`, newest first, as the history: a copy's bytes are written once, and the
    /// bytes of a copy no longer listed are removed.
    pub(super) fn write<'a>(&self, copies: impl Iterator<Item = &'a Copy>) -> Result<(), String> {
        let failed = |error: std::io::Error| format!("the clipboard history was not kept: {error}");
        tilo_files::native::private::directory(&self.dir).map_err(failed)?;
        let mut listed = Vec::new();
        for copy in copies {
            let key = copy.key();
            let path = self.dir.join(&key);
            if !path.exists() {
                tilo_files::native::private::write_atomic(&path, &copy.bytes).map_err(failed)?;
            }
            listed.push(Listed {
                key,
                mime: copy.mime.clone(),
                created_ms: copy.created_ms,
                pinned: copy.pinned,
            });
        }
        let index = serde_json::to_vec(&listed)
            .map_err(|error| format!("the clipboard history does not write: {error}"))?;
        tilo_files::native::private::write_atomic(&self.dir.join(INDEX), &index).map_err(failed)?;
        for entry in std::fs::read_dir(&self.dir).map_err(failed)? {
            let name = entry.map_err(failed)?.file_name();
            let name = name.to_string_lossy();
            if name != INDEX && !listed.iter().any(|listed| listed.key == name) {
                std::fs::remove_file(self.dir.join(name.as_ref())).map_err(failed)?;
            }
        }
        Ok(())
    }
}
