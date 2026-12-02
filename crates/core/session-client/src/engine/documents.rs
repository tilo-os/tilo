//! What a device whose engine holds its workspaces' records in its own replica writes of them:
//! each write drafted, sealed and signed into the replica as the device its identity certifies.
//! Reads are not the engine's: a page reads its workspace through the workspace service's document
//! core over the same replica (`tilo_workspace_service::documents::HeldDocuments`), and a desktop
//! session through the device's workspace service.

use std::sync::Arc;

use tilo_desktop_model::WorkspaceId;
use tilo_peer_state::owner::{LocalWrite, WriteRefusal};
use tilo_peer_state::workspace_documents::{DeviceWrites, DocumentWrite};

use super::Engine;

impl Engine {
    /// This device's documents, written as the device its identity certifies: each write is
    /// drafted, sealed and signed into the replica this engine owns, and kept as a frame its
    /// links carry ([`tilo_peer_state::owner::DeviceWorkspaces::write_local`]).
    ///
    /// A write the engine holds no replica of `workspace` for is refused, as is one whose
    /// workspace has not admitted what it needs here yet ([`WriteRefusal::Waiting`]): the caller
    /// keeps it and writes it again once it can.
    #[must_use]
    pub fn document_writes(self: &Arc<Self>) -> Arc<dyn DeviceWrites> {
        Arc::new(EngineWrites(Arc::clone(self)))
    }
}

/// A device's documents written through the replica its engine keeps.
struct EngineWrites(Arc<Engine>);

impl DeviceWrites for EngineWrites {
    fn write(
        &self,
        workspace: &str,
        changes: &[u8],
        writing: tilo_peer_state::workspace_documents::DocumentWriting<'_>,
    ) -> DocumentWrite {
        let Some(workspace_id) = WorkspaceId::parse(workspace) else {
            let named = workspace.to_owned();
            return Box::pin(async move {
                Err(WriteRefusal::Refused(format!("{named} is not a workspace")))
            });
        };
        let route = collab_types::DocumentRoute {
            app_id: writing.app.to_owned(),
            cluster_id: workspace.to_owned(),
            document: writing.record.to_owned(),
        };
        // What a write names besides its changes, read from this device's copy and its keys:
        // whether it is the whole record, whether the record is one this page starts, who reads
        // it, and the keys it seals under.
        let snapshot = automerge::stored_document_heads(changes).is_some();
        let founding = snapshot
            && !self
                .0
                .owner()
                .with_current(workspace_id, |view| {
                    Ok(view.peer().holds_document(writing.app, writing.record))
                })
                .unwrap_or(false);
        let readers = self
            .0
            .named_document_readers(workspace_id, writing.record)
            .ok()
            .flatten();
        let sealed = match self.0.document_seal_keys(&route) {
            Ok(crate::engine::SealKeys::Here(keys)) => Some(keys),
            Ok(crate::engine::SealKeys::Waiting | crate::engine::SealKeys::NoSecretStore)
            | Err(_) => None,
        };
        let identity = self.0.identity();
        self.0.owner().write_local(
            workspace_id,
            identity.device_cert.device_public_key,
            Arc::clone(&identity.signer),
            LocalWrite {
                app: writing.app,
                document: writing.record,
                readers: readers.as_deref(),
                changes,
                founding,
                snapshot,
                sealed: sealed.as_ref(),
                commit: None,
                running_version: false,
                now: crate::clock::system_time(tilo_clock::unix_now_ns()),
            },
        )
    }
}
