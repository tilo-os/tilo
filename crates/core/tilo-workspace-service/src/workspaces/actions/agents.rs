//! What an agent acting for a person may do of a workspace's governance and of
//! the server's own operations: the grants naming it in the workspace decide, at
//! the node an app's action of the same provider, kind and verb has
//! ([`AnswerScope::action`]), as for any action of an app. Its person sets them
//! for it as for any other action. Without one, the agent's delegation
//! answers ([`tilo_member_types::Acting::handed_preset`]), as it does where no
//! workspace is asked about: reading is allowed,
//! and whatever changes something waits for the person's yes, as the call's
//! asked record. The person's own checks follow,
//! the same their own page gets ([`Workspaces::authorize`]), so an agent never
//! does more than its person may.
//!
//! The person acting themselves is the person here, and so is a key they made
//! for their own programs ([`tilo_user_identity::DeviceCapabilities::server_key`]).

use std::sync::Arc;
use tilo_action_policy::ActingPolicy as _;

use serde_json::Value;
use tilo_action_policy::agent_answers::AnswerScope;
use tilo_action_policy::roles::{GOVERNANCE_KIND, governance};
use tilo_action_policy::{Answer, Context, Grant, Grantee, Party, WorkspacePolicy};
use tilo_action_types::ActionKind;
use tilo_actions::remote::asked::{AskedFacts, Fact};
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::workspaces::WorkspacesRequest;
use tilo_server_protocol::workspaces::{CREATE_WORKSPACE, ENTER_WORKSPACE, LIST_WORKSPACES};
use tilo_user_identity::DeviceCert;
use tilo_workspace_agent::WorkspaceAgents;

use super::super::authority::WorkspaceOp;
use super::Workspaces;

/// One action of a workspace's governance or of the server's own operations, as the
/// grants deciding an agent's call of it name it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Operation<'a> {
    /// The provider publishing it: the workspaces' or the server's own.
    pub provider: &'a str,
    /// The kind of resource it is on.
    pub kind: &'a str,
    pub action: &'a str,
    /// Reading, an undoable change or one that reaches beyond the document.
    pub effect: ActionKind,
    /// What the person reads it as when they are asked.
    pub label: &'a str,
    /// Whether its contract declares that a call of it is confirmed before it runs: an
    /// agent's waits for its person's yes, whatever its grants answer.
    pub confirms: bool,
}

/// Whether `caller`, on the device `certificate` certifies, is that device's
/// person in `workspace` (the account where `None`): acting themselves, or
/// through a key they made for their own programs that reaches it. A key of
/// theirs for one workspace is them there and nowhere else.
pub(crate) fn is_the_person(
    caller: &Caller,
    certificate: &DeviceCert,
    workspace: Option<WorkspaceId>,
) -> bool {
    let reaches = match workspace {
        Some(workspace) => certificate.capabilities.own_key_in(&workspace.to_string()),
        None => certificate.capabilities.own_key_in("all"),
    };
    caller.acting().is_person()
        || (reaches && caller.device_public_key() == Some(&certificate.device_public_key))
}

/// Whether the certificate `certificate`, which `caller`'s person signed for the agent acting
/// through it, grants it `operation` of the server itself (`workspace` `None`): their signature
/// is their yes, so the agent is not asked again for it. An agent's grant that reaches all of
/// its person's workspaces makes workspaces ([`tilo_user_identity::AgentScope::makes_workspaces`]);
/// no certificate grants anything else of the server's own operations, which still ask.
fn certificate_grants(
    caller: &Caller,
    certificate: &DeviceCert,
    workspace: Option<WorkspaceId>,
    operation: &Operation<'_>,
) -> bool {
    let its_own = caller.device_public_key() == Some(&certificate.device_public_key)
        && caller.user_public_key() == Some(&certificate.user_public_key)
        && certificate.capabilities.agent_grant_holds();
    let makes = matches!(
        operation.action,
        tilo_server_protocol::workspaces::CREATE_OWN_WORKSPACE | CREATE_WORKSPACE
    ) && certificate
        .capabilities
        .agent
        .as_ref()
        .is_some_and(tilo_user_identity::AgentScope::makes_workspaces);
    workspace.is_none() && its_own && makes
}

/// Whether `caller` acts for the person of its device: that person, or an
/// agent of theirs. A bot acts for nobody here.
pub(crate) fn acts_for_its_person(caller: &Caller) -> bool {
    caller.acting().is_person() || caller.acting().is_agent()
}

/// What decides an agent's calls in one workspace: the grants there naming it,
/// the bound the workspace's list of its agents keeps for it, as its person set
/// it under Agents, and its delegation. Asked in no workspace, or in one not
/// hosted here, its delegation alone.
pub(crate) struct AgentGrants {
    /// The agent: its id and the person its certificate chains to, whose grants alone reach
    /// it. `None` may do nothing here.
    agent: Option<tilo_member_types::MemberId>,
    workspace: String,
    policy: Option<Arc<WorkspacePolicy>>,
    granted: Vec<Grant>,
}

impl AgentGrants {
    /// The party the agent is decided by here: its person's, bounded by the rules on the agent
    /// and what it was handed. `None` where it may do nothing here.
    #[cfg(feature = "files")]
    pub(crate) fn party(&self) -> Option<Party<'_>> {
        let (agent, person) = self
            .agent
            .as_ref()
            .and_then(tilo_member_types::MemberId::as_agent)?;
        let policy = self.policy.as_deref()?;
        Some(
            policy
                .party_of_agent(agent, person.as_str())
                .with_grants(&self.granted),
        )
    }

    const NONE: Self = Self {
        agent: None,
        workspace: String::new(),
        policy: None,
        granted: Vec::new(),
    };

    /// The answer for `operation` at `now`, Unix nanoseconds.
    pub(crate) fn answer(&self, operation: &Operation<'_>, now: u64) -> Answer {
        let Some((agent, person)) = self
            .agent
            .as_ref()
            .and_then(tilo_member_types::MemberId::as_agent)
        else {
            return Answer::Deny;
        };
        let node = AnswerScope::action(operation.provider, operation.kind, operation.action)
            .node(&self.workspace);
        let cx = Context::at_time(super::super::system_time(now));
        self.policy
            .as_deref()
            .map_or_else(
                || Party::new(vec![Grantee::agent(agent, person.clone())], &[]),
                |policy| policy.party_of_agent(agent, person.as_str()),
            )
            .with_grants(&self.granted)
            .decide(&node, operation.effect, &cx)
            .answer
    }
}

impl Workspaces {
    /// What decides `caller`'s agent's calls in the workspace `workspace_id`
    /// carries. An agent of a device the workspace does not hold may do
    /// nothing there.
    pub(crate) async fn agent_grants(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
    ) -> AgentGrants {
        let acting = caller.acting();
        let Some(agent) = acting.member_id().filter(|member| member.is_agent()) else {
            return AgentGrants::NONE;
        };
        let hosted = match workspace_id {
            Some(id) => self.held(id).await,
            None => None,
        };
        let (Some(hosted), Some(device)) = (hosted, caller.device_public_key()) else {
            return AgentGrants {
                agent: Some(agent.clone()),
                workspace: String::new(),
                policy: None,
                granted: [acting.handed_preset(""), caller.granted()].concat(),
            };
        };
        let now = tilo_clock::unix_now_ns();
        let member = hosted
            .lock()
            .await
            .peer()
            .permissions(*device, super::super::system_time(now));
        let Ok(member) = member else {
            return AgentGrants::NONE;
        };
        let workspace = member.policy.workspace.clone();
        let mut granted = acting.handed_preset(&workspace);
        granted.extend(caller.granted());
        // The approval its person signed is the key's own grant: what the workspace hands the
        // agent a key acts as (its certificate names it).
        granted.extend(member.granted.iter().cloned());
        AgentGrants {
            agent: Some(agent.clone()),
            workspace,
            policy: Some(member.policy),
            granted,
        }
    }

    /// The resource `document` of `app` in `workspace` as this server holds it,
    /// read as `R`; `None` where the workspace has none.
    ///
    /// # Errors
    /// The workspace is not hosted here, or the resource does not read as `R`.
    pub async fn read_resource<R: tilo_resource::Resource>(
        &self,
        workspace: &str,
        (app, document): (&str, &str),
    ) -> Result<Option<R::State>, String> {
        let Some(bytes) = self
            .resource_document(workspace, app, document)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Ok(None);
        };
        read_resource_bytes::<R>((workspace, document), &bytes).map(Some)
    }

    /// What `workspace`'s list of its agents calls the agent `agent`, when it names it: the name
    /// its person reads, which a question it asks is put under. `None` while the list does not
    /// name it, or cannot be read.
    pub async fn agent_name(&self, workspace: &str, agent: &str) -> Option<String> {
        let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        let agents = self
            .read_resource::<WorkspaceAgents>(workspace, (tilo_workspace_agent::OWNER, &list))
            .await
            .ok()??;
        let named = agents
            .agents
            .find(&tilo_resource::Id::from_raw(agent.to_owned()))?;
        let name = named.name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    /// Why `caller`, an agent's key ([`tilo_member_types::key_agent_id`]), does not act in its
    /// workspace, as its client reads it: the workspace's record of its agents, as this device
    /// follows it ([`FollowedAgents`]), does not list its agent active for its person. `None`
    /// for a caller that is no agent's key, and for one whose agent the record lists. Refused,
    /// never let through, on a device that follows no list of agents.
    #[cfg(feature = "apps")]
    pub(crate) fn key_agent_refusal(&self, caller: &Caller) -> Option<String> {
        use tilo_broker_core::services::AgentRoster as _;
        let agent = key_agent(caller)?;
        let followed = self
            .inner
            .followed_agents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .upgrade();
        let Some(followed) = followed else {
            // Only a device that runs agents follows its workspaces' agents, from its start:
            // one that follows none never takes an agent's call.
            return Some(
                "this device doesn't run agents, so no agent's key acts through it".into(),
            );
        };
        let (Some(workspace), Some(person)) =
            (caller.workspace(), caller.acting().acted_for_person())
        else {
            return Some(followed.refusal("", agent));
        };
        let member = tilo_member_types::MemberId::agent(agent, person);
        followed.admits(workspace, &member).err()
    }

    /// Read `workspace`'s list of its agents again where this device's own write of `app`'s
    /// record `record` was that list, before the write answers: the follower's next answer is
    /// the list as written ([`FollowedAgents`]).
    #[cfg(feature = "apps")]
    pub(crate) async fn read_wrote_agents(&self, workspace: &str, app: &str, record: &str) {
        let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        if app != tilo_workspace_agent::OWNER
            || (record != list
                && tilo_resource_store::content_resource(record).is_none_or(|(_, id)| id != list))
        {
            return;
        }
        let followed = self
            .inner
            .followed_agents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .upgrade();
        if let Some(followed) = followed {
            followed.read(self, workspace.to_owned()).await;
        }
    }

    /// The agents that work in `workspace`, as its list of its agents names them, each with the
    /// person it acts for: whom a broker admits as an agent there. None while the list does not
    /// exist or cannot be read.
    #[cfg(feature = "apps")]
    pub async fn listed_agents(
        &self,
        workspace: &str,
    ) -> Vec<tilo_broker_core::services::ListedAgent> {
        self.read_listed_agents(workspace).await.unwrap_or_default()
    }

    /// [`Self::listed_agents`], `None` when the list cannot be read: an empty list is one that
    /// names no agent, never one that was not read.
    #[cfg(feature = "apps")]
    async fn read_listed_agents(
        &self,
        workspace: &str,
    ) -> Option<Vec<tilo_broker_core::services::ListedAgent>> {
        self.read_agents(workspace).await.map(|(listed, _)| listed)
    }

    /// The agents `workspace`'s list names active, and those it names paused or retired, by id:
    /// `None` when the list cannot be read.
    #[cfg(feature = "apps")]
    async fn read_agents(
        &self,
        workspace: &str,
    ) -> Option<(
        Vec<tilo_broker_core::services::ListedAgent>,
        std::collections::HashMap<String, Stopped>,
    )> {
        let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        let agents = self
            .read_resource::<WorkspaceAgents>(workspace, (tilo_workspace_agent::OWNER, &list))
            .await
            .ok()?;
        let listed = agents
            .iter()
            .flat_map(WorkspaceAgents::active)
            .map(|agent| tilo_broker_core::services::ListedAgent {
                id: agent.id.0.as_str().to_owned(),
                name: agent.name.clone(),
                avatar: agent.avatar.clone(),
                acts_for: agent.acts_for.clone(),
            })
            .collect();
        let stopped = agents
            .iter()
            .flat_map(|agents| agents.agents.iter())
            .filter_map(|agent| {
                let stopped = if agent.is_paused() {
                    Stopped::Paused
                } else if agent.is_retired() {
                    Stopped::Retired
                } else {
                    return None;
                };
                Some((agent.id.0.as_str().to_owned(), stopped))
            })
            .collect();
        Some((listed, stopped))
    }

    /// Whether the agent `agent` still works in `workspace`: the workspace's list of its
    /// agents names it and it is not retired.
    pub async fn agent_is_active(&self, workspace: &str, agent: &str) -> bool {
        let list = collab_types::workspace_document_id(tilo_workspace_agent::KIND);
        matches!(
            self.read_resource::<WorkspaceAgents>(
                workspace,
                (tilo_workspace_agent::OWNER, &list)
            )
            .await,
            Ok(Some(agents))
                if agents
                    .agents
                    .find(&tilo_resource::Id::from_raw(agent.to_owned()))
                    .is_some_and(tilo_workspace_agent::Agent::is_active)
        )
    }

    /// Let `caller`, on the device `certificate` certifies, take `operation`
    /// in the workspace `workspace_id` carries (`None`: asked of the server
    /// itself), with `arguments`: at once for its person, and for their agent
    /// as its grants answer, asking the person first where they say so.
    ///
    /// # Errors
    /// A bot, an agent its grants refuse, or one its person did not allow.
    pub(crate) async fn admit_operation(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        certificate: &DeviceCert,
        operation: &Operation<'_>,
        (arguments, approved): (&serde_json::Map<String, Value>, bool),
    ) -> Result<(), ActionCallError> {
        // A workspace's deletion ends every member's copy of it, which only a device of the
        // person's own signs: a key they made for their programs acts as them, and still asks
        // them, so the device they answer on signs it.
        let the_person = is_the_person(caller, certificate, workspace_id);
        if the_person
            && (certificate.signs_endings()
                || operation.action != tilo_server_protocol::workspaces::DELETE_WORKSPACE)
        {
            return Ok(());
        }
        if !the_person && caller.acting().agent_id().is_none() {
            return Err(ActionCallError::UnknownAction);
        }
        let now = tilo_clock::unix_now_ns();
        let granted = !the_person
            && match self
                .agent_grants(workspace_id, caller)
                .await
                .answer(operation, now)
            {
                Answer::Allow => true,
                Answer::Deny => {
                    return Err(ActionCallError::Refused {
                        reason: format!(
                            "this agent may not {} here; its person allows it in the workspace's \
                             settings, under Agents",
                            operation.label.to_lowercase()
                        ),
                    });
                }
                Answer::Ask => certificate_grants(caller, certificate, workspace_id, operation),
            };
        // What its contract has confirmed first waits for the person's yes, whatever the agent's
        // grants allow it.
        if approved || (granted && !operation.confirms) {
            return Ok(());
        }
        // A delete is on the workspace it deletes, not the one it was asked in: the person
        // reads which one goes.
        let named = arguments
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|_| operation.action == tilo_server_protocol::workspaces::DELETE_WORKSPACE)
            .and_then(WorkspaceId::parse);
        let place = match named.or(workspace_id) {
            Some(id) => self.workspace_name(id).await,
            None => None,
        };
        let shown = |value: &Value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        };
        Err(ActionCallError::asks(AskedFacts {
            on: Some(place.unwrap_or_else(|| "your workspaces".into())),
            // An argument of named values (a workspace's labels) shows each of them on its own.
            facts: arguments
                .iter()
                .flat_map(|(name, value)| match value {
                    Value::Object(named) => named
                        .iter()
                        .map(|(each, value)| Fact::new(format!("{name}: {each}"), shown(value)))
                        .collect(),
                    _ => vec![Fact::new(name.clone(), shown(value))],
                })
                .collect(),
            verb: operation.label.to_lowercase(),
            destructive: operation.confirms,
            ..AskedFacts::by(crate::workspaces::asking::asked_by(caller))
        }))
    }
}

/// Each request a page asks ([`WorkspacesRequest`]), by its name, as the
/// action asked of the server itself (`true`) or of the workspaces it is: an agent's grant
/// for the one is its grant for the other.
const PAGE_ACTIONS: [(&str, bool, &str); 19] = [
    ("List", true, LIST_WORKSPACES),
    ("Create", true, CREATE_WORKSPACE),
    ("Place", true, CREATE_WORKSPACE),
    ("Enter", true, ENTER_WORKSPACE),
    ("Invite", false, tilo_actions::remote::WORKSPACE_INVITE),
    ("PreAdmit", false, tilo_actions::remote::WORKSPACE_INVITE),
    ("Cancel", false, super::CANCEL_INVITATION),
    ("Pending", false, super::INVITATIONS),
    ("WaitList", false, super::WAIT_LIST),
    ("Unlist", false, super::UNLIST),
    ("MailInvite", false, super::MAIL_INVITATION),
    ("Notices", false, MEMBERS_READ.action),
    ("Permits", false, MEMBERS_READ.action),
    ("Name", false, super::NAME),
    ("Rename", false, governance::RENAME),
    ("Servers", false, super::SERVERS),
    ("AddServer", false, super::ADD_SERVER),
    ("RemoveServer", false, super::REMOVE_SERVER),
    // The change's own action is taken from the change ([`Workspaces::admit_page`]): setting a
    // member's role is not defining one of the workspace's own.
    ("EditRoles", false, governance::SET_ROLE),
];

/// The read of the workspace's members (`tilo.workspace/members`) as an agent's
/// grants decide it: what the workspace tells its people, and what each may do, are read under it.
pub(crate) const MEMBERS_READ: Operation<'static> = Operation {
    provider: tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER,
    kind: tilo_resource_store::WORKSPACE_MEMBERS_KIND,
    action: "read",
    effect: ActionKind::Read,
    label: "Read the workspace's members",
    confirms: false,
};

/// The action `action` of the server itself (`own`) or of the workspaces, as the grants
/// deciding an agent's call of it name it: as its verb is published, and
/// what no verb publishes as the workspace's governance all the same.
fn operation_of(own: bool, action: &'static str) -> Operation<'static> {
    let (publisher, verb) = if own {
        let verb = super::host::ACCOUNT_VERBS
            .iter()
            .map(|(verb, _)| verb)
            .find(|verb| verb.id == action);
        (super::host::ACCOUNT, verb)
    } else {
        let verb = super::VERBS.iter().find(|verb| verb.id == action);
        (super::PERMISSIONS, verb)
    };
    verb.map_or_else(
        || Operation {
            provider: publisher.provider,
            kind: publisher.kind,
            action,
            effect: GOVERNANCE_KIND,
            label: action,
            confirms: super::confirms(action, GOVERNANCE_KIND),
        },
        |verb| verb.operation(publisher),
    )
}

impl Workspaces {
    /// Let `caller`, on `device`, have the page request `request` answered:
    /// what the same action asked of the workspaces or the server would let it
    /// ([`Self::admit_operation`]), `approved` being its person's yes to the
    /// call it waits in.
    ///
    /// # Errors
    /// Why not, as the page reads a refusal; one that waits for the person
    /// answers [`ActionCallError::ConfirmationRequired`], which the dispatch
    /// keeps as the record they are shown.
    pub async fn admit_page(
        &self,
        device: &DeviceCert,
        caller: &Caller,
        request: &WorkspacesRequest,
        approved: bool,
    ) -> Result<(), ActionCallError> {
        // The request is its name, with its fields under it: what the person
        // reads of it is its text, and the people it names by their key.
        let asked = serde_json::to_value(request).unwrap_or_default();
        let (name, fields) = match &asked {
            Value::Object(asked) => asked
                .iter()
                .next()
                .map_or(("", Value::Null), |(name, fields)| {
                    (name.as_str(), fields.clone())
                }),
            Value::String(name) => (name.as_str(), Value::Null),
            _ => ("", Value::Null),
        };
        let workspace_id = fields
            .get("workspace")
            .or_else(|| fields.pointer("/grant/workspace"))
            .and_then(Value::as_str)
            .and_then(WorkspaceId::parse);
        if is_the_person(caller, device, workspace_id) {
            return Ok(());
        }
        let Some(&(_, own, action)) = PAGE_ACTIONS.iter().find(|(page, ..)| *page == name) else {
            return Err(ActionCallError::refused(format!(
                "an agent does not ask for {name} here"
            )));
        };
        // What the person's own checks refuse is refused before they are
        // asked about it.
        self.check_page(device, request)
            .await
            .map_err(|refused| ActionCallError::refused(refused.to_string()))?;
        let operation = match request {
            WorkspacesRequest::EditRoles { change, .. } => operation_of(false, change.action()),
            WorkspacesRequest::Notices { .. } | WorkspacesRequest::Permits { .. } => MEMBERS_READ,
            _ => operation_of(own, action),
        };
        let arguments = fields
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| match value {
                Value::String(_) => Some((name.clone(), value.clone())),
                Value::Array(bytes) if bytes.len() == 32 && name.ends_with("public_key") => {
                    let key: Vec<u8> = bytes
                        .iter()
                        .filter_map(|byte| u8::try_from(byte.as_u64()?).ok())
                        .collect();
                    Some((name.clone(), Value::String(hex::encode(key))))
                }
                _ => None,
            })
            .collect();
        self.admit_operation(
            workspace_id,
            caller,
            device,
            &operation,
            (&arguments, approved),
        )
        .await
    }
}

/// Making a workspace, as a page asks for it.
const CREATING: WorkspaceOp<'static> =
    WorkspaceOp::Host(crate::service_authority::ServiceOperation::CreateWorkspace);

impl Workspaces {
    /// The person's own checks of the page request `request` by `device`, as
    /// the request makes them when it is carried out:
    /// the role an invitation gives, making a workspace, the governance
    /// action an invitation's or the workspace's name's change is decided by,
    /// and a role change, which its own change decides.
    async fn check_page(
        &self,
        device: &DeviceCert,
        request: &WorkspacesRequest,
    ) -> Result<(), super::super::CollaborationError> {
        use WorkspacesRequest as Asked;
        let (workspace, op) = match request {
            Asked::Invite {
                workspace,
                role,
                administrator,
                ..
            } => (Some(workspace), WorkspaceOp::admit(*role, *administrator)),
            Asked::Create { .. } | Asked::Place { .. } => (None, CREATING),
            Asked::Cancel { workspace, .. }
            | Asked::Unlist { workspace, .. }
            | Asked::MailInvite { workspace, .. } => {
                (Some(workspace), WorkspaceOp::Govern(governance::ADD_MEMBER))
            }
            Asked::EditRoles {
                workspace, change, ..
            } => (Some(workspace), WorkspaceOp::Change(change)),
            _ => return Ok(()),
        };
        self.check_now(device, workspace.map(String::as_str), op)
            .await
    }
}

#[cfg(test)]
pub(super) mod tests;

pub(in crate::workspaces) fn read_resource_bytes<R: tilo_resource::Resource>(
    (workspace, id): (&str, &str),
    bytes: &[u8],
) -> Result<R::State, String> {
    let mut doc = automerge::AutoCommit::load(bytes).map_err(|error| error.to_string())?;
    tilo_resource::founding::bring_up_resource::<R>(workspace, id, &mut doc)
        .map_err(|error| format!("bring the resource up to version {}: {error}", R::VERSION))?;
    R::read(&doc).map_err(|error| error.to_string())
}

/// The agent `caller` is when it is an agent's key, the agent its person's root certified that
/// very key as ([`tilo_member_types::key_agent_id`]): what the workspace's record must list for
/// it to act. `None` for any other caller.
#[cfg(feature = "apps")]
pub(crate) fn key_agent(caller: &Caller) -> Option<&str> {
    let agent = tilo_member_types::bare_agent_id(caller.acting().agent_id()?);
    tilo_member_types::is_key_agent(agent, caller.device_public_key()?).then_some(agent)
}

/// The agent a run is and the person it acts for, as the workspace's list must name them for it
/// to go on: the agent's own caller, whichever key it acts under. `None` for a person's run.
#[cfg(feature = "apps")]
fn run_agent(caller: &Caller) -> Option<(&str, &str)> {
    let agent = tilo_member_types::bare_agent_id(caller.acting().agent_id()?);
    Some((agent, caller.acting().acted_for_person()?))
}

/// Why no agent acts while this device reads its workspace's list of agents again.
#[cfg(feature = "apps")]
const REREADING: &str =
    "this device is reading the workspace's agents again after a change; try again in a moment";

/// A workspace's agents, as its list names them.
#[cfg(feature = "apps")]
type AgentsList = Vec<tilo_broker_core::services::ListedAgent>;

/// Why no agent acts while this device could not read its workspace's list of agents.
#[cfg(feature = "apps")]
const UNREAD: &str =
    "this device couldn't read the workspace's agents, so no agent acts through it until it can";

/// Why an agent the workspace's list does not name at all does not act there.
#[cfg(feature = "apps")]
fn unlisted(agent: &str) -> String {
    format!("the workspace keeps no active agent {agent}")
}

/// The agents each workspace held here records, as its list was last read, kept current by
/// [`FollowedAgents::follow`]: what answers a caller that cannot wait on the workspaces. A list
/// read before a write of it began is behind, and names no agent until it is read again: an agent
/// retired is refused at once, one added waits for the read.
#[cfg(feature = "apps")]
pub struct FollowedAgents {
    workspaces: super::super::WeakWorkspaces,
    /// Each workspace's list as last read, with how many writes of it had begun then: `None`
    /// when it could not be read.
    lists: std::sync::Mutex<std::collections::HashMap<String, (u64, Option<AgentsList>)>>,
    /// The agents each workspace's list names but not active, as last read: why one of them
    /// does not act ([`Stopped`]).
    stopped: std::sync::Mutex<
        std::collections::HashMap<String, std::collections::HashMap<String, Stopped>>,
    >,
}

/// Why an agent the workspace's list names does not act there.
#[cfg(feature = "apps")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// One of the workspace's people paused it: it acts again once they let it work again.
    Paused,
    /// It was taken out of the workspace, which is final: its id comes back for nobody.
    Retired,
}

#[cfg(feature = "apps")]
impl Stopped {
    /// What the client of an agent stopped so reads on every call it makes.
    fn words(self) -> &'static str {
        match self {
            Self::Paused => {
                "this agent is paused, so it can't act in this workspace until one of the \
                 workspace's people lets it work again in Settings, under Agents"
            }
            Self::Retired => {
                "this agent was taken out of the workspace and can't act there again; to have \
                 this program act there, give it a new agent key"
            }
        }
    }
}

#[cfg(feature = "apps")]
impl FollowedAgents {
    /// The agents `workspaces` record, read once [`Self::follow`] runs.
    #[must_use]
    pub fn new(workspaces: &Workspaces) -> Arc<Self> {
        let followed = Arc::new(Self {
            workspaces: workspaces.downgrade(),
            lists: std::sync::Mutex::default(),
            stopped: std::sync::Mutex::default(),
        });
        // What an agent's key's every call is admitted on ([`Workspaces::key_agent_refusal`]).
        *workspaces
            .inner
            .followed_agents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::downgrade(&followed);
        followed
    }

    /// Whether a write of `workspace`'s list began since it was last read, or it was never read:
    /// what it names is being read again.
    fn behind(&self, workspace: &str) -> bool {
        let Some(workspaces) = self.workspaces.upgrade() else {
            return false;
        };
        let written = workspaces.agents_written(workspace);
        self.lists
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(workspace)
            .is_none_or(|(read_at, _)| *read_at != written)
    }

    /// The agents `workspace`'s list names, as last read, when no write of it began since; none
    /// otherwise.
    #[must_use]
    pub fn listed(&self, workspace: &str) -> Vec<tilo_broker_core::services::ListedAgent> {
        let Some(workspaces) = self.workspaces.upgrade() else {
            return Vec::new();
        };
        let written = workspaces.agents_written(workspace);
        match self
            .lists
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(workspace)
        {
            Some((read_at, Some(listed))) if *read_at == written => listed.clone(),
            _ => Vec::new(),
        }
    }

    /// Read `workspace`'s list now and keep it, unless a read begun after this one kept it first;
    /// the runs of every agent it does not name active end, each with why
    /// ([`Workspaces::end_callers`]). A list that cannot be read names no agent until it reads,
    /// and ends no run.
    async fn read(&self, workspaces: &Workspaces, workspace: String) {
        // Counted before the read: a write that begins while it reads leaves it behind.
        let read_at = workspaces.agents_written(&workspace);
        let read = workspaces.read_agents(&workspace).await;
        let behind = |lists: &std::collections::HashMap<String, (u64, _)>| {
            lists
                .get(&workspace)
                .is_some_and(|(kept_at, _)| *kept_at > read_at)
        };
        {
            let mut lists = self
                .lists
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if behind(&lists) {
                return;
            }
            // Why an agent stopped is kept with the list that stops it, so a refusal never says
            // less than the list it refuses by.
            if let Some((_, stopped)) = &read {
                self.stopped
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(workspace.clone(), stopped.clone());
            }
            let listed = read.as_ref().map(|(listed, _)| listed.clone());
            lists.insert(workspace.clone(), (read_at, listed));
        }
        let Some((listed, stopped)) = read else {
            return;
        };
        // Where the list's change lands here, whichever device wrote it, the runs of an agent it
        // no longer names end with it: an agent paused or taken out makes no further call, and
        // none waits for its next call to find it gone.
        if let Some(id) = WorkspaceId::parse(&workspace) {
            workspaces.end_callers(Some(id), &|caller| {
                let (agent, person) = run_agent(caller)?;
                let named = |listed: &tilo_broker_core::services::ListedAgent| {
                    listed.id == agent && listed.acts_for == person
                };
                (!listed.iter().any(named)).then(|| {
                    stopped
                        .get(agent)
                        .map_or_else(|| unlisted(agent), |stopped| stopped.words().to_owned())
                })
            });
        }
    }

    /// Read every workspace's list now, one again on each write to it, and every one again when
    /// a workspace comes to be held here or a write went by unread; until the workspaces or this
    /// are gone. Spawned on the runtime the workspaces run on.
    pub async fn follow(self: Arc<Self>) {
        let following = Arc::downgrade(&self);
        drop(self);
        let Some(workspaces) = following
            .upgrade()
            .and_then(|followed| followed.workspaces.upgrade())
        else {
            return;
        };
        let mut writes = workspaces.document_writes();
        let mut holds = workspaces.holds_changed();
        holds.borrow_and_update();
        drop(workspaces);
        let mut every = true;
        let mut written = None::<String>;
        loop {
            let Some(followed) = following.upgrade() else {
                return;
            };
            let Some(workspaces) = followed.workspaces.upgrade() else {
                return;
            };
            let read = if every {
                workspaces
                    .ids()
                    .await
                    .into_iter()
                    .map(|workspace| workspace.to_string())
                    .collect()
            } else {
                written.take().into_iter().collect::<Vec<_>>()
            };
            for workspace in read {
                followed.read(&workspaces, workspace).await;
            }
            drop((workspaces, followed));
            every = false;
            tokio::select! {
                write = writes.recv() => match write {
                    Ok(write) if write.is_agents_list() => {
                        written = Some(write.workspace);
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => every = true,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                },
                changed = holds.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    every = true;
                }
            }
        }
    }
}

#[cfg(feature = "apps")]
impl tilo_broker_core::services::AgentRoster for FollowedAgents {
    fn listed(&self, workspace: &str) -> Vec<tilo_broker_core::services::ListedAgent> {
        FollowedAgents::listed(self, workspace)
    }

    fn refusal(&self, workspace: &str, agent: &str) -> String {
        let agent = tilo_member_types::bare_agent_id(agent);
        if self.behind(workspace) {
            return REREADING.to_owned();
        }
        let unread = self
            .lists
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(workspace)
            .is_some_and(|(_, listed)| listed.is_none());
        if unread {
            return UNREAD.to_owned();
        }
        self.stopped
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(workspace)
            .and_then(|stopped| stopped.get(agent))
            .map_or_else(|| unlisted(agent), |stopped| stopped.words().to_owned())
    }
}
