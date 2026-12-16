//! Watching the folders that file-changed triggers name.
//! [`FolderWatch`] watches exactly the folders it was last given
//! ([`watched_folders`], resolved from each trigger's capability)
//! and reports what changed inside them since the last look, as [`FolderChange`]s for the
//! file-changed trigger source.
//! A shortcut's folder is a path of its workspace's tree, watched where this device holds that
//! tree: no mount of the workspace's files is needed, and a device that serves none of them still
//! fires the shortcut.
//! A file is reported once, and only after it has stopped changing: dropping one file into a folder
//! makes the tree move the same folder several times on the way, so a shortcut watching the folder
//! would otherwise run again and again on a file it already has. A first sighting of a file
//! restarts its `SETTLE` timer; the change it is reported as is the first one seen (a file that is
//! written and then renamed into the folder is there as a creation), and a change seen while a
//! file settles keeps it settling.

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::time::{Duration, Instant};

use tilo_automation::TriggerSpec;
use tilo_workspace_service::workspaces::Workspaces;

use super::Armed;

#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use std::collections::BTreeSet;
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use tilo_server_protocol::WorkspaceId;
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use tilo_workspace_service::files::{FilesWatch, FolderEntry};

/// How a file in a watched folder changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FileChange {
    Created,
    Modified,
    Removed,
}

impl FileChange {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Modified => "modified",
            Self::Removed => "removed",
        }
    }
}

/// A folder a file-changed trigger watches: the folder the capability `capability` of `workspace`
/// shares with the shortcut's saver, as a path in that workspace's tree, the root being empty.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WatchedFolder {
    pub workspace: String,
    pub capability: String,
    pub folder: String,
}

/// One file that changed inside a watched folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FolderChange {
    pub workspace: String,
    pub capability: String,
    /// The file's path inside the folder.
    pub file: String,
    pub change: FileChange,
}

impl FolderChange {
    /// Whether `other` is about the same file, so one file settling is one change however many
    /// kinds of change it made.
    fn same_file(&self, other: &Self) -> bool {
        (&self.workspace, &self.capability, &self.file)
            == (&other.workspace, &other.capability, &other.file)
    }
}

/// The folders the file-changed triggers of `armed` watch. A trigger names a capability of its
/// shortcut's workspace; it watches that capability's folder only while the capability is a
/// filesystem grant the saver may still read through, so a revoked or narrowed grant stops the
/// watch.
#[must_use]
pub fn watched_folders(armed: &[Armed]) -> Vec<WatchedFolder> {
    let mut folders = Vec::new();
    for armed in armed {
        let saver = tilo_actions::Actor::from(tilo_actions::MemberId::person(armed.saver.clone()));
        for trigger in &armed.shortcut.triggers {
            let TriggerSpec::FileChanged { capability } = trigger else {
                continue;
            };
            let Ok(path) = crate::automation::readable_folder(&armed.described, capability, &saver)
            else {
                continue;
            };
            match tree_folder(&path, &armed.workspace) {
                Ok(folder) => folders.push(WatchedFolder {
                    workspace: armed.workspace.clone(),
                    capability: capability.clone(),
                    folder,
                }),
                Err(why) => tracing::warn!(
                    %why,
                    path = %path.display(),
                    "a shortcut folder is not in its workspace's tree"
                ),
            }
        }
    }
    folders.sort();
    folders.dedup();
    folders
}

/// The folder `path`, as a mount of the workspace's files names it, within `workspace`'s tree:
/// the root is empty and every other path has no leading or trailing slash. A path outside the
/// mount, or one in another workspace's part of it, is no folder this workspace's tree holds.
fn tree_folder(path: &Path, workspace: &str) -> Result<String, String> {
    let outside = || format!("{:?} is outside the workspace mount", path.display());
    let rest = path
        .strip_prefix(tilo_paths::WORKSPACE_MOUNT)
        .map_err(|_| outside())?;
    let mut parts = Vec::new();
    for component in rest.components() {
        match component {
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return Err(outside()),
        }
    }
    if parts
        .first()
        .is_some_and(|first| first == tilo_paths::WORKSPACE_TREES_DIR)
    {
        let id = parts
            .get(1)
            .ok_or_else(|| format!("{:?} names no workspace's part", path.display()))?;
        if id != workspace {
            return Err(format!(
                "{:?} is a folder of another workspace's part",
                path.display()
            ));
        }
        parts.drain(..2);
    }
    Ok(parts.join("/"))
}

/// How long a file must go untouched before the change is reported, so one write of a file is one
/// change.
pub const SETTLE: Duration = Duration::from_millis(1500);

/// A watcher over the folders file-changed triggers name.
#[derive(Default)]
pub struct FolderWatch {
    folders: Vec<WatchedFolder>,
    /// What each watched folder held at the last look, by workspace and the folder's path in its
    /// tree.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    seen: BTreeMap<(String, String), BTreeMap<String, Shape>>,
    /// The folders each workspace's tree said moved, as its watch reports them.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    moved: Option<tokio::sync::mpsc::UnboundedReceiver<(String, Vec<String>)>>,
    /// The tree watches of the workspaces the folders are in: they stop when these are dropped.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    watches: Vec<FilesWatch>,
    /// Changes seen but not yet reported, and when each file was last seen changing.
    settling: BTreeMap<FolderChange, Instant>,
}

impl std::fmt::Debug for FolderWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderWatch")
            .field("folders", &self.folders)
            .field("settling", &self.settling.len())
            .finish_non_exhaustive()
    }
}

impl FolderWatch {
    /// Watch exactly `folders` from now on, through the trees of the workspaces this device
    /// holds. A folder whose workspace this device does not hold is not watched.
    pub async fn watch(&mut self, workspaces: &Workspaces, folders: Vec<WatchedFolder>) {
        if folders == self.folders {
            return;
        }
        self.folders = folders;
        self.settling.clear();
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        self.watch_trees(workspaces).await;
        #[cfg(not(all(feature = "files", not(target_arch = "wasm32"))))]
        let _ = workspaces;
    }

    /// Watch each workspace's tree, and remember what the folders hold now: what a change of the
    /// tree is compared with from then on.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn watch_trees(&mut self, workspaces: &Workspaces) {
        self.watches.clear();
        self.seen.clear();
        self.moved = None;
        if self.folders.is_empty() {
            return;
        }
        let (sender, moved) = tokio::sync::mpsc::unbounded_channel();
        self.moved = Some(moved);
        let mut watching: BTreeSet<&str> = BTreeSet::new();
        for folder in &self.folders {
            if !watching.insert(folder.workspace.as_str()) {
                continue;
            }
            let Some(id) = WorkspaceId::parse(&folder.workspace) else {
                tracing::warn!(
                    workspace = %folder.workspace,
                    "a shortcut folder is not watched: no workspace has that id"
                );
                continue;
            };
            let sender = sender.clone();
            let workspace = folder.workspace.clone();
            let started = workspaces
                .puts()
                .watch(id, move |moved| {
                    let _ = sender.send((workspace.clone(), moved));
                })
                .await;
            match started {
                Ok(watch) => self.watches.push(watch),
                Err(why) => tracing::warn!(
                    %why,
                    workspace = %folder.workspace,
                    "a shortcut folder is not watched: this device does not hold the workspace's tree"
                ),
            }
        }
        let folders = self.folders.clone();
        for folder in &folders {
            if let Err(why) = self.remember(workspaces, folder).await {
                tracing::info!(
                    %why,
                    workspace = %folder.workspace,
                    folder = %folder.folder,
                    "a shortcut folder is not watched: it is not in the workspace's tree here"
                );
            }
        }
    }

    /// Read what `folder` of its workspace holds now, answering it and keeping it as the look
    /// later changes are compared with.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn remember(
        &mut self,
        workspaces: &Workspaces,
        folder: &WatchedFolder,
    ) -> Result<BTreeMap<String, Shape>, String> {
        let id = WorkspaceId::parse(&folder.workspace)
            .ok_or_else(|| format!("{:?} is no workspace's id", folder.workspace))?;
        let now: BTreeMap<String, Shape> = workspaces
            .puts()
            .entries_below(id, &folder.folder)
            .await?
            .iter()
            .map(|entry| (entry.path.clone(), Shape::of(entry)))
            .collect();
        self.seen.insert(
            (folder.workspace.clone(), folder.folder.clone()),
            now.clone(),
        );
        Ok(now)
    }

    /// What the tree watches reported since the last look, as changes inside the watched folders
    /// the moved folders lie in.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn look(&mut self, workspaces: &Workspaces) -> Vec<FolderChange> {
        let mut moved = Vec::new();
        if let Some(receiver) = self.moved.as_mut() {
            while let Ok(report) = receiver.try_recv() {
                moved.push(report);
            }
        }
        let folders = self.folders.clone();
        let mut rereading: BTreeSet<(String, String)> = BTreeSet::new();
        for (workspace, at) in &moved {
            for folder in folders
                .iter()
                .filter(|folder| folder.workspace == *workspace)
                .filter(|folder| at.iter().any(|moved| holds(&folder.folder, moved)))
            {
                rereading.insert((folder.workspace.clone(), folder.folder.clone()));
            }
        }
        let mut seen = Vec::new();
        for folder in folders
            .iter()
            .filter(|folder| rereading.contains(&(folder.workspace.clone(), folder.folder.clone())))
        {
            let key = (folder.workspace.clone(), folder.folder.clone());
            let was = self.seen.get(&key).cloned().unwrap_or_default();
            match self.remember(workspaces, folder).await {
                Ok(now) => seen.extend(delta(folder, &was, &now)),
                Err(why) => tracing::warn!(
                    %why,
                    workspace = %folder.workspace,
                    folder = %folder.folder,
                    "a shortcut folder could not be read again"
                ),
            }
        }
        seen
    }

    /// Every file that changed inside a watched folder and has since settled, once per file:
    /// rewriting a file, or removing it and writing it again, reports the first change seen, so one
    /// file is one run.
    pub async fn changes(&mut self, workspaces: &Workspaces) -> Vec<FolderChange> {
        self.changes_at(workspaces, tilo_clock::now()).await
    }

    /// [`Self::changes`], with `now` deciding which files have settled.
    pub async fn changes_at(&mut self, workspaces: &Workspaces, now: Instant) -> Vec<FolderChange> {
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        let seen = self.look(workspaces).await;
        // A build without the workspace's trees watches no folder here: triggers run where one is.
        #[cfg(not(all(feature = "files", not(target_arch = "wasm32"))))]
        let seen: Vec<FolderChange> = {
            let _ = workspaces;
            Vec::new()
        };
        for found in seen {
            self.settle(found, now);
        }
        self.settled(now)
    }

    /// The changes whose `SETTLE` window passed by `now`, once each, and forget them.
    fn settled(&mut self, now: Instant) -> Vec<FolderChange> {
        let mut changes = Vec::new();
        self.settling.retain(|change, last_seen| {
            if now.saturating_duration_since(*last_seen) < SETTLE {
                return true;
            }
            changes.push(change.clone());
            false
        });
        changes.sort();
        changes
    }

    /// Record that `found` was seen changing at `now` , keeping the change a file is first reported
    /// as.
    fn settle(&mut self, found: FolderChange, now: Instant) {
        let seen = self
            .settling
            .iter_mut()
            .find(|(settling, _)| settling.same_file(&found));
        match seen {
            Some((_, at)) => *at = now,
            None => {
                self.settling.insert(found, now);
            }
        }
    }
}

/// What a watcher remembers of an entry between looks. A folder is its name alone: what it holds
/// is compared on its own, and a folder's time moves whenever anything inside it does. A file is
/// changed when its size or its time moved.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    folder: bool,
    size: u64,
    modified_ms: u64,
}

#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
impl Shape {
    fn of(entry: &FolderEntry) -> Self {
        Self {
            folder: entry.folder,
            size: entry.size,
            modified_ms: entry.modified_ms,
        }
    }
}

/// Whether the folder `folder` of a workspace's tree holds `path`: itself, or anything below it.
/// The tree's root holds everything.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn holds(folder: &str, path: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What changed inside `folder` between what it held before (`was`) and what it holds now (`now`).
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn delta(
    folder: &WatchedFolder,
    was: &BTreeMap<String, Shape>,
    now: &BTreeMap<String, Shape>,
) -> Vec<FolderChange> {
    let mut found = Vec::new();
    for (path, shape) in now {
        let change = match was.get(path) {
            None => FileChange::Created,
            // A name that is another kind of entry than it was is an entry here now: the one it
            // was is gone, and this one appeared.
            Some(before) if before.folder != shape.folder => FileChange::Created,
            Some(before) if !shape.folder && before != shape => FileChange::Modified,
            Some(_) => continue,
        };
        found.push(inside(folder, path, change));
    }
    for path in was.keys().filter(|path| !now.contains_key(*path)) {
        found.push(inside(folder, path, FileChange::Removed));
    }
    found
}

/// The change `change` of `path`, a path inside `folder`, as a [`FolderChange`].
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn inside(folder: &WatchedFolder, path: &str, change: FileChange) -> FolderChange {
    FolderChange {
        workspace: folder.workspace.clone(),
        capability: folder.capability.clone(),
        file: path.to_owned(),
        change,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder `folder` of `workspace`, watching the tree's root or a path below it.
    fn watching(folder: &str) -> WatchedFolder {
        WatchedFolder {
            workspace: "workspace".into(),
            capability: "inbox-read".into(),
            folder: folder.into(),
        }
    }

    fn shape(size: u64, modified_ms: u64) -> Shape {
        Shape {
            folder: false,
            size,
            modified_ms,
        }
    }

    fn directory() -> Shape {
        Shape {
            folder: true,
            size: 0,
            modified_ms: 1,
        }
    }

    #[test]
    fn a_folder_holds_itself_and_everything_below_it() {
        assert!(holds("", "Inbox/scan.pdf"));
        assert!(holds("Inbox", "Inbox"));
        assert!(holds("Inbox", "Inbox/scan.pdf"));
        assert!(holds("Inbox", "Inbox/sub/scan.pdf"));
        assert!(!holds("Inbox", "Inboxed/scan.pdf"));
        assert!(!holds("Inbox/sub", "Inbox/scan.pdf"));
    }

    #[test]
    fn the_mounts_folder_is_a_path_of_the_workspaces_tree() {
        assert_eq!(
            tree_folder(Path::new("/var/workspace"), "w"),
            Ok(String::new())
        );
        assert_eq!(
            tree_folder(Path::new("/var/workspace/Inbox"), "w"),
            Ok("Inbox".into())
        );
        assert_eq!(
            tree_folder(Path::new("/var/workspace/.workspaces/w/Inbox/sub"), "w"),
            Ok("Inbox/sub".into())
        );
        assert!(tree_folder(Path::new("/var/workspacex/Inbox"), "w").is_err());
        assert!(tree_folder(Path::new("/var/workspace/.workspaces/other/Inbox"), "w").is_err());
        assert!(tree_folder(Path::new("/var/workspace/../etc"), "w").is_err());
    }

    #[test]
    fn a_look_reports_what_appeared_moved_and_went_inside_a_watched_folder() {
        let folder = watching("Inbox");
        let was = BTreeMap::from([
            ("scan.pdf".to_owned(), shape(2, 10)),
            ("gone.pdf".to_owned(), shape(4, 10)),
            ("photos".to_owned(), directory()),
        ]);
        let now = BTreeMap::from([
            ("scan.pdf".to_owned(), shape(9, 20)),
            ("new.pdf".to_owned(), shape(1, 30)),
            ("photos".to_owned(), directory()),
        ]);
        let mut seen = delta(&folder, &was, &now);
        seen.sort();
        assert_eq!(
            seen,
            [
                inside(&folder, "gone.pdf", FileChange::Removed),
                inside(&folder, "new.pdf", FileChange::Created),
                inside(&folder, "scan.pdf", FileChange::Modified),
            ]
        );
    }

    #[test]
    fn a_file_is_reported_once_it_stops_changing() {
        let folder = watching("Inbox");
        let start = Instant::now();
        let write = |change| inside(&folder, "Inbox/scan.pdf", change);
        let mut seen = Vec::new();
        let mut watch = FolderWatch::default();
        // A file written, and written again a moment later, settles from the second write: the
        // first one's window passing reports nothing.
        watch.settle(write(FileChange::Created), start);
        watch.settle(write(FileChange::Modified), start + SETTLE / 2);
        seen.extend(watch.settled(start + SETTLE));
        assert!(
            seen.is_empty(),
            "the file was written again half a settle before: {seen:?} {:?}",
            watch.settling
        );
        seen.extend(watch.settled(start + SETTLE * 2));
        assert_eq!(
            seen,
            [write(FileChange::Created)],
            "one report, as first seen, once it stops"
        );
        assert!(watch.settled(start + SETTLE * 4).is_empty(), "once only");

        // A file removed and written again is the same one file.
        let mut watch = FolderWatch::default();
        watch.settle(write(FileChange::Removed), start);
        watch.settle(write(FileChange::Created), start);
        assert_eq!(watch.settled(start + SETTLE), [write(FileChange::Removed)]);
        assert!(watch.settling.is_empty());
    }
}
