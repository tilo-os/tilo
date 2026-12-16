//! The folders an app's sandbox was bound with, followed while it runs.
//!
//! The launcher builds an app's sandbox once, when it starts the process, and binds the folders the
//! workspace granted it then. A bind cannot be taken out of a sandbox that runs, so a workspace
//! that later refuses one — a grant taken back, or a restriction added over it — would leave the
//! running app reading it. The session therefore reads the workspace's grants on its pass and, when
//! one an app holds is gone or lost its write, ends that launch and starts it again in the tab its
//! window was in: the new sandbox is built from the grants as they are now. The person is told
//! which folder it was, since the app comes back with something they had given it missing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use tilo_app_launch::{Event, Folder, Launch, Workspace};

use super::{Apps, as_this_machine_knows_it};
use crate::platform::notice::Notices;

/// A launch this session started that a sandbox confined: what it was bound with, and what
/// starting it again needs.
#[derive(Clone)]
struct Bound {
    /// The launch as it was asked for, which starts again.
    launch: Launch,
    /// The app, for the log and the notice.
    app: String,
    /// The workspace whose grants bound it.
    workspace: String,
    /// The tab the shell held for its window, where it starts again.
    instance: Option<u64>,
    /// The folders its sandbox bound, and whether it could write each.
    folders: Vec<Folder>,
}

/// The folders each running app's sandbox was bound with, and how the session follows the
/// workspace's grants of them ([`Apps::note_bound`], [`Apps::follow_folders`]).
#[derive(Default)]
pub(super) struct Folders {
    /// What the sandbox of each launch of this session was bound with, by the launch's id.
    bound: RefCell<BTreeMap<u64, Bound>>,
    /// The launches this session ended for a folder the workspace took, by their id, until their
    /// end is read and they start again.
    restarting: RefCell<BTreeMap<u64, Bound>>,
    /// Where the person is told, once the session lent it.
    notices: RefCell<Option<Rc<dyn Notices>>>,
}

impl Apps {
    /// Lend the notices this session tells the person, which say what a workspace took from an app.
    pub(crate) fn answer_notices_with(&self, notices: Rc<dyn Notices>) {
        *self.folders.notices.borrow_mut() = Some(notices);
    }

    /// Note what the sandbox of the launch `id` was bound with, when it is a package's: the folders
    /// the workspace grants it as it starts, which [`Self::follow_folders`] follows while it runs.
    /// A launch the shell holds no workspace for, and one that binds no folder, holds nothing that
    /// a grant can take away, so neither is noted.
    pub(super) fn note_bound(
        &self,
        id: u64,
        launch: Launch,
        workspace: &str,
        instance: Option<u64>,
    ) {
        let workspace = self.held_workspace(workspace);
        let Some(workspace) = workspace else {
            return;
        };
        let folders = workspace.granted_folders(
            launch.app(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|since| since.as_secs()),
        );
        if folders.is_empty() {
            return;
        }
        self.folders.bound.borrow_mut().insert(
            id,
            Bound {
                app: launch.app().to_owned(),
                launch,
                workspace: workspace.id,
                instance,
                folders,
            },
        );
    }

    /// Follow the workspace's grants of the folders each running app was bound with: one the
    /// workspace took away (or took the write of) ends its launch, which starts again with the
    /// sandbox the live grants build, and the person is told which folder it was.
    pub(super) fn follow_folders(&self) {
        if self.desktop.borrow().is_none() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|since| since.as_secs());
        let mut refused: Vec<(u64, Bound, Vec<PathBuf>)> = Vec::new();
        for (id, bound) in self.folders.bound.borrow().iter() {
            let Some(workspace) = self.held_workspace(&bound.workspace) else {
                // The shell holds no such workspace, so nothing is known of what it grants: a
                // workspace the person closed is no refusal of the app's folders.
                continue;
            };
            let taken = taken_away(&bound.folders, &workspace.granted_folders(&bound.app, now));
            if taken.is_empty() {
                continue;
            }
            refused.push((*id, bound.clone(), taken));
        }
        for (id, bound, taken) in refused {
            let folders: Vec<String> = taken
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            let named = crate::app_names::app_name(&bound.app);
            tracing::info!(
                app = %bound.app,
                folders = ?folders,
                "the workspace took a folder from an app: it starts again with the grants as they are"
            );
            if let Some(notices) = self.folders.notices.borrow().clone() {
                notices.show(&crate::notices::app_folder_refused_notice(&named, &folders));
            }
            self.folders.bound.borrow_mut().remove(&id);
            self.folders.restarting.borrow_mut().insert(id, bound);
            self.state.borrow().spawner.end_one(id);
        }
    }

    /// The launch `event` ended, and this session ended it because the workspace took a folder from
    /// it: it starts again in the tab its window was in, under the grants as they are now. Whether
    /// it was one.
    pub(super) fn refused_ended(&self, event: &Event) -> bool {
        let Some(bound) = self.folders.restarting.borrow_mut().remove(&event.id) else {
            return false;
        };
        self.end_launch(event.id, super::Got::Closed);
        let launch = as_this_machine_knows_it(bound.launch);
        let workspace = self.workspace_named(&bound.workspace);
        if let Err(error) = self.start_at(&launch, &workspace, bound.instance) {
            tracing::warn!(
                app = %bound.app,
                %error,
                "an app did not start again after the workspace took a folder"
            );
        }
        true
    }

    /// The launch `id` ended: what its sandbox was bound with is no part of this session any more.
    pub(super) fn forget_bound(&self, id: u64) {
        self.folders.bound.borrow_mut().remove(&id);
    }

    /// The workspace `id` names, while the shell holds it: what it grants an app as of now. `None`
    /// when no shell is mounted, or it shows no such workspace, so nothing is read as a refusal.
    fn held_workspace(&self, id: &str) -> Option<Workspace> {
        let desktop = self.desktop.borrow().clone()?;
        let held = desktop.with_policy(|policy| {
            policy.handle().read(|tree| {
                tree.workspaces
                    .iter()
                    .any(|workspace| workspace.id().to_string() == id)
            })
        });
        held.then(|| self.workspace_named(id))
    }
}

/// What the folders `now` take from a sandbox bound with `held`: each folder the app held that the
/// live grants no longer let it reach, or let it reach only where it could write.
fn taken_away(held: &[Folder], now: &[Folder]) -> Vec<PathBuf> {
    // A binding over a folder above it reaches it too: the sandbox mounts both.
    let reaches = |folders: &[Folder], path: &std::path::Path| {
        folders.iter().any(|folder| path.starts_with(&folder.path))
    };
    let writes = |path: &std::path::Path| {
        now.iter()
            .any(|folder| folder.writable && path.starts_with(&folder.path))
    };
    held.iter()
        .filter(|folder| !reaches(now, &folder.path) || (folder.writable && !writes(&folder.path)))
        .map(|folder| folder.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(path: &str, writable: bool) -> Folder {
        Folder {
            path: PathBuf::from(path),
            writable,
        }
    }

    fn taken(held: &Folder, now: &[Folder]) -> Vec<PathBuf> {
        taken_away(std::slice::from_ref(held), now)
    }

    /// A live grant takes a folder when it is gone, when it keeps only a folder above it read-only,
    /// and never while something it holds still reaches the folder with the write it had.
    #[test]
    fn a_folder_is_taken_when_the_live_grants_no_longer_reach_it_as_it_did() {
        let documents = folder("/home/ada/Documents", true);
        let pictures = folder("/home/ada/Pictures", false);

        assert_eq!(
            taken(&documents, &[]),
            std::slice::from_ref(&documents.path),
            "a grant taken back takes the folder"
        );
        assert!(
            taken(&documents, std::slice::from_ref(&documents)).is_empty(),
            "the same grant takes nothing"
        );
        assert_eq!(
            taken(&documents, &[folder("/home/ada/Documents", false)]),
            std::slice::from_ref(&documents.path),
            "losing the write takes the folder as the app held it"
        );
        assert_eq!(
            taken(&documents, &[folder("/home/ada", false)]),
            std::slice::from_ref(&documents.path),
            "a read-only grant over the home above it does not keep the write"
        );
        assert!(
            taken(&documents, &[pictures.clone(), folder("/home/ada", true)]).is_empty(),
            "a writable grant over the home above it reaches what the app held"
        );
        assert_eq!(
            taken(&pictures, &[folder("/home/ada/Documents", true)]),
            std::slice::from_ref(&pictures.path),
            "a grant on another folder takes nothing"
        );
    }
}
