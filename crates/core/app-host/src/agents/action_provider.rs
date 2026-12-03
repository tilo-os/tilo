//! Turn-scoped [`TurnProvider`] for `so.tilo.assistant` and `tilo.activity` hosted actions,
//! plus a single helper that attaches all Phase-1 turn providers onto a [`TurnScope`].

use std::sync::Arc;

use tilo_action_services::workspace_activity;
use tilo_actions::remote::{
    ActionCallError, Caller, CatalogueProvider, CatalogueQuery, InvokeRequest, Pending,
    RemoteActionTarget, pending, person_device_context,
};
use tilo_actions::{ActionOutput, InvocationUpdate};
use tilo_person_services::PersonServices;
use tilo_person_services::hosted_use::HostedTurn;
use tilo_workspace_service::workspaces::Workspaces;

use super::initiative::Initiative;
use super::shortcuts::{TurnShortcuts, TurnTrace};
use super::skills::TurnSkills;
use super::supervision::Supervision;
use super::turn_provider::{Ending, Rows};
use super::{Turn, TurnProvider, TurnScope, WorkspaceId};

const ASSISTANT_PROVIDER: &str = tilo_app_id::apps::ASSISTANT;

/// Turn-scoped provider forwarding `so.tilo.assistant` and `tilo.activity` calls through
/// [`PersonServices::hosted_assistant_rows`] / [`PersonServices::hosted_assistant_invoke`].
#[derive(Clone)]
pub struct TurnAssistant {
    workspaces: Workspaces,
    workspace: String,
    workspace_id: WorkspaceId,
    initiative: Option<Arc<Initiative>>,
}

impl TurnAssistant {
    #[must_use]
    pub fn for_turn(
        workspaces: &Workspaces,
        workspace: &str,
        workspace_id: WorkspaceId,
        initiative: Option<Arc<Initiative>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            workspaces: workspaces.clone(),
            workspace: workspace.to_owned(),
            workspace_id,
            initiative,
        })
    }

    async fn take(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let services = PersonServices::of(&self.workspaces);
        let policy = self.agent_policy(caller).await;
        let hosted = HostedTurn {
            workspace: self.workspace_id,
            caller,
            policy: policy.as_ref(),
        };
        let value = services.hosted_assistant_invoke(&hosted, request).await?;
        if request.target.provider == ASSISTANT_PROVIDER
            && request.target.address.resource == person_device_context::RESOURCE
            && request.target.address.action == person_device_context::RESOLVE_LOOP
            && let Some(initiative) = &self.initiative
            && let Ok(res) =
                serde_json::from_value::<person_device_context::ResolveLoopResult>(value.clone())
        {
            let ids: Vec<String> = res.item.linked_proposal_id.into_iter().collect();
            let titles = vec![res.item.title];
            let resolved = initiative
                .resolve_context_proposals(self.workspace_id, caller, &ids, &titles)
                .await;
            if resolved > 0 {
                tracing::debug!(
                    workspace = %self.workspace,
                    resolved,
                    "withdrew context proposals matching resolved open loop"
                );
            }
        }
        Ok(InvocationUpdate::Succeeded {
            invocation: request.invocation,
            output: ActionOutput {
                value: Some(value),
                resources: Vec::new(),
            },
        })
    }

    async fn agent_policy(&self, caller: &Caller) -> Option<tilo_action_policy::WorkspacePolicy> {
        let (agent, owner) = caller
            .acting()
            .member_id()
            .and_then(tilo_member_types::MemberId::as_agent)?;
        self.workspaces
            .agent_policy(&self.workspace, agent, owner.as_str())
            .await
    }
}

impl TurnProvider for TurnAssistant {
    fn providers(&self, _caller: &Caller) -> Vec<CatalogueProvider> {
        vec![
            CatalogueProvider {
                provider: ASSISTANT_PROVIDER.to_owned(),
                app_id: ASSISTANT_PROVIDER.to_owned(),
                workspace: self.workspace.clone(),
                document_id: String::new(),
                browsable: true,
                live: false,
            },
            CatalogueProvider {
                provider: workspace_activity::PROVIDER.to_owned(),
                app_id: workspace_activity::PROVIDER.to_owned(),
                workspace: self.workspace.clone(),
                document_id: String::new(),
                browsable: true,
                live: false,
            },
        ]
    }

    fn rows(&self, caller: &Caller, query: &CatalogueQuery) -> Option<Rows> {
        let wanted = query.provider.as_deref()?;
        if wanted != ASSISTANT_PROVIDER && wanted != workspace_activity::PROVIDER {
            return None;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return Some(Pending::ready(Ok(Vec::new())));
        };
        let (completer, answer) = pending();
        let (this, caller, wanted) = (self.clone(), caller.clone(), wanted.to_owned());
        runtime.spawn(async move {
            let policy = this.agent_policy(&caller).await;
            let hosted = HostedTurn {
                workspace: this.workspace_id,
                caller: &caller,
                policy: policy.as_ref(),
            };
            let rows: Vec<_> = PersonServices::of(&this.workspaces)
                .hosted_assistant_rows(&hosted)
                .await
                .into_iter()
                .filter(|r| r.provider == wanted)
                .collect();
            completer.complete(Ok(rows));
        });
        Some(answer)
    }

    fn takes(&self, target: &RemoteActionTarget) -> bool {
        target.provider == ASSISTANT_PROVIDER || target.provider == workspace_activity::PROVIDER
    }

    fn carries_untrusted(&self, target: &RemoteActionTarget) -> bool {
        target.provider == ASSISTANT_PROVIDER
            && target.address.resource == person_device_context::RESOURCE
    }

    fn invoke(self: Arc<Self>, caller: Caller, request: InvokeRequest) -> Ending {
        Box::pin(async move { self.take(&caller, &request).await })
    }
}

/// Attach `TurnAssistant`, `TurnSkills`, `TurnShortcuts`, and (when configured) `TurnInitiative`
/// onto `scope.provider`.
pub(super) fn attach_turn_providers(
    workspaces: &Workspaces,
    supervision: Option<Arc<Supervision>>,
    initiative: Option<Arc<Initiative>>,
    turn: &Turn,
    trace: TurnTrace,
    scope: &mut TurnScope,
) {
    let assistant = TurnAssistant::for_turn(
        workspaces,
        &scope.workspace,
        scope.workspace_id,
        initiative.clone(),
    );
    scope.provider = scope.provider.clone().answering(assistant);
    if let Some(skills) = TurnSkills::for_turn(
        workspaces,
        supervision,
        &scope.workspace,
        scope.workspace_id,
        turn,
    ) {
        scope.provider = scope.provider.clone().answering(skills);
    }
    let shortcuts = TurnShortcuts::for_turn(
        workspaces,
        scope.provider.clone(),
        &scope.workspace,
        scope.workspace_id,
        turn,
        trace,
    );
    scope.provider = scope.provider.clone().answering(shortcuts);
    if let Some(init) = initiative {
        let provider =
            super::initiative::TurnInitiative::new(init, &scope.workspace, scope.workspace_id);
        scope.provider = scope.provider.clone().answering(Arc::new(provider));
    }
}
