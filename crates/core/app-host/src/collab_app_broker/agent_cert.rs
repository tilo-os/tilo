//! Agents in the broker: a join on a member's own session, for an agent the workspace's record
//! lists, and the agent sessions agents work in. The agents are the workspace's: any member's
//! admitted device is a runner for one, and the agent acts for that member, capped, so the
//! workspace's grants decide what it does. Checked again on every revalidation, with whether the
//! agent session it works in still goes.

use super::{AdmittedJoinIdentity, AppBrokerState, roles};

impl AppBrokerState {
    /// The agent session `caller` works in, while it goes, by the session its caller names.
    /// `None` for a caller in no agent session.
    pub(super) fn agent_session_of(
        &self,
        caller: Option<&tilo_actions::remote::Caller>,
        workspace: &str,
    ) -> Option<Result<crate::services::GoingSession, String>> {
        let caller = caller?;
        let acting = caller.acting();
        let (session, agent) = acting
            .agent_session
            .as_ref()
            .zip(acting.member_id().filter(|member| member.is_agent()))?;
        // A turn this device's agent engine runs is a session the engine holds, not a connection
        // the person admitted: it goes while the turn's run does, which the engine ends with the
        // turn.
        if caller.is_engine_turn_here() {
            return Some(self.lists_agent(workspace, agent).and_then(|()| {
                caller
                    .execution_is_live()
                    .then(crate::services::GoingSession::default)
                    .ok_or_else(|| "the turn the agent answers is over".to_owned())
            }));
        }
        Some(self.turn_session_goes(workspace, agent, session.as_str()))
    }

    /// That the workspace lists `agent`, of its person, as active.
    fn lists_agent(
        &self,
        workspace: &str,
        agent: &tilo_member_types::MemberId,
    ) -> Result<(), String> {
        self.services
            .agents
            .as_deref()
            .ok_or("this host reads no workspace's agents")?
            .lists(workspace, agent)
            .then_some(())
            .ok_or_else(|| format!("the workspace lists no agent {}", agent.id()))
    }

    /// The session `session` of `agent`, while it answers a turn in `workspace`: the workspace
    /// lists the agent, of its person, and the turn goes.
    pub(super) fn turn_session_goes(
        &self,
        workspace: &str,
        agent: &tilo_member_types::MemberId,
        session: &str,
    ) -> Result<crate::services::GoingSession, String> {
        self.lists_agent(workspace, agent)?;
        self.services
            .agent_sessions
            .as_deref()
            .ok_or("this host serves no agent sessions")?
            .going(workspace, agent.id(), session)
            .ok_or_else(|| "the turn the agent answers is over".to_owned())
    }

    /// `caller`, working in an agent session, took the step `action` names in `app` on `provider`:
    /// the session's shell says what it is doing beside its face, and the app whose record it changed
    /// where the call names that app's records. Any other caller says nothing.
    pub(super) fn took_step(
        &self,
        caller: Option<&tilo_actions::remote::Caller>,
        app: &str,
        (action, step): (&str, Option<tilo_actions::StepKind>),
        provider: &str,
    ) {
        let Some(caller) = caller.filter(|caller| caller.acting().is_agent()) else {
            return;
        };
        let Some(session) = caller
            .acting()
            .agent_session
            .as_ref()
            .filter(|session| tilo_broker_core::services::is_agent_session(session.as_str()))
        else {
            return;
        };
        let Some(sessions) = self.services.agent_sessions.as_deref() else {
            return;
        };
        sessions.acting(
            session.as_str(),
            &tilo_broker_core::services::AgentStep {
                action: action.to_owned(),
                step,
                app: Some(app.to_owned()),
                changed: tilo_actions::remote::names_app(provider)
                    .then(|| (provider.to_owned(), String::new())),
            },
        );
    }

    /// That an agent working for its person on this device asks for `request` under the key
    /// its person certified for it, held to the bound its record keeps, checked as a host checks
    /// one ([`tilo_server_protocol::invocation::verify_agent_invocation`]) against the
    /// revocations the workspace's document records. Everyone else is admitted as they are.
    pub(super) fn signed_by_agent(
        &self,
        caller: &tilo_actions::remote::Caller,
        request: &tilo_actions::remote::InvokeRequest,
    ) -> Result<(), tilo_actions::remote::ActionCallError> {
        use tilo_actions::remote::ActionCallError;
        let (Some(person), Some(key)) = (caller.user_public_key(), caller.device_public_key())
        else {
            return Ok(());
        };
        if caller.roster_created_at().is_none() {
            return Ok(());
        }
        let refused = |reason: String| ActionCallError::Refused { reason };
        let workspace = caller.workspace().ok_or(ActionCallError::NotPermitted)?;
        // A sub-agent works under the key of the agent that heads its line.
        let agent = caller
            .approved_agent()
            .ok_or(ActionCallError::NotPermitted)?;
        let revocations = self
            .membership
            .as_ref()
            .and_then(|membership| membership.workspace_revocations(workspace))
            .ok_or_else(|| refused("this device holds no revocations of the workspace".into()))?;
        let cert = tilo_server_protocol::invocation::verify_agent_invocation(
            workspace,
            request,
            (person, agent, key),
            &revocations,
            tilo_clock::unix_now_ns(),
        )
        .map_err(|error| refused(format!("{}: {error}", error.code())))?;
        // A key its person's device made acts only as far as the record it read bounds it: one
        // whose bound nobody read is refused, never left unbounded.
        if cert.capabilities.agent.is_some() && caller.granted().is_empty() {
            return Err(refused(
                "the agent's bound was not read, so it may act on nothing".into(),
            ));
        }
        Ok(())
    }
}

/// Admit agent `agent_id`, listed in `workspace`, to join on the session of a
/// member running it. The workspace's record of its agents and the member's own
/// admission are the whole of it: the agent acts for that member, capped
/// ([`roles::agent_policy::ROLE_CAP`]), so the workspace's grants decide what
/// it does. A record that no
/// longer lists it refuses the join and every later revalidation of it.
///
/// A device the workspace caps runs an agent only under the grant its person's root signed for
/// that agent in this workspace ([`root_granted`]), and the agent stays within that device's
/// cap as well as its own.
pub(super) fn admit_listed_agent(
    roster: &dyn crate::services::AgentRoster,
    workspace: &str,
    admitted: &mut AdmittedJoinIdentity,
    agent_id: &str,
) -> Result<(), String> {
    tilo_peer_state::workspace_membership::valid_agent_id(agent_id)?;
    if admitted.verified.capped && !root_granted(admitted, workspace, agent_id) {
        return Err(format!(
            "the agent {agent_id} runs only on a member's own device, not on one the workspace caps"
        ));
    }
    // The agent the device's person runs: the record names it for them, not another person's
    // agent of the same id.
    let agent = tilo_member_types::MemberId::agent(agent_id, admitted.actor_key.clone());
    if !roster.lists(workspace, &agent) {
        return Err(roster.refusal(workspace, agent_id));
    }
    admitted.role = roles::agent_policy::role(admitted.role);
    admitted.agent_id = Some(agent_id.to_string());
    // A session one of its person's devices handed the agent is delegated; an agent acting on
    // its own key is not: it reads and changes what both its grants and its person's allow
    // (`resource_read::agent_person`).
    admitted.session_delegated = !admitted
        .certificate
        .iter()
        .chain(&admitted.agent_grant)
        .any(|key| tilo_member_types::is_key_agent(agent_id, &key.device_public_key));
    Ok(())
}

/// Whether `admitted` carries a grant its person's root signed, in force now, for the agent
/// `agent_id` in `workspace`: the person's yes, given when they let in the computer the agent
/// runs on, which is often no device of Tilo's and so one the workspace caps. An agent's key
/// is such a grant for the agent it is (`grant-<key>`, [`tilo_member_types::key_agent_id`]):
/// its person's root certified that very key for an agent, in the workspaces its scope reaches,
/// and every run of a key is one the workspace caps.
fn root_granted(admitted: &AdmittedJoinIdentity, workspace: &str, agent_id: &str) -> bool {
    admitted.agent_grant.as_ref().is_some_and(|grant| {
        let named = match &grant.capabilities.agent {
            Some(tilo_user_identity::AgentScope::Agent(scope)) => {
                scope.agent == agent_id
                    && tilo_workspace_service::workspace_access::granted_agent_key(grant, workspace)
            }
            Some(scope) => {
                tilo_member_types::is_key_agent(agent_id, &grant.device_public_key)
                    && grant.issuer.is_none()
                    && !grant.capabilities.stand_in
                    && !grant.capabilities.workspace_service
                    && grant.capabilities.records.is_none()
                    && scope.reaches(workspace)
            }
            None => false,
        };
        grant.user_public_key == admitted.verified.user_public_key
            && named
            && tilo_user_identity::verify_device_cert_at(grant, tilo_clock::unix_now_ns()).is_ok()
    })
}
