//! The agents a workspace keeps, and the sessions they work in: an MCP client's connection.

/// The prefix of an agent session's id: the desktop names each session beneath it by an id of its
/// own.
pub const AGENT_SESSION_PREFIX: &str = "so.tilo.session/agent-session/";

/// Whether `id` names an agent session: [`AGENT_SESSION_PREFIX`] and one plain id.
#[must_use]
pub fn is_agent_session(id: &str) -> bool {
    id.strip_prefix(AGENT_SESSION_PREFIX).is_some_and(|id| {
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// One agent member as the workspace's record of its agents names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedAgent {
    pub id: String,
    pub name: String,
    /// The picture it wears wherever an author is shown, as a `data:` URL; none shows its
    /// initials.
    pub avatar: Option<String>,
    /// The person the agent acts for.
    pub acts_for: String,
}

/// The agents a workspace keeps, as its own record of them names them (`chat.agent`): an agent
/// works here because the record names the person it acts for, and that person's session its
/// device joins on.
pub trait AgentRoster: Send + Sync {
    /// Whether the workspace's record names `agent` active in `workspace`: its id, acting for
    /// its person. Another person's agent of the same id is another agent.
    fn lists(&self, workspace: &str, agent: &tilo_member_types::MemberId) -> bool {
        agent.as_agent().is_some_and(|(id, person)| {
            self.listed(workspace)
                .iter()
                .any(|listed| listed.id == id && listed.acts_for == person.as_str())
        })
    }
    /// The active agents the workspace's record names: its agent members.
    fn listed(&self, workspace: &str) -> Vec<ListedAgent>;
    /// Why `agent` does not act in `workspace`, as its client reads it, where [`Self::lists`]
    /// does not list it: paused, taken out, or never listed. Every refusal of an agent that is not
    /// listed says this, on its first call and every call after.
    fn refusal(&self, workspace: &str, agent: &str) -> String {
        let _ = workspace;
        format!("the workspace keeps no active agent {agent}")
    }
    /// That `agent` acts in `workspace`: [`Self::lists`] lists it, and otherwise why not, in the
    /// words of [`Self::refusal`]. The one answer every admission of an agent asks.
    ///
    /// # Errors
    /// The workspace does not list `agent` active for its person.
    fn admits(&self, workspace: &str, agent: &tilo_member_types::MemberId) -> Result<(), String> {
        if self.lists(workspace, agent) {
            return Ok(());
        }
        Err(self.refusal(
            workspace,
            agent.as_agent().map_or_else(|| agent.id(), |(id, _)| id),
        ))
    }
    /// What `agent` may spend on the day its person counts: the limit its
    /// person set and what it spent of it. `None` where this host reads no
    /// such record, and then the agent works unmetered.
    fn spend(&self, workspace: &str, agent: &str) -> Option<runtime_collab::AgentSpend> {
        let _ = (workspace, agent);
        None
    }
}

/// The agent sessions a host serves: each MCP connection the person admitted, for as long as it
/// lasts.
pub trait AgentSessions: Send + Sync {
    /// The session `session` of `agent` in `workspace`, while it goes.
    fn going(&self, workspace: &str, agent: &str, session: &str) -> Option<GoingSession>;
    /// Keep `grant`, the person's "allow" for every later step like the one
    /// `session` asked about, for as long as the session lasts.
    fn keep_answer(&self, session: &str, grant: tilo_action_policy::Grant);
    /// `session` took `step`: what its workspace says it is doing beside its face, and the record
    /// it changed where it changed one. A host that shows no session does nothing.
    fn acting(&self, session: &str, step: &AgentStep) {
        let _ = (session, step);
    }
}

/// One step an agent session took, as its workspace says it beside its face.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentStep {
    /// The action's name in the catalogue ("Replace text at a place"); the action's id where the
    /// catalogue names none.
    pub action: String,
    /// The kind of step the action declares.
    pub step: Option<tilo_actions::StepKind>,
    /// The app it acts in, when its provider says which one.
    pub app: Option<String>,
    /// The record it changed, as the app that keeps it and the record: what taking its work back
    /// undoes. `None` where its action changes no record of an app.
    pub changed: Option<(String, String)>,
}

/// An agent session while it goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoingSession {
    /// The other device of the person's that the connection came from; `None`
    /// for a program on this device.
    pub origin: Option<tilo_actions::InvokerDevice>,
    /// What the person allowed it for every later step like the one it asked about.
    pub answers: Vec<tilo_action_policy::Grant>,
}
