//! The device's one store, as apps write and read their resources in it.
//!
//! An app holds no store of its own: the broker certifies the app and workspace its route names,
//! and this answers the command from the service that holds the workspace. A write goes through
//! the workspace's store and is committed as this device's signed write of every document it
//! changed; a read asks the store, which answers only what the device's person may read.

use collab_types::store::wire::Command;

use super::services::{ResourceAnswer, ResourceRequestContext, ResourceServices};
use tilo_workspace_service::workspaces::Workspaces;

/// The store of the workspaces this device's service holds, as apps write and read in it.
#[derive(Clone)]
pub struct ServiceResources {
    workspaces: Workspaces,
    /// The runtime the service makes its writes on.
    runtime: Option<tokio::runtime::Handle>,
    /// The runtime the service carries the reads that take a store's lock on.
    reads: Option<tokio::runtime::Handle>,
}

impl ServiceResources {
    /// The store of the workspaces `service` keeps.
    #[must_use]
    pub fn of(service: &tilo_workspace_service::service::WorkspaceService) -> Self {
        Self {
            workspaces: service.workspaces().clone(),
            runtime: service.writes_runtime(),
            reads: service.workspaces().reads_runtime(),
        }
    }
}

/// `work` done on `runtime`, one of the service's own threads, when it has one. A write holds the
/// workspace's lock while it waits, so it must not need the thread that asked, or any other a
/// read can block, to finish; and a read that takes the store's lock waits there for a write,
/// never on the broker's thread, which answers every app's commands.
pub(super) async fn on_the_service<T: Send + 'static>(
    runtime: Option<tokio::runtime::Handle>,
    work: impl std::future::Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    match runtime {
        Some(runtime) => runtime
            .spawn(work)
            .await
            .map_err(|_| "the workspace service stopped before it answered".to_owned())?,
        None => work.await,
    }
}

impl ResourceServices for ServiceResources {
    fn command(&self, context: &ResourceRequestContext, command: Command) -> ResourceAnswer {
        let context = context.clone();
        let workspaces = self.workspaces.clone();
        if !command.writes() {
            // What the store's index holds is answered here, at once: it is read off the copy
            // the store's last write published, which takes no lock.
            if let Some(answer) = workspaces.read_index_now(&context, &command) {
                return Box::pin(std::future::ready(answer));
            }
            // Any other read takes the store's lock, which a write holds while it commits: it
            // waits on the service's reads threads, never on the thread that asked, which answers
            // every app's commands, nor on the one thread that makes the service's writes.
            let reads = self.reads.clone();
            return Box::pin(on_the_service(reads, async move {
                Box::pin(workspaces.resource_command(&context, command)).await
            }));
        }
        let runtime = self.runtime.clone();
        Box::pin(async move {
            // A drop of retired fields that must wait is answered here too: the app asks again
            // as it runs, and each such ask would otherwise wait its turn behind every write.
            if workspaces.retire_waits(&context, &command).await {
                return Ok(collab_types::store::wire::Reply::Retire {
                    dropped: 0,
                    waiting: true,
                });
            }
            on_the_service(runtime, async move {
                Box::pin(workspaces.resource_command(&context, command)).await
            })
            .await
        })
    }
}
