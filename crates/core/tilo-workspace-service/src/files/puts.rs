//! Files put into a workspace's tree where this service holds it.
//!
//! A command or an agent that has a file's content and no folder of its own puts it into the
//! workspace through an action, and the action is answered by whichever device holds the tree.
//! Where this service holds it, the put is a change of the tree like a file copied into a
//! mounted folder: it is made on the tree this service syncs ([`TreeSync`]), kept on disk, and
//! handed to the workspace in the order the tree may go out, by the one writer every change of
//! the tree goes through.
//!
//! The tree of each workspace is opened when the first file is put into it, and kept while this
//! service runs: the service's stop lets go of the trees ([`Puts::let_go`]).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tilo_fs::tree_sync::TreeSync;
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;

use crate::workspaces::{WeakWorkspaces, Workspaces};

/// How long the changes of a burst — a folder copied in, a sync's pass — are gathered before the
/// folders they moved are told once.
const SETTLE: Duration = Duration::from_millis(150);

/// One change of, or read of, a workspace's tree, as a caller asks for it. It may move between
/// threads, so a task this service spawns can make the change or take the read.
type TreeCall<'a> =
    dyn FnMut(&mut tilo_fs::namespace::Namespace) -> Result<serde_json::Value, String> + Send + 'a;

/// The trees this service puts files into, by workspace.
pub struct Puts {
    /// The workspaces the trees are put into, held weakly: they keep these puts, so a strong
    /// hold would keep them, and the endpoint they sync over, alive after their part ended.
    workspaces: WeakWorkspaces,
    /// Where each workspace's tree is kept between runs.
    root: PathBuf,
    /// The trees opened so far. Each tree holds the workspaces it syncs, so the workspaces' stop
    /// lets go of them ([`Self::let_go`]).
    held: Arc<std::sync::Mutex<HashMap<WorkspaceId, Arc<TreeSync>>>>,
}

/// A watch of a workspace's files ([`Puts::watch`]): the watch ends when this is dropped.
pub struct FilesWatch {
    task: tokio::task::JoinHandle<()>,
}

/// An entry beneath a folder of a workspace's tree, as a watcher of that folder compares it with
/// its last look ([`Puts::entries_below`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    /// The entry's path below the folder looked at, with no leading slash.
    pub path: String,
    /// Whether the entry is a folder.
    pub folder: bool,
    /// The file's size in bytes, `0` for a folder.
    pub size: u64,
    /// When the tree last changed the entry, in Unix milliseconds; `0` when it does not say.
    pub modified_ms: u64,
}

impl Drop for FilesWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Puts {
    pub(crate) fn new(workspaces: &Workspaces, root: PathBuf) -> Self {
        let held: Arc<std::sync::Mutex<HashMap<WorkspaceId, Arc<TreeSync>>>> = Arc::default();
        // A workspace this host deleted is let go of: its tree is no one's to sync.
        let mut deletions = workspaces.deletions();
        let stopping = Arc::clone(&held);
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async move {
                while let Ok((_, workspace)) = deletions.recv().await {
                    stopping.lock_recover().remove(&workspace);
                }
            });
        }
        Self {
            workspaces: workspaces.downgrade(),
            root,
            held,
        }
    }

    /// Let go of every tree opened: the workspaces stopped, and a tree kept would keep them.
    pub(crate) fn let_go(&self) {
        let trees = std::mem::take(&mut *self.held.lock_recover());
        drop(trees);
    }

    /// The workspaces the trees are put into, while their service runs: a stopped one opens no
    /// tree again.
    fn workspaces(&self) -> Result<Workspaces, String> {
        self.workspaces
            .upgrade()
            .filter(|workspaces| !workspaces.stopped())
            .ok_or_else(|| "this device's workspace service stopped".to_owned())
    }

    /// Change `workspace`'s tree with `change`, as `acting`, and answer what it answered once the
    /// workspace's records carry the change.
    ///
    /// # Errors
    /// This device does not hold the workspace, the change is refused, or the workspace did not
    /// take it in time.
    #[allow(
        clippy::future_not_send,
        reason = "the change runs on the thread that asks for it, through the host's block_on"
    )]
    pub async fn change(
        &self,
        workspace: WorkspaceId,
        acting: Option<tilo_actions::ActionContext>,
        change: &mut TreeCall<'_>,
    ) -> Result<serde_json::Value, String> {
        let tree = self.held_tree(workspace).await?;
        tree.change(acting, change).await
    }

    /// What `read` answers of `workspace`'s tree, as the workspace has it now.
    ///
    /// # Errors
    /// This device does not hold the workspace, or its tree does not open.
    #[allow(
        clippy::future_not_send,
        reason = "the read runs on the thread that asks for it, through the host's block_on"
    )]
    pub async fn read(
        &self,
        workspace: WorkspaceId,
        read: &mut TreeCall<'_>,
    ) -> Result<serde_json::Value, String> {
        let tree = self.held_tree(workspace).await?;
        tree.read(read).await
    }

    /// Watch `workspace`'s tree where this device holds it: `changed` is called with the folders
    /// whose entries moved — an entry made, renamed or taken away, here or by the workspace's
    /// sync — until the returned watch is dropped. The changes themselves come from the tree's
    /// own signal, so nothing asks the tree again on a timer.
    ///
    /// # Errors
    /// This device does not hold the workspace, or its tree does not open.
    pub async fn watch(
        &self,
        workspace: WorkspaceId,
        changed: impl Fn(Vec<String>) + Send + 'static,
    ) -> Result<FilesWatch, String> {
        let tree = self.held_tree(workspace).await?;
        let namespace = Arc::clone(&tree.namespace);
        // Subscribed before the heads are read, so a change made in between is announced.
        let (mut news, mut seen) = {
            let mut namespace = namespace.lock_recover();
            (namespace.subscribe_changes(), namespace.heads())
        };
        let task = tokio::spawn(async move {
            while news.changed().await.is_ok() {
                // A folder copied in is one change of many: the folders it moved are told once.
                tokio::time::sleep(SETTLE).await;
                news.borrow_and_update();
                let folders = {
                    let mut namespace = namespace.lock_recover();
                    let moved = namespace.kernel_changes_since(&seen);
                    seen = namespace.heads();
                    let mut folders = BTreeSet::new();
                    for ino in &moved.directories {
                        if let Some(path) = namespace.kernel_path_for(*ino) {
                            folders.insert(path.to_string_lossy().into_owned());
                        }
                    }
                    folders
                };
                if !folders.is_empty() {
                    changed(folders.into_iter().collect());
                }
            }
        });
        Ok(FilesWatch { task })
    }

    /// Every entry `folder` of `workspace` holds, everything beneath it too, as the tree has it
    /// now: what a watcher of the folder compares with its last look to know what moved inside
    /// it, the folder itself being the root when empty.
    ///
    /// # Errors
    /// A path that leaves the workspace or names no folder of it, or this device does not hold
    /// the workspace.
    pub async fn entries_below(
        &self,
        workspace: WorkspaceId,
        folder: &str,
    ) -> Result<Vec<FolderEntry>, String> {
        let folder = super::paths::path_of(folder)?;
        let mut entries = Vec::new();
        self.read(workspace, &mut |tree| {
            entries.clear();
            let start = tree
                .resolve_path_ino(&folder)
                .ok_or_else(|| format!("{folder:?} is no folder of this workspace"))?;
            // Each folder is taken with the path its entries are named by below the folder looked
            // at, and the path it stands at in the tree, which a failure names.
            let mut folders = vec![(start, String::new(), folder.clone())];
            while let Some((ino, at, held)) = folders.pop() {
                let children = tree
                    .readdir(ino)
                    .ok_or_else(|| format!("{held:?} is no folder of this workspace"))?;
                for (child, _, name) in children {
                    // A name that is not UTF-8 is no path a listing offers, and the tree lists
                    // its dot entries as any directory does.
                    let Ok(name) = String::from_utf8(name.as_bytes().to_vec()) else {
                        continue;
                    };
                    if name == "." || name == ".." {
                        continue;
                    }
                    let Some(attr) = tree.getattr(child) else {
                        continue;
                    };
                    let path = if at.is_empty() {
                        name
                    } else {
                        format!("{at}/{name}")
                    };
                    let is_folder = attr.kind == tilo_fs::node::FileType::Directory;
                    entries.push(FolderEntry {
                        folder: is_folder,
                        size: if is_folder { 0 } else { attr.size },
                        modified_ms: attr
                            .mtime
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |since| {
                                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                            }),
                        path: path.clone(),
                    });
                    if is_folder {
                        let below = if folder.is_empty() {
                            path.clone()
                        } else {
                            format!("{folder}/{path}")
                        };
                        folders.push((child, path, below));
                    }
                }
            }
            Ok(serde_json::Value::Null)
        })
        .await?;
        entries.sort_by(|one, other| one.path.cmp(&other.path));
        Ok(entries)
    }

    /// The tree `workspace`'s files are changed and read through, holding the workspace here,
    /// opened when it is not open yet.
    async fn held_tree(&self, workspace: WorkspaceId) -> Result<Arc<TreeSync>, String> {
        if self
            .workspaces()?
            .read_now(&workspace.to_string(), |_| ())
            .is_none()
        {
            return Err(format!("this device does not hold {workspace}"));
        }
        self.hold(workspace).await
    }

    /// The tree of `workspace`, opened when it is not open yet: the one this service syncs,
    /// kept under this service's state.
    async fn hold(&self, workspace: WorkspaceId) -> Result<Arc<TreeSync>, String> {
        if let Some(tree) = self.held.lock_recover().get(&workspace) {
            return Ok(Arc::clone(tree));
        }
        let workspaces = self.workspaces()?;
        let certificate = workspaces.device_cert();
        let device = certificate.device_public_key;
        let kept_at = self.root.join(workspace.to_string());
        let tree = crate::files::start(&workspaces, workspace, &kept_at, device, None, None)
            .await
            .map_err(|error| format!("the workspace's tree does not open: {error}"))?;
        // A put that opened one meanwhile keeps the first: both sync the same records.
        Ok(Arc::clone(
            self.held
                .lock_recover()
                .entry(workspace)
                .or_insert_with(|| Arc::new(tree)),
        ))
    }
}
