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

use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// An entry of a folder of a workspace's tree, as a watcher of that folder compares it with its
/// last look ([`Puts::entries_in`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    /// The entry's name in the folder.
    pub name: String,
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

    /// What each of `folders` of `workspace` holds directly, as `view` shows it: an entry the
    /// view does not hold is absent, as a files mount leaves it out. A folder that is not one of
    /// the tree now is absent from the answer. Only the folders named are read, so what a look
    /// costs follows the folders that changed and not the size of the tree.
    ///
    /// `view` is read again first when a node it shares stands elsewhere in the tree now
    /// ([`super::access::FilesView::follow`]), and kept so.
    ///
    /// # Errors
    /// A path that leaves the workspace, or this device does not hold the workspace.
    pub async fn entries_in(
        &self,
        workspace: WorkspaceId,
        folders: &[String],
        view: &mut super::access::FilesView,
    ) -> Result<BTreeMap<String, Vec<FolderEntry>>, String> {
        let folders = folders
            .iter()
            .map(|folder| super::paths::path_of(folder))
            .collect::<Result<Vec<_>, _>>()?;
        let mut listed = BTreeMap::new();
        let mut followed: Option<super::access::FilesView> = None;
        let given = &*view;
        self.read(workspace, &mut |tree| {
            listed.clear();
            if let Some(again) = followed.as_ref().unwrap_or(given).follow(tree) {
                followed = Some(again);
            }
            let view = followed.as_ref().unwrap_or(given);
            for folder in &folders {
                let Some(children) = tree
                    .resolve_path_ino(folder)
                    .and_then(|ino| tree.readdir(ino))
                else {
                    continue;
                };
                let mut entries = Vec::new();
                for (child, _, name) in children {
                    // A name is read as the host names it, as the tree's watch names the folders
                    // that moved; one that is not UTF-8 is no path a listing offers, and the
                    // tree lists its dot entries as any directory does.
                    let Some(name) = tilo_fs::node::host_name(name.as_bytes())
                        .to_str()
                        .map(str::to_owned)
                    else {
                        continue;
                    };
                    if name == "." || name == ".." {
                        continue;
                    }
                    let path = if folder.is_empty() {
                        name.clone()
                    } else {
                        format!("{folder}/{name}")
                    };
                    if !view.shows(&path) {
                        continue;
                    }
                    let Some(attr) = tree.getattr(child) else {
                        continue;
                    };
                    let is_folder = attr.kind == tilo_fs::node::FileType::Directory;
                    entries.push(FolderEntry {
                        name,
                        folder: is_folder,
                        size: if is_folder { 0 } else { attr.size },
                        modified_ms: attr
                            .mtime
                            .duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |since| {
                                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                            }),
                    });
                }
                listed.insert(folder.clone(), entries);
            }
            Ok(serde_json::Value::Null)
        })
        .await?;
        if let Some(followed) = followed {
            *view = followed;
        }
        Ok(listed)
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
