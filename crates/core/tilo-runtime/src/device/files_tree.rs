//! The trees of the workspaces this daemon holds, served on a socket to the files daemon that
//! mounts them ([`tilo_fs::tree_sync::remote`]).
//!
//! The daemon is the device's one workspace service, so the mount syncs through it: a
//! connection is taken from a process of this account alone, the keys of a tree's group come
//! from the daemon's own identity service, the bytes a mount lacks are asked of the daemon's
//! record content, and the bytes it keeps are the ones that record content hands the
//! workspace. The access list the mount enforces is the workspaces' own: each one's policy
//! and members, and the folders it grants its apps, as its governance keeps them. It is made
//! again on every change of what a decision reads, and at the moment a member's time-limited
//! grant lapses.
//!
//! Where each mounted folder stands, as its mount says it, is this device's resource
//! [`FOLDERS_APP`]: the person's shell follows it to show what reached the workspace.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tilo_workspace_service::files::socket::{self, Daemons, Keys, Offers, Serving};
use tilo_workspace_service::files::{FOLDERS_APP, Folders};
use tilo_workspace_service::service::ServiceSlot;
use tokio::sync::{Notify, watch};

use super::workspaces::ServiceWorkspaces;

/// The trees' socket while it is served.
pub(crate) struct FilesTree {
    _serving: Serving,
    access: tokio::task::JoinHandle<()>,
    policy: tokio::task::JoinHandle<()>,
}

impl Drop for FilesTree {
    fn drop(&mut self) {
        self.access.abort();
        self.policy.abort();
    }
}

/// Serve the trees of the workspaces `workspaces` holds at `path`, for the mounts of `person`
/// on `device`, with their keys from the identity service at `identity`; each mount joins
/// `daemons`, through which the daemon's record content reads and keeps its files' bytes.
/// `None` before the daemon's broker serves record content: a mount would have no bytes to read.
pub(crate) fn serve(
    path: &Path,
    workspaces: &Arc<ServiceWorkspaces>,
    daemons: Arc<Daemons>,
    hosted_app: socket::HostedApp,
    identity: PathBuf,
    (person, device): (String, [u8; 32]),
) -> Option<FilesTree> {
    let Some(content) = workspaces.record_content_service() else {
        tracing::warn!(
            "the workspaces' trees are not served: this device's record content is not open, so no files daemon reaches its workspaces"
        );
        return None;
    };
    let service = ServiceSlot::default();
    service.install(Arc::clone(workspaces.service()));
    let keys: Keys = Arc::new(move |workspace| {
        let keys = tilo_fs::hydration::FileKeys::new(workspace, identity.clone());
        Box::pin(async move {
            let keys = keys.access().await.map_err(|error| format!("{error:#}"))?;
            keys.to_bytes()
                .map(|bytes| bytes.to_vec())
                .map_err(|error| format!("{error:#}"))
        })
    });
    let (told, access) = watch::channel(None);
    let copies = workspaces.copies().clone();
    let follows = tilo_rt::part().spawn(follow_access(copies, (person, device), told));
    // The workspace this device's session shows, as the session keeps it in the device's own
    // record: a mount serves that one's files, and reads it here before it opens a tree.
    let (told_shown, shown) = watch::channel(None);
    {
        let workspaces = Arc::clone(workspaces);
        tilo_rt::part().spawn(async move {
            loop {
                let now = workspaces
                    .device_records()
                    .and_then(|records| records.get(tilo_session_client::session_shown::SHOWN))
                    .and_then(|value| {
                        shown_to_serve(&value, &workspaces.copies().held_workspaces())
                    });
                told_shown.send_if_modified(|was| {
                    if *was == now {
                        return false;
                    }
                    *was = now;
                    true
                });
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        });
    }
    // The policy of each workspace the session showed, which a mount of it decides the apps
    // the device hosts by.
    let (told_policy, policy) = watch::channel(std::collections::BTreeMap::new());
    let policies = tilo_rt::part().spawn(follow_policy(
        workspaces.copies().clone(),
        shown.clone(),
        told_policy,
    ));
    // Where each folder a mount holds stands: how much it has to send and to fetch.
    let folders = Folders::default();
    workspaces.copies().publish_own(
        FOLDERS_APP,
        tilo_workspace_service::workspaces::OwnReaders::ThisDevice,
        Arc::new(folders.clone()),
    );
    let serving = socket::serve(
        path,
        service,
        content,
        // Every process of this account is admitted, as the socket's own check of its peer
        // decides: the mount is the account's, as the daemon is.
        Arc::new(|_, _| true),
        Offers {
            daemons,
            hosted_app,
            keys,
            access,
            policy,
            shown,
        },
        folders,
    );
    Some(FilesTree {
        _serving: serving,
        access: follows,
        policy: policies,
    })
}

/// The workspace a mount is told to serve, from the device record of what this device's session
/// shows (`shown`), among the workspaces this device holds (`held`): the one in front, once it is
/// held here.
///
/// Every workspace the session shows is served, the one the person was founded with included: the
/// mount's root holds no one's files, so each one's folder is `.workspaces/<id>`. Nothing shown
/// names none, and a workspace this device does not hold yet is one a mount cannot open: it is
/// named once the device has it.
fn shown_to_serve(shown: &serde_json::Value, held: &[String]) -> Option<String> {
    let workspace = tilo_session_client::session_shown::shown_workspace(shown)?;
    if workspace == tilo_desktop_model::WorkspaceId::nil().to_string() {
        return None;
    }
    held.iter()
        .any(|held| held == workspace)
        .then(|| workspace.to_owned())
}

/// Tell the mounts the workspaces' access list each time it changes, as long as they listen.
async fn follow_access(
    copies: tilo_workspace_service::workspaces::Workspaces,
    (person, device): (String, [u8; 32]),
    told: watch::Sender<Option<String>>,
) {
    let changed = Arc::new(Notify::new());
    let watch = tilo_identity::policy_change::Watch::new({
        let changed = Arc::clone(&changed);
        move || changed.notify_one()
    });
    loop {
        let seen = watch.arm();
        let mut writes = copies.document_writes();
        let listed = copies.files_access(&person, Some(device)).await;
        if let Some(at) = listed.refresh_at {
            tilo_identity::policy_change::wake_at(at.saturating_mul(1_000_000));
        }
        match serde_json::to_string(&listed.authority) {
            Ok(json) => {
                told.send_if_modified(|was| {
                    let new = was.as_deref() != Some(json.as_str());
                    if new {
                        *was = Some(json);
                    }
                    new
                });
            }
            Err(error) => tracing::warn!(%error, "the workspaces' file access list is not JSON"),
        }
        if told.is_closed() {
            return;
        }
        if tilo_identity::policy_change::epoch() != seen {
            continue;
        }
        if listed.follows_trees {
            tokio::select! {
                () = changed.notified() => {}
                () = tree_written(&mut writes) => {}
            }
        } else {
            changed.notified().await;
        }
    }
}

/// Until a workspace's files tree takes a write, from this device or any other: a rename or a
/// move changes the path a rule on an item is listed at.
async fn tree_written(
    writes: &mut tokio::sync::broadcast::Receiver<
        tilo_workspace_service::workspaces::ResourceWrite,
    >,
) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match writes.recv().await {
            Ok(write) => {
                // A write the store took in is told by the document it keeps the record in.
                let record = collab_types::store_content_resource(&write.record)
                    .map_or(write.record.as_str(), |(_, id)| id);
                if write.app == fs_protocol::tree::FILES_APP
                    && fs_protocol::tree::chunk_of_record(record).is_some()
                {
                    return;
                }
            }
            Err(RecvError::Closed) => std::future::pending().await,
            Err(RecvError::Lagged(_)) => return,
        }
    }
}

/// Tell the mounts the policy of each workspace the session showed, by its id, each time one
/// changes, as long as they listen: a mount keeps the workspace it served first after the
/// session shows another, and is decided by that one's policy still.
async fn follow_policy(
    copies: tilo_workspace_service::workspaces::Workspaces,
    mut shown: watch::Receiver<Option<String>>,
    told: watch::Sender<std::collections::BTreeMap<String, String>>,
) {
    let mut showed = std::collections::BTreeSet::new();
    let changed = Arc::new(Notify::new());
    let watch = tilo_identity::policy_change::Watch::new({
        let changed = Arc::clone(&changed);
        move || changed.notify_one()
    });
    loop {
        let seen = watch.arm();
        showed.extend(shown.borrow_and_update().clone());
        let mut policies = std::collections::BTreeMap::new();
        for workspace in &showed {
            // A workspace the device holds no more has no policy to tell: its mount refuses
            // the apps it hosts once nothing decides them.
            let Some(policy) = copies.policy_of(workspace).await else {
                continue;
            };
            match serde_json::to_string(&(workspace, &policy)) {
                Ok(json) => {
                    policies.insert(workspace.clone(), json);
                }
                Err(error) => tracing::warn!(%error, "a workspace's policy is not JSON"),
            }
        }
        told.send_if_modified(|was| {
            let new = *was != policies;
            if new {
                *was = policies;
            }
            new
        });
        if told.is_closed() {
            return;
        }
        if tilo_identity::policy_change::epoch() == seen {
            tokio::select! {
                () = changed.notified() => {}
                moved = shown.changed() => {
                    if moved.is_err() {
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shown_to_serve;

    /// A computer whose person has no other workspace yet: the one they were founded with is
    /// their first, and the one their session shows. A mount serves it, or the person sees none
    /// of their files.
    #[test]
    fn a_session_showing_the_persons_first_workspace_is_served() {
        let theirs = tilo_action_policy::roles::person_workspace_id(&[7; 32]);
        let shown = serde_json::json!({ "active": theirs });
        assert_eq!(
            shown_to_serve(&shown, std::slice::from_ref(&theirs)),
            Some(theirs),
        );
    }

    /// A workspace this device does not hold yet is named once it has it: a mount that opened it
    /// now would open a tree this device does not keep.
    #[test]
    fn a_session_showing_an_unheld_workspace_is_not_served_yet() {
        let work = "207953f8-1cd4-47a9-9b7e-c0c49d69934d".to_owned();
        let shown = serde_json::json!({ "active": work });
        assert_eq!(
            shown_to_serve(&shown, &[]),
            None,
            "a workspace this device does not hold is not served"
        );
    }

    /// A session that shows no workspace names none, and the record's nil id is the same nothing.
    #[test]
    fn a_session_showing_none_is_not_served() {
        let nil = tilo_desktop_model::WorkspaceId::nil().to_string();
        assert_eq!(
            shown_to_serve(
                &serde_json::json!({ "active": nil }),
                std::slice::from_ref(&nil)
            ),
            None,
        );
        assert_eq!(
            shown_to_serve(&serde_json::json!({ "active": "" }), &[]),
            None,
        );
        assert_eq!(shown_to_serve(&serde_json::json!({}), &[]), None);
    }
}
