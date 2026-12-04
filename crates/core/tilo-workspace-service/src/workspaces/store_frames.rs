//! The frames the device's store keeps of a workspace, kept in the workspace's change log.
//!
//! The store appends a workspace's frames to its segments (`workspaces/<workspace>/…pack`).
//! While a part that keeps the workspace serves it, each append is a record of the workspace's
//! change log as well ([`super::change_log::Kind::Frames`]), and a sync of the segment is the
//! log's: a write that changed the workspace's copy, its store documents and its frames waits
//! for one flush, not one for the log and another for the store. The segment's file is written
//! as the sync asks, and synced only before a segment of the log holding its records is removed
//! ([`ChangeLog::keep_apart`]). A start takes what the log holds of each segment into the
//! segment's file before the store reads it ([`take_into_segments`]).

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;
use tilo_peer_state::store::{Appender, Backend, FsBackend, ReadAt};
use tilo_server_protocol::WorkspaceId;

use super::change_log::{self, Appended, ChangeLog, KeptApart};

/// The change log of each workspace a part that keeps it serves, by the workspace's id.
type Logs = Arc<Mutex<BTreeMap<String, ChangeLog>>>;

/// The store's files on the device's disk, a workspace's segments appended through its change
/// log while a part that keeps the workspace serves it ([`Self::keep_in`]).
pub(crate) struct StoreFiles {
    root: PathBuf,
    disk: FsBackend,
    logs: Logs,
}

impl std::fmt::Debug for StoreFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreFiles")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl StoreFiles {
    /// The store's files under `root`.
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            disk: FsBackend::new(root.clone()),
            root,
            logs: Arc::default(),
        }
    }

    /// Append the segments of `workspace` through `log`, the workspace's change log, from the
    /// next append on: until it is let go, then on their own again.
    pub(crate) fn keep_in(&self, workspace: WorkspaceId, log: ChangeLog) {
        self.logs.lock_recover().insert(workspace.to_string(), log);
    }

    /// Release `workspace`'s change log handle when the workspace hibernates or closes.
    pub(crate) fn forget(&self, workspace: WorkspaceId) {
        self.logs.lock_recover().remove(&workspace.to_string());
    }
}

/// The workspace whose segment `path` is, as the store lays its files out.
fn workspace_of(path: &Path) -> Option<String> {
    let mut components = path.components();
    let (Some(Component::Normal(top)), Some(Component::Normal(workspace))) =
        (components.next(), components.next())
    else {
        return None;
    };
    (top == "workspaces").then(|| workspace.to_str().map(str::to_owned))?
}

impl Backend for StoreFiles {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.disk.read(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<Box<dyn ReadAt>> {
        self.disk.open_read(path)
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<(PathBuf, bool)>> {
        self.disk.list(dir)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.disk.is_dir(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        self.disk.is_file(path)
    }

    fn create_dir_all(&self, dir: &Path) -> std::io::Result<()> {
        self.disk.create_dir_all(dir)
    }

    fn open_append(&self, path: &Path) -> std::io::Result<Box<dyn Appender>> {
        let Some(workspace) = workspace_of(path) else {
            return self.disk.open_append(path);
        };
        let full_path = self.root.join(path);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&full_path)?;
        let len = file.metadata()?.len();
        drop(file);
        Ok(Box::new(Appending(Arc::new(Segment {
            workspace,
            path: path.to_string_lossy().into_owned(),
            full_path,
            logs: Arc::clone(&self.logs),
            appended: Mutex::new(Unwritten {
                len,
                bytes: Vec::new(),
                records: Vec::new(),
                log: None,
                unsynced: false,
            }),
            writing: Mutex::new(()),
        }))))
    }

    fn create(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.disk.create(path, bytes)
    }

    fn replace(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.disk.replace(path, bytes)
    }

    fn truncate(&self, path: &Path, len: u64) -> std::io::Result<()> {
        self.disk.truncate(path, len)
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.disk.rename(from, to)
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        self.disk.remove(path)
    }

    fn remove_all(&self, dir: &Path) -> std::io::Result<()> {
        self.disk.remove_all(dir)
    }

    fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
        self.disk.sync_dir(dir)
    }
}

/// A workspace's segment as the store appends to it.
struct Segment {
    workspace: String,
    /// Its path in the store, as a record of the log names it.
    path: String,
    /// Absolute path on disk: opened only while writing/syncing so idle workspaces hold zero FDs.
    full_path: PathBuf,
    logs: Logs,
    appended: Mutex<Unwritten>,
    /// Held while its file is written: what is written goes in the order it was appended.
    writing: Mutex<()>,
}

/// What was appended to a segment and not written to its file yet.
struct Unwritten {
    /// The segment's length with everything appended.
    len: u64,
    bytes: Vec<u8>,
    /// The log's record of each append not flushed yet, with where the append ends.
    records: Vec<(u64, ChangeLog, Appended)>,
    /// The change log the segment appends through now, and keeps its records apart from.
    log: Option<ChangeLog>,
    /// Bytes were appended to it alone since its file was last synced.
    unsynced: bool,
}

impl Segment {
    /// The change log appends go through now: the workspace's, while a part that keeps it
    /// serves it.
    fn log(&self) -> Option<ChangeLog> {
        let log = self.logs.lock_recover().get(&self.workspace).cloned()?;
        (log.writes() && !log.is_closed()).then_some(log)
    }

    /// Write what was appended to the file, in order.
    fn write_out(&self) -> std::io::Result<()> {
        let _writing = self.writing.lock_recover();
        let bytes = std::mem::take(&mut self.appended.lock_recover().bytes);
        if bytes.is_empty() {
            return Ok(());
        }
        change_log::step("writing a segment of the store").map_err(std::io::Error::other)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.full_path)?;
        file.write_all(&bytes)
    }
}

impl KeptApart for Segment {
    fn keep(&self) -> std::io::Result<()> {
        let _writing = self.writing.lock_recover();
        let bytes = std::mem::take(&mut self.appended.lock_recover().bytes);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.full_path)?;
        if !bytes.is_empty() {
            change_log::step("writing a segment of the store").map_err(std::io::Error::other)?;
            file.write_all(&bytes)?;
        }
        file.sync_data()
    }
}

/// The store's handle on a [`Segment`].
struct Appending(Arc<Segment>);

impl Appending {
    /// Append `bytes` to the segment and as a record of `log`; `false` when `log` was let go
    /// meanwhile, and nothing was appended.
    #[expect(
        clippy::significant_drop_tightening,
        reason = "where a record says its bytes start and its place in the log are one step"
    )]
    fn append_logged(&self, log: &ChangeLog, bytes: &[u8]) -> std::io::Result<bool> {
        let segment = &self.0;
        let switching = segment
            .appended
            .lock_recover()
            .log
            .as_ref()
            .is_none_or(|current| !current.is(log));
        if switching {
            // What was appended without this log is durable before the log names bytes after
            // it: a start takes the log's records into the file only where it ends.
            let unsynced = std::mem::replace(&mut segment.appended.lock_recover().unsynced, false);
            if unsynced && let Err(error) = segment.keep() {
                segment.appended.lock_recover().unsynced = true;
                return Err(error);
            }
            log.keep_apart(Arc::clone(segment) as Arc<dyn KeptApart>);
            segment.appended.lock_recover().log = Some(log.clone());
        }
        let mut appended = segment.appended.lock_recover();
        let body = postcard::to_stdvec(&(segment.path.as_str(), appended.len, bytes))
            .map_err(std::io::Error::other)?;
        let framed =
            change_log::frame(change_log::Kind::Frames, &body).map_err(std::io::Error::other)?;
        match log.append(&framed) {
            Ok((record, _)) => {
                appended.bytes.extend_from_slice(bytes);
                appended.len = appended.len.saturating_add(bytes.len() as u64);
                let end = appended.len;
                appended.records.push((end, log.clone(), record));
                Ok(true)
            }
            Err(error) if error == change_log::LET_GO => Ok(false),
            Err(error) => Err(std::io::Error::other(error)),
        }
    }
}

impl Appender for Appending {
    fn append(&self, bytes: &[u8]) -> std::io::Result<()> {
        let segment = &self.0;
        if let Some(log) = segment.log()
            && self.append_logged(&log, bytes)?
        {
            return Ok(());
        }
        {
            let mut appended = segment.appended.lock_recover();
            appended.bytes.extend_from_slice(bytes);
            appended.len = appended.len.saturating_add(bytes.len() as u64);
            appended.unsynced = true;
        }
        Ok(())
    }

    fn truncate(&self, len: u64) -> std::io::Result<()> {
        // An append that fails appends nothing, so there is nothing of one to cut.
        if len < self.0.appended.lock_recover().len {
            return Err(std::io::Error::other(
                "a segment appended through the change log is not cut",
            ));
        }
        Ok(())
    }

    fn sync(&self, through: u64) -> std::io::Result<()> {
        let segment = &self.0;
        let (record, unsynced) = {
            let mut appended = segment.appended.lock_recover();
            let record = appended
                .records
                .iter()
                .find(|(end, _, _)| *end >= through)
                .map(|(_, log, record)| (log.clone(), *record));
            (record, std::mem::replace(&mut appended.unsynced, false))
        };
        // Written before the log is flushed, so the store reads it back once it serves it.
        let written = if unsynced {
            segment.keep()
        } else {
            segment.write_out()
        };
        if let Err(error) = written {
            segment.appended.lock_recover().unsynced |= unsynced;
            return Err(error);
        }
        if let Some((log, record)) = record {
            log.sync(record).map_err(std::io::Error::other)?;
            segment
                .appended
                .lock_recover()
                .records
                .retain(|(end, _, _)| *end > through);
        }
        Ok(())
    }
}

/// Take what the change log of each workspace in `dir` holds of the store's segments into
/// their files under `store`, the store's directory, and make them durable: what a part that
/// stopped had flushed to the log and not to them. A segment whose file is gone was written
/// again under another name, which holds what of it the store still keeps.
///
/// # Errors
/// A log does not read, a segment's file could not be written, or a segment's file ends before
/// bytes the log holds of it start: bytes before them that were answered are lost.
pub(crate) fn take_into_segments(dir: &Path, store: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut written: BTreeMap<PathBuf, std::fs::File> = BTreeMap::new();
    for entry in entries {
        let log = entry.map_err(|error| error.to_string())?.path();
        if log
            .extension()
            .is_none_or(|extension| extension != "changes")
            || !log.is_dir()
        {
            continue;
        }
        for (path, at, bytes) in change_log::frames(&log)? {
            let relative = Path::new(&path);
            if workspace_of(relative).is_none()
                || !relative
                    .components()
                    .all(|component| matches!(component, Component::Normal(_)))
            {
                return Err(format!(
                    "{}: a record of the store's frames names {path}, which is no segment of \
                     the store",
                    log.display()
                ));
            }
            let segment = store.join(relative);
            let file = match written.entry(segment.clone()) {
                std::collections::btree_map::Entry::Occupied(file) => file.into_mut(),
                std::collections::btree_map::Entry::Vacant(vacant) => {
                    match std::fs::OpenOptions::new().append(true).open(&segment) {
                        Ok(file) => vacant.insert(file),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(format!("{}: {error}", segment.display())),
                    }
                }
            };
            let len = file
                .metadata()
                .map_err(|error| format!("{}: {error}", segment.display()))?
                .len();
            if len < at {
                return Err(format!(
                    "{}: the store's segment ends at byte {len}, before the bytes {} holds of \
                     it from byte {at}",
                    segment.display(),
                    log.display()
                ));
            }
            let missing = usize::try_from(len.saturating_sub(at)).unwrap_or(usize::MAX);
            if let Some(tail) = bytes.get(missing..).filter(|tail| !tail.is_empty()) {
                file.write_all(tail)
                    .map_err(|error| format!("{}: {error}", segment.display()))?;
            }
        }
    }
    for (segment, file) in written {
        file.sync_data()
            .map_err(|error| format!("{}: {error}", segment.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
