//! Where each folder the files daemon holds stands, as the daemon last said it: published as this
//! device's resource [`FOLDERS_APP`], so a person's shell (`device.folders`) shows whether what
//! they put in a folder has reached the workspace before they rely on it being there.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tilo_actions::remote::{
    ActionCallError, Caller, ResourceAddress, ResourceCopy, ResourceReads, ResourceWake,
};
use tilo_fs::tree_sync::{FolderState, Status};
use tilo_lock::MutexRecover as _;

/// The resource this device's folders are read at, in the person's own workspace (`record`
/// empty): a reading of [`FolderList`], answered to this device's own person on this device
/// alone.
pub const FOLDERS_APP: &str = "tilo.folders";

/// One folder as it is shown: where its sync stands, and the names a person knows its workspace
/// and the server keeping it by.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Folder {
    pub workspace: String,
    pub name: String,
    /// The name of the device that keeps the workspace's content, empty while none is named.
    pub server: String,
    /// Where this workspace's files stand on this computer, empty while they are not mounted
    /// here: the place a person opens to browse them.
    #[serde(default)]
    pub path: String,
    /// The mount's connection to this device's files service is not up: the folder stays listed
    /// while that service or the mount restarts, and clears when it links again. A mount that
    /// says goodbye is gone instead, not waiting.
    #[serde(default)]
    pub waiting: bool,
    /// Some of the folder's content waits for a device that holds it, by this daemon's own
    /// content routes: the state says it too unless files are still going out to the server,
    /// which a person needs to hear first.
    #[serde(default)]
    pub content_waits: bool,
    /// The folder protocol this folder's mount speaks, while it speaks another than this
    /// device's files service: `None` once it is this build's. Said with
    /// [`Self::service_wire`], as the two are what a person is told to bring together.
    #[serde(default)]
    pub mount_wire: Option<u32>,
    /// The folder protocol this device's files service speaks, beside [`Self::mount_wire`].
    #[serde(default)]
    pub service_wire: Option<u32>,
    pub status: Status,
}

/// The reading of [`FOLDERS_APP`]: every folder this device holds, by workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FolderList {
    pub folders: Vec<Folder>,
}

/// The folders the files daemon holds, each as it last said.
#[derive(Clone, Default)]
pub struct Folders(Arc<Shown>);

#[derive(Default)]
struct Shown {
    folders: Mutex<BTreeMap<String, Folder>>,
    /// The workspaces whose mounts said goodbye: a status still in flight from one does not
    /// show the folder again, and the next link does.
    ended: Mutex<BTreeSet<String>>,
    revision: AtomicU64,
    /// The reads waiting for a folder to move.
    waiting: Mutex<Vec<ResourceWake>>,
}

impl Folders {
    /// Show `folder` as it stands now.
    pub(crate) fn show(&self, mut folder: Folder) {
        if self.0.ended.lock_recover().contains(&folder.workspace) {
            return;
        }
        let mut folders = self.0.folders.lock_recover();
        // A status in flight when the mount's connection ended does not end the wait that end
        // began: only a link does (`linked`).
        if let Some(shown) = folders.get(&folder.workspace) {
            folder.waiting = shown.waiting;
        }
        // The state as this daemon knows it: a holder the folder waits for is said only where
        // files still going out to the server do not come first. A mount that speaks this build's
        // folder protocol says it, so the folder is reachable again.
        folder.mount_wire = None;
        folder.service_wire = None;
        folder.status.state = folder.status.folder_state_with(folder.content_waits);
        if folders.get(&folder.workspace) == Some(&folder) {
            return;
        }
        folders.insert(folder.workspace.clone(), folder);
        drop(folders);
        self.moved();
    }

    /// `workspace`'s mount speaks another folder protocol than this device's files service: the
    /// folder stays shown, saying the two versions, until a mount of this build reaches it.
    pub(crate) fn unsupported(&self, workspace: &str, theirs: Option<u32>, ours: u32) {
        self.0.ended.lock_recover().remove(workspace);
        let mut folders = self.0.folders.lock_recover();
        let folder = Folder {
            workspace: workspace.to_owned(),
            name: String::new(),
            server: String::new(),
            path: String::new(),
            waiting: false,
            content_waits: false,
            mount_wire: theirs,
            service_wire: Some(ours),
            status: Status {
                state: FolderState::Unsupported,
                ..Status::default()
            },
        };
        if folders.get(workspace) == Some(&folder) {
            return;
        }
        folders.insert(workspace.to_owned(), folder);
        drop(folders);
        self.moved();
    }

    /// The daemon no longer holds `workspace`'s folder: its mount said goodbye, and a status
    /// still on its way does not show it again.
    pub(crate) fn gone(&self, workspace: &str) {
        self.0.ended.lock_recover().insert(workspace.to_owned());
        if self.0.folders.lock_recover().remove(workspace).is_some() {
            self.moved();
        }
    }

    /// The mount that held `workspace` lost its connection without saying goodbye: the folder
    /// stays listed, waiting for this device's files service to reach it again.
    pub(crate) fn waiting(&self, workspace: &str) {
        self.set_waiting(workspace, true);
    }

    /// A mount holds `workspace`'s folder again.
    pub(crate) fn linked(&self, workspace: &str) {
        self.0.ended.lock_recover().remove(workspace);
        self.set_waiting(workspace, false);
    }

    fn set_waiting(&self, workspace: &str, waiting: bool) {
        let mut folders = self.0.folders.lock_recover();
        let Some(folder) = folders.get_mut(workspace) else {
            return;
        };
        if folder.waiting == waiting {
            return;
        }
        folder.waiting = waiting;
        drop(folders);
        self.moved();
    }

    fn moved(&self) {
        self.0.revision.fetch_add(1, Ordering::Relaxed);
        let waiting = std::mem::take(&mut *self.0.waiting.lock_recover());
        for wake in waiting {
            wake.wake();
        }
    }

    /// Every folder, by its workspace.
    #[must_use]
    pub fn all(&self) -> Vec<Folder> {
        self.0.folders.lock_recover().values().cloned().collect()
    }
}

impl ResourceReads for Folders {
    fn answer_read(
        self: std::sync::Arc<Self>,
        caller: &Caller,
        correlation: u64,
        read: tilo_actions::remote::ResourceReadRequest,
    ) -> tilo_actions::remote::ReadingAnswer
    where
        Self: 'static,
    {
        Box::pin(tilo_action_calls::answer_read(
            self,
            caller.clone(),
            correlation,
            read,
        ))
    }

    fn read<'a>(
        &'a self,
        _caller: &'a Caller,
        address: &'a ResourceAddress,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ResourceCopy> {
        tilo_actions::remote::reads_answer(async move {
            if address.app != FOLDERS_APP || !address.record.is_empty() {
                return Ok(ResourceCopy::Absent);
            }
            // The revision first: a folder that moves while they are read moves it past this one.
            let revision = self.0.revision.load(Ordering::Relaxed).to_string();
            serde_json::to_value(FolderList {
                folders: self.all(),
            })
            .map(|value| ResourceCopy::reading(value, Some(revision)))
            .map_err(|error| ActionCallError::Unavailable {
                reason: error.to_string(),
            })
        })
    }

    fn watch<'a>(
        &'a self,
        _caller: &'a Caller,
        _address: &'a ResourceAddress,
        wake: &'a ResourceWake,
    ) -> tilo_actions::remote::ReadsAnswer<'a, ()> {
        tilo_actions::remote::reads_answer(async move {
            let mut waiting = self.0.waiting.lock_recover();
            waiting.retain(ResourceWake::waiting);
            waiting.push(wake.clone());
            drop(waiting);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use tilo_fs::tree_sync::{FolderState, Refusal, Status, Waiting};

    use super::{Folder, FolderList, Folders};

    /// The `tilo.folders` reading as the build before this one reads it (`cac2cf5133c6`): a
    /// shell of that build shows every folder this one publishes, and the refusal a store cannot
    /// get past is held here, never among the reading's fields.
    #[derive(serde::Deserialize)]
    #[allow(
        dead_code,
        clippy::struct_excessive_bools,
        reason = "a decoder mirrors a wire type whole"
    )]
    struct OlderStatus {
        opened: bool,
        waiting_for_workspace: bool,
        sent: bool,
        durable: bool,
        files: usize,
        path: String,
        bytes: u64,
        #[serde(skip)]
        local_bytes: u64,
        paused: bool,
        stuck: Vec<Waiting>,
        host_lacks: Option<u32>,
        state: FolderState,
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code, reason = "a decoder mirrors a wire type whole")]
    struct OlderFolder {
        workspace: String,
        name: String,
        server: String,
        #[serde(default)]
        path: String,
        #[serde(default)]
        waiting: bool,
        status: OlderStatus,
    }

    #[derive(serde::Deserialize)]
    #[allow(dead_code, reason = "a decoder mirrors a wire type whole")]
    struct OlderList {
        folders: Vec<OlderFolder>,
    }

    #[test]
    fn a_folders_reading_decodes_before_this_build() {
        let status = Status {
            files: 2,
            stuck: vec![Waiting::Refused(Refusal::Other(
                "a change was refused".to_owned(),
            ))],
            refused_for_good: Some("a founding is not the one its kind derives".to_owned()),
            state: FolderState::Stuck,
            ..Status::default()
        };
        let reading = FolderList {
            folders: vec![Folder {
                workspace: "207953f8-1cd4-47a9-9b7e-c0c49d69934d".to_owned(),
                name: "Studio".to_owned(),
                server: "home-server".to_owned(),
                path: "/home/ada/Studio".to_owned(),
                waiting: false,
                content_waits: false,
                mount_wire: None,
                service_wire: None,
                status,
            }],
        };
        let json = serde_json::to_vec(&reading).expect("the reading writes");
        let older: OlderList =
            serde_json::from_slice(&json).expect("a build before this one reads the reading");
        assert_eq!(older.folders.len(), 1);
        assert_eq!(older.folders[0].name, "Studio");
        assert_eq!(older.folders[0].status.files, 2);
        assert_eq!(older.folders[0].status.stuck.len(), 1);
    }

    /// A mount whose folder protocol is not this service's leaves the folder shown, saying the
    /// two versions in words a person reads, and a mount of this build reaching it says its
    /// own state again.
    #[test]
    fn a_folder_whose_mount_speaks_another_protocol_says_the_two_versions() {
        let folders = Folders::default();
        folders.unsupported("studio", Some(1), 2);
        let shown = folders.all();
        let [shown] = shown.as_slice() else {
            panic!("the folder is shown");
        };
        assert_eq!(shown.status.state, FolderState::Unsupported);
        assert_eq!((shown.mount_wire, shown.service_wire), (Some(1), Some(2)));
        assert!(!shown.waiting, "the folder is not said to wait for a link");

        let mut shown = shown.clone();
        shown.status = Status {
            opened: true,
            sent: true,
            durable: true,
            host_lacks: Some(0),
            ..Status::default()
        };
        folders.show(shown);
        let shown = folders.all();
        let [again] = shown.as_slice() else {
            panic!("the folder is shown once");
        };
        assert_eq!(again.status.state, FolderState::InSync);
        assert_eq!((again.mount_wire, again.service_wire), (None, None));
    }
}
