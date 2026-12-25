//! The device hosts the person's proposal decisions. Only the person's private
//! assistant turn receives the separate proposal tools. Both paths use the same
//! book, and every write to Tasks still goes through the device's dispatch.

use std::sync::{Arc, Weak};

use tilo_action_policy::WorkspacePolicy;
use tilo_actions::ActionParam;
use tilo_actions::remote::person_device_context::{self, AnalysisDayLimit, AnalysisHold};
use tilo_actions::remote::person_initiative as pi;
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CatalogueProvider, CatalogueQuery, CatalogueRow,
    InvokeRequest, RemoteActionTarget, WORKSPACE_GOVERNANCE_KIND, WORKSPACE_GOVERNANCE_PROVIDER,
    workspace_governance_child, workspace_governance_resource,
};
use tilo_person_services::person_device_context::ReviewEligibility;
use tilo_person_services::person_device_context::analysis::{
    AnalysisCheck, AnalysisFuture, AnalysisInput, AnalysisScope,
};
use tilo_person_services::{PersonServices, hosted_use};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::DeviceCert;
use tilo_workspace_agent::Agent;
use tilo_workspace_service::workspaces::Workspaces;
use tilo_workspace_service::workspaces::providers::{
    Answered, Answering, WorkspaceAnswers, WorkspaceCall,
};

use super::actions::{Asked, refused, unavailable};
use super::store::ContextGrant;
use super::{Asker, EngineActions, Initiative, Inner, catalogue, snapshot};
use crate::agents::{Turn, assistant, discovery, turn_context};

impl Initiative {
    /// One proposal provider serves the person's local session and the
    /// workspace host's authenticated device calls. No schedule is created.
    #[must_use]
    pub(in crate::agents) fn manual_on_device(
        workspaces: &Workspaces,
        actions: EngineActions,
        certify: impl Fn(&Caller, &DeviceCert) -> Result<Dispatch, String> + Send + Sync + 'static,
    ) -> Arc<Self> {
        let service = Arc::new(Self::open(
            workspaces.clone(),
            workspaces.dir().join("agents"),
            None,
            Some(actions),
            None,
        ));
        let consent = Arc::downgrade(&service);
        PersonServices::of(workspaces).bind_review_consent(consent);
        let decisions = Arc::new(Decisions {
            service: Arc::downgrade(&service.inner),
            certify: Box::new(certify),
        });
        workspaces
            .providers()
            .answer_in_workspaces(pi::PROVIDER, pi::PROVIDER, decisions);
        service
    }

    /// A private chat and a personally held workspace are both required. Even
    /// the summary of waiting work is private. Recheck the roster and policy
    /// when the assistant actually uses a tool.
    pub(super) fn private_request(&self, turn: &Turn) -> bool {
        turn.private
            && (turn.typed || self.inner.steps.is_some())
            && turn.ask.message().is_some()
            && turn.saved_by.is_none()
            && turn.agent.acts_for == turn.person
            && !turn.agent.is_sub()
            && turn.agent.mcp_client.is_none()
            && turn.agent.is_active()
    }

    pub(crate) async fn for_private_turn(&self, workspace: &str, turn: &Turn) -> bool {
        if !self.private_request(turn) {
            return false;
        }
        let Ok(person) = assistant::person_of(&turn.person) else {
            return false;
        };
        self.assistant_policy(workspace, &person, &turn.agent)
            .await
            .is_some_and(|policy| {
                permitted(
                    &policy,
                    workspace,
                    &turn.agent,
                    &pi::target(pi::PROPOSALS, pi::LIST),
                )
            })
    }

    pub(super) async fn assistant_policy(
        &self,
        workspace: &str,
        person: &[u8; 32],
        agent: &Agent,
    ) -> Option<WorkspacePolicy> {
        let (primary, policy) = self.primary_in_private_workspace(workspace, person).await?;
        (primary.id == agent.id && primary.created_at == agent.created_at).then_some(policy)
    }

    pub(super) async fn primary_in_private_workspace(
        &self,
        workspace: &str,
        person: &[u8; 32],
    ) -> Option<(Agent, WorkspacePolicy)> {
        let workspaces = &self.inner.workspaces;
        if !turn_context::owns_workspace(workspaces, person, workspace).await {
            return None;
        }
        // Select the same active non-worker that receives the background analysis.
        let roster = discovery::active_agents(workspaces, workspace).await.ok()?;
        let primary = discovery::primary_assistants(&roster).remove(person)?;
        Some((primary, workspaces.policy_of(workspace).await?))
    }

    async fn eligible_for_context(
        &self,
        workspace: &str,
        person: &[u8; 32],
    ) -> Option<ContextGrant> {
        let (agent, policy) = self.primary_in_private_workspace(workspace, person).await?;
        if ![pi::LIST, pi::PROPOSE].into_iter().all(|action| {
            permitted(
                &policy,
                workspace,
                &agent,
                &pi::target(pi::PROPOSALS, action),
            )
        }) {
            return None;
        }
        Some(ContextGrant {
            assistant: agent.member(),
            created_at: agent.created_at,
        })
    }

    /// Called under the same per-owner lock as filing and withdrawal. A
    /// successful opt-out therefore fences out queued background writes.
    pub(super) async fn set_context_suggestions(
        &self,
        asked: &Asked<'_>,
        choice: pi::ContextSuggestions,
    ) -> Result<(), ActionCallError> {
        if asked.asker != Asker::Person
            || !(asked.caller.is_own_connection()
                || asked
                    .device
                    .is_some_and(|owner| owner.person == asked.person))
            || !turn_context::owns_workspace(&self.inner.workspaces, &asked.person, &asked.owner.0)
                .await
        {
            return Err(ActionCallError::UnknownAction);
        }
        let seconds = choice.draft_seconds.unwrap_or_default();
        if seconds > 600 || (!choice.enabled && seconds != 0) {
            return Err(refused(
                "Give a first draft up to ten minutes, or zero to suggest only.".to_owned(),
            ));
        }
        let grant = if choice.enabled {
            Some(
                self.eligible_for_context(&asked.owner.0, &asked.person)
                    .await
                    .ok_or_else(|| {
                        refused("your current assistant cannot propose tasks here".to_owned())
                    })?,
            )
        } else {
            // Stopping publication must still work if the assistant has gone.
            PersonServices::of(&self.inner.workspaces)
                .set_context_retry_enabled(&asked.person, &asked.owner.0, false)
                .await
                .map_err(unavailable)?;
            None
        };
        let old = self.kept(&asked.owner);
        if choice.enabled && (old.context_suggestions != grant || old.draft_seconds != seconds) {
            PersonServices::of(&self.inner.workspaces)
                .invalidate_recovered_retries(&asked.person, &asked.owner.0)
                .await
                .map_err(unavailable)?;
        }
        self.change(&asked.owner, |kept| {
            if kept.context_suggestions != grant || seconds == 0 {
                kept.after_work.clear();
            }
            kept.context_suggestions = grant;
            kept.draft_seconds = seconds;
        })
        .map_err(unavailable)?;
        if choice.enabled {
            PersonServices::of(&self.inner.workspaces)
                .set_context_retry_enabled(&asked.person, &asked.owner.0, true)
                .await
                .map_err(unavailable)?;
        }
        Ok(())
    }

    async fn context_grant(
        &self,
        workspace: &str,
        person: &[u8; 32],
    ) -> Option<(ContextGrant, u32)> {
        let id = WorkspaceId::parse(workspace)?;
        let kept = self.kept(&(id.to_string(), hex::encode(person)));
        let saved = kept.context_suggestions?;
        let current = self.eligible_for_context(workspace, person).await?;
        (saved == current).then_some((saved, kept.draft_seconds))
    }

    /// Use only an existing, still-current owner grant. Serialize the check
    /// with opt-out. A settings notification or a reader cannot grant scope.
    pub(crate) async fn recover_upload_scope(&self, workspace: &str, person: &[u8; 32]) {
        let services = PersonServices::of(&self.inner.workspaces);
        if !services.needs_upload_scope(person, workspace) {
            return;
        }
        let lock = self.proposal_lock(&(workspace.to_owned(), hex::encode(person)));
        let _guard = lock.lock().await;
        if self.context_grant(workspace, person).await.is_some()
            && services.owns_private_workspace(person, workspace).await
            && services
                .recover_upload_scope(person, workspace)
                .await
                .is_err()
        {
            tracing::warn!("Unable to verify an unfinished context upload");
        }
    }

    /// None keeps the observation private. Zero is the earlier, suggestions-only choice.
    pub(crate) async fn draft_seconds(&self, workspace: &str, person: &[u8; 32]) -> Option<u32> {
        self.context_grant(workspace, person)
            .await
            .map(|(_, seconds)| seconds)
    }

    /// Use the primary assistant's current signed session for both a new
    /// suggestion and a withdrawal. The broker checks the signature on each write.
    pub(super) async fn may_publish_as(&self, asked: &Asked<'_>) -> bool {
        let caller = asked.caller;
        if asked.asker != Asker::Assistant
            || !caller.is_engine_turn_here()
            || !caller.execution_is_live()
            || caller.is_session_delegated()
            || caller.acting().app().is_some()
            || caller.acting().agent_session.is_none()
            || caller.approved_agent() != caller.acting().agent_id()
            || caller.device_public_key().is_none()
            || caller.user_public_key() != Some(&asked.person)
            || caller.turn_person() != Some(&asked.person)
        {
            return false;
        }
        if caller.turn().is_some()
            && PersonServices::of(&self.inner.workspaces)
                .asked_turn_of(asked.workspace_id, caller)
                .await
                .is_err()
        {
            return false;
        }
        let Some((grant, _)) = self.context_grant(&asked.owner.0, &asked.person).await else {
            return false;
        };
        caller.acting().member_id() == Some(&grant.assistant)
            && caller.roster_created_at() == Some(grant.created_at)
    }
}

/// A newly made Active agent has no state scalar. Its creation operation
/// is the initial activation only when the identity fields were made with
/// the row and its history has never written state. A deletion is not a
/// return to that initial activation.
fn activation(doc: &automerge::Automerge, agent: &Agent, bind_limit: bool) -> Option<String> {
    use automerge::ReadDoc as _;
    use std::fmt::Write as _;

    if doc.queued_changes().next().is_some() {
        return None;
    }
    let mut row = automerge::ROOT;
    for key in ["agents", &agent.id.0] {
        let entries = doc.get_all(&row, key).ok()?;
        let [(_, id)] = entries.as_slice() else {
            return None;
        };
        row = id.clone();
    }
    let made = doc.hash_for_opid(&row)?;
    for key in ["id", "created_at", "acts_for"] {
        let entries = doc.get_all(&row, key).ok()?;
        let [(_, id)] = entries.as_slice() else {
            return None;
        };
        if doc.hash_for_opid(id)? != made {
            return None;
        }
    }
    let versions = doc.get_all(&row, "state").ok()?;
    let op = match versions.as_slice() {
        [(_, op)] => op,
        [] => &row,
        _ => return None,
    };
    // Display is counter@actor and omits the transient actor-table index.
    let mut identity = format!("{}:{op}", doc.hash_for_opid(op)?);
    let mut cleared = false;
    if bind_limit {
        let limits = doc.get_all(&row, "spend_limit_micros").ok()?;
        match (limits.as_slice(), agent.spend_limit_micros) {
            ([(_, limit)], Some(_)) => {
                write!(identity, ":{}:{limit}", doc.hash_for_opid(limit)?).ok()?;
            }
            ([], None) => cleared = true,
            _ => return None,
        }
    }
    if versions.is_empty() || cleared {
        // Option::None deletes the key, leaving no visible op. Bind only
        // changes to that field, including concurrent clears in stable order.
        // Charging the daily counter must leave the approval intact.
        let mut edits = Vec::new();
        let mut history = doc.change_hashes().iter().rev();
        loop {
            let hash = history.next()?;
            if doc.change_writes_within(hash, &row) {
                let touches = doc.change_touches(&doc.get_change_by_hash(hash)?)?;
                for (object, key) in touches.writes {
                    if object == row {
                        match key.as_deref() {
                            Some("state") if versions.is_empty() => return None,
                            Some("spend_limit_micros") if cleared => edits.push(*hash),
                            _ => {}
                        }
                    }
                }
            }
            if *hash == made {
                break;
            }
        }
        edits.sort_unstable();
        for edit in edits {
            write!(identity, ":cleared:{edit}").ok()?;
        }
    }
    Some(blake3::hash(identity.as_bytes()).to_hex().to_string())
}

impl Initiative {
    async fn review_primary(
        &self,
        workspace: &str,
        person: &[u8; 32],
        bind_limit: bool,
    ) -> Option<(Agent, String)> {
        use tilo_resource::Resource as _;
        use tilo_workspace_agent::WorkspaceAgents;

        // Read the typed roster and the state operation from the same snapshot.
        // A resume restores the value, but never the earlier operation.
        let record = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        let bytes = self
            .inner
            .workspaces
            .resource_document(workspace, tilo_workspace_agent::OWNER, &record)
            .await
            .ok()??;
        let mut doc = automerge::AutoCommit::load(&bytes).ok()?;
        // Never derive authority from a field synthesized during a read.
        if tilo_resource::founding::bring_up_resource::<WorkspaceAgents>(
            workspace, &record, &mut doc,
        )
        .ok()?
        {
            return None;
        }
        let roster = WorkspaceAgents::read(&doc)
            .ok()?
            .agents
            .into_iter()
            .map(|agent| (agent.id.0.clone(), agent))
            .collect();
        let primary = discovery::primary_assistants(&roster).remove(person)?;
        let state = activation(doc.document(), &primary, bind_limit)?;
        Some((primary, state))
    }
}

impl tilo_person_services::person_device_context::ReviewConsent for Initiative {
    fn profile_activation<'a>(
        &'a self,
        workspace: &'a str,
        person: &'a [u8; 32],
    ) -> AnalysisFuture<'a, String> {
        Box::pin(async move {
            self.review_primary(workspace, person, false)
                .await
                .map(|(_, activation)| activation)
                .ok_or(AnalysisHold::Paused)
        })
    }

    fn analysis_scope<'a>(
        &'a self,
        workspace: &'a str,
        person: &'a [u8; 32],
        check: AnalysisCheck<'a>,
    ) -> AnalysisFuture<'a, AnalysisScope> {
        Box::pin(async move {
            let (primary, activation) = self
                .review_primary(workspace, person, true)
                .await
                .ok_or(AnalysisHold::Unavailable)?;
            let workspaces = &self.inner.workspaces;
            // The assistant record selects the primary. Only the workspace
            // membership resource admits it to a conversation with this owner.
            let owner = hex::encode(person);
            let caller = collab_types::MemberId::person(owner.clone());
            let expected = collab_types::MemberId::agent(&primary.id.0, &owner);
            if !workspaces.lists_member(workspace, &caller, &expected).await {
                return Err(AnalysisHold::Paused);
            }
            let policy = workspaces
                .policy_of(workspace)
                .await
                .ok_or(AnalysisHold::Unavailable)?;
            if !permitted(
                &policy,
                workspace,
                &primary,
                &person_device_context::target(person_device_context::READ),
            ) {
                return Err(AnalysisHold::Paused);
            }
            let expected = AnalysisDayLimit::from_setting(primary.spend_limit_micros)?;
            let (options, day_limit_micros) =
                crate::agents::device_context::briefing::analysis_route(
                    workspaces,
                    workspace,
                    person,
                    &primary.id.0,
                    check,
                )
                .await?;
            if day_limit_micros != expected {
                return Err(AnalysisHold::Budget);
            }
            let (current, now) = self
                .review_primary(workspace, person, true)
                .await
                .ok_or(AnalysisHold::Changed)?;
            if now != activation
                || current.id != primary.id
                || current.created_at != primary.created_at
                || current.model != primary.model
                || current.spend_limit_micros != primary.spend_limit_micros
            {
                return Err(AnalysisHold::Changed);
            }
            Ok(AnalysisScope {
                assistant: primary.id.0,
                activation,
                route: options.route,
                model: options.model,
                destination: options.destination,
                day_limit_micros,
            })
        })
    }

    fn execute_analysis<'a>(&'a self, input: &'a AnalysisInput) -> AnalysisFuture<'a, ()> {
        Box::pin(crate::agents::device_context::briefing::execute_analysis(
            &self.inner.workspaces,
            input,
        ))
    }

    fn current<'a>(
        &'a self,
        workspace: &'a str,
        person: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn Future<Output = Option<ReviewEligibility>> + Send + 'a>> {
        Box::pin(async move {
            let (grant, seconds) = self.context_grant(workspace, person).await?;
            let (primary, state) = self.review_primary(workspace, person, false).await?;
            if primary.member() != grant.assistant || primary.created_at != grant.created_at {
                return None;
            }
            let choice = serde_json::to_vec(&(workspace, person, grant, seconds)).ok()?;
            Some(ReviewEligibility {
                grant: blake3::hash(&choice).to_hex().to_string(),
                state,
            })
        })
    }
}

pub(super) fn permitted(
    policy: &WorkspacePolicy,
    workspace: &str,
    agent: &Agent,
    target: &RemoteActionTarget,
) -> bool {
    let member = (agent.id.0.as_str(), agent.acts_for.as_str());
    let now = tilo_action_policy::Context::at_time(tilo_clock::wall());
    !policy.stops(member.0, member.1, &now)
        && (!policy.answers_narrow(member.0, member.1, &now)
            || hosted_use::agent_policy_grants(Some(policy), Some(member), workspace, target))
}

/// Keep no strong reference from the workspace's provider registry back to
/// itself. An engine that stopped serving cannot continue to accept decisions.
struct Decisions {
    service: Weak<Inner>,
    certify: Box<Certify>,
}

pub(super) type Dispatch = Arc<dyn ActionProvider + Send + Sync>;
type Certify = dyn Fn(&Caller, &DeviceCert) -> Result<Dispatch, String> + Send + Sync;

/// Constructed only after the transport has authenticated this exact device and
/// the broker has retained its original admission for the nested Tasks action.
pub(super) struct VerifiedOwner {
    person: [u8; 32],
    pub(super) through: Dispatch,
}

impl Decisions {
    async fn admitted_device(
        &self,
        call: WorkspaceCall<'_>,
    ) -> Option<(Initiative, WorkspaceId, [u8; 32])> {
        let owner = PersonServices::direct_person_device(call)?;
        let id = call.workspace?;
        let service = Initiative {
            inner: self.service.upgrade()?,
        };
        let asked = Initiative::asked(id, call.caller).ok()?;
        if asked.asker != Asker::Person
            || asked.person != owner
            || !turn_context::owns_workspace(&service.inner.workspaces, &owner, &asked.owner.0)
                .await
        {
            return None;
        }
        Some((service, id, owner))
    }
}

impl WorkspaceAnswers for Decisions {
    fn children(&self) -> &'static [&'static str] {
        &[pi::PROPOSALS]
    }

    fn tree_rows<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        workspace: &'a str,
    ) -> Answering<'a, Vec<CatalogueRow>> {
        Box::pin(async move {
            let Some((service, id, _)) = self.admitted_device(call).await else {
                return Vec::new();
            };
            if workspace != id.to_string() {
                return Vec::new();
            }
            service.decision_rows(Some(workspace))
        })
    }

    fn params(&self, target: &RemoteActionTarget) -> Option<Vec<ActionParam>> {
        self.declaration(target).map(|action| action.params)
    }

    fn contract(&self, target: &RemoteActionTarget) -> Option<tilo_actions::ActionContract> {
        self.declaration(target).map(|action| action.contract)
    }

    fn offer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        query: &'a CatalogueQuery,
    ) -> Answering<'a, Vec<(CatalogueProvider, Vec<CatalogueRow>)>> {
        Box::pin(async move {
            if query.provider.as_deref().is_some_and(|p| p != pi::PROVIDER) {
                return Vec::new();
            }
            let Some((service, id, _)) = self.admitted_device(call).await else {
                return Vec::new();
            };
            let Some(provider) = service.provider(id, call.caller) else {
                return Vec::new();
            };
            vec![(provider, service.decision_rows(None))]
        })
    }

    fn answer<'a>(
        &'a self,
        call: WorkspaceCall<'a>,
        request: &'a InvokeRequest,
    ) -> Answering<'a, Result<Answered, ActionCallError>> {
        Box::pin(async move {
            let (service, id, owner) = self
                .admitted_device(call)
                .await
                .ok_or(ActionCallError::UnknownAction)?;
            let workspace = id.to_string();
            let tree = (request.target.provider == WORKSPACE_GOVERNANCE_PROVIDER)
                .then_some(workspace.as_str());
            service
                .decision(tree, &request.target)
                .ok_or(ActionCallError::UnknownAction)?;
            let snapshot = matches!(
                request.target.address.action.as_str(),
                pi::SNAPSHOT_OPTIONS | pi::SNAPSHOT_CONTEXT | pi::ASSESS
            );
            // A nested operation cannot borrow the host's identity. Revalidate
            // this same certificate and keep the run only for this decision.
            let certificate = call.certificate.ok_or(ActionCallError::UnknownAction)?;
            let owner = VerifiedOwner {
                person: owner,
                through: (self.certify)(call.caller, certificate).map_err(|why| {
                    if snapshot {
                        ActionCallError::UnknownAction
                    } else {
                        unavailable(why)
                    }
                })?,
            };
            if snapshot {
                let asked = Initiative::asked(id, call.caller)?;
                return snapshot::answer(&service, &asked, &owner, request)
                    .await
                    .map(Answered::Value);
            }
            service
                .proposing(id, call.caller, request, Some(&owner))
                .await
                .map(Answered::Value)
        })
    }
}

impl Decisions {
    fn declaration(&self, target: &RemoteActionTarget) -> Option<tilo_actions::ActionDescriptor> {
        let service = Initiative {
            inner: self.service.upgrade()?,
        };
        let workspace = match target.provider.as_str() {
            pi::PROVIDER => None,
            WORKSPACE_GOVERNANCE_PROVIDER => {
                let name = target
                    .address
                    .resource
                    .strip_prefix(&workspace_governance_resource(""))?;
                Some(name.split_once('/')?.0)
            }
            _ => return None,
        };
        service.decision(workspace, target)
    }
}

impl Initiative {
    // Publish the same owner actions by address for native clients and as
    // workspace/proposals for clients that discover resources through the tree.
    fn decision_rows(&self, workspace: Option<&str>) -> Vec<CatalogueRow> {
        let mut rows = self.rows_for(Asker::Person);
        // The client binds review, delivery and cancellation to this exact
        // provider. A generic workspace tree operation must never alias it.
        if workspace.is_none() {
            rows.extend(catalogue::snapshot_rows());
        }
        rows.into_iter()
            .filter(|row| row.resource.id == pi::PROPOSALS)
            .filter_map(|row| {
                let Some(workspace) = workspace else {
                    return Some(row);
                };
                let mut action = row.action?;
                action.address.resource =
                    workspace_governance_child(workspace, Some(pi::PROPOSALS));
                WORKSPACE_GOVERNANCE_KIND.clone_into(&mut action.resource_kind);
                if action.address.action == pi::LIST {
                    action
                        .contract
                        .tags
                        .push(tilo_actions::DOCUMENT_READ_TAG.to_owned());
                }
                let mut child = CatalogueRow::for_action(
                    WORKSPACE_GOVERNANCE_PROVIDER,
                    WORKSPACE_GOVERNANCE_PROVIDER,
                    action,
                );
                child.parent_resource = workspace_governance_resource(workspace);
                Some(child)
            })
            .collect()
    }

    fn decision(
        &self,
        workspace: Option<&str>,
        target: &RemoteActionTarget,
    ) -> Option<tilo_actions::api::ActionDescriptor> {
        self.decision_rows(workspace)
            .into_iter()
            .filter(|row| row.provider == target.provider)
            .filter_map(|row| row.action)
            .find(|action| action.address == target.address)
    }
}
