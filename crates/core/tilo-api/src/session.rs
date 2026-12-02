//! One agent session through the server: an MCP session of the agent, served here
//! by the agent surface `tilo mcp` serves ([`tilo_mcp::McpServer`]),
//! its actions asked of the workspace's relay over the grant's own session
//! ([`crate::server`], [`SessionActions`]). Record actions run on the server's
//! app workers, and each record the agent makes or changes opens on the
//! workspace's shell as a window of the person's, naming the session, so whoever
//! enters the workspace sees what the agent did.
//!
//! - **Pinned** (a one-workspace grant): the session serves that one
//!   workspace. It cannot name another: the server admits the grant nowhere
//!   else; the account it reaches is its own keys ([`crate::account`]).
//! - **Account** (an all-workspaces grant): the session offers the
//!   workspace tools with one more argument, `workspace`. A call naming a
//!   workspace is served in it, entering it the first time; a call naming
//!   none walks the account's tree alone: `account/workspaces#create`,
//!   `account/keys#mint` and the rest.
//!
//! Every tree a session walks publishes the account beside the workspace's own actions
//! ([`crate::account::Joined`]), so its actions are reached as any other is.
//!
//! A program the API runs (`POST …/programs`) runs in a program session of
//! its own: the `tilo` tool's session (its `let`s, the references its answers
//! showed, the steps `undo` takes back) on a
//! queue of the workspace's session that only that program session's calls
//! take. The caller names the program session each later program continues;
//! at most [`MAX_PROGRAM_SESSIONS`] are kept, the least recently used ending
//! first.
//!
//! A server inside a Tilo desktop serving its own person ([`Here`]) forwards nothing: the
//! desktop answers each workspace itself, keeps and lists its workspaces, and asks the person's
//! account at their server ([`AccountServer`]) for the rest, where it reaches one.
//!
//! The session's name is the person's: the client's name and a number of
//! their own sessions ("Claude Code #2"), which History groups the session's
//! actions under, and which the workspace's host shows present, doing what it
//! does, while the session lives: the host is the session's one voice, so the
//! server says nothing of it itself.

use crate::account::{Account, Joined, ROOT_TREE};
pub use crate::server::Workspace;
use crate::server::{Connection, ServerError};
use crate::store::Scope;
use crate::v1::errors::ApiError;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Instant,
};
use tilo_mcp::McpServer;

/// The header naming an MCP session (Streamable HTTP).
pub const SESSION_HEADER: &str = "mcp-session-id";
/// The argument naming the workspace an account session's call acts in.
pub const WORKSPACE_ARGUMENT: &str = "workspace";
const PROTOCOL_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];
const MAX_NAME_CHARS: usize = 80;
/// How many program sessions one run keeps.
pub const MAX_PROGRAM_SESSIONS: usize = 16;

/// What a request to a session answers: JSON-RPC messages, the last of them
/// the reply. More than one only when the server tells the client something
/// first (that its tools changed), which needs an event stream.
pub struct Reply {
    pub messages: Vec<Value>,
    /// 202 for a notification, which answers nothing.
    pub status: u16,
}

impl Reply {
    fn one(message: Value) -> Self {
        Self {
            messages: vec![message],
            status: 200,
        }
    }
    const fn accepted() -> Self {
        Self {
            messages: Vec::new(),
            status: 202,
        }
    }
}

/// A workspace's actions, as one session reaches them.
pub type Provider = Arc<dyn tilo_actions::remote::ActionProvider + Send + Sync>;

/// The session in one workspace: the workspace's published tree as the session walks it, over
/// the workspace's actions. The API's routes call it typed; the MCP endpoint speaks MCP over it.
struct Served {
    server: McpServer<Provider>,
}

/// A workspace as the desktop here reaches it.
pub struct Reached {
    /// Its actions, as the person.
    pub provider: Provider,
    /// The person, as the workspace names them.
    pub person: String,
    /// The caller a key's run was admitted as, which every call of the session is made as, so the
    /// workspace's grants and presence see the key rather than its person; `None` where the
    /// desktop answers as its person themselves.
    pub caller: Option<tilo_actions::remote::Caller>,
    /// Where its programs run: the device here starts each task's host; `None` where it runs
    /// none.
    pub tasks: Option<Arc<dyn tilo_mcp::TaskHosts>>,
}

/// What a device's own daemon answers of the person's account, without a server: the
/// workspaces the device keeps for them and the keys they make here.
///
/// A key's calls are served as that key: every method takes the key's own
/// [`GrantKey`](crate::grant_key::GrantKey), and the device refuses a key its own person's root
/// did not certify.
pub trait AccountHere: Send + Sync {
    /// The workspaces `key` reaches here, each with what its person labelled it and whether it
    /// runs unattended.
    fn workspaces(&self, key: &crate::grant_key::GrantKey) -> Vec<Workspace>;
    /// Make a workspace called `name`, labelled `labels`, under `id` when the caller chose one.
    fn create(
        &self,
        key: crate::grant_key::GrantKey,
        name: String,
        labels: tilo_server_protocol::workspaces::WorkspaceLabels,
        id: Option<uuid::Uuid>,
    ) -> AccountAnswer<Result<Workspace, ServerError>>;
    /// Branch `source`, one of the key's person's own, as a new workspace called `name`.
    fn branch(
        &self,
        key: crate::grant_key::GrantKey,
        source: String,
        name: String,
        labels: tilo_server_protocol::workspaces::WorkspaceLabels,
        id: Option<uuid::Uuid>,
    ) -> AccountAnswer<Result<Workspace, ServerError>>;
    /// Name `workspace` `name`.
    fn rename(
        &self,
        key: crate::grant_key::GrantKey,
        workspace: String,
        name: String,
    ) -> AccountAnswer<Result<Workspace, ServerError>>;
    /// Delete `workspace`, with everything the device keeps of it: deleted now, or waiting for
    /// its person's yes where an agent asked it.
    fn delete(
        &self,
        key: crate::grant_key::GrantKey,
        workspace: String,
    ) -> AccountAnswer<Result<Held<()>, ServerError>>;
    /// Turn running commands unattended on or off in `workspace`: answered now, or waiting for
    /// its person's yes where the workspace asks them first.
    fn unattended(
        &self,
        key: crate::grant_key::GrantKey,
        workspace: String,
        on: bool,
    ) -> AccountAnswer<Result<Held<bool>, ServerError>>;
    /// Record `grant` revoked in `workspace`, when the workspace keeps it; whether it changed,
    /// now or once its person said yes where the workspace asks them first.
    fn revoke_key(
        &self,
        key: crate::grant_key::GrantKey,
        workspace: String,
        grant: String,
    ) -> AccountAnswer<Result<Held<bool>, ServerError>>;
    /// The webhooks the key registered, in `workspace` alone when one is named, each with why
    /// nothing is posted to its URL where nothing is: `{"webhooks": [...]}`, now or once its
    /// person said yes where a workspace asks them first.
    fn webhooks(
        &self,
        _key: crate::grant_key::GrantKey,
        _workspace: Option<String>,
    ) -> AccountAnswer<Result<Held<serde_json::Value>, ServerError>> {
        Box::pin(async { Err(ServerError::NoAccountHere) })
    }
    /// Ask `request` of `workspace`'s dispatch as `key` (a turn of its model, or a key the
    /// person is asked for in their own workspace), and answer where it runs: the receipt, the
    /// provider the key's run asks it at, and the caller it runs as, which a follower observes it
    /// through. `None` where this device does not serve the workspace to the key.
    fn ask(
        &self,
        _key: crate::grant_key::GrantKey,
        _workspace: String,
        _request: tilo_actions::remote::InvokeRequest,
    ) -> AccountAnswer<AskedModel> {
        Box::pin(async { None })
    }
    /// Register a webhook of the key's in `workspace`, answered as it was made, with the key
    /// its deliveries are signed with, now or once its person said yes where the workspace asks
    /// them first.
    fn create_webhook(
        &self,
        _key: crate::grant_key::GrantKey,
        _workspace: String,
        _url: String,
        _events: Vec<String>,
        _path: Option<String>,
    ) -> AccountAnswer<Result<Held<serde_json::Value>, ServerError>> {
        Box::pin(async { Err(ServerError::NoAccountHere) })
    }
    /// Remove a webhook the key registered, wherever it is kept: `{"deleted": webhook}`, now or
    /// once its person said yes where the workspace asks them first.
    fn delete_webhook(
        &self,
        _key: crate::grant_key::GrantKey,
        _webhook: String,
    ) -> AccountAnswer<Result<Held<serde_json::Value>, ServerError>> {
        Box::pin(async { Err(ServerError::NoAccountHere) })
    }
}

/// What an operation answered that its person may be asked about first.
pub enum Held<T> {
    /// It ran, and answered this.
    Now(T),
    /// It waits for its person's yes in this asked record, and this answers how it ends once
    /// they decide ([`ServerError::Declined`] after their no).
    Awaiting(
        tilo_actions::remote::asked::RecordRef,
        AccountAnswer<Result<T, ServerError>>,
    ),
}

/// What an [`AccountHere`] method answers, awaited where the account runs it.
pub type AccountAnswer<T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'static>>;

/// What [`AccountHere::ask`] answers: the receipt, the provider the key's run asks its turn at,
/// and the caller it runs as there.
pub type AskedModel = Option<(
    tilo_actions::remote::InvocationReceipt,
    Provider,
    tilo_actions::remote::Caller,
)>;

/// The Tilo desktop a server is part of, answering its person's workspaces itself: a desktop
/// session serving the API to its own person's programs on this computer.
pub trait Here: Send + Sync {
    /// The workspaces it holds that `key` reaches: none for a key of a person it does not know.
    fn workspaces(&self, key: &tilo_user_identity::DeviceCert) -> Vec<Workspace>;
    /// `workspace`'s actions as `key` reaches them here: its calls are the key's own, decided by
    /// what the workspace grants that key, never its person's.
    ///
    /// Awaited: admitting the key waits on the workspaces, which are served on the runtime the
    /// API's connections run on.
    ///
    /// # Errors
    /// It holds no such workspace, the key's person is not in it, or it cannot serve it now.
    fn enter(&self, workspace: &str, key: &crate::grant_key::GrantKey) -> Asked<'_, Reached>;

    /// The person's account at their server, which makes, branches and deletes their
    /// workspaces and lists those this host does not keep. `None` for a desktop that reaches no
    /// server. Awaited: a device knows the server by reading the copy of the person's own
    /// workspace, which is served on the runtime its programs run on, so blocking there would
    /// wait on itself.
    fn account(&self) -> FoundAccount<'_> {
        Box::pin(async { None })
    }

    /// Keep `workspace`, one the person takes part in, here: a copy of it synced with its host.
    fn keep(&self, _workspace: &str) -> Asked<'_, ()> {
        Box::pin(async { Err(ServerError::NoAccountHere.to_string()) })
    }

    /// Leave `workspace`: it goes off the person's list, and from every device of theirs.
    fn leave(&self, _workspace: &str) -> Asked<'_, ()> {
        Box::pin(async { Err(ServerError::NoAccountHere.to_string()) })
    }

    /// Join the workspace `invite` invites the person into, and keep it here: its id.
    fn join(&self, _invite: &str) -> Asked<'_, String> {
        Box::pin(async { Err(ServerError::NoAccountHere.to_string()) })
    }

    /// Join `workspace` through its open entry at `host`, and keep it here: its id. The device
    /// signs its own admission with its own key; the host signs nothing for it.
    fn join_entry(
        &self,
        _workspace: &str,
        _host: tilo_server_protocol::web::PageHost,
    ) -> Asked<'_, String> {
        Box::pin(async { Err(ServerError::NoAccountHere.to_string()) })
    }

    /// The workspaces `key`'s person's list shows on this device that it holds no copy of yet,
    /// each with why ([`Workspace::not_here`]): none for a key of a person it does not know. It
    /// takes them in by itself, trying again until it has them.
    fn not_here(&self, _key: &tilo_user_identity::DeviceCert) -> Vec<Workspace> {
        Vec::new()
    }

    /// Answered the next time the workspaces this host keeps change; `None` when it cannot tell.
    fn workspaces_changed(&self) -> Option<tilo_actions::remote::Pending<()>> {
        None
    }

    /// The device's record of every invocation it was asked for, shared with the account: `None`
    /// for a host that keeps none, whose account keeps its own.
    fn invocations(&self) -> Option<Arc<tilo_invocations::Invocations>> {
        None
    }

    /// The person's account as this device serves it itself: `None` for a host that answers only
    /// its workspaces, whose account is a server's. Shared, because the host that keeps its
    /// person's workspaces itself hands out the account it answers for them, and a host reached
    /// through a weak reference cannot lend one out for longer than the call that asked.
    fn account_here(&self) -> Option<Arc<dyn AccountHere>> {
        None
    }

    /// Make a workspace of the person's as `creating` says, on the device of theirs that founds
    /// their workspaces: asked there by this device, which founds none itself. Its answer as that
    /// device gave it. A host whose person has no such device refuses it.
    fn create_where_founded(&self, creating: Creating) -> FoundingAnswer<'_> {
        let _ = creating;
        Box::pin(std::future::ready(Err(NotFounded::NoFoundingDevice)))
    }
}

/// A workspace the person asks to make, as one of their devices asks the device that founds
/// their workspaces for it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Creating {
    /// What it is called.
    pub name: String,
    /// What the person labelled it, for their programs to find it by.
    #[serde(
        default,
        skip_serializing_if = "tilo_server_protocol::workspaces::WorkspaceLabels::is_empty"
    )]
    pub labels: tilo_server_protocol::workspaces::WorkspaceLabels,
    /// The id the caller chose, so a create asked again makes the same workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<uuid::Uuid>,
}

/// Why the device that founds the person's workspaces made none for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotFounded {
    /// None of the person's devices founds their workspaces.
    NoFoundingDevice,
    /// The device that founds them did not answer within `waited`.
    Unreached {
        /// How long it was waited for.
        waited: std::time::Duration,
    },
    /// It asked the person first, and they said no there.
    Declined,
    /// It asked the person first, and nobody answered there within `waited`.
    Unanswered {
        /// How long the answer was waited for.
        waited: std::time::Duration,
    },
    /// It answered, and made none, saying why.
    Refused(String),
}

impl std::fmt::Display for NotFounded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFoundingDevice => f.write_str("none of your devices makes your workspaces"),
            Self::Unreached { waited } => write!(
                f,
                "the device that makes your workspaces didn't answer within {} seconds",
                waited.as_secs()
            ),
            Self::Declined => {
                f.write_str("you said no to making it on the device that makes your workspaces")
            }
            Self::Unanswered { waited } => write!(
                f,
                "nobody answered on the device that makes your workspaces within {} minutes",
                waited.as_secs().div_ceil(60)
            ),
            Self::Refused(why) => write!(
                f,
                "the device that makes your workspaces didn't make this one: {why}"
            ),
        }
    }
}

/// What [`Here::create_where_founded`] answers, once the founding device did.
pub type FoundingAnswer<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, NotFounded>> + Send + 'a>>;

/// What a [`Here`] or an [`AccountServer`] answers, once it did.
pub type Asked<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, String>> + Send + 'a>>;

/// What a [`Here`] answers for its person's account: `None` when it reaches no server.
pub type FoundAccount<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Option<Arc<dyn AccountServer>>> + Send + 'a>,
>;

/// The person's account at their server, as a host asks it for itself, signed as its device.
pub trait AccountServer: Send + Sync {
    /// Invoke `target` at the server (one of its own operations, `workspace.create-own`, or a
    /// workspace's governance) with `arguments`: what it answered, or why not.
    fn call(
        &self,
        target: tilo_actions::remote::RemoteActionTarget,
        arguments: Map<String, Value>,
    ) -> Asked<'_, Value>;

    /// The person's workspaces as their own workspace's list record names them, read through the
    /// record API and joined with each workspace's membership for its role and its owner's
    /// labels: none for an account that reads no records.
    fn listed(
        &self,
        _person: &[u8; 32],
        _labels: &tilo_server_protocol::workspaces::WorkspaceLabels,
        _workspace: Option<&str>,
    ) -> Asked<'_, tilo_server_protocol::workspaces::PersonWorkspaces> {
        Box::pin(async { Ok(tilo_server_protocol::workspaces::PersonWorkspaces::default()) })
    }
}

/// A workspace a desktop keeps, as the account lists it: the person's `role` there names it own.
#[must_use]
pub fn held(id: String, name: String, role: Option<&str>) -> Workspace {
    Workspace {
        id,
        name,
        host: None,
        role: role.map(str::to_owned),
        labels: Labels::new(),
        unattended: false,
        own: role == Some(tilo_server_protocol::workspaces::OWNER_ROLE),
        kept_here: true,
        not_here: None,
        address: None,
    }
}

/// How a session reaches the person's workspaces.
#[derive(Clone)]
pub(crate) enum Reach {
    /// The grant's own connection, to wherever the call is forwarded.
    Forwarded(Arc<Connection>),
    /// The desktop this server is part of, reached as the grant's key.
    Here(Arc<dyn Here>, Box<crate::grant_key::GrantKey>),
}

/// Why a workspace or the account did not answer.
type Refusal = ServerError;
type Labels = tilo_server_protocol::workspaces::WorkspaceLabels;

/// One workspace's session, once whoever entered it holds it: a lock per
/// workspace, so entering one does not hold another's requests.
type Entered<Run> = Arc<tokio::sync::Mutex<Option<Arc<Run>>>>;

pub struct Session {
    pub grant: String,
    pub scope: Scope,
    /// The session's name, as History shows it.
    pub label: String,
    /// The session's id, which every invocation of it belongs to.
    id: String,
    /// The person, as their workspaces name them.
    person: String,
    /// The agent the key is, which acts for the person.
    agent: String,
    /// Who its requests are by ([`Self::caller`]).
    caller: tilo_actions::remote::Caller,
    /// How the session reaches the workspaces.
    reach: Reach,
    /// The account's actions, in every tree the session walks.
    account: Account,
    /// The account's tree alone, which a call naming no workspace walks.
    own: McpServer<Provider>,
    /// The sessions in the workspaces it reaches, by [`queue`], each entered
    /// under its own lock.
    served: tokio::sync::Mutex<HashMap<String, Entered<Served>>>,
    /// The program sessions, `(workspace, id)`, the most recently used last.
    programs: tokio::sync::Mutex<Vec<(String, String)>>,
    /// The workspace tools, once a workspace served them.
    tools: Mutex<Option<Vec<Value>>>,
    pub(crate) last_used: Mutex<Instant>,
}

/// A call outside the one workspace a key for one reaches.
fn beyond_scope() -> ApiError {
    ApiError::new("beyond_scope", "this key reaches another workspace only")
}

/// A JSON-RPC error reply.
#[must_use]
pub fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn result(id: &Value, value: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":value})
}

/// The run's name: the name the client registered under (or declared), and
/// the person's run number.
#[must_use]
pub fn agent_session_label(registered: &str, initialize: &Value, number: u64) -> String {
    let declared = initialize
        .pointer("/clientInfo/title")
        .or_else(|| initialize.pointer("/clientInfo/name"))
        .and_then(Value::as_str);
    let name = [Some(registered), declared]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|name| !name.is_empty() && *name != "MCP agent")
        .unwrap_or("Agent");
    let name: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    format!("{name} #{number}")
}

impl Session {
    /// Who the session's requests are by: the key's person at the key, as its certificate names
    /// them, which the host reads as that person or as their agent. Never a label.
    pub(crate) fn caller(&self) -> tilo_actions::remote::Caller {
        self.caller.clone()
    }

    pub(crate) fn new(
        grant: &crate::store::Grant,
        scope: Scope,
        label: String,
        cert: &tilo_user_identity::DeviceCert,
        reach: Reach,
        server: std::sync::Weak<crate::Server>,
    ) -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let person = hex::encode(cert.user_public_key);
        let caller = tilo_workspace_join::key_caller::caller_of_certificate(cert);
        let account = Account::new(server, grant.clone(), reach.clone(), caller.clone());
        let grant = grant.id.clone();
        let agent = tilo_member_types::key_agent_id(&cert.device_public_key);
        let own = McpServer::for_agent(
            Joined::provider(ROOT_TREE, None, account.clone()),
            ROOT_TREE.to_owned(),
            &agent,
            &person,
        )
        .with_agent_session(&id);
        Self {
            grant,
            scope,
            label,
            id,
            person,
            agent,
            caller,
            reach,
            account,
            own,
            served: tokio::sync::Mutex::default(),
            programs: tokio::sync::Mutex::default(),
            tools: Mutex::default(),
            last_used: Mutex::new(Instant::now()),
        }
    }

    fn pinned(&self) -> Option<&str> {
        match &self.scope {
            Scope::Workspace(workspace) => Some(workspace),
            Scope::Account => None,
        }
    }

    fn touch(&self) {
        *self
            .last_used
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
    }

    /// Whether the session still reaches its workspaces.
    pub(crate) fn is_live(&self) -> bool {
        match &self.reach {
            Reach::Forwarded(connection) => connection.is_live(),
            Reach::Here(..) => true,
        }
    }

    /// The workspaces the session reaches, labelled with every one of `labels` where labels are
    /// kept.
    pub(crate) async fn workspaces(&self, labels: &Labels) -> Result<Vec<Workspace>, Refusal> {
        match &self.reach {
            Reach::Forwarded(connection) => connection.server().labelled(connection, labels).await,
            Reach::Here(here, key) => Ok(here.workspaces(key.cert())),
        }
    }

    /// `workspace` as the session reaches it, when it does.
    pub(crate) async fn workspace(&self, workspace: &str) -> Result<Option<Workspace>, Refusal> {
        match &self.reach {
            Reach::Forwarded(connection) => {
                connection.server().workspace(connection, workspace).await
            }
            Reach::Here(here, key) => Ok(here
                .workspaces(key.cert())
                .into_iter()
                .find(|held| held.id == workspace)),
        }
    }

    /// The session in `workspace`, entering it the first time. Each workspace's
    /// entry has a lock of its own, so entering one does not hold another's
    /// answers.
    async fn served(
        &self,
        workspace: &str,
        program: Option<&str>,
    ) -> Result<Arc<Served>, ServerError> {
        let slot = {
            let mut runs = self.served.lock().await;
            let slot = Arc::clone(runs.entry(queue(workspace, program)).or_default());
            drop(runs);
            slot
        };
        let mut entered = slot.lock().await;
        if let Some(known) = entered.as_ref() {
            return Ok(Arc::clone(known));
        }
        let connection = match &self.reach {
            Reach::Forwarded(connection) => connection,
            // The desktop here answers as its person, in a group of the session's own.
            Reach::Here(here, key) => {
                if !here
                    .workspaces(key.cert())
                    .iter()
                    .any(|held| held.id == workspace)
                {
                    return Err(Refusal::NotFound);
                }
                let reached = here
                    .enter(workspace, key)
                    .await
                    .map_err(Refusal::Unavailable)?;
                let provider =
                    Joined::provider(workspace, Some(reached.provider), self.account.clone());
                let server = match reached.caller {
                    Some(caller) => McpServer::admitted(provider, caller)
                        .map_err(|error| Refusal::Unavailable(error.to_string()))?,
                    None => McpServer::for_person(provider, workspace.to_owned(), &reached.person),
                }
                .with_work_group(tilo_actions::WorkGroup {
                    id: format!("{}-{}", self.id, program.unwrap_or_default()),
                    label: Some(self.label.clone()),
                    kind: "api".into(),
                    declared_id: None,
                    session: None,
                })
                .with_task_hosts(reached.tasks);
                let held = Arc::new(Served { server });
                *entered = Some(Arc::clone(&held));
                drop(entered);
                return Ok(held);
            }
        };
        // One of the person's devices keeps it: its actions are asked of that device over its
        // action service, signed by this key, and the device's members and policy decide them.
        let held = if let Some(address) = self.device_address(workspace).await {
            let device = address.address().map_err(Refusal::Unavailable)?;
            if device.workspace_id.to_string() != workspace {
                return Err(Refusal::Unavailable(
                    "that address is another workspace's".to_owned(),
                ));
            }
            let endpoint = connection.endpoint().await?;
            let actions = tilo_peer_state::actions::ActionService::new(
                connection.key.key().clone(),
                Arc::new(tilo_peer_state::actions::NoActions),
            )
            .remote(&endpoint, &device.endpoint_addr, workspace);
            Served {
                server: self.agent_surface(Arc::new(actions), workspace),
            }
        } else {
            let id = connection.server().enter(connection, workspace).await?;
            Served {
                // Every action, a change to who is in the workspace among them, is the host's
                // to run, where the workspace is kept.
                server: self.agent_surface(Arc::new(connection.device.actions(id)), workspace),
            }
        };
        let held = Arc::new(held);
        *entered = Some(Arc::clone(&held));
        drop(entered);
        Ok(held)
    }

    /// The agent surface over `actions`, the actions of `workspace`, with the account's beside
    /// them, in this session.
    fn agent_surface(&self, actions: Provider, workspace: &str) -> McpServer<Provider> {
        let actions = Joined::provider(workspace, Some(actions), self.account.clone());
        // Its programs run on the device its calls go to, as a step of this session there: only
        // a device starts tilolang processes, in their sandbox, and this server is none.
        McpServer::for_agent(actions, workspace.to_owned(), &self.agent, &self.person)
            .with_agent_session(&self.id)
            .with_programs_on_device()
    }

    /// Answer `request` in `workspace`'s session, showing the person what a
    /// tool call did beside the agent.
    async fn serve(&self, workspace: &str, request: Value) -> Reply {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let entering = timing_start();
        let served = match self.served(workspace, None).await {
            Ok(held) => held,
            Err(ServerError::NotFound) => {
                return Reply::one(error(&id, -32602, "no such workspace"));
            }
            // Said as such, so its caller asks the person for another key.
            Err(revoked @ ServerError::KeyRevoked) => {
                return Reply::one(json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32000, "message": revoked.to_string(),
                    "data": {"code": tilo_actions::remote::KEY_REVOKED, "next_steps": [crate::APPROVE_AGAIN]},
                }}));
            }
            Err(other) => return Reply::one(error(&id, -32000, &other.to_string())),
        };
        timing_done("api.enter", entering);
        let handling = timing_start();
        let answer = Box::pin(served.server.handle(request))
            .await
            .map_or_else(Reply::accepted, Reply::one);
        timing_done("api.handle", handling);
        answer
    }

    /// Where `workspace` is hosted when one of the person's devices hosts it,
    /// as their list says (a key for one workspace reads that one's).
    async fn device_address(
        &self,
        workspace: &str,
    ) -> Option<tilo_server_protocol::workspaces::KeepingDeviceAddress> {
        let address = self.workspace(workspace).await.ok()??.address?;
        // A listed address with a hint is a device's own, never the answering device's.
        address.address().ok()?;
        Some(address)
    }

    /// Answer the client's `initialize`. A pinned session enters its one
    /// workspace now, so a workspace that cannot be reached fails the
    /// connect, with the JSON-RPC error it failed with.
    pub(crate) async fn initialize(&self, request: &Value) -> Result<Value, Value> {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        if let Some(workspace) = self.pinned().map(str::to_owned) {
            let reply = self.serve(&workspace, request.clone()).await;
            let answer = reply.messages.into_iter().last().ok_or_else(|| {
                error(
                    &id,
                    -32000,
                    "your workspace didn't answer; try again in a minute",
                )
            })?;
            if answer.get("error").is_some() {
                return Err(answer);
            }
            return Ok(answer);
        }
        let asked = request
            .pointer("/params/protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let version = PROTOCOL_VERSIONS
            .into_iter()
            .find(|version| *version == asked)
            .unwrap_or("2025-06-18");
        Ok(result(
            &id,
            &json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "tilo", "title": "Tilo", "version": env!("CARGO_PKG_VERSION")},
                "instructions": ACCOUNT_INSTRUCTIONS,
            }),
        ))
    }

    /// Answer one message after `initialize`.
    pub(crate) async fn handle(&self, request: Value) -> Reply {
        self.touch();
        if let Some(workspace) = self.pinned().map(str::to_owned) {
            return Box::pin(self.serve(&workspace, request)).await;
        }
        let id = request.get("id").cloned();
        let method = request
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(id) = id else {
            // Notifications concern the server's own session.
            return Reply::accepted();
        };
        match method {
            "ping" => Reply::one(result(&id, &json!({}))),
            "tools/list" => Reply::one(result(&id, &json!({"tools": self.account_tools()}))),
            "tools/call" => self.account_call(&id, request).await,
            "resources/list" => Reply::one(result(&id, &json!({"resources": []}))),
            _ => Reply::one(error(&id, -32601, "Method not found")),
        }
    }

    /// The workspace tools, each with the `workspace` it acts in: the ones a
    /// workspace served, or, before one did, the same set the API and every
    /// session serve, so an account key and a one-workspace key see one
    /// vocabulary.
    fn account_tools(&self) -> Vec<Value> {
        self.known_tools().map_or_else(shared_tools, |known| {
            known.iter().map(with_workspace_argument).collect()
        })
    }

    /// The id of the workspace `named`: an id as it is, or the account's
    /// workspace of that name, so an agent may say `sdkfix` as the CLI and
    /// SDKs do.
    async fn workspace_id(&self, named: &str) -> Option<String> {
        if uuid::Uuid::parse_str(named).is_ok() {
            return Some(named.to_owned());
        }
        self.workspaces(&Labels::new())
            .await
            .ok()?
            .into_iter()
            .find(|workspace| crate::calls::names(named, &workspace.name))
            .map(|workspace| workspace.id)
    }

    fn known_tools(&self) -> Option<Vec<Value>> {
        self.tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Learn the workspace tools from `workspace`'s session.
    async fn learn_tools(&self, workspace: &str) -> Option<Vec<Value>> {
        let listed = self
            .serve(
                workspace,
                json!({"jsonrpc":"2.0","id":"tilo-api-tools","method":"tools/list"}),
            )
            .await;
        let tools = listed
            .messages
            .last()?
            .pointer("/result/tools")?
            .as_array()?
            .clone();
        *self
            .tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tools.clone());
        Some(tools)
    }

    /// A call of an account session: in the workspace it names, or on the account's tree when
    /// it names none.
    async fn account_call(&self, id: &Value, mut request: Value) -> Reply {
        let named = request
            .pointer("/params/arguments")
            .and_then(|arguments| arguments.get(WORKSPACE_ARGUMENT))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(named) = named else {
            if !on_account(request.pointer("/params/arguments")) {
                return Reply::one(error(id, -32602, NAME_THE_WORKSPACE));
            }
            return Box::pin(self.own.handle(request))
                .await
                .map_or_else(Reply::accepted, Reply::one);
        };
        let workspace = self.workspace_id(&named).await.unwrap_or(named);
        // A key for one workspace reaches it alone: a tool naming another is a call that failed,
        // which the agent reads, not a protocol error.
        if let Some(pinned) = self.pinned()
            && pinned != workspace
        {
            return Reply::one(result(
                id,
                &json!({"content": [{"type": "text",
                    "text": format!("this key reaches {pinned} alone")}],
                    "isError": true}),
            ));
        }
        if let Some(arguments) = request
            .pointer_mut("/params/arguments")
            .and_then(Value::as_object_mut)
        {
            arguments.remove(WORKSPACE_ARGUMENT);
        }
        let reply = self.serve(&workspace, request).await;
        if self.known_tools().is_none() {
            self.learn_tools(&workspace).await;
        }
        reply
    }

    /// Call `tool` with `arguments` in `workspace` (`None` for the account, or for the one
    /// workspace a session for one acts in), as a step of the invocation group `group`
    /// (`{"id", "title"}`): its typed result. Every route of the API calls this.
    ///
    /// # Errors
    /// The session reaches no such workspace, the call was malformed, or the tool refused it.
    pub async fn typed(
        &self,
        workspace: Option<&str>,
        tool: &str,
        arguments: Value,
        group: Option<Value>,
    ) -> Result<Value, ApiError> {
        self.touch();
        let arguments = match arguments {
            Value::Null => json!({}),
            arguments => arguments,
        };
        match self.reached(workspace, Some(&arguments)).await? {
            Some(workspace) => {
                self.typed_in(&workspace, None, tool, arguments, group)
                    .await
            }
            None => Box::pin(self.own.typed(tool, arguments, group))
                .await
                .map_err(|refused| {
                    ApiError::of_answer(Some(&refused.error), refused.action.as_ref())
                }),
        }
    }

    /// What `ask` lists in `workspace` (`None` for the account, or for the one workspace a
    /// session for one acts in), typed: the walk's listing, as every route lists.
    ///
    /// # Errors
    /// The session reaches no such workspace, or the listing was refused.
    pub async fn ls(
        &self,
        workspace: Option<&str>,
        ask: tilo_actions::tree::LsAsk<'_>,
        language: Option<&str>,
    ) -> Result<tilo_actions::tree::answers::Listing, ApiError> {
        self.touch();
        let path = ask.path.map(|path| json!({"path": path}));
        // A listing names each type and action as the programs this API runs write them (a
        // record is `tasks.Task`, never the `tl.so.tilo.tasks.Task` it is published as), so a
        // name read off a row is the one a program and a path name it by. The language goes with
        // the call: the session's walk is shared by every key that reaches this grant.
        let walked = if let Some(workspace) = self.reached(workspace, path.as_ref()).await? {
            let served = self.served(&workspace, None).await?;
            let walk = served
                .server
                .walk()
                .clone()
                .in_language(language.map(str::to_owned));
            Box::pin(walk.ls(ask, served.server.program_forms())).await
        } else {
            let walk = self
                .own
                .walk()
                .clone()
                .in_language(language.map(str::to_owned));
            Box::pin(walk.ls(ask, self.own.program_forms())).await
        }
        .map_err(|why| listed_refusal(why.to_string()))?;
        walked
            .listing
            .map_err(|said| ApiError::new("not_found", said))
    }

    /// The workspace a call naming `workspace` with `arguments` goes to, or `None` for the
    /// account's own tree.
    async fn reached(
        &self,
        workspace: Option<&str>,
        arguments: Option<&Value>,
    ) -> Result<Option<String>, ApiError> {
        Ok(Some(match (self.pinned(), workspace) {
            (Some(pinned), Some(asked)) if pinned != asked => {
                return Err(beyond_scope());
            }
            (Some(pinned), _) => pinned.to_owned(),
            (None, Some(named)) => self
                .workspace_id(named)
                .await
                .unwrap_or_else(|| named.to_owned()),
            (None, None) if on_account(arguments) => return Ok(None),
            (None, None) => return Err(ApiError::new("invalid_request", NAME_THE_WORKSPACE)),
        }))
    }

    /// [`Self::typed`] in `workspace`, on the queue of the program session `program` when it
    /// names one.
    async fn typed_in(
        &self,
        workspace: &str,
        program: Option<&str>,
        tool: &str,
        arguments: Value,
        group: Option<Value>,
    ) -> Result<Value, ApiError> {
        let served = self.served(workspace, program).await?;
        Box::pin(served.server.typed(tool, arguments, group))
            .await
            .map_err(ApiError::from)
    }

    /// The account's actions, as this session reaches them.
    pub(crate) const fn account(&self) -> &Account {
        &self.account
    }

    /// Run `arguments` (the `tilo` tool's: `{program, confirm}`) in
    /// `workspace`, in the program session `session` names, or a new one
    /// when it names none: the run, and the session it ran in.
    ///
    /// # Errors
    /// The run reaches no such workspace, or `session` names a session that
    /// ended.
    pub async fn run_program(
        &self,
        workspace: &str,
        session: Option<&str>,
        arguments: Value,
        group: Option<Value>,
    ) -> Result<(Value, String), ApiError> {
        if self.pinned().is_some_and(|pinned| pinned != workspace) {
            return Err(beyond_scope());
        }
        self.touch();
        let session = self.program_session(workspace, session).await?;
        let ran = self
            .typed_in(workspace, Some(&session), "tilo", arguments, group)
            .await?;
        Ok((ran, session))
    }

    /// The program session `asked` names in `workspace`, now the most
    /// recently used, or a new one when it names none. A new one beyond
    /// [`MAX_PROGRAM_SESSIONS`] ends the least recently used.
    async fn program_session(
        &self,
        workspace: &str,
        asked: Option<&str>,
    ) -> Result<String, ApiError> {
        let mut sessions = self.programs.lock().await;
        let id = match asked {
            Some(asked) => {
                let at = sessions
                    .iter()
                    .position(|(known, id)| known == workspace && id == asked)
                    .ok_or_else(|| {
                        ApiError::new(
                            "not_found",
                            "that program session ended: its lets and references are gone; \
                             leave `session` out to start a new one",
                        )
                    })?;
                sessions.remove(at).1
            }
            None => uuid::Uuid::new_v4().simple().to_string(),
        };
        sessions.push((workspace.to_owned(), id.clone()));
        let over = sessions.len().saturating_sub(MAX_PROGRAM_SESSIONS);
        let ended: Vec<String> = sessions
            .drain(..over)
            .map(|(workspace, id)| queue(&workspace, Some(&id)))
            .collect();
        drop(sessions);
        for queue in &ended {
            self.served.lock().await.remove(queue);
        }
        Ok(id)
    }

    /// End the run: the agent leaves every workspace. The grant's session
    /// with the server, which its other runs share, ends with the last of
    /// them, or when the grant is revoked.
    pub(crate) async fn close(&self) {
        self.served.lock().await.clear();
    }
}

/// The key a workspace's run is kept under: the workspace, or the queue of
/// one program session there.
fn queue(workspace: &str, program: Option<&str>) -> String {
    program.map_or_else(|| workspace.to_owned(), |id| format!("{workspace} {id}"))
}

/// Why a call of an account session that names no workspace was refused.
const NAME_THE_WORKSPACE: &str = "name the workspace this acts in: `workspace`, its id or its \
name as account/workspaces#list answers them; only paths under `account` need none";

/// Whether a call with `arguments` and no workspace walks the account's tree: a path under
/// `account`, or none, which lists it.
fn on_account(arguments: Option<&Value>) -> bool {
    let path = arguments
        .and_then(|arguments| arguments.get("path"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    path.is_empty() || path.split(['/', '#']).next() == Some("account")
}

/// What an account session is told first: how to reach the account and its
/// workspaces, and how a product gives each customer's agent a workspace of
/// its own.
pub const ACCOUNT_INSTRUCTIONS: &str = "You act in the person's Tilo workspaces. \
Paths under `account` manage them and need no `workspace`: `tilo_ls account` lists its actions; \
`tilo_do {path: \"account/workspaces#list\"}` names the workspaces, \
each with the part the person takes in it (`owner` for one of their own, else the role they were \
invited with), \
`account/workspaces#create {name, labels?}` makes one, labelled for your programs to find it by \
(`labels: {customer_id: \"cus_8121\"}`, which only the person's keys read), \
`account/workspaces#list {labels?}` lists those labelled so, \
`account/workspaces#branch {workspace, name, labels?}` makes a new one of the person's own that starts as \
a copy of one of theirs (every record with its history, and its files; not its conversations, \
nor anyone but the person) and goes on apart from it, so a workspace set up once is branched per task \
or customer, and `account/workspaces#delete {workspace}` deletes one \
of the person's own for good, with everything in it and every key minted for it (no undo; the call \
is the confirmation, so delete only what you were asked to). Every other call acts in one workspace, \
named by id in its `workspace` argument. To give another agent one workspace and nothing else \
(one workspace per customer), `tilo_do {path: \"account/keys#mint\", args: {workspace}}` answers \
an `mcp_url` and a `token` for it; revoking this key ends every key it minted. \
`tilo_ls workspace` (with `workspace`) lists the workspace's governance beside its apps, as any \
path lists: its people (`workspace/members`), its open invitations (`workspace/invitations`, whose \
`invite {role}` answers the `link` that brings a person in), its wait list (`workspace/waiting`), \
the servers keeping it (`workspace/servers`), the versions of apps and the bots it \
uses (`workspace/apps`) and its mail accounts (`workspace/mail-accounts`). \
A command an agent runs in a workspace's Linux machine (`terminal#run`) asks the person each \
time; `tilo_do {path: \"account/workspaces#unattended\", args: {workspace, on: true}}` asks them once \
to let keys minted for that workspace alone run commands there without asking (and in branches \
made from it), answering `pending` until they decide; this key itself is still asked, and \
`{on: false}` asks again from the next command. \
`tilo_ls invocations` (with `workspace`, `limit` and `cursor`) lists a workspace's invocations in records this \
key may read, newest first, whoever made them, read whole through the record API: who made \
it, how it stands \
(`waiting` for the person, `running`, `ended`, `failed`, `cancelled`, `undone`), what it changed and \
whether it can still be taken back; its `id` is the invocation `tilo_status` reads, stops (`cancel`) \
and takes back (`undo`). \
A call that changed a record answers its `link`, and `tilo_link {path, workspace}` answers the link \
to anything a path names: hand it to the person reviewing your work. It opens the record in its \
app for the workspace's members and carries no secret, so invite the person first. \
Files go in with `tilo_put_begin`/`_append`/`_finish` (or `PUT /v1/workspaces/<workspace>/contents/<hash>`), answering \
a `tilo.content:<hash>` an action takes; an action that makes a file (Writer's `export-content`) \
names its `tilo.content:` in the answer's resources, and `tilo_get {content, offset}` reads it back.";

/// The tools every session serves, each with the `workspace` an account
/// session's call names: what the API and every workspace session answer,
/// so a key to all the person's workspaces is offered the same vocabulary as
/// a key for one.
fn shared_tools() -> Vec<Value> {
    tilo_mcp::tools_json()
        .get("tools")
        .and_then(Value::as_array)
        .map(|tools| tools.iter().map(with_workspace_argument).collect())
        .unwrap_or_default()
}

/// `tool` with the `workspace` argument an account session adds: required
/// but for paths under `account`.
fn with_workspace_argument(tool: &Value) -> Value {
    let mut tool = tool.clone();
    let Some(schema) = tool.get_mut("inputSchema").and_then(Value::as_object_mut) else {
        return tool;
    };
    let properties = schema
        .entry("properties")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(properties) = properties.as_object_mut() {
        properties.insert(
            WORKSPACE_ARGUMENT.into(),
            json!({"type":"string","description":"The workspace this acts in: its id, as account/workspaces#list answers it, or its name. Omit it for paths under `account`."}),
        );
    }
    tool
}

/// A clock read for timing one phase of a call, when the `tilo_api::timing`
/// target is at debug: off, it reads no clock.
fn timing_start() -> Option<Instant> {
    tracing::enabled!(target: "tilo_api::timing", tracing::Level::DEBUG).then(Instant::now)
}

/// Time the phase `step`, begun at `started` ([`timing_start`]), in
/// microseconds: `TIMING <step> <µs>` says where a slow call waited.
fn timing_done(step: &'static str, started: Option<Instant>) {
    if let Some(started) = started {
        tracing::debug!(
            target: "tilo_api::timing",
            "TIMING {step} {}",
            started.elapsed().as_micros()
        );
    }
}

/// Why a listing was refused, as the API answers refusals: the code the walk's words start
/// with where they name one, else `not_found`.
pub(crate) fn listed_refusal(why: String) -> ApiError {
    let coded = |code: &&str| {
        code.chars()
            .all(|character| character.is_ascii_lowercase() || character == '_')
    };
    match why.split_once(": ") {
        Some((code, said)) if coded(&code) => ApiError::new(code, said),
        _ => ApiError::new("not_found", why),
    }
}
