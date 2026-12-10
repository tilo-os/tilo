//! Deleting a hosted workspace, as its owner asks
//! ([`tilo_server_protocol::workspaces::DELETE_WORKSPACE`]): final, and with
//! everything this host keeps of it.
//!
//! Releasing a workspace ([`Workspaces::release`]) stops serving it and keeps
//! its files, because it lives on elsewhere. Deleting it ends it: everyone in
//! every link to it ends and its devices are told it was deleted ([`tilo_server_protocol::refusal::Refusal::WorkspaceDeleted`]) while their link is
//! still open, and let in no more; its record, the state and history it
//! retained, and whatever else this host lists for it go from the disk and
//! from memory, so the storage it took no longer counts against its owner;
//! and whoever keeps more of it here (the content its members posted, the
//! app workers acting in it) hears it went ([`Workspaces::deletions`]).
//!
//! Its Linux machine goes first, while the workspace is still there for the
//! machine's host to hold ([`Workspaces::machines`]): a machine that could not
//! be deleted fails the deletion, which is asked again, and the workspace
//! stays as it was.
//!
//! A marker beside where its record was is written first and stays
//! (`<workspace>.deleted`): a host stopped halfway finishes deleting it when it
//! opens again, and the workspace is never made again under its identity. Where
//! its owner deleted it, the marker holds the deletion they signed and who it
//! had as members, which this host hands on to their devices from then on.
//!
//! A branch that did not take everything was never anyone's: nobody was
//! answered its identity, so it is discarded rather than deleted
//! ([`Workspaces::discard_unfinished`]). Its marker (`<workspace>.branching`)
//! is written before it is made and goes only once it is its person's: a host
//! that stops before then opens none of it again, and the same branch can be
//! asked for again under the same identity.

use std::path::Path;
use std::sync::Arc;

use super::{HostedWorkspace, Workspaces};
use tilo_lock::MutexRecover as _;
#[cfg(feature = "agents")]
use tilo_lock::RwLockRecover as _;
use tilo_peer_state::direct::DeletedHere;
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::ended::{Ended, Endings, WorkspaceDeletion};
use tilo_server_protocol::workspaces::WorkspaceSummary;

/// The extension of the marker of a workspace this host deleted.
pub(super) const DELETED: &str = "deleted";
/// The extension of the marker of a branch being made here, until it is its
/// person's.
const BRANCHING: &str = "branching";

/// What a call for a workspace this device does not have is refused with, and a call by someone
/// the workspace does not have as a member: whether it exists is not a fact a refusal gives away.
const NOT_HERE: &str = "this device does not have that workspace";

/// Whether the summary a sleeping workspace keeps lists `person` among its people now. It may
/// only refuse, before the workspace is opened: one it lists is decided by its own governance.
fn lists(summary: &WorkspaceSummary, person: [u8; 32]) -> bool {
    let person = hex::encode(person);
    summary
        .members
        .iter()
        .any(|member| !member.removed && member.id.person_id() == Some(person.as_str()))
}

/// The person `hosted`'s governance names as its owner, read on the workspace itself: whose call
/// deletes it.
fn owner_holding(hosted: &HostedWorkspace) -> [u8; 32] {
    hosted.peer().governance().owner_user_public_key()
}

impl Workspaces {
    /// `workspace` opened, or `None` for one this device does not have. A workspace that is here
    /// and does not open is refused with what its owner reads, where `told` says the caller is
    /// one its list admits: a stranger hears what a workspace that is not here is answered with.
    ///
    /// # Errors
    ///
    /// The workspace is here and could not be opened: it is said, not that it is missing.
    async fn opened(
        &self,
        workspace: &str,
        told: bool,
    ) -> Result<Option<Arc<tokio::sync::Mutex<HostedWorkspace>>>, String> {
        match self.wake(workspace).await {
            Ok(Some(hosted)) => Ok(Some(hosted)),
            // A workspace a restart left closed is here: its record did not read as the host
            // opened, and its files stayed as they were.
            Ok(None) => match self.closed_workspace(workspace) {
                Some(closed) if told => Err(Self::did_not_open(workspace, &closed.reason)),
                _ => Ok(None),
            },
            Err(why) => Err(Self::did_not_open(workspace, &why)),
        }
    }

    /// The person `workspace`'s governance names as its owner: whose call deletes it. A workspace
    /// that sleeps here is woken for the answer, and its governance is the one place that says
    /// whose it is: `None` for one this device does not have, which every caller refuses as it
    /// refuses any workspace that is not here. `told` says the caller is one the workspace's list
    /// admits: a workspace that is here but does not open says so to them, and to no one else.
    ///
    /// # Errors
    ///
    /// The workspace is here and could not be opened: why is said, not that it is missing.
    pub(super) async fn owner_of(
        &self,
        workspace: &str,
        told: bool,
    ) -> Result<Option<[u8; 32]>, String> {
        let Some(hosted) = self.opened(workspace, told).await? else {
            return Ok(None);
        };
        let hosted = hosted.lock().await;
        Ok(Some(owner_holding(&hosted)))
    }

    /// Delete `workspace`, with everything this host keeps of it: final. `by` is the person the
    /// call is made for, and only the person the workspace's governance names as its owner may
    /// delete it: its owner is asked before its machine is, so a call that may not delete does not
    /// start one, and once more under the lock the workspace's own link takes a change of hands
    /// under, until that link is gone, so one that lands while its machine is deleted is no more
    /// its former owner's.
    ///
    /// `by_its_owner` is the deletion a device of the workspace's owner signed, where its owner
    /// deleted it: this host keeps it, with the people the workspace had then, and hands it to
    /// every device of theirs it turns away from then on ([`Self::endings_for`]), which lets its
    /// copy go once the signature verifies against the owner the copy names. This host mints
    /// none: a deletion its owner makes through this host without a signed one is said deleted
    /// with nothing to check, and its members' devices keep what they hold of it.
    ///
    /// # Errors
    ///
    /// The workspace is not hosted here, the caller is not its owner, it changed hands while it
    /// was being deleted, the deletion names another one, its Linux machine could not be
    /// deleted, or the deletion could not be recorded. Once recorded, what is left of it is
    /// removed when the host opens again.
    pub async fn delete(
        &self,
        workspace: &str,
        by: [u8; 32],
        by_its_owner: Option<WorkspaceDeletion>,
    ) -> Result<(), String> {
        // The summary a sleeping workspace keeps names its people and only refuses: someone it
        // does not list is answered as one asking about a workspace this device does not have is,
        // before anything opens, so their call wakes nothing and learns nothing.
        let sleeping = self.inner.hibernated.get(workspace);
        if sleeping.is_some_and(|stub| !lists(&stub.summary, by)) {
            return Err(NOT_HERE.to_owned());
        }
        // A workspace a restart left closed has no summary to refuse with: the index of whose
        // workspaces are whose names who may hear that it is here but does not open, and every
        // other caller hears what a workspace this device does not have is answered with.
        let told = self.own().is_some_and(|own| own.is_of(&by, workspace));
        let Some(hosted) = self.opened(workspace, told).await? else {
            return Err(NOT_HERE.to_owned());
        };
        // Its governance decides, awake or woken for this call: one rule, read on the workspace.
        {
            let hosted = hosted.lock().await;
            if owner_holding(&hosted) != by {
                return Err(NOT_HERE.to_owned());
            }
        }
        // Before the workspace is held: its machine's host enters it to be
        // asked, which takes the workspace's lock.
        self.delete_machine(workspace).await?;
        let hosted = hosted.lock().await;
        let workspace_id = hosted.workspace_id();
        if by_its_owner
            .as_ref()
            .is_some_and(|deletion| deletion.workspace != workspace_id)
        {
            return Err("the deletion names another workspace".to_owned());
        }
        // Who it had as members is what the deletion is told to: their devices, and nobody else's.
        let by_its_owner = by_its_owner.map(|deletion| DeletedHere {
            deletion,
            members: hosted
                .peer()
                .governance()
                .member_list_access(tilo_clock::wall())
                .map(|access| access.member_user_roots)
                .unwrap_or_default(),
        });
        let kept = match &by_its_owner {
            Some(deleted) => postcard::to_stdvec(deleted).map_err(|error| error.to_string())?,
            None => Vec::new(),
        };
        // Its owner is asked under the lock its link takes a change of hands under, and the
        // marker is written under it: one that lands before is in when the owner is read, and one
        // that comes later waits until the link is gone, with nothing left to change. The
        // marker is recorded with the owner's deletion before anything goes: a host stopped
        // halfway finishes when it opens, and still hands the deletion on. Written off the
        // runtime's threads: a sync of a new file is disk latency, which every other request on
        // this runtime would wait for.
        let marker = hosted.path.with_extension(DELETED);
        let replica = hosted.peer.clone();
        let direct = self.inner.direct.clone();
        let refused = tokio::task::spawn_blocking(move || -> Result<bool, String> {
            let mut peer = replica.lock();
            if peer.governance().owner_user_public_key() != by {
                return Ok(true);
            }
            peer.unlocked(|| -> Result<(), String> {
                std::fs::write(&marker, &kept).map_err(|error| error.to_string())?;
                let file = std::fs::File::open(&marker).map_err(|error| error.to_string())?;
                file.sync_all().map_err(|error| error.to_string())?;
                if let Some(dir) = marker.parent() {
                    std::fs::File::open(dir)
                        .and_then(|dir| dir.sync_all())
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            })?;
            direct.delete(workspace_id, by_its_owner);
            drop(peer);
            Ok(false)
        })
        .await
        .map_err(|error| error.to_string())??;
        if refused {
            return Err(crate::i18n::message(
                None,
                "workspace-changed-hands",
                &tilo_history::FluentArgs::new(),
            ));
        }
        self.inner.workspaces.remove(workspace);
        self.inner.hibernated.remove(workspace);
        self.abort_workspace_tasks(workspace);
        self.inner.readings.forget(workspace);
        // A workspace gone from here admits nobody at the handshake either.
        self.inner.memberships.forget(workspace);
        self.inner.host.access.people_moved();
        // Every link to it ended with the workspace's own deletion
        // ([`tilo_peer_state::direct::Serving::delete`]), told why; nobody is
        // let in again.
        self.stop_serving(workspace_id).await;
        drop(hosted);
        self.forget_deleted(workspace, workspace_id).await;
        tracing::info!(%workspace, workspace_id = %workspace_id, "hosted workspace deleted");
        let _ = self
            .inner
            .deletions
            .send((workspace.to_owned(), workspace_id));
        let _ = self.inner.changes.send(workspace.to_owned());
        // Gone from the owner's list too, remembered as gone so a device that was away lets it
        // go: `by` is its owner, as its deletion answered.
        self.unlist_for(&by, workspace).await;
        Ok(())
    }

    /// `workspace`, a copy this device holds as a member, was deleted by its owner: `deletion`,
    /// signed by a device of theirs, verified against the owner the copy names. The copy goes as a
    /// workspace deleted here does, with everything this device keeps of it, and off its person's
    /// list, which every device of theirs follows: each takes it off its shell, and one that was
    /// away lets it go when it is back. The deletion stays here too, for any device that dials
    /// this one for it. Off the member copy's own dialling, which letting the copy go ends.
    pub(super) fn deleted_by_its_owner(&self, workspace: &str, deletion: WorkspaceDeletion) {
        tracing::info!(%workspace, "a workspace its owner deleted leaves this device");
        self.member_ended(workspace, super::sync::Status::Deleted);
        let workspaces = self.clone();
        let workspace = workspace.to_owned();
        tokio::spawn(async move {
            if let Some(id) = WorkspaceId::parse(&workspace) {
                workspaces.let_go_member(id);
            }
            let by = deletion.signer.user_public_key;
            if let Err(error) = workspaces.delete(&workspace, by, Some(deletion)).await {
                tracing::warn!(
                    %workspace,
                    %error,
                    "a workspace its owner deleted was not let go here"
                );
            }
        });
    }

    /// What ended each workspace this host had `person` (a root) in, as whoever ended it signed
    /// it, encoded as the frame a device of theirs is sent when it is turned away
    /// ([`tilo_server_protocol::ended::Endings`]): the deletions their owners signed, and the
    /// membership operations that removed them. `None` when nothing ended any.
    pub async fn endings_for(&self, person: [u8; 32]) -> Option<Vec<u8>> {
        let mut ended: Vec<Ended> = self
            .inner
            .direct
            .deletions_for(&person)
            .into_iter()
            .map(|deletion| Ended::Deleted(Box::new(deletion)))
            .collect();
        let states: Vec<_> = self.inner.workspaces.values();
        for state in states {
            let hosted = state.lock().await;
            let workspace = hosted.workspace_id();
            let removal = hosted.peer().governance().removal_of(&person);
            drop(hosted);
            if let Some(operation) = removal {
                ended.push(Ended::Removed {
                    workspace,
                    operation,
                });
            }
        }
        if ended.is_empty() {
            return None;
        }
        postcard::to_stdvec(&Endings { ended }).ok()
    }

    /// Let go of `workspace` (`workspace_id`) here with everything this host
    /// keeps of it, and mark nothing: unlike a deleted workspace it is not
    /// refused afterwards, and can be held again under the same identity.
    ///
    /// # Errors
    ///
    /// Who may reach it could not be recorded.
    #[cfg(feature = "agents")]
    pub(super) async fn discard(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
    ) -> Result<(), String> {
        let hosted = self.inner.workspaces.get(workspace);
        if let Some(hosted) = hosted {
            let hosted = hosted.lock().await;
            self.inner.workspaces.remove(workspace);
            self.abort_workspace_tasks(workspace);
            self.inner.readings.forget(workspace);
            self.inner.memberships.forget(workspace);
            // Served no more, and not refused as deleted: it can come again.
            self.inner.direct.release(workspace_id);
            self.stop_serving(workspace_id).await;
            drop(hosted);
        } else if self.inner.hibernated.remove(workspace).is_some() {
            self.abort_workspace_tasks(workspace);
            self.inner.memberships.forget(workspace);
            self.inner.direct.release(workspace_id);
            self.stop_serving(workspace_id).await;
        }
        self.forget_deleted(workspace, workspace_id).await;
        Ok(())
    }

    /// Whether the workspace whose server workspace is `workspace_id` was
    /// deleted here: whoever asks for it is told so
    /// ([`tilo_server_protocol::refusal::Refusal::WorkspaceDeleted`]), the same on every queue.
    #[must_use]
    pub fn deleted(&self, workspace_id: WorkspaceId) -> bool {
        self.inner.direct.deleted(workspace_id)
    }

    /// The workspaces this host deleted, as each goes: its id and the
    /// server workspace that carried it. Whoever keeps more of a workspace
    /// than its record (the content its members posted, app workers acting
    /// in it) lets go of it on hearing.
    #[must_use]
    pub fn deletions(&self) -> tokio::sync::broadcast::Receiver<(String, WorkspaceId)> {
        self.inner.deletions.subscribe()
    }

    /// Forget everything this host keeps of `workspace` (`workspace_id`),
    /// deleted: who owns it and what it took, who it listed, and its files. Its
    /// entry went with its governance.
    async fn forget_deleted(&self, workspace: &str, workspace_id: WorkspaceId) {
        if let Some(own) = self.own()
            && let Err(error) = own.forget(workspace)
        {
            tracing::warn!(%workspace, %error, "a deleted workspace stays in the record of whose workspaces are whose");
        }
        self.inner.memberships.forget(workspace);
        self.inner.channel_notices.lock_recover().remove(workspace);
        self.inner
            .queued_admissions
            .lock_recover()
            .remove(workspace);
        self.inner.queued_writes.lock_recover().remove(workspace);
        // Its retained history and its files go off the runtime's threads:
        // removing a workspace walks and unlinks directories, and the store's
        // index is held only while its entry is dropped.
        let (store, dir, workspace_owned) = (
            Arc::clone(&self.inner.store),
            self.inner.dir.clone(),
            workspace.to_owned(),
        );
        let removed = tokio::task::spawn_blocking(move || {
            if let Err(error) = store.forget(workspace_id) {
                tracing::warn!(%workspace_owned, %error, "a deleted workspace's history stays in the store");
            }
            remove_files(&dir, &workspace_owned);
        })
        .await;
        if let Err(error) = removed {
            tracing::warn!(%workspace, %error, "a deleted workspace's files are not removed");
        }
    }
}

/// Whether the host opening the records in `dir` passes over `path`: anything but a record; the
/// marker of a workspace deleted here, which `direct` refuses as deleted from now on, whoever asks;
/// and the record of one deleted while the host stopped halfway, whose remains go.
pub(super) fn passed_over(
    dir: &Path,
    direct: &tilo_peer_state::direct::Serving,
    path: &Path,
) -> bool {
    let stem = path.file_stem().and_then(|stem| stem.to_str());
    match path.extension().and_then(|extension| extension.to_str()) {
        Some(DELETED) => {
            if let Some(workspace_id) = stem.and_then(tilo_server_protocol::WorkspaceId::parse) {
                // The marker holds the owner's deletion where they deleted it: empty where their
                // call carried none.
                // One that does not read is still refused as deleted, with nothing to show.
                let by_its_owner = match std::fs::read(path) {
                    Ok(kept) if kept.is_empty() => None,
                    Ok(kept) => match postcard::from_bytes::<DeletedHere>(&kept) {
                        Ok(deleted) => Some(deleted),
                        Err(error) => {
                            tracing::warn!(%workspace_id, %error, "a deleted workspace's marker does not read: its owner's deletion is not shown to its members");
                            None
                        }
                    },
                    Err(error) => {
                        tracing::warn!(%workspace_id, %error, "a deleted workspace's marker does not read: its owner's deletion is not shown to its members");
                        None
                    }
                };
                direct.delete(workspace_id, by_its_owner);
            }
            true
        }
        Some("workspace") if path.with_extension(DELETED).exists() => {
            if let Some(workspace) = stem {
                remove_files(dir, workspace);
            }
            true
        }
        // A branch a stop cut short was never anyone's: none of it opens, and
        // its marker stays for the next ask under its identity, which discards
        // what else it left ([`Workspaces::discard_unfinished`]).
        Some("workspace") if path.with_extension(BRANCHING).exists() => {
            if let Some(workspace) = stem {
                remove_files(dir, workspace);
            }
            true
        }
        Some("workspace") => false,
        _ => true,
    }
}

/// Remove what the host whose workspaces' records are in `dir` keeps of
/// `workspace` on disk: the files beside its record, its record last, and the
/// state and history it retained. The marker of its deletion stays.
pub(super) fn remove_files(dir: &Path, workspace: &str) {
    let beside = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.split_once('.'))
                .is_some_and(|(stem, what)| {
                    stem == workspace && what != DELETED && what != BRANCHING && what != "workspace"
                })
        });
    let mut paths: Vec<_> = beside.collect();
    paths.push(dir.join(workspace).with_extension("workspace"));
    if let (Some(state), Some(workspace_id)) = (
        dir.parent(),
        tilo_server_protocol::WorkspaceId::parse(workspace),
    ) {
        paths.push(state.join("workspaces").join(workspace_id.to_string()));
        paths.push(state.join("files-puts").join(workspace_id.to_string()));
        paths.push(
            state
                .join("store")
                .join("workspaces")
                .join(workspace_id.to_string()),
        );
    }
    for path in paths {
        let removed = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if let Err(error) = removed
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), %error, "a deleted workspace's file stays");
        }
    }
}

impl Workspaces {
    /// The marker of `branch`, a branch's identity (a UUID), beside where its
    /// record is.
    fn branching_marker(&self, branch: &str) -> std::path::PathBuf {
        self.inner.dir.join(branch).with_extension(BRANCHING)
    }

    /// Whether `branch` is a branch this host began and never finished: never
    /// answered to anyone, so it may be discarded and made again.
    pub(super) fn unfinished_branch(&self, branch: &str) -> bool {
        tilo_server_protocol::WorkspaceId::parse(branch).is_some()
            && self.branching_marker(branch).exists()
    }

    #[cfg(feature = "agents")]
    /// Mark `branch` as a branch being made, durably, before anything of it is:
    /// only an identity nothing here holds, so a marker never stands beside a
    /// workspace made otherwise.
    ///
    /// # Errors
    ///
    /// Something here holds `branch` already, or the marker could not be written.
    pub(super) async fn begin_branch(&self, branch: &str) -> Result<(), String> {
        let record = self.inner.dir.join(branch);
        let held = self.inner.workspaces.contains_key(branch)
            || ["workspace", DELETED, super::RELEASED]
                .iter()
                .any(|extension| record.with_extension(extension).exists());
        if held || tilo_server_protocol::WorkspaceId::parse(branch).is_none() {
            return Err("this host has that workspace already".to_owned());
        }
        let marker = self.branching_marker(branch);
        tokio::task::spawn_blocking(move || synced(&marker))
            .await
            .map_err(|error| error.to_string())?
    }

    #[cfg(feature = "agents")]
    /// `branch` is its person's: its marker goes, durably, before anyone is
    /// answered it.
    ///
    /// # Errors
    ///
    /// The marker could not be removed: the branch is not finished.
    pub(super) async fn finish_branch(&self, branch: &str) -> Result<(), String> {
        let marker = self.branching_marker(branch);
        tokio::task::spawn_blocking(move || {
            std::fs::remove_file(&marker).map_err(|error| error.to_string())?;
            sync_parent(&marker)
        })
        .await
        .map_err(|error| error.to_string())?
    }

    #[cfg(feature = "agents")]
    /// Discard `branch`, a branch this host began and never finished
    /// ([`Self::unfinished_branch`]): nobody was answered its identity, so,
    /// unlike a deleted workspace, nothing marks it gone and it can be made
    /// again under the same identity. Its machine goes first, as any
    /// workspace's does; then what this host holds and keeps of it, the
    /// content its records named, and its marker last, so a host stopped
    /// halfway discards the rest on the next ask. Refused for any other
    /// workspace: a workspace that was ever answered is deleted, never this.
    ///
    /// # Errors
    ///
    /// `branch` is not an unfinished branch, or its machine or files stay.
    pub(super) async fn discard_unfinished(&self, branch: &str) -> Result<(), String> {
        let workspace_id = tilo_server_protocol::WorkspaceId::parse(branch)
            .filter(|_| self.unfinished_branch(branch))
            .ok_or("that is no branch being made here")?;
        self.delete_machine(branch).await?;
        self.discard(branch, workspace_id).await?;
        let content = self.inner.branch_content.read_recover().clone();
        if let Some(content) = content {
            let branch = branch.to_owned();
            tokio::task::spawn_blocking(move || content.discard(&branch))
                .await
                .map_err(|error| error.to_string())??;
        }
        let marker = self.branching_marker(branch);
        tokio::task::spawn_blocking(move || {
            std::fs::remove_file(&marker).map_err(|error| error.to_string())?;
            sync_parent(&marker)
        })
        .await
        .map_err(|error| error.to_string())??;
        tracing::info!(%branch, "a branch that did not take everything was discarded");
        Ok(())
    }
}

#[cfg(feature = "agents")]
/// Write the empty file `path` and its directory's entry for it to disk.
fn synced(path: &Path) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    sync_parent(path)
}

#[cfg(feature = "agents")]
/// Write `path`'s directory to disk: a file made or removed in it stays so.
fn sync_parent(path: &Path) -> Result<(), String> {
    match path.parent() {
        Some(dir) => std::fs::File::open(dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|error| error.to_string()),
        None => Ok(()),
    }
}
