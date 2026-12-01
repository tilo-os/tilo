//! The keys a workspace admitted, as a walk of `tilo.grants` lists them: one resource per grant
//! its caller may read (`tilo.grants/<grant>`), which the workspace's record reader reads as a
//! record of [`KEY_GRANTS`]. A key's own actions (its revoke) stay the account's
//! (`account/keys/<grant>#revoke`): nothing is invoked here.

use std::sync::Arc;

use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, CatalogueResource,
    CatalogueRow, InvocationReceipt, InvocationState, InvokeRequest, KEY_GRANTS, Pending,
};

use crate::workspaces::providers::Reach;
use crate::workspaces::{WeakWorkspaces, Workspaces};

/// The kind a grant is listed as.
pub const GRANT_KIND: &str = "tilo.grant";

/// List the keys of the workspaces this device keeps under [`KEY_GRANTS`] from now on, for its own
/// callers and the devices of those workspaces.
pub fn register(workspaces: &Workspaces) {
    workspaces.providers().provide(
        KEY_GRANTS,
        KEY_GRANTS,
        Reach::Devices,
        Arc::new(KeyGrants(workspaces.downgrade())),
    );
}

/// The keys of the workspaces a device keeps.
struct KeyGrants(WeakWorkspaces);

/// The rows of the grants `listed` names, each the resource a read of it takes.
fn rows(listed: Vec<tilo_actions::remote::ListedResource>) -> Vec<CatalogueRow> {
    listed
        .into_iter()
        .filter(|listed| listed.address.app == KEY_GRANTS)
        .map(|listed| CatalogueRow {
            provider: KEY_GRANTS.to_owned(),
            app_id: KEY_GRANTS.to_owned(),
            resource: CatalogueResource {
                id: listed.address.record.clone(),
                kind: GRANT_KIND.to_owned(),
                label: listed.address.record,
                presentation: None,
            },
            ..CatalogueRow::default()
        })
        .collect()
}

impl ActionProvider for KeyGrants {
    /// The grants of the caller's workspace it may read, as the workspace's record reader decides
    /// each.
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        let (Some(workspaces), Some(workspace)) = (self.0.upgrade(), caller.workspace()) else {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        };
        // Asked on whatever thread its caller answers on, which may drive no runtime.
        let runtime = match tilo_rt::asked_runtime() {
            Ok(runtime) => runtime,
            Err(error) => {
                return Pending::ready(Err(ActionCallError::Unavailable {
                    reason: error.to_string(),
                }));
            }
        };
        let (done, answer) = tilo_actions::remote::pending();
        let (caller, workspace) = (caller.clone(), workspace.to_owned());
        runtime.spawn(async move {
            let reads = workspaces.resource_reads();
            let listed =
                tilo_actions::remote::ResourceReads::list(&*reads, &caller, &workspace, KEY_GRANTS)
                    .await;
            done.complete(listed.map(|listed| {
                let rows = rows(listed);
                let named: Vec<&str> = rows.iter().map(|row| row.resource.id.as_str()).collect();
                let revision = blake3::hash(named.join("\n").as_bytes())
                    .to_hex()
                    .to_string();
                CataloguePage::from_rows(revision, rows, &query)
            }));
        });
        answer
    }

    /// A grant is read, never invoked here.
    fn invoke(
        &self,
        _caller: &Caller,
        _request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownAction))
    }

    fn observe(&self, _caller: &Caller, _id: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _caller: &Caller, _id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(ActionCallError::UnknownInvocation))
    }
}
