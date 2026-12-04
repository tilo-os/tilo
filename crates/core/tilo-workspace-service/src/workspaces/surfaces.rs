//! The app surfaces this host lacks, asked of its workspaces until they
//! arrive.
//!
//! A member's change names the content hash of the surface it was written
//! with, and the host decides it against that version's surface: the one it
//! runs the app with, or one the workspace keeps for it
//! ([`crate::surfaces`]). What it lacks it asks the workspace's members for
//! ([`Workspaces::ask_surface`]) — the member that wrote the change answers
//! with the bytes, or any other member that has them — and asks again each
//! time a link to the workspace's devices starts, until a member answers and
//! the changes held for it are decided. A member that lacked it answers once
//! it keeps it, unasked.
//!
//! Nothing here reads a registry: a surface is content of the workspace, and
//! the workspace is where it comes from.

use tilo_lock::MutexRecover as _;

use super::Workspaces;
use crate::surfaces::address;

impl Workspaces {
    /// Note that this host lacks the app version `hash` of `app` in `workspace`, named by a
    /// change in the record `document`, so a change naming it is decided once a member answers:
    /// asked for at once, and again each time a link to the workspace's devices starts
    /// ([`Self::ask_surfaces_when_linked`]). The record is the resource a member reads to read
    /// the version's code ([`Self::content_answer_each`]).
    pub(super) fn note_missing_surface(
        &self,
        workspace: &str,
        app: &str,
        document: &str,
        hash: &str,
    ) {
        let Some(hash) = address(hash) else {
            return;
        };
        let noted = self
            .inner
            .content
            .missing
            .lock_recover()
            .insert(
                hash,
                (workspace.to_owned(), app.to_owned(), document.to_owned()),
            )
            .is_none();
        if !noted {
            return;
        }
        tracing::debug!(
            %workspace,
            %app,
            surface = %hex::encode(hash),
            "a change names a surface this host lacks; the workspace is asked for it"
        );
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        let workspaces = self.clone();
        let (workspace, app) = (workspace.to_owned(), app.to_owned());
        runtime.spawn(async move {
            workspaces
                .ask_surface(&workspace, &app, &hex::encode(hash))
                .await;
        });
    }

    /// Ask `workspace`'s members again for the surfaces this host lacks each time `link` starts
    /// carrying content to one of them: a member that keeps the surface may have just been
    /// reached, and what a link that ended carried of an ask or its answer ended with it. Asked
    /// on that event alone, for as long as the link lasts.
    pub(super) fn ask_surfaces_when_linked(
        &self,
        workspace: &str,
        link: &tilo_peer_state::direct::DirectSync,
    ) {
        let mut linked = link.content_linked();
        let workspaces = self.downgrade();
        let workspace = workspace.to_owned();
        let Some(runtime) = self.record_writes_runtime() else {
            return;
        };
        let tracked_name = workspace.clone();
        let handle = runtime.spawn(async move {
            while linked.changed().await.is_ok() {
                let Some(workspaces) = workspaces.upgrade() else {
                    return;
                };
                workspaces.ask_missing_surfaces(&workspace).await;
            }
        });
        self.track_workspace_task(&tracked_name, handle.abort_handle());
    }

    /// Ask `workspace`'s members for every surface this host lacks there: what it asked already
    /// is asked once more, saying what arrived of it, and what it never asked or gave up on is
    /// asked afresh. What arrived meanwhile is forgotten.
    async fn ask_missing_surfaces(&self, workspace: &str) {
        let missing: Vec<([u8; 32], String)> = self
            .inner
            .content
            .missing
            .lock_recover()
            .iter()
            .filter(|(_, (named, _, _))| named == workspace)
            .map(|(hash, (_, app, _))| (*hash, app.clone()))
            .collect();
        let mut lacked = Vec::new();
        for (hash, app) in missing {
            if crate::surfaces::holds(&hex::encode(hash)) {
                self.inner.content.missing.lock_recover().remove(&hash);
            } else {
                lacked.push((hash, app));
            }
        }
        if lacked.is_empty() {
            return;
        }
        let device = self.device_cert().device_public_key;
        let again: Vec<neighbour_wire::content::Wanted> = {
            let mut surfaces = self.inner.content.surfaces.lock_recover();
            surfaces.relinked(workspace);
            surfaces
                .reask(tilo_clock::unix_now_ms())
                .into_iter()
                .filter(|reasked| reasked.cluster_id == workspace)
                .map(|reasked| reasked.wanted)
                .collect()
        };
        for request in neighbour_wire::content::asks(&device, workspace, again) {
            if let Err(error) = self.ask_members(workspace, request).await {
                tracing::debug!(%workspace, %error, "could not ask the workspace again for its surfaces");
            }
        }
        // A surface never asked for, or one whose ask lapsed, is asked afresh; one asked a moment
        // ago was asked again above, and is not asked twice.
        for (hash, app) in lacked {
            self.ask_surface(workspace, &app, &hex::encode(hash)).await;
        }
    }
}
