//! A device's own documents, as its workspace service holds them.
//!
//! The service answers the reads and writes its own roles make of the workspaces it holds:
//! the ones it hosts and the member copies it joined. A read is decided for the device the
//! service acts as, and a write is signed and sealed as that device, then committed through
//! the service's one commit path, so it is kept, carried and published as any member's write
//! is.
//!
//! Synchronous, as those roles read and write: the service's tasks must be driven by a
//! runtime with a worker of its own, never by the thread that calls here.

use futures::executor::block_on;

use crate::service::ServiceSlot;
use crate::workspace_documents::{
    DeviceWrites, DocumentPort, DocumentRead, DocumentServing, DocumentWrite,
};
use crate::workspaces::{KeptDocument, RecordRead, Workspaces};

/// The most bytes of one document a session's own read hands out.
const MAX_DEVICE_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;

/// The workspaces a service holds, as its own roles read and write them: the service itself,
/// or where its embedder installs it once it opens.
#[derive(Clone)]
enum Held {
    Service(Workspaces),
    Unopened(ServiceSlot),
}

impl Held {
    fn copies(&self) -> Option<Workspaces> {
        match self {
            Self::Service(workspaces) => Some(workspaces.clone()),
            Self::Unopened(unopened) => Some(unopened.service()?.workspaces().clone()),
        }
    }
}

/// Wait for `future` with this thread, or on a thread of its own where this one already drives a
/// runtime: what a read that must not jam its caller's executor waits with.
#[cfg(not(target_arch = "wasm32"))]
pub fn on_its_own<F>(future: F) -> F::Output
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    if tokio::runtime::Handle::try_current().is_err() {
        return block_on(future);
    }
    std::thread::scope(|scope| match scope.spawn(|| block_on(future)).join() {
        Ok(output) => output,
        Err(panic) => std::panic::resume_unwind(panic),
    })
}

/// Wait for `future` with this thread: a page drives no runtime beside it.
#[cfg(target_arch = "wasm32")]
pub fn on_its_own<F>(future: F) -> F::Output
where
    F: std::future::Future,
{
    block_on(future)
}

/// [`DocumentPort`] over the service's own copy of the workspaces it holds: what a device's
/// own roles read.
#[derive(Clone)]
pub struct ServiceDocuments(Held);

impl ServiceDocuments {
    /// Reads of the documents of the workspaces held by the service whose embedder holds
    /// `service`, from the moment it is.
    #[must_use]
    pub const fn on(service: ServiceSlot) -> Self {
        Self(Held::Unopened(service))
    }

    /// Reads of the documents of the workspaces `workspaces` holds already, for an embedder
    /// that holds them itself: the code that serves them in this same process.
    #[must_use]
    pub const fn of(workspaces: Workspaces) -> Self {
        Self(Held::Service(workspaces))
    }
}

impl ServiceDocuments {
    /// [`DocumentPort::read`], awaited: what code on the service's own runtime reads with,
    /// never blocking a thread on it.
    ///
    /// # Errors
    /// The service holds no such workspace, or the read is refused.
    pub async fn read_awaited(
        &self,
        workspace: &str,
        (app, resource): (&str, &str),
        since: &[[u8; 32]],
    ) -> Result<DocumentRead, String> {
        let workspaces = self
            .0
            .copies()
            .ok_or("this device's workspace service holds no workspaces")?;
        workspaces
            .own_read(workspace, (app, resource), since, MAX_DEVICE_DOCUMENT_BYTES)
            .await
    }
}

impl DocumentPort for ServiceDocuments {
    fn read(
        &self,
        workspace: &str,
        app: &str,
        resource: &str,
        since: Option<&[[u8; 32]]>,
    ) -> Result<DocumentRead, String> {
        let workspaces = self
            .0
            .copies()
            .ok_or("this device's workspace service holds no workspaces")?;
        let workspace = workspace.to_owned();
        let app = app.to_owned();
        let resource = resource.to_owned();
        let since = since.map(<[[u8; 32]]>::to_vec);
        on_its_own(async move {
            // A record its app declares is the store's, sealed for the workspace's channel: this
            // daemon opens it from the store it keeps and serves it in the clear to its own
            // person's programs, as it answers every record they read. The sealed route answers
            // the rest (a workspace's layout).
            let held: Vec<automerge::ChangeHash> = since
                .iter()
                .flatten()
                .map(|head| automerge::ChangeHash(*head))
                .collect();
            match workspaces
                .resource_document_after(&workspace, &app, &resource, &held)
                .await
            {
                // A reader that keeps up is handed what came after what it holds, not the whole
                // record again for each change.
                Ok(RecordRead::Kept(Some(KeptDocument::After { heads, changes }))) => {
                    let revision = collab_types::document::revision(&heads);
                    let (mut now, mut was) = (heads.clone(), held);
                    now.sort_unstable();
                    was.sort_unstable();
                    if now == was {
                        return Ok(DocumentRead::Unchanged(revision));
                    }
                    Ok(DocumentRead::Changes {
                        revision,
                        heads: heads.iter().map(|head| head.0).collect(),
                        bytes: changes,
                    })
                }
                Ok(RecordRead::Kept(Some(KeptDocument::Whole(bytes)))) => {
                    let mut document =
                        automerge::AutoCommit::load(&bytes).map_err(|error| error.to_string())?;
                    let revision = collab_types::document::revision(&document.get_heads());
                    let heads: Vec<[u8; 32]> =
                        document.get_heads().iter().map(|head| head.0).collect();
                    let since = since.as_deref().unwrap_or_default();
                    if !since.is_empty()
                        && revision
                            == collab_types::document::revision(
                                &since
                                    .iter()
                                    .map(|head| automerge::ChangeHash(*head))
                                    .collect::<Vec<_>>(),
                            )
                    {
                        return Ok(DocumentRead::Unchanged(revision));
                    }
                    Ok(DocumentRead::Whole {
                        revision,
                        heads,
                        bytes,
                        hint: None,
                    })
                }
                Ok(RecordRead::Kept(None)) => Ok(DocumentRead::Absent),
                // The record is on its way here: a reader of it asks again once it is.
                Ok(RecordRead::Arriving) => Ok(DocumentRead::Pending),
                Err(error) => Err(error.to_string()),
            }
        })
    }

    fn readable(&self, workspace: &str, app: &str, resource: &str) -> bool {
        let Some(workspaces) = self.0.copies() else {
            return false;
        };
        let (workspace, app, resource) =
            (workspace.to_owned(), app.to_owned(), resource.to_owned());
        on_its_own(async move { workspaces.own_readable(&workspace, (&app, &resource)).await })
    }

    fn listing(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_actions::remote::ListedResource>, String> {
        let workspaces = self
            .0
            .copies()
            .ok_or("this device's workspace service holds no workspaces")?;
        workspaces.own_documents(workspace)
    }

    fn holds(&self, workspace: &str, app: &str, resource: &str) -> bool {
        let Some(workspaces) = self.0.copies() else {
            return false;
        };
        workspaces.holds_resource(workspace, app, resource)
    }

    fn workspaces(&self) -> Vec<String> {
        let Some(workspaces) = self.0.copies() else {
            return Vec::new();
        };
        workspaces.held_workspaces()
    }

    fn member_changes(
        &self,
        workspace: &str,
    ) -> Result<Vec<tilo_peer_state::workspace_documents::MemberChange>, String> {
        self.0
            .copies()
            .ok_or("this device's workspace service holds no workspaces")?
            .member_changes(workspace)
    }
}

/// [`DeviceWrites`] over the service's own copy of the workspaces it holds: what a device's own
/// roles write.
#[derive(Clone)]
pub struct ServiceWrites(Held);

impl ServiceWrites {
    /// Writes into the documents of the workspaces held by the service whose embedder holds
    /// `service`, from the moment it is.
    #[must_use]
    pub const fn on(service: ServiceSlot) -> Self {
        Self(Held::Unopened(service))
    }

    /// Writes into the documents of the workspaces `workspaces` holds already, for an embedder
    /// that holds them itself: the code that serves them in this same process.
    #[must_use]
    pub const fn of(workspaces: Workspaces) -> Self {
        Self(Held::Service(workspaces))
    }
}

impl DeviceWrites for ServiceWrites {
    fn write(
        &self,
        workspace: &str,
        changes: &[u8],
        writing: tilo_peer_state::workspace_documents::DocumentWriting<'_>,
    ) -> DocumentWrite {
        let workspaces = self.0.copies();
        let workspace = workspace.to_owned();
        let app = writing.app.to_owned();
        let kind = writing.kind.map(str::to_owned);
        let record = writing.record.to_owned();
        let changes = changes.to_vec();
        Box::pin(async move {
            let workspaces = workspaces.ok_or_else(|| {
                tilo_peer_state::owner::WriteRefusal::Refused(
                    "this device's workspace service holds no workspaces".to_owned(),
                )
            })?;
            workspaces
                .own_record_write(&workspace, (&app, kind.as_deref(), &record), &changes, None)
                .await
        })
    }

    fn served(&self, workspace: &str, documents: &[(&str, &str)]) -> Option<DocumentServing> {
        self.0.copies()?.served(workspace, documents)
    }
}
