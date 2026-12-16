//! Watching the folders that file-changed triggers name.
//! [`FolderWatch`] watches exactly the folders it was last given
//! ([`watched_folders`], resolved from each trigger's capability)
//! and reports what changed inside them since the last look, as [`FolderChange`]s for the
//! file-changed trigger source.
//! A shortcut's folder is a path of its workspace's tree, watched where this device holds that
//! tree: no mount of the workspace's files is needed, and a device that serves none of them still
//! fires the shortcut.
//! A folder holds what the shortcut's saver sees of it, as a files mount serving them shows it:
//! a file they cannot see is no change of theirs. The tree's watch names the folders that moved,
//! and only those are read again, so a change costs the folder it is in, not the whole tree.
//! A file is reported once, and only after it has stopped changing: dropping one file into a folder
//! makes the tree move the same folder several times on the way, so a shortcut watching the folder
//! would otherwise run again and again on a file it already has. A first sighting of a file
//! restarts its `SETTLE` timer; the change it is reported as is the first one seen (a file that is
//! written and then renamed into the folder is there as a creation), and a change seen while a
//! file settles keeps it settling.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use tilo_workspace_service::workspaces::Workspaces;

use super::Armed;

#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use std::collections::BTreeSet;
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use std::path::Path;
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use tilo_server_protocol::WorkspaceId;
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
use tilo_workspace_service::files::access::FilesView;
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

/// A folder a file-changed trigger watches for `saver`, whose shortcut it is: the folder the
/// capability `capability` of `workspace` shares with them, as a path in that workspace's tree,
/// the root being empty. What is in it is what `saver` sees of it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct WatchedFolder {
    pub workspace: String,
    pub capability: String,
    pub saver: String,
    pub folder: String,
}

/// One file that changed inside a watched folder, as its saver sees the folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FolderChange {
    pub workspace: String,
    pub capability: String,
    pub saver: String,
    /// The file's path inside the folder.
    pub file: String,
    pub change: FileChange,
}

impl FolderChange {
    /// Whether `other` is about the same file, so one file settling is one change however many
    /// kinds of change it made.
    fn same_file(&self, other: &Self) -> bool {
        (&self.workspace, &self.capability, &self.saver, &self.file)
            == (
                &other.workspace,
                &other.capability,
                &other.saver,
                &other.file,
            )
    }
}

/// The folders the file-changed triggers of `armed` watch. A trigger names a capability of its
/// shortcut's workspace; it watches that capability's folder only while the capability is a
/// filesystem grant the saver may still read through, so a revoked or narrowed grant stops the
/// watch.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
#[must_use]
pub fn watched_folders(armed: &[Armed]) -> Vec<WatchedFolder> {
    use tilo_automation::TriggerSpec;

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
            // The folder is read as the access list reads the mount's paths: a workspace's own
            // files are at `.workspaces/<id>` of the mount, and the device's folders beside them
            // are in no tree.
            let Some(folder) =
                tilo_workspace_service::files::access::tree_path(&path, &armed.workspace)
            else {
                tracing::warn!(
                    path = %path.display(),
                    workspace = %armed.workspace,
                    "a shortcut folder is not in its workspace's tree: it is not watched"
                );
                continue;
            };
            folders.push(WatchedFolder {
                workspace: armed.workspace.clone(),
                capability: capability.clone(),
                saver: armed.saver.clone(),
                folder,
            });
        }
    }
    folders.sort();
    folders.dedup();
    folders
}

/// A build without the workspace's trees watches no folder: triggers run where one is.
#[cfg(not(all(feature = "files", not(target_arch = "wasm32"))))]
#[must_use]
pub fn watched_folders(_armed: &[Armed]) -> Vec<WatchedFolder> {
    Vec::new()
}

/// How long a file must go untouched before the change is reported, so one write of a file is one
/// change.
pub const SETTLE: Duration = Duration::from_millis(1500);

/// The folders of a workspace's tree its watch said moved, by the workspace's id.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
type Moved = (String, Vec<String>);

/// What a watched folder held at the last look.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
#[derive(Debug)]
enum Look {
    /// Not read yet: this device does not hold the workspace's tree, or did not when it last
    /// asked. What the folder holds once it is read is where changes start from.
    Unread,
    /// The folder is not in the tree: what it holds once it is there appeared in it.
    Absent,
    /// What the folder and each folder beneath it held, by its path below the watched folder
    /// (the folder itself being empty), each entry by its name.
    Held(BTreeMap<String, BTreeMap<String, Shape>>),
}

/// A watcher over the folders file-changed triggers name.
#[derive(Default)]
pub struct FolderWatch {
    folders: Vec<WatchedFolder>,
    /// What each watched folder held at the last look.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    looks: BTreeMap<WatchedFolder, Look>,
    /// What each saver sees of each workspace's files, by workspace and saver, with the
    /// announcement of a policy change it was read after. A view follows the nodes it shares
    /// itself, as the tree is read ([`FilesView::follow`]).
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    views: BTreeMap<(String, String), (u64, FilesView)>,
    /// Where each workspace's tree watch tells which of its folders moved, and where it is read.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    moved: Option<(
        tokio::sync::mpsc::UnboundedSender<Moved>,
        tokio::sync::mpsc::UnboundedReceiver<Moved>,
    )>,
    /// The tree watches of the workspaces the folders are in: they stop when these are dropped.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    watches: BTreeMap<String, FilesWatch>,
    /// The workspaces whose tree watch did not start, already said: each look asks again.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    unwatched: BTreeSet<String>,
    /// How many entries the last look listed.
    listed: usize,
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
    /// holds. A folder whose workspace this device does not hold yet is watched once it does.
    pub async fn watch(&mut self, workspaces: &Workspaces, folders: Vec<WatchedFolder>) {
        if folders == self.folders {
            return;
        }
        self.folders = folders;
        self.settling.clear();
        self.listed = 0;
        #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
        {
            self.watches.clear();
            self.unwatched.clear();
            self.views.clear();
            self.moved = None;
            self.looks = self
                .folders
                .iter()
                .map(|folder| (folder.clone(), Look::Unread))
                .collect();
            if !self.folders.is_empty() {
                self.moved = Some(tokio::sync::mpsc::unbounded_channel());
            }
            // What the folders hold now is where their changes start from: nothing is reported.
            let _ = self.catch_up(workspaces).await;
        }
        #[cfg(not(all(feature = "files", not(target_arch = "wasm32"))))]
        let _ = workspaces;
    }

    /// How many entries the last look at the folders listed: what reading the changes cost,
    /// which follows the folders that moved and not the size of the folders watched.
    #[must_use]
    pub const fn listed(&self) -> usize {
        self.listed
    }

    /// Start the tree watch of each workspace that has none yet, and read each folder not read
    /// yet: a watch that did not start, or a folder that could not be read or was not there, is
    /// asked for again at every look, so none is lost. A folder that comes into the tree reports
    /// what it holds as appeared there.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn catch_up(&mut self, workspaces: &Workspaces) -> Vec<FolderChange> {
        let Some((sender, _)) = self.moved.as_ref() else {
            return Vec::new();
        };
        let sender = sender.clone();
        let wanted: BTreeSet<String> = self
            .folders
            .iter()
            .map(|folder| folder.workspace.clone())
            .collect();
        for workspace in wanted {
            if self.watches.contains_key(&workspace) {
                continue;
            }
            let started = match WorkspaceId::parse(&workspace) {
                Some(id) => {
                    let sender = sender.clone();
                    let told = workspace.clone();
                    workspaces
                        .puts()
                        .watch(id, move |moved| {
                            let _ = sender.send((told.clone(), moved));
                        })
                        .await
                }
                None => Err(format!("{workspace:?} is no workspace's id")),
            };
            match started {
                Ok(watch) => {
                    self.unwatched.remove(&workspace);
                    self.watches.insert(workspace, watch);
                }
                Err(why) => {
                    if self.unwatched.insert(workspace.clone()) {
                        tracing::warn!(
                            %why,
                            %workspace,
                            "a shortcut folder is not watched yet: the workspace's tree is not \
                             held here; it is asked for again at every look"
                        );
                    }
                }
            }
        }
        let mut found = Vec::new();
        let folders = self.folders.clone();
        for folder in &folders {
            let came = match self.looks.get(folder) {
                Some(Look::Unread) => false,
                Some(Look::Absent) => true,
                _ => continue,
            };
            // A folder read before its tree's watch starts would miss what moved in between.
            if !self.watches.contains_key(&folder.workspace) {
                continue;
            }
            match self.read_whole(workspaces, folder).await {
                Ok(Some(held)) => {
                    if came {
                        for (at, entries) in &held {
                            for name in entries.keys() {
                                found.push(inside(folder, &joined(at, name), FileChange::Created));
                            }
                        }
                    }
                    self.looks.insert(folder.clone(), Look::Held(held));
                }
                Ok(None) => {
                    self.looks.insert(folder.clone(), Look::Absent);
                }
                // Its tree is watched, so this is a read that failed, not a tree still to come.
                Err(why) => tracing::warn!(
                    %why,
                    workspace = %folder.workspace,
                    folder = %folder.folder,
                    "a shortcut folder could not be read; it is asked for again at every look"
                ),
            }
        }
        found
    }

    /// What `saver` sees of `workspace`'s files, read again whenever a policy may have changed.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn view(
        &mut self,
        workspaces: &Workspaces,
        workspace: &str,
        saver: &str,
    ) -> Result<&mut FilesView, String> {
        let epoch = tilo_identity::policy_change::epoch();
        let key = (workspace.to_owned(), saver.to_owned());
        if self.views.get(&key).is_none_or(|(at, _)| *at != epoch) {
            let id = WorkspaceId::parse(workspace)
                .ok_or_else(|| format!("{workspace:?} is no workspace's id"))?;
            let view = workspaces.files_view(id, saver).await?;
            self.views.insert(key.clone(), (epoch, view));
        }
        self.views
            .get_mut(&key)
            .map(|(_, view)| view)
            .ok_or_else(|| format!("no view of {workspace} for {saver}"))
    }

    /// What `at`, folders below `folder` by their paths below it, hold now as `folder`'s saver
    /// sees them, each by its name: a folder that is not there now is absent.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn list(
        &mut self,
        workspaces: &Workspaces,
        folder: &WatchedFolder,
        at: &[String],
    ) -> Result<BTreeMap<String, BTreeMap<String, Shape>>, String> {
        let id = WorkspaceId::parse(&folder.workspace)
            .ok_or_else(|| format!("{:?} is no workspace's id", folder.workspace))?;
        let paths: Vec<String> = at.iter().map(|at| joined(&folder.folder, at)).collect();
        let view = self
            .view(workspaces, &folder.workspace, &folder.saver)
            .await?;
        let mut listed = workspaces.puts().entries_in(id, &paths, view).await?;
        let mut held = BTreeMap::new();
        for (below, path) in at.iter().zip(&paths) {
            let Some(entries) = listed.remove(path) else {
                continue;
            };
            self.listed = self.listed.saturating_add(entries.len());
            held.insert(
                below.clone(),
                entries
                    .into_iter()
                    .map(|entry| {
                        let shape = Shape::of(&entry);
                        (entry.name, shape)
                    })
                    .collect(),
            );
        }
        Ok(held)
    }

    /// Everything `folder` holds now, each folder beneath it too, as its saver sees it: `None`
    /// when the folder is not in the tree.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn read_whole(
        &mut self,
        workspaces: &Workspaces,
        folder: &WatchedFolder,
    ) -> Result<Option<BTreeMap<String, BTreeMap<String, Shape>>>, String> {
        let mut held = BTreeMap::new();
        let mut next = vec![String::new()];
        while !next.is_empty() {
            let listed = self.list(workspaces, folder, &next).await?;
            if held.is_empty() && !listed.contains_key("") {
                return Ok(None);
            }
            next = listed
                .iter()
                .flat_map(|(at, entries)| {
                    entries
                        .iter()
                        .filter(|(_, shape)| shape.folder)
                        .map(|(name, _)| joined(at, name))
                })
                .collect();
            held.extend(listed);
        }
        Ok(Some(held))
    }

    /// What changed in `folder` at `moved`, the folders at or below it that its tree's watch
    /// said moved, by their paths below it: only those are read, and each folder that appeared
    /// in them, so a change costs what moved and not what the folder holds.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn read_moved(
        &mut self,
        workspaces: &Workspaces,
        folder: &WatchedFolder,
        moved: BTreeSet<String>,
    ) -> Vec<FolderChange> {
        let mut found = Vec::new();
        let Some(Look::Held(mut held)) = self.looks.remove(folder) else {
            return found;
        };
        let mut next: Vec<String> = moved.into_iter().collect();
        while !next.is_empty() {
            let mut listed = match self.list(workspaces, folder, &next).await {
                Ok(listed) => listed,
                Err(why) => {
                    tracing::warn!(
                        %why,
                        workspace = %folder.workspace,
                        folder = %folder.folder,
                        "a shortcut folder could not be read again"
                    );
                    break;
                }
            };
            let mut deeper = Vec::new();
            for at in next {
                let Some(now) = listed.remove(&at) else {
                    if at.is_empty() {
                        // The watched folder itself went: everything in it went with it, and
                        // what is there once it is back appeared in it.
                        gone_below(folder, &mut held, "", &mut found);
                        self.looks.insert(folder.clone(), Look::Absent);
                        return found;
                    }
                    // A folder below that went is told by the folder holding it.
                    continue;
                };
                let was = held.remove(&at).unwrap_or_default();
                for (name, shape) in &now {
                    let path = joined(&at, name);
                    let change = match was.get(name) {
                        None => FileChange::Created,
                        // A name that is another kind of entry than it was is an entry here now:
                        // the one it was is gone, and this one appeared.
                        Some(before) if before.folder != shape.folder => {
                            if before.folder {
                                gone_below(folder, &mut held, &path, &mut found);
                            }
                            FileChange::Created
                        }
                        Some(before) if !shape.folder && before != shape => FileChange::Modified,
                        Some(_) => continue,
                    };
                    if change == FileChange::Created && shape.folder {
                        deeper.push(path.clone());
                    }
                    found.push(inside(folder, &path, change));
                }
                for (name, shape) in was.iter().filter(|(name, _)| !now.contains_key(*name)) {
                    let path = joined(&at, name);
                    if shape.folder {
                        gone_below(folder, &mut held, &path, &mut found);
                    }
                    found.push(inside(folder, &path, FileChange::Removed));
                }
                held.insert(at, now);
            }
            next = deeper;
        }
        self.looks.insert(folder.clone(), Look::Held(held));
        found
    }

    /// What the tree watches reported since the last look, as changes inside the watched folders
    /// the moved folders lie in, and what the folders read for the first time brought.
    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    async fn look(&mut self, workspaces: &Workspaces) -> Vec<FolderChange> {
        self.listed = 0;
        let mut moved: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        if let Some((_, receiver)) = self.moved.as_mut() {
            while let Ok((workspace, at)) = receiver.try_recv() {
                moved.entry(workspace).or_default().extend(at);
            }
        }
        let mut seen = self.catch_up(workspaces).await;
        let folders = self.folders.clone();
        for folder in &folders {
            let Some(at) = moved.get(&folder.workspace) else {
                continue;
            };
            let mut below: BTreeSet<String> = at
                .iter()
                .filter_map(|moved| inside_path(&folder.folder, moved))
                .collect();
            // A folder above the watched one moved: the watched folder may have gone or come
            // back, which only its own listing says.
            if at.iter().any(|moved| above(moved, &folder.folder)) {
                below.insert(String::new());
            }
            if below.is_empty() || !matches!(self.looks.get(folder), Some(Look::Held(_))) {
                continue;
            }
            seen.extend(self.read_moved(workspaces, folder, below).await);
        }
        if self.listed > 0 {
            tracing::debug!(
                listed = self.listed,
                changes = seen.len(),
                "shortcut folders read again"
            );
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
    const fn of(entry: &FolderEntry) -> Self {
        Self {
            folder: entry.folder,
            size: entry.size,
            modified_ms: entry.modified_ms,
        }
    }
}

/// `path` below `folder`, both paths of a workspace's tree as its watch names them (the root
/// being empty), compared name by name: `None` when `path` is not `folder` or below it, and empty
/// when it is `folder` itself.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn inside_path(folder: &str, path: &str) -> Option<String> {
    Path::new(path)
        .strip_prefix(folder)
        .ok()
        .and_then(Path::to_str)
        .map(str::to_owned)
}

/// Whether `path` is a folder above `folder`, both paths of a workspace's tree.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn above(path: &str, folder: &str) -> bool {
    path != folder && Path::new(folder).starts_with(path)
}

/// `name` within `folder`, a path relative to the same place (`folder` empty being that place).
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn joined(folder: &str, name: &str) -> String {
    match (folder.is_empty(), name.is_empty()) {
        (true, _) => name.to_owned(),
        (_, true) => folder.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// Forget what `held` kept at and below `at`, a folder below `folder` that went, each entry it
/// held reported removed.
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn gone_below(
    folder: &WatchedFolder,
    held: &mut BTreeMap<String, BTreeMap<String, Shape>>,
    at: &str,
    found: &mut Vec<FolderChange>,
) {
    let gone: Vec<String> = held
        .keys()
        .filter(|below| inside_path(at, below).is_some())
        .cloned()
        .collect();
    for below in gone {
        if let Some(entries) = held.remove(&below) {
            for name in entries.keys() {
                found.push(inside(folder, &joined(&below, name), FileChange::Removed));
            }
        }
    }
}

/// The change `change` of `path`, a path inside `folder`, as a [`FolderChange`].
#[cfg(all(feature = "files", not(target_arch = "wasm32")))]
fn inside(folder: &WatchedFolder, path: &str, change: FileChange) -> FolderChange {
    FolderChange {
        workspace: folder.workspace.clone(),
        capability: folder.capability.clone(),
        saver: folder.saver.clone(),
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
            saver: "saver".into(),
            folder: folder.into(),
        }
    }

    #[cfg(all(feature = "files", not(target_arch = "wasm32")))]
    #[test]
    fn a_folder_holds_itself_and_everything_below_it_name_by_name() {
        assert_eq!(
            inside_path("", "Inbox/scan.pdf").as_deref(),
            Some("Inbox/scan.pdf")
        );
        assert_eq!(inside_path("Inbox", "Inbox").as_deref(), Some(""));
        assert_eq!(
            inside_path("Inbox", "Inbox/sub/scan.pdf").as_deref(),
            Some("sub/scan.pdf")
        );
        assert_eq!(inside_path("Inbox", "Inboxed/scan.pdf"), None);
        assert_eq!(inside_path("Inbox/sub", "Inbox"), None);
        assert!(above("", "Inbox"));
        assert!(above("Inbox", "Inbox/sub"));
        assert!(!above("Inbox", "Inbox"));
        assert!(!above("Inbox/sub", "Inbox"));
        assert!(!above("Inbox", "Inboxed/sub"));
    }

    #[test]
    fn a_file_is_reported_once_it_stops_changing() {
        let folder = watching("Inbox");
        let start = Instant::now();
        let write = |change| FolderChange {
            workspace: folder.workspace.clone(),
            capability: folder.capability.clone(),
            saver: folder.saver.clone(),
            file: "scan.pdf".to_owned(),
            change,
        };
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
