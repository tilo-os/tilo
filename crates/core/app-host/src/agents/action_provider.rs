//! Turn-scoped [`TurnProvider`] for `so.tilo.assistant` and `tilo.activity` hosted actions,
//! plus a single helper that attaches all Phase-1 turn providers onto a [`TurnScope`].

use std::sync::Arc;

use tilo_action_services::workspace_activity;
use tilo_actions::remote::{
    ActionCallError, Caller, CatalogueProvider, CatalogueQuery, InvokeRequest, Pending,
    RemoteActionTarget, pending, person_device_context, person_knowledge,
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
    private_context: Option<PrivateContext>,
}

#[derive(Clone)]
struct PrivateContext {
    owner: [u8; 32],
    agent: tilo_member_types::MemberId,
    conversation: String,
}

fn is_personal_context(resource: &str) -> bool {
    matches!(
        resource,
        person_device_context::RESOURCE | person_knowledge::RESOURCE
    )
}

impl TurnAssistant {
    #[must_use]
    pub fn for_turn(
        workspaces: &Workspaces,
        workspace: &str,
        workspace_id: WorkspaceId,
        initiative: Option<Arc<Initiative>>,
        turn: &Turn,
    ) -> Arc<Self> {
        Arc::new(Self {
            workspaces: workspaces.clone(),
            workspace: workspace.to_owned(),
            workspace_id,
            initiative,
            private_context: turn.context_owner().map(|owner| PrivateContext {
                owner,
                agent: turn.agent.member(),
                conversation: turn.conversation.clone(),
            }),
        })
    }

    async fn may_recall(&self, caller: &Caller) -> bool {
        let Some(access) = &self.private_context else {
            return false;
        };
        caller.is_engine_turn_here()
            && caller.acting().member_id() == Some(&access.agent)
            && caller.workspace() == Some(self.workspace.as_str())
            && caller
                .turn()
                .is_some_and(|at| at.conversation == access.conversation)
            && super::turn_context::owns_workspace(&self.workspaces, &access.owner, &self.workspace)
                .await
    }

    async fn take(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationUpdate, ActionCallError> {
        if request.target.provider == ASSISTANT_PROVIDER
            && is_personal_context(&request.target.address.resource)
            && !self.may_recall(caller).await
        {
            return Err(ActionCallError::UnknownAction);
        }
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
            let resolved = initiative
                .resolve_context_proposals(self.workspace_id, caller, &ids)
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
            let include_context = wanted == ASSISTANT_PROVIDER && this.may_recall(&caller).await;
            let rows: Vec<_> = PersonServices::of(&this.workspaces)
                .hosted_assistant_rows(&hosted, include_context)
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
        turn,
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
    if let Some(init) = initiative
        && let Some(provider) =
            super::initiative::TurnInitiative::for_turn(init, scope.workspace_id, turn)
    {
        scope.provider = scope.provider.clone().answering(Arc::new(provider));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "fixture assertions")]

    use crate::agents::{
        Ask, FixedKeys, ServerAgents, assistant, device_turn_tests, going, invocation_of,
    };
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use tilo_actions::remote::{
        ActionProvider, InvokeArgument, ReceiptStatus, TestProvider,
        person_device_context as context, person_knowledge as knowledge,
    };
    use tilo_workspace_service::workspaces::fixtures::admit;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn personal_tools_require_private_scope_at_each_call() {
        let scratch = tempfile::tempdir().unwrap();
        let (host, workspace, person) = device_turn_tests::scout_on_a_device(scratch.path()).await;
        let ws = host.workspaces();
        let broker = Arc::new(TestProvider::new());
        let engine = ServerAgents::on_device(ws.clone(), broker.clone(), Arc::new(FixedKeys));
        let mut turn = going::tests::wrote("What do I need to know?");
        turn.person = person;
        turn.agent = assistant::assistant_of(ws, &workspace, &ws.device_cert().user_public_key)
            .await
            .unwrap()
            .unwrap();
        let Ask::Triggered(place) = &turn.ask;
        turn.conversation = place.conversation();
        // Start a private turn and a public turn with the same owner and agent.
        // Calling a hidden address directly must not grant access.
        let mut public = engine.scope(&workspace, &turn).await.unwrap();
        engine
            .attach_tools(&mut public, &turn, Arc::new(AtomicBool::default()), None)
            .await;
        let public_caller = public.reply(&turn).caller;
        turn.private = true;
        let mut private = engine.scope(&workspace, &turn).await.unwrap();
        engine
            .attach_tools(&mut private, &turn, Arc::new(AtomicBool::default()), None)
            .await;
        let private_caller = private.reply(&turn).caller;
        let targets = [
            context::target(context::STATUS),
            knowledge::target(knowledge::STATUS),
        ];
        for target in &targets {
            let req = || invocation_of(target.clone(), InvokeArgument::None);
            let denied = public
                .provider
                .invoke(&public_caller, req())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(denied.status, ReceiptStatus::Rejected { .. }),
                "{denied:?}"
            );
            let admitted = private
                .provider
                .invoke(&private_caller, req())
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(admitted.status, ReceiptStatus::Completed { .. }),
                "{admitted:?}"
            );
        }
        admit(ws, &workspace, ws.device_cert(), 89).await;
        for target in targets {
            let req = invocation_of(target, InvokeArgument::None);
            let denied = private
                .provider
                .invoke(&private_caller, req)
                .await
                .unwrap()
                .unwrap();
            assert!(
                matches!(denied.status, ReceiptStatus::Rejected { .. }),
                "{denied:?}"
            );
        }
        assert!(broker.asked().is_empty());
        host.shutdown().await;
    }
}
