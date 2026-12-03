//! What a turn of a person's own assistant is told of their other workspaces.
//!
//! A person's assistant lives in the workspace that is theirs alone, and a turn of it reaches
//! that workspace's resources and nothing of any other workspace. [`TurnElsewhere`] is the
//! one way past that, a provider of the turn's own ([`TurnProvider`]): it lists the other
//! workspaces its person is a member of on this server, each with whether the assistant may
//! read there. It reads nothing in any of them and changes nothing anywhere.
//!
//! Whom it answers, decided again at every call:
//!
//! - a turn this server carries out ([`Workspaces::asked_turn`]): never a sub-agent's,
//!   and an agent the workspace's answers name the action for ([`agent_policy_allows`]);
//! - in a workspace that is its person's own: one this server keeps as theirs
//!   ([`Workspaces::owns`]), or, on a server that keeps none for people, one they are the
//!   owner of;
//! - where they are the only member not removed. Whoever is in that workspace holds the
//!   conversation, so from the moment somebody else is, a call is refused in words that say
//!   why. A turn of theirs that begins after that is still named the list where this server
//!   keeps the workspace as theirs, so that its call says so. On a server that keeps no
//!   workspaces for people nothing tells a person's own workspace that gained a member from a
//!   shared one they own, and such a turn is named none.
//!
//! Every other caller is answered what an unknown action is, and its listing of everything
//! names no such provider.
//!
//! What the list says of each workspace:
//!
//! - `always`: the person let reading there stay allowed for this agent
//!   (a grant of the workspace's policy, [`Workspaces::granted`]);
//! - `not_asked`: they are asked before anything is read there;
//! - `no_device`: the workspace admits them on no device of their own now. A device this
//!   server placed itself for a workspace's window is certified in a person's name and is
//!   often the newest they have there, and this server's own device is a member of every
//!   workspace it hosts. Neither is ever the device a read for a person acts as, so a
//!   person with no other device there is on none. A server that was not told which devices
//!   it placed (`knowing_placed` of this server's agents) cannot tell them apart and says the
//!   same of every workspace;
//! - `another_server`: the person's own list of their workspaces names it and this server
//!   does not host it ([`Workspaces::kept_elsewhere`]).
//!
//! A workspace the person is no member of is not in the list, whether it exists or not.

use std::sync::Arc;
use tilo_person_services::PersonServices;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tilo_actions::remote::ActionCallError as NotTaken;
use tilo_actions::remote::{
    Caller, CatalogueProvider, CatalogueQuery, CatalogueRow, InvokeRequest, Pending,
    RemoteActionTarget,
};
use tilo_actions::{
    ActionContract, ActionDescriptor, ActionFailure, ActionKind, ActionOutput, ActionParam,
    InvocationId, InvocationUpdate, ParamType,
};
use tilo_agent_turn::Tools;
use tilo_mcp::McpServer;
use tilo_person_services::model_answers::{AllowedDestination, DestinationPolicy};
use tilo_workspace_agent::Agent;

use super::turn_provider::{Ending, Rows};
use super::{EngineActions, Turn, TurnProvider, TurnScope, WorkspaceActionProvider, WorkspaceId};
use tilo_person_services::hosted_use::agent_policy_allows;
use tilo_workspace_service::environment::EnvironmentRegistry;
use tilo_workspace_service::workspaces::Workspaces;

/// The provider a turn's tools find its person's other workspaces under.
const PROVIDER: &str = "tilo.other-workspaces";
/// The one resource it holds: the person's other workspaces.
const MINE: &str = "workspaces";
/// The read of them.
const LIST: &str = "list";
/// Reading in one of them, as a permission that stays names it.
const READ: &str = "read";
/// Listing apps/resources in one of them.
const LIST_IN_WORKSPACE: &str = "list-in-workspace";
/// The code of a call refused in words.
const REFUSED: &str = "refused";
const NOT_MEMBER: &str = "not_member";
const DESTINATION_BLOCKED: &str = "destination_blocked";
/// The role of a workspace's owner, as its membership names it.
const OWNER: &str = "owner";

const MAX_PATH_BYTES: usize = 512;
const MAX_CURSOR_BYTES: usize = 256;
const MAX_READ_CHARS: usize = 32_768;
const MAX_LIST_LIMIT: usize = 200;
const THIS_SERVER: &[AllowedDestination] = &[AllowedDestination::ThisServer];

/// The person let reading in the workspace stay allowed.
const ALWAYS: &str = "always";
/// The person is asked before anything is read in the workspace.
const NOT_ASKED: &str = "not_asked";
/// The workspace admits the person on no device of their own now.
const NO_DEVICE: &str = "no_device";
/// Another server keeps the workspace.
const ANOTHER_SERVER: &str = "another_server";

/// What a call is told once its person's own workspace has somebody else in it.
const NOT_ALONE: &str = "The workspace this conversation is in has another member now, and \
     whoever is in it can read this conversation. So nothing of your person's other \
     workspaces is listed or read from here. Tell them that, and that it holds for as long \
     as somebody else is a member of this workspace.";

/// What one turn is told of its person's other workspaces.
pub(super) struct TurnElsewhere {
    workspaces: Workspaces,
    actions: EngineActions,
    /// The devices this server placed itself, where it was told them.
    placed: Option<EnvironmentRegistry>,
    /// The turn's own workspace.
    workspace: String,
    workspace_id: WorkspaceId,
    /// The turn's agent, as the workspace's list held it when the turn began.
    agent: Agent,
    conversation: String,
    cause: String,
    asked: String,
    /// Whether the turn's listing names the provider: this answered the turn when it began,
    /// or would have but for somebody else in its person's own workspace, where this server
    /// keeps that workspace as theirs. No other turn's listing names it.
    offered: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadArgs {
    workspace: String,
    path: String,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    max_chars: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInArgs {
    workspace: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    cursor: Option<String>,
}

struct AuthorizedTarget {
    target_id: WorkspaceId,
    target_workspace: String,
    target_name: String,
    person: [u8; 32],
    device: [u8; 32],
    member_role: String,
    source_policy: DestinationPolicy,
    destination_policy: DestinationPolicy,
}

enum MemberHere {
    Role(String),
    None,
    Unread,
}

/// Why a caller is told nothing of its person's other workspaces.
enum Refusal {
    /// It is no turn this answers: it is answered what an unknown action is.
    Unknown,
    /// Its person's own workspace has somebody else in it now.
    NotAlone,
}

/// Make `scope`'s service answer as well for the other workspaces of `turn`'s person, where
/// `placed` holds the devices this server placed itself.
pub(super) async fn join(
    workspaces: &Workspaces,
    placed: Option<&EnvironmentRegistry>,
    turn: &Turn,
    scope: &mut TurnScope,
) {
    let mut own = TurnElsewhere {
        workspaces: workspaces.clone(),
        actions: scope.provider.actions.clone(),
        placed: placed.cloned(),
        workspace: scope.workspace.clone(),
        workspace_id: scope.workspace_id,
        agent: turn.agent.clone(),
        conversation: turn.conversation.clone(),
        cause: turn.cause.clone(),
        asked: turn.asked.clone(),
        offered: false,
    };
    let caller = scope.reply(turn).caller;
    own.offered = match own.whose(&caller, LIST).await {
        Ok(_) => true,
        // Where this server keeps the workspace as that person's own, a turn of theirs that
        // begins once somebody else is in it is still named the list, so that its call says
        // why nothing is listed. Nobody else's turn is named it.
        Err(Refusal::NotAlone) => workspaces.keeps_own_workspaces(),
        Err(Refusal::Unknown) => false,
    };
    let service = &mut scope.provider;
    *service = service.clone().answering(Arc::new(own));
}

impl TurnElsewhere {
    /// The person `caller`'s turn acts for, where it is one this answers `action` to: a turn
    /// they asked of the agent, in a workspace that is theirs and holds nobody else now.
    async fn whose(&self, caller: &Caller, action: &str) -> Result<[u8; 32], Refusal> {
        if self.agent.is_sub() {
            return Err(Refusal::Unknown);
        }
        let Ok(asked) = PersonServices::of(&self.workspaces)
            .asked_turn_of(self.workspace_id, caller)
            .await
        else {
            return Err(Refusal::Unknown);
        };
        let Some((agent, owner)) = asked.agent.as_agent() else {
            return Err(Refusal::Unknown);
        };
        let policy = self
            .workspaces
            .agent_policy(&self.workspace, agent, owner.as_str())
            .await;
        let target = RemoteActionTarget {
            provider: PROVIDER.to_owned(),
            address: tilo_actions::ActionAddress::new(MINE, action),
        };
        if asked.agent != self.agent.member()
            || !agent_policy_allows(
                policy.as_ref(),
                Some((agent, owner.as_str())),
                &self.workspace,
                &target,
            )
        {
            return Err(Refusal::Unknown);
        }
        let person = hex::encode(asked.person);
        let Ok((_, people)) = self.workspaces.membership(&self.workspace).await else {
            return Err(Refusal::Unknown);
        };
        let theirs = if self.workspaces.keeps_own_workspaces() {
            self.workspaces.owns(&asked.person, &self.workspace)
        } else {
            people
                .get(&person)
                .is_some_and(|mark| !mark.removed && !mark.banned && mark.role == OWNER)
        };
        if !theirs {
            return Err(Refusal::Unknown);
        }
        if people
            .iter()
            .any(|(who, mark)| *who != person && !mark.removed)
        {
            return Err(Refusal::NotAlone);
        }
        Ok(asked.person)
    }

    /// The device of `person`'s own that a read for them in the workspace `there` acts as:
    /// the newest that workspace admits them on now that is neither this server's own device
    /// nor one this server placed itself ([`Workspaces::persons_own_device`]). None where they
    /// have no such device there, and none where these agents were not told what this server
    /// placed. What the agents were told is asked once more here.
    async fn device_there(&self, there: WorkspaceId, person: [u8; 32]) -> Option<[u8; 32]> {
        let placed = self.placed.as_ref()?;
        let device = PersonServices::of(&self.workspaces)
            .persons_own_device(there, person)
            .await?;
        let theirs = device != self.workspaces.device_cert().device_public_key
            && placed.of(&device, tilo_clock::unix_now_ns()).is_none();
        theirs.then_some(device)
    }

    /// What a grant to read in the workspace `there` names: this agent, asked in the turn's
    /// own workspace, reading in that one workspace.
    fn reading_in(&self, there: &str) -> tilo_action_policy::TreePath {
        tilo_action_policy::TreePath::workspace(&self.workspace)
            .app(PROVIDER)
            .kind(MINE)
            .resource(there)
            .action(READ)
    }

    /// The other workspaces `person` is a member of on this server, and those their own list
    /// says another server keeps, each with whether this agent may read there.
    async fn list(&self, person: [u8; 32]) -> Value {
        let me = hex::encode(person);
        let mut here = self.workspaces.list().await;
        here.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.workspace.cmp(&b.workspace))
        });
        let mut listed = Vec::new();
        for summary in here {
            if summary.workspace == self.workspace {
                continue;
            }
            let member = self
                .workspaces
                .membership(&summary.workspace)
                .await
                .is_ok_and(|(_, people)| {
                    people
                        .get(&me)
                        .is_some_and(|mark| !mark.removed && !mark.banned && !mark.role.is_empty())
                });
            if !member {
                continue;
            }
            let reading = if self
                .device_there(summary.workspace_id, person)
                .await
                .is_none()
            {
                NO_DEVICE
            } else if self
                .workspaces
                .granted(
                    &self.workspace,
                    &self.agent.member(),
                    &self.reading_in(&summary.workspace),
                )
                .await
            {
                ALWAYS
            } else {
                NOT_ASKED
            };
            listed.push(json!({
                "workspace": summary.workspace,
                "name": summary.name,
                "reading": reading,
            }));
        }
        for (workspace, name) in self.workspaces.kept_elsewhere(&person).await {
            listed.push(json!({
                "workspace": workspace,
                "name": name,
                "reading": ANOTHER_SERVER,
            }));
        }
        json!({
            "workspaces": listed,
            "reading": {
                "always": "Your person allowed reading there for good.",
                "not_asked": "Your person is asked before anything is read there.",
                "no_device": "That workspace admits your person on no device of their own \
                              now, so nothing is read there for them.",
                "another_server": "Another server keeps that workspace. Nothing of it is \
                                   reached from here.",
            },
        })
    }

    async fn active_role(&self, workspace: &str, person_hex: &str) -> MemberHere {
        let Ok((_, people)) = self.workspaces.membership(workspace).await else {
            return MemberHere::Unread;
        };
        match people
            .get(person_hex)
            .filter(|m| !m.removed && !m.banned && !m.role.is_empty())
        {
            Some(m) => MemberHere::Role(m.role.clone()),
            None => MemberHere::None,
        }
    }

    fn provenance(&self, target: &AuthorizedTarget, path: Option<&str>) -> Value {
        json!({
            "workspace_origin": target.target_workspace,
            "workspace_origin_name": target.target_name,
            "destination_workspace": self.workspace,
            "path": path,
            "acting_identity": {
                "person": hex::encode(target.person),
                "device": hex::encode(target.device),
                "agent": self.agent.id.0,
                "agent_name": self.agent.name,
                "role": target.member_role,
            },
            "destination_boundary": {
                "source_policy": describe_policy(&target.source_policy),
                "destination_policy": describe_policy(&target.destination_policy),
                "preserved": true,
            },
            "read_only": true,
        })
    }

    fn refused_with<const N: usize>(
        &self,
        code: &str,
        message: impl Into<String>,
        target_workspace: &str,
        extra: [(&str, Value); N],
    ) -> ActionFailure {
        let mut details = Map::from_iter([
            ("reason".into(), json!(code)),
            ("workspace_origin".into(), json!(target_workspace)),
            ("destination_workspace".into(), json!(self.workspace)),
        ]);
        for (k, v) in extra {
            details.insert(k.to_owned(), v);
        }
        ActionFailure {
            code: code.to_owned(),
            message: message.into(),
            details: Some(Value::Object(details)),
            retryable: false,
        }
    }

    fn refused(&self, code: &str, message: &str, target_workspace: &str) -> ActionFailure {
        self.refused_with(code, message, target_workspace, [])
    }

    async fn member_role_there(
        &self,
        person: [u8; 32],
        target_workspace: &str,
    ) -> Result<String, ActionFailure> {
        match self.active_role(target_workspace, &hex::encode(person)).await {
            MemberHere::Role(role) => Ok(role),
            MemberHere::None => Err(self.refused(
                NOT_MEMBER,
                "Your person is not an active member of that workspace on this server, so nothing may be read there.",
                target_workspace,
            )),
            MemberHere::Unread => {
                if let Some((_, name)) = self
                    .workspaces
                    .kept_elsewhere(&person)
                    .await
                    .into_iter()
                    .find(|(id, _)| id == target_workspace)
                {
                    return Err(self.refused_with(
                        ANOTHER_SERVER,
                        format!(
                            "Another server keeps that workspace ({name}). Cross-workspace reads only reach workspaces governed on this server."
                        ),
                        target_workspace,
                        [("workspace_origin_name", json!(name))],
                    ));
                }
                Err(self.refused(
                    NOT_MEMBER,
                    "That workspace is not governed on this server for your person, so nothing may be read there.",
                    target_workspace,
                ))
            }
        }
    }

    fn check_destination_boundary(
        &self,
        target_id: WorkspaceId,
        target_workspace: &str,
    ) -> Result<(DestinationPolicy, DestinationPolicy), Box<ActionFailure>> {
        let services = PersonServices::of(&self.workspaces);
        let read = |id: &WorkspaceId, msg: &str| {
            services
                .workspace_destinations(id)
                .map_err(|_| Box::new(self.refused(DESTINATION_BLOCKED, msg, target_workspace)))
        };
        let src = read(
            &target_id,
            "The target workspace's data-destination policy could not be read, so nothing is read from it.",
        )?;
        let dst = read(
            &self.workspace_id,
            "This workspace's data-destination policy could not be read, so nothing is brought in from another workspace.",
        )?;
        if !destination_allows(&src, &dst) {
            return Err(Box::new(self.refused_with(
                DESTINATION_BLOCKED,
                "The target workspace restricts where its data may go more tightly than this conversation's workspace, so reading its content here is refused to preserve its destination boundary.",
                target_workspace,
                [
                    ("source_policy", describe_policy(&src)),
                    ("destination_policy", describe_policy(&dst)),
                ],
            )));
        }
        Ok((src, dst))
    }

    async fn authorize_target(
        &self,
        person: [u8; 32],
        target_id: WorkspaceId,
    ) -> Result<AuthorizedTarget, ActionFailure> {
        let target_workspace = target_id.to_string();
        if target_id == self.workspace_id {
            return Err(self.refused(
                REFUSED,
                "That workspace is the one this conversation is already in; use the ordinary workspace tools here.",
                &target_workspace,
            ));
        }
        let member_role = self.member_role_there(person, &target_workspace).await?;
        let device = self
            .device_there(target_id, person)
            .await
            .ok_or_else(|| {
                self.refused(
                    NO_DEVICE,
                    "That workspace admits your person on no active device of their own now (a server-owned or server-placed device is never used), so nothing is read there for them.",
                    &target_workspace,
                )
            })?;
        let allowed = self
            .workspaces
            .granted(
                &self.workspace,
                &self.agent.member(),
                &self.reading_in(&target_workspace),
            )
            .await;
        if !allowed {
            return Err(self.refused(
                NOT_ASKED,
                "Your person has not granted read access to that workspace for this assistant yet. Ask your person to allow reading in that workspace before looking there.",
                &target_workspace,
            ));
        }
        let (source_policy, destination_policy) = self
            .check_destination_boundary(target_id, &target_workspace)
            .map_err(|e| *e)?;
        let target_name = self
            .workspaces
            .workspace_name(target_id)
            .await
            .unwrap_or_default();
        Ok(AuthorizedTarget {
            target_id,
            target_workspace,
            target_name,
            person,
            device,
            member_role,
            source_policy,
            destination_policy,
        })
    }

    fn target_caller(&self, person: [u8; 32], device: [u8; 32], target_workspace: &str) -> Caller {
        let hash = blake3::hash(
            format!(
                "{}\0{}\0{}\0{}\0{}",
                self.workspace, target_workspace, self.conversation, self.agent.id.0, self.cause
            )
            .as_bytes(),
        );
        let session = format!(
            "agent-session:across-{}",
            hash.to_hex().get(..24).unwrap_or_default()
        );
        Caller::authenticated(person, device)
            .in_workspace(target_workspace)
            .delegated_to(self.agent.id.0.clone())
            .named(&self.agent.name)
            .in_agent_session(session)
            .asked(&self.asked)
            .on_roster_turn(tilo_action_policy::turn::Turn::new(
                self.conversation.clone(),
                self.cause.clone(),
            ))
    }

    async fn run_lookup(
        &self,
        invocation: InvocationId,
        person: [u8; 32],
        raw_workspace: &str,
        path: Option<&str>,
        tool: &str,
        tool_args: Map<String, Value>,
    ) -> Result<InvocationUpdate, NotTaken> {
        let target_id = WorkspaceId::parse(raw_workspace.trim())
            .ok_or_else(|| invalid("workspace must be a valid workspace id"))?;
        let auth = match self.authorize_target(person, target_id).await {
            Ok(a) => a,
            Err(error) => return Ok(InvocationUpdate::Failed { invocation, error }),
        };
        let provider = WorkspaceActionProvider::new(self.actions.clone(), auth.target_id);
        let caller = self.target_caller(auth.person, auth.device, &auth.target_workspace);
        let fail = |msg: String| InvocationUpdate::Failed {
            invocation,
            error: ActionFailure {
                code: REFUSED.to_owned(),
                message: msg,
                details: Some(self.provenance(&auth, path)),
                retryable: false,
            },
        };
        let server = match McpServer::for_turn(provider, caller) {
            Ok(s) => s,
            Err(e) => {
                return Ok(fail(format!(
                    "Could not open a read-only lookup in that workspace: {e}"
                )));
            }
        };
        let answer = Tools::call(&server, tool, Value::Object(tool_args)).await;
        if answer.is_error {
            return Ok(fail(answer.text));
        }
        let mut payload = self.provenance(&auth, path);
        if let Some(fields) = payload.as_object_mut() {
            fields.insert("content".into(), Value::String(answer.text));
        }
        Ok(InvocationUpdate::Succeeded {
            invocation,
            output: ActionOutput {
                value: Some(payload),
                resources: Vec::new(),
            },
        })
    }

    /// Take the call `request` asks for as `caller`: how it ended, or why this server did
    /// not take it.
    async fn take(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Result<InvocationUpdate, NotTaken> {
        let invocation = request.invocation;
        let address = &request.target.address;
        let verb = address.action.as_str();
        if address.resource != MINE || !matches!(verb, LIST | READ | LIST_IN_WORKSPACE) {
            return Err(NotTaken::UnknownAction);
        }
        let person = match self.whose(caller, verb).await {
            Ok(person) => person,
            Err(Refusal::Unknown) => return Err(NotTaken::UnknownAction),
            Err(Refusal::NotAlone) => {
                return Ok(InvocationUpdate::Failed {
                    invocation,
                    error: ActionFailure {
                        code: REFUSED.to_owned(),
                        message: NOT_ALONE.to_owned(),
                        details: None,
                        retryable: false,
                    },
                });
            }
        };
        match verb {
            LIST => Ok(InvocationUpdate::Succeeded {
                invocation,
                output: ActionOutput {
                    value: Some(self.list(person).await),
                    resources: Vec::new(),
                },
            }),
            READ => {
                let args: ReadArgs = decode_args(request)?;
                let path = validate_path(&args.path)?;
                let cursor = args.cursor.as_deref().map(validate_cursor).transpose()?;
                let max_chars = args
                    .max_chars
                    .map(|n| validate_bound("max_chars", n, MAX_READ_CHARS))
                    .transpose()?;
                let tool_args = opt_args([
                    ("path", Some(Value::String(path.clone()))),
                    ("cursor", cursor.map(Value::String)),
                    ("max_chars", max_chars.map(Value::from)),
                ]);
                self.run_lookup(
                    invocation,
                    person,
                    &args.workspace,
                    Some(&path),
                    "tilo_read",
                    tool_args,
                )
                .await
            }
            LIST_IN_WORKSPACE => {
                let args: ListInArgs = decode_args(request)?;
                let path = args
                    .path
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(validate_path)
                    .transpose()?;
                let kind = args.kind.as_deref().map(validate_list_kind).transpose()?;
                let limit = args
                    .limit
                    .map(|n| validate_bound("limit", n, MAX_LIST_LIMIT))
                    .transpose()?;
                let cursor = args.cursor.as_deref().map(validate_cursor).transpose()?;
                let tool_args = opt_args([
                    ("path", path.as_deref().map(Value::from)),
                    ("kind", kind.map(Value::from)),
                    ("limit", limit.map(Value::from)),
                    ("cursor", cursor.map(Value::String)),
                ]);
                self.run_lookup(
                    invocation,
                    person,
                    &args.workspace,
                    path.as_deref(),
                    "tilo_ls",
                    tool_args,
                )
                .await
            }
            _ => Err(NotTaken::UnknownAction),
        }
    }
}

impl TurnProvider for TurnElsewhere {
    /// The provider, as a listing of everything names it beside the workspace's resources:
    /// to a turn this did not answer when it began, not at all.
    fn providers(&self, _caller: &Caller) -> Vec<CatalogueProvider> {
        if !self.offered {
            return Vec::new();
        }
        vec![CatalogueProvider {
            provider: PROVIDER.to_owned(),
            app_id: PROVIDER.to_owned(),
            workspace: self.workspace.clone(),
            document_id: String::new(),
            browsable: true,
            live: false,
        }]
    }

    /// The rows `query` asks for, when it asks this provider.
    fn rows(&self, _caller: &Caller, query: &CatalogueQuery) -> Option<Rows> {
        (self.offered && query.provider.as_deref() == Some(PROVIDER))
            .then(|| Pending::ready(Ok(rows())))
    }

    /// Everything asked of this provider is this one's to answer, also what it refuses.
    fn takes(&self, target: &RemoteActionTarget) -> bool {
        target.provider == PROVIDER
    }

    fn carries_untrusted(&self, target: &RemoteActionTarget) -> bool {
        target.provider == PROVIDER
            && target.address.resource == MINE
            && matches!(target.address.action.as_str(), READ | LIST_IN_WORKSPACE)
    }

    /// A turn's caller changes when its person writes again while it works, so a call is
    /// taken as the caller of the tool call that asked for it.
    fn invoke(self: Arc<Self>, caller: Caller, request: InvokeRequest) -> Ending {
        Box::pin(async move { self.take(&caller, &request).await })
    }
}

fn decode_args<T: serde::de::DeserializeOwned>(request: &InvokeRequest) -> Result<T, NotTaken> {
    let obj = match &request.argument {
        tilo_actions::remote::InvokeArgument::Json(map) => Value::Object(map.clone()),
        _ => Value::Object(Map::new()),
    };
    serde_json::from_value(obj).map_err(|e| invalid(e.to_string()))
}

#[cfg_attr(not(test), allow(dead_code, reason = "helper exercised by unit tests"))]
fn reading_only(workspace: &str) -> Vec<tilo_action_policy::Rule> {
    vec![tilo_action_policy::Rule::new(
        tilo_action_policy::TreePath::workspace(workspace).rest(),
        tilo_action_types::KindSet::UNDOABLE.union(tilo_action_types::KindSet::OUTSIDE),
        tilo_action_policy::Answer::Deny,
    )]
}

fn policy_rules(p: &DestinationPolicy) -> Option<&[AllowedDestination]> {
    match p {
        DestinationPolicy::Any => None,
        DestinationPolicy::NoneOutsideServer => Some(THIS_SERVER),
        DestinationPolicy::Only(r) => Some(r.as_slice()),
    }
}

fn destination_allows(source: &DestinationPolicy, destination: &DestinationPolicy) -> bool {
    let Some(src) = policy_rules(source) else {
        return true;
    };
    let Some(dst) = policy_rules(destination) else {
        return false;
    };
    !src.is_empty() && !dst.is_empty() && dst.iter().all(|d| src.iter().any(|s| rule_covers(s, d)))
}

fn rule_covers(source: &AllowedDestination, destination: &AllowedDestination) -> bool {
    match (source, destination) {
        (AllowedDestination::ThisServer, AllowedDestination::ThisServer)
        | (AllowedDestination::PrivateNetwork, AllowedDestination::PrivateNetwork) => true,
        (AllowedDestination::Provider(s), AllowedDestination::Provider(d))
        | (AllowedDestination::Endpoint(s), AllowedDestination::Endpoint(d)) => {
            !s.trim().is_empty() && s.trim().eq_ignore_ascii_case(d.trim())
        }
        _ => false,
    }
}

fn describe_policy(policy: &DestinationPolicy) -> Value {
    match policy {
        DestinationPolicy::Any => json!({"kind": "any"}),
        DestinationPolicy::NoneOutsideServer => json!({"kind": "none_outside_server"}),
        DestinationPolicy::Only(rules) => json!({
            "kind": "only",
            "allowed": rules.iter().map(AllowedDestination::describe).collect::<Vec<_>>(),
        }),
    }
}

fn opt_args<const N: usize>(pairs: [(&str, Option<Value>); N]) -> Map<String, Value> {
    pairs
        .into_iter()
        .filter_map(|(k, v)| v.map(|val| (k.to_owned(), val)))
        .collect()
}

fn invalid(reason: impl Into<String>) -> NotTaken {
    NotTaken::InvalidRequest {
        reason: reason.into(),
    }
}

fn validate_path(raw: &str) -> Result<String, NotTaken> {
    let path = raw.trim();
    if path.is_empty() {
        return Err(invalid("path must not be empty"));
    }
    if path.len() > MAX_PATH_BYTES {
        return Err(invalid(format!("path exceeds {MAX_PATH_BYTES} bytes")));
    }
    if path.chars().any(char::is_control) {
        return Err(invalid("path must not contain control characters"));
    }
    if path.starts_with('/') || path.ends_with('/') || path.contains(['\\', '#']) {
        return Err(invalid(
            "path must be a relative app or resource path without action suffixes",
        ));
    }
    let mut segs = path.split('/');
    let first = segs.next().unwrap_or_default();
    if first.is_empty() || first.starts_with('.') || first.contains(':') {
        return Err(invalid("path must begin with a valid app or provider name"));
    }
    if segs.any(|s| s.is_empty() || s == "." || s == "..") {
        return Err(invalid("path must not contain empty or traversal segments"));
    }
    Ok(path.to_owned())
}

fn validate_cursor(raw: &str) -> Result<String, NotTaken> {
    let c = raw.trim();
    if c.is_empty() || c.len() > MAX_CURSOR_BYTES || c.chars().any(char::is_control) {
        return Err(invalid("cursor is not valid"));
    }
    Ok(c.to_owned())
}

fn validate_list_kind(raw: &str) -> Result<&'static str, NotTaken> {
    match raw.trim() {
        "resources" => Ok("resources"),
        "actions" => Ok("actions"),
        _ => Err(invalid("kind must be \"resources\" or \"actions\"")),
    }
}

fn validate_bound(name: &str, value: usize, max: usize) -> Result<usize, NotTaken> {
    if value == 0 || value > max {
        return Err(invalid(format!("{name} must be between 1 and {max}")));
    }
    Ok(value)
}

fn row(action: &str, label: &str, description: &str, params: Vec<ActionParam>) -> CatalogueRow {
    let mut contract = ActionContract {
        kind: ActionKind::Read,
        ..ActionContract::default()
    };
    contract.set_audience(tilo_actions::contract::Audience::Agents);
    CatalogueRow::for_action(
        PROVIDER,
        PROVIDER,
        ActionDescriptor {
            did: None,
            state: tilo_actions::ActionState::default(),
            semantic_identity: None,
            address: tilo_actions::ActionAddress::new(MINE, action),
            resource_kind: MINE.to_owned(),
            resource_label: "Other workspaces".to_owned(),
            action_label: label.to_owned(),
            keywords: Vec::new(),
            icon: None,
            description: Some(description.to_owned()),
            locus: tilo_actions::ExecutionLocus::ServerPreferred,
            kind: tilo_actions::OperationKind::Effect,
            contract,
            input: tilo_actions::InputSpec::None,
            params,
            view: None,
        },
    )
}

/// The rows a catalogue offers an agent: list, read, and list-in-workspace.
fn rows() -> Vec<CatalogueRow> {
    let req = |n, a| ActionParam::required(n, ParamType::Text, a);
    let opt = |n, t, a| ActionParam::optional(n, t, a);
    let ws = || req("workspace", "Target workspace UUID from `list`.");
    let cursor = || opt("cursor", ParamType::Text, "Pagination cursor.");
    vec![
        row(
            LIST,
            "List workspaces",
            "The other workspaces your person is a member of on this server, each by its \
             name and id, with whether you may read there: always, not asked yet, on no \
             device of their own there, or kept by another server. It reads nothing in \
             any of them.",
            Vec::new(),
        ),
        row(
            READ,
            "Read in workspace",
            "Strictly read-only read of `path` in another workspace on this server (requires active membership, own device, `always` permission, and compatible destination policy).",
            vec![
                ws(),
                req(
                    "path",
                    "Resource path in the target workspace (e.g. `notes/Todo`).",
                ),
                cursor(),
                opt(
                    "max_chars",
                    ParamType::Integer,
                    "Max characters per page (1..32768).",
                ),
            ],
        ),
        row(
            LIST_IN_WORKSPACE,
            "List in workspace",
            "Strictly read-only listing of apps or resources in another workspace on this server under the same membership, own-device, `always`, and destination checks as `read`.",
            vec![
                ws(),
                opt(
                    "path",
                    ParamType::Text,
                    "Optional app/resource path (omit to list apps).",
                ),
                opt(
                    "kind",
                    ParamType::Text,
                    "Optional filter: `resources` or `actions`.",
                ),
                opt("limit", ParamType::Integer, "Max rows to return (1..200)."),
                cursor(),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, reason = "test assertions")]
    use super::*;

    #[test]
    fn rows_validators_destination_policy_and_read_only_rules() {
        let offered = rows();
        assert_eq!(
            offered
                .iter()
                .filter_map(|e| Some(e.action.as_ref()?.address.action.as_str()))
                .collect::<Vec<_>>(),
            [LIST, READ, LIST_IN_WORKSPACE]
        );
        for e in &offered {
            let a = e.action.as_ref().expect("action");
            assert!(
                a.contract.kind == ActionKind::Read
                    && a.contract.reaches_agents()
                    && !a.contract.reaches_people()
            );
        }
        for ok in [
            "notes",
            "notes/Todo",
            "so.tilo.notes/Q3: Plan",
            "notes@w1/Todo",
        ] {
            assert_eq!(validate_path(ok).as_deref(), Ok(ok));
        }
        for bad in [
            "",
            "/notes",
            "notes/",
            "notes//a",
            "../s",
            "a/../b",
            "a/./b",
            ".hid/a",
            "a\\b",
            "a#del",
            "raw:so.tilo.chat:1",
            "a/\0b",
            "a/\nb",
        ] {
            assert!(validate_path(bad).is_err(), "{bad:?}");
        }
        assert!(validate_path(&format!("notes/{}", "a".repeat(MAX_PATH_BYTES))).is_err());
        assert!(
            validate_list_kind(" actions ") == Ok("actions")
                && validate_list_kind("writes").is_err()
                && validate_bound("limit", 0, MAX_LIST_LIMIT).is_err()
                && validate_cursor("a\nb").is_err()
        );

        let prov = |n: &str| AllowedDestination::Provider(n.into());
        let (local, any, none) = (
            DestinationPolicy::NoneOutsideServer,
            DestinationPolicy::Any,
            DestinationPolicy::Only(Vec::new()),
        );
        let (only_server, only_anth, only_oai) = (
            DestinationPolicy::Only(vec![AllowedDestination::ThisServer]),
            DestinationPolicy::Only(vec![prov("Anthropic")]),
            DestinationPolicy::Only(vec![prov("openai")]),
        );
        let both = DestinationPolicy::Only(vec![AllowedDestination::ThisServer, prov("anthropic")]);
        for (src, dst, ok) in [
            (&any, &local, true),
            (&local, &only_server, true),
            (&local, &any, false),
            (&local, &both, false),
            (&only_anth, &only_oai, false),
            (&both, &local, true),
            (&both, &only_anth, true),
            (&both, &only_oai, false),
            (&none, &local, false),
        ] {
            assert_eq!(destination_allows(src, dst), ok);
        }
        let r = &reading_only("00000000-0000-0000-0000-000000000001")[0];
        assert!(
            r.answer == tilo_action_policy::Answer::Deny
                && r.kinds.contains(ActionKind::Undoable)
                && r.kinds.contains(ActionKind::Outside)
                && !r.kinds.contains(ActionKind::Read)
        );
    }
}
