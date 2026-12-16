//! Using another peer's actions: a transport-neutral vocabulary.
//!
//! A peer that serves live apps (a desktop session, a headless app server)
//! can let an authenticated remote caller list the actions it
//! publishes, invoke one, follow its progress, and cancel it. This module is
//! the whole contract between the two sides:
//!
//! - [`RemoteActionMessage`] — requests and their answers, wrapped in a
//!   versioned [`RemoteActionFrame`] that any transport carries as opaque
//!   bytes.
//! - [`ActionProvider`] — what a peer implements to answer them; `tilo_action_calls::serve`
//!   maps one request frame onto a provider. Answers that need an
//!   application's help arrive later as a [`Pending`], so no caller blocks.
//! - [`CatalogueQuery`] — paged, filtered browsing of what a provider offers.
//! - `tilo_action_calls::InvocationLog` — the idempotency rule every provider shares: an
//!   invocation is keyed by its caller-chosen [`InvocationId`], so a retry
//!   after a lost reply observes the original invocation instead of running
//!   the action twice.
//!
//! Who is calling is never read from a payload. The transport that
//! authenticated the connection constructs the [`Caller`] and hands it to the
//! provider beside the message; nothing in a frame can name or change it.
//!
//! Descriptors, addresses, arguments, outputs and lifecycle updates are the
//! same types the local action surface already uses ([`ActionDescriptor`](crate::api::ActionDescriptor),
//! [`ActionAddress`], [`InvocationUpdate`], [`ActionOutput`],
//! [`ActionFailure`]), so a remote caller sees exactly what a local one does.

use serde::{Deserialize, Serialize};

pub use window_actions::{activation_requested, link_scheme, render_anchor};

#[macro_use]
pub(crate) mod wire;

pub mod admitted;
/// Tilo's HTTP API, asked on a connection to the device's daemon.
pub mod api;
pub use admitted::{Admits, Admitted, LiveRead, LiveView, Outcome, ReportsProgress, Serving};
mod application;
pub mod asked;
/// An app's sound output on the device, on the connection its launcher handed it.
pub mod audio_output;
/// An outside service's call carried into a workspace's call, on an app's connection.
pub mod call;
mod caller;
/// An app's own place in a workspace's call, on the connection its launcher handed it.
pub mod native_media;
/// A shell the device's shell runtime runs, carried on an app's connection.
pub mod shell;
pub use caller::{Caller, Invited, KeptCaller, KeyCall, PlacedCaller, device_agent_id};
pub mod argument_parts;
pub mod launch_attestation;
pub mod signed_invocation;
pub use signed_invocation::{CallAllowed, SignedCall, SignedInvocation};
pub mod asking;
mod catalogue;
mod changes;
mod confirmation;
mod content_get;
mod content_link;
mod content_put;
mod handed_on;
mod pending;
pub mod person_day;
pub mod person_device_context;
pub mod person_events;
pub mod person_imessage;
pub mod person_initiative;
pub mod person_knowledge;
pub mod person_profiles;
pub mod person_telling;
pub mod press_arguments;
pub mod press_points;
mod vault;
pub use vault::{
    ItemRef, VAULT_FIND, VAULT_ITEM_KIND, VAULT_KEEP, VAULT_PROVIDER, VAULT_RELEASE,
    VAULT_RESOURCE, VAULT_SECRET_ANSWERS, item_param, takes_item, vault_target,
};
#[cfg(any(test, feature = "test-support"))]
pub mod probe;
mod providers;
mod resource_read;
pub mod secret_arguments;
mod session_state;
mod shared_provider;
mod store_commands;
#[cfg(any(test, feature = "test-support"))]
mod test_provider;
pub use session_state::{SessionState, SyncState, WorkspaceState};
mod wait;
mod watch;
pub use watch::{CHANGED_UNAVAILABLE, Here, HereWindow, KEY_GRANTS, PRESENCE, WatchScope};
mod window_actions;
mod within;

pub use application::{
    APPLICATION_PROVIDER, application_action_target, application_open_target, application_provider,
    application_provider_resource, application_provider_token, application_resource_target,
    valid_file_name,
};
pub use confirmation::{
    ASK, ASK_PROVIDER, ASK_RESOURCE, ASK_WITH_CHOICES, Confirmation, ConfirmationQuestion,
    ConfirmationReply, MAX_ASK_CHARS, MAX_ASK_CHOICES, MAX_CHOICE_CHARS, PersonAnswer, PersonAsk,
    argument_digest, ask_target, is_ask, unanswered as confirmation_unanswered,
};
pub use providers::{
    APPLICATION_OPEN_ACTION, APPLICATION_RESOURCE_KIND, APPLICATION_RESOURCE_PREFIX,
    APPLICATION_START_ACTION, DEVICE_FILES_FOLDER, DEVICE_FILES_PROVIDER, DEVICE_FILES_VERBS,
    OWN_PROVIDER, SHARE_LINK_ACTION, WORKSPACE_FILES_READS, WORKSPACE_PROVIDER, names_app,
    names_its_own_app, record_in, record_path,
};

pub use catalogue::{
    CanonicalActionRoute, CatalogueLimits, CataloguePage, CatalogueProvider, CatalogueQuery,
    CatalogueResource, CatalogueRow, MAX_BY_RESOURCE_PAGE, MAX_CATALOGUE_PAGE,
    MAX_CATALOGUE_PAGE_BYTES, Offered, ProvidedPackage, ProvidedResource, ResourceViewLocator,
    RowVisibility, ViewResourceQuery, compact, expand, rows_weight, stem_word, truncate_bytes,
    truncate_resources, truncate_rows,
};
pub use changes::{CHANGE_FEED_UNAVAILABLE, ChangeFeed, ChangePage, ResourceChanged, What};
pub use content_get::{CONTENT_GETS_UNAVAILABLE, ContentGetAnswer, ContentGets, ContentPiece};
pub use content_link::{
    CONTENT_LINK_TTL_SECS, CONTENT_LINKS_UNAVAILABLE, ContentLink, ContentLinkAsk, ContentLinkFile,
    MAX_CONTENT_LINK_FILES, viewable,
};
pub use content_put::{
    CONTENT_PUTS_UNAVAILABLE, CONTENT_REFERENCE, ContentPut, ContentPutAnswer, ContentPutStep,
    ContentPuts, HostedContentPuts, MAX_CONTENT_PUT_AHEAD, MAX_CONTENT_PUT_CHUNK, MAX_HAVE_HASHES,
    MAX_HOSTED_CONTENT_PUTS, MAX_OPEN_CONTENT_PUTS, MAX_PUT_MANY_BYTES, MAX_PUT_MANY_FILES,
    content_hash,
};
pub use store_commands::{STORE_COMMANDS_UNAVAILABLE, StoreCommands};
mod execution_lease;
pub use execution_lease::ExecutionLease;
pub use pending::{Abandoned, Completer, Pending, PendingPoll, pending};
pub use resource_read::{
    DEVICE_JOBS, DEVICE_SETTINGS, DEVICE_SETTINGS_REFUSED, Decided, HeldCopies, ListedResource,
    RESOURCE_READ_REFUSED, RESOURCE_READS_FOR_AGENTS, RESOURCE_READS_UNAVAILABLE,
    RESOURCE_WRITE_REFUSED, ReadingAnswer, ReadsAnswer, ResourceAddress, ResourceAsk, ResourceCopy,
    ResourceReadings, ResourceReads, ResourceWake, answered, device_job_address, device_job_path,
    device_record_address, device_record_space, parse_device_record_space, parse_job_path,
    reads_answer, record_value, unanswered,
};
#[cfg(any(test, feature = "test-support"))]
pub use test_provider::TestProvider;
pub use wait::{MAX_REMOTE_WAIT, MAX_REMOTE_WAIT_MS, UpdateMark, deadline as wait_deadline};

use crate::api::ActionAddress;
use crate::context::ActionContext;
use crate::outcome::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate};
use crate::params::ARGUMENTS_JSON_PREFIX;

/// Version of the [`RemoteActionFrame`] schema this build speaks.
///
/// Additive changes keep the version; a change an older peer would misread
/// bumps it, and [`RemoteActionFrame::decode`] refuses a version it does not know.
pub const REMOTE_ACTIONS_VERSION: u16 = 5;

/// Upper bound on one encoded frame: a provider pages its catalogue rather than raise this.
pub const MAX_REMOTE_ACTION_FRAME_BYTES: usize = 1024 * 1024;

/// The most raw bytes one piece of content carries, into a workspace's store
/// ([`ContentPutStep::Append`]) or out of it ([`ContentGetAnswer`]): hex doubles
/// them, and a caller splits anything larger.
pub const MAX_CONTENT_FRAME_BYTES: usize = 384 * 1024;

/// Which published action an invocation names on the provider.
///
/// `provider` is an opaque token the provider issued in a [`CataloguePage`]
/// (which live app published the action); `address` is the app's own stable
/// resource/action pair. A caller copies both from a catalogue entry and
/// never constructs a provider itself.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteActionTarget {
    pub provider: String,
    pub address: ActionAddress,
}

/// The provider the actions on a workspace's layout are published under, by the device that keeps
/// it: a device's own, so a change made through it shows no window of its own.
pub const LAYOUT_PROVIDER: &str = "tilo.layout";
/// The resource those actions are published on: the layout of the workspace the call is made in.
pub const LAYOUT_RESOURCE: &str = "workspace:layout";

/// The provider a workspace's own governance actions (membership, roles, grants,
/// bans) are answered under. It is the provider's, not an app's, so it is the
/// one provider a caller names without reading it from a catalogue page.
pub const WORKSPACE_GOVERNANCE_PROVIDER: &str = tilo_action_policy::agent_answers::WORKSPACE_APP;
/// The resource kind of a workspace's governance resource.
pub const WORKSPACE_GOVERNANCE_KIND: &str = "workspace.permissions";

impl RemoteActionTarget {
    /// The governance action granted as `verb` (one of
    /// `tilo_action_policy::roles::governance`, `server.add` and the like) on
    /// the workspace `workspace`, at the address its tree publishes it
    /// ([`workspace_governance_address`]).
    #[must_use]
    pub fn workspace_governance(workspace: &str, verb: &str) -> Self {
        Self {
            provider: WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
            address: workspace_governance_address(workspace, verb),
        }
    }
}

/// The root of a workspace's governance tree: the workspace itself, the
/// resource an agent's path `workspace` names.
#[must_use]
pub fn workspace_governance_resource(workspace: &str) -> String {
    format!("{WORKSPACE_GOVERNANCE_KIND}:{workspace}")
}

/// The servers keeping a workspace, under its governance root
/// (`workspace/servers`).
pub const WORKSPACE_SERVERS: &str = "servers";
/// The apps and bots a workspace uses, under its governance root
/// (`workspace/apps`).
pub const WORKSPACE_APPS: &str = "apps";
/// The attestors a workspace trusts and the publisher keys it refuses, under
/// its governance root (`workspace/trust`).
pub const WORKSPACE_TRUST: &str = "trust";
/// The registries a workspace fetches apps from, under its governance root
/// (`workspace/registries`).
pub const WORKSPACE_REGISTRIES: &str = "registries";
/// The limits a workspace's owners set on what members post there, under its
/// governance root (`workspace/content`): the largest file a host keeps and
/// what one member's files may take, now and in any hour. Read by every
/// member as the Workspace package's `content` root.
pub const WORKSPACE_CONTENT: &str = "content";
/// The mail accounts a workspace keeps on its server, under its governance
/// root (`workspace/mail-accounts`): `tilo.accounts`'s, reached by path.
pub const WORKSPACE_MAIL_ACCOUNTS: &str = "mail-accounts";
/// The items of a workspace's vault, under its governance root
/// (`workspace/vault`): `tilo.vault`'s, reached by path.
pub const WORKSPACE_VAULT: &str = "vault";
/// The model providers a workspace keeps on its server, under its governance
/// root (`workspace/models`): `tilo.models`'s, reached by path.
pub const WORKSPACE_MODELS: &str = "models";
/// The people in a workspace, under its governance root (`workspace/members`).
pub const WORKSPACE_MEMBERS: &str = "members";
/// One person among a workspace's people (`workspace/members/<person>`, their user public key
/// in hex): what changes their role and removes them is published on them.
pub const WORKSPACE_MEMBER: &str = "members/*";
/// The workspace's action that issues an invitation: letting someone in put off until they
/// redeem it, so the workspace's `add-member` grants decide it for the role it hands out, as they
/// decide redeeming it.
pub const WORKSPACE_INVITE: &str = "invite";
/// The action `workspace/members#admit` publishes: admit a person to the workspace at a place,
/// whether or not they held one, as [`WORKSPACE_MEMBER_PLACED`] would a member's. The change that
/// admits them keeps their membership record with it.
pub const WORKSPACE_MEMBER_ADMITTED: &str = "admit";
/// The action `workspace/members/<person>#role` publishes: change the place of a person the
/// workspace holds. A person it does not hold is added by [`WORKSPACE_MEMBER_ADMITTED`], never
/// given a place here.
pub const WORKSPACE_MEMBER_PLACED: &str = "role";
/// The action `workspace/members/<person>#remove` publishes: remove the person, as the
/// workspace's grants on removing let whoever asks, or themselves.
pub const WORKSPACE_MEMBER_REMOVED: &str = "remove";
/// The invitations a workspace has open, under its governance root
/// (`workspace/invitations`).
pub const WORKSPACE_INVITATIONS: &str = "invitations";
/// The addresses left at a workspace's entry while it takes people by
/// invitation, under its governance root (`workspace/waiting`).
pub const WORKSPACE_WAITING: &str = "waiting";
/// The grants of a workspace's policy, under its governance root (`workspace/permissions`).
pub const WORKSPACE_PERMISSIONS: &str = "permissions";
/// One grant of a workspace's policy (`workspace/permissions/<grant>`, by its id): what takes
/// it back is published on it.
pub const WORKSPACE_PERMISSION: &str = "permissions/*";
/// The operation a workspace's grant is taken back by, published as
/// `workspace/permissions/<grant>#revoke`: by the person who gave it, or by whoever the
/// workspace's policy lets revoke grants.
pub const WORKSPACE_GRANT_REVOKE: &str = "grant.revoke";
/// The operation that lets a person or a role read one resource (`workspace/members#grant-read`):
/// a grant on the resource's own node, admitted by the workspace's grant on granting. Who belongs
/// to a channel, a shared folder or any resource is who reads it, so this is how one is let in
/// (`tilo_action_policy::reading`).
pub const WORKSPACE_READ_GRANT: &str = "reading.grant";
/// The operation that keeps a person or a role from reading one resource
/// (`workspace/members#revoke-read`), admitted by the workspace's grant on revoking.
pub const WORKSPACE_READ_REVOKE: &str = "reading.revoke";
/// The operation that shares one item of the workspace's files with a person
/// (`workspace/members#share-file`): a role over that file or folder alone, on the tree node it
/// stands at, so the person opens it and nothing beside it. A role of none takes it back.
pub const WORKSPACE_SHARE_FILE: &str = "file.share";
/// The roles a workspace's people hold over its parts, under its member list
/// (`workspace/grants`).
pub const WORKSPACE_GRANTS: &str = "grants";
/// Give a person, or everyone, a role over one part of the workspace, or take that share back
/// (`workspace/grants#set`): `person` (their root key in hex, or `everyone`), `address` (such as
/// `<workspace>/files/**`) and `role` (none takes the share back).
pub const WORKSPACE_GRANT_SET: &str = "grant.set";
/// Let an app reach a part of the workspace for some kinds of action, or take that back
/// (`workspace/grants#app`): `app`, and either `device` (a device key in hex, for the grant that
/// lets the app drive it) or `node` (the part of the workspace, in its text form), `kinds`
/// (`read` or `all`) and `allowed` (false takes the grant back). The change is decided as any
/// grant is, and names the signing person as the one who gave it.
pub const WORKSPACE_APP_GRANT: &str = "app.grant";
/// The workspace's record of its agents, under its governance root (`workspace/agents`): who
/// works in the workspace, changed only by the three actions published there.
pub const WORKSPACE_AGENTS: &str = "agents";
/// Make an agent of the workspace (`workspace/agents#create`): the record's `create_agent`, its
/// arguments as that action takes them. Answers `{agent}`, the agent's id.
pub const WORKSPACE_AGENT_CREATE: &str = "agent.create";
/// Change one of the workspace's agents (`workspace/agents#update`): `{action, arguments}`, any
/// action of the record but making and retiring one, by its id and with its arguments.
pub const WORKSPACE_AGENT_UPDATE: &str = "agent.update";
/// Retire one of the workspace's agents (`workspace/agents#delete`): `{agent}`, its id. What it
/// did stays readable under its name.
pub const WORKSPACE_AGENT_DELETE: &str = "agent.delete";
/// The app that keeps a workspace's record of its agents: the workspace's own service.
pub const WORKSPACE_AGENTS_APP: &str = "tilo.workspace";
/// The kind of the workspace's record of its agents: what [`WORKSPACE_AGENT_CREATE`],
/// [`WORKSPACE_AGENT_UPDATE`] and [`WORKSPACE_AGENT_DELETE`] write.
pub const WORKSPACE_AGENTS_KIND: &str = "tilo.workspace.agent";
/// The steps of the record of agents [`WORKSPACE_AGENT_UPDATE`] takes: every one but making and
/// retiring an agent, and where an agent waits or runs, which the device that runs it writes.
pub const WORKSPACE_AGENT_CHANGES: [&str; 15] = [
    "set-agent-spend-limit",
    "record-agent-spend",
    "rename-agent",
    "set-agent-avatar",
    "set-agent-model",
    "set-agent-instruction",
    "pause-agent",
    "resume-agent",
    "start-sub-agent",
    "note-sub-agent",
    "stop-sub-agent",
    "sub-agent-stands",
    "sub-agent-produced",
    "sub-agent-coding",
    "set-sub-agent-limits",
];

/// What the agents' action `operation` (one of [`WORKSPACE_AGENT_CREATE`],
/// [`WORKSPACE_AGENT_UPDATE`] and [`WORKSPACE_AGENT_DELETE`]) writes: the steps the workspace's
/// host takes in its record of its agents when it answers the call. Nothing for any other
/// operation.
#[must_use]
pub fn workspace_agent_effects(operation: &str) -> Vec<crate::ActionEffect> {
    let step =
        |verb: &str| crate::ActionEffect::new(WORKSPACE_AGENTS_APP, WORKSPACE_AGENTS_KIND, verb);
    match operation {
        WORKSPACE_AGENT_CREATE => vec![step("create-agent")],
        WORKSPACE_AGENT_UPDATE => WORKSPACE_AGENT_CHANGES
            .iter()
            .map(|verb| step(verb))
            .collect(),
        WORKSPACE_AGENT_DELETE => vec![step("retire-agent")],
        _ => Vec::new(),
    }
}
/// Where a workspace's governance tree publishes the actions it grants by
/// another name: the operation a grant and a policy name it by, the resource
/// under the root it is on (none for the root itself) and its id there, as a
/// person names it. An operation not listed is published on the root under its
/// own name; one listed on [`WORKSPACE_MEMBER`] is published on each person, who
/// is its `person`. One listed on [`WORKSPACE_PERMISSION`] is published on each of the
/// workspace's grants.
pub const WORKSPACE_MEMBER_LIST_PUBLISHED: [(&str, Option<&str>, &str); 50] = [
    (
        "member.add",
        Some(WORKSPACE_MEMBERS),
        WORKSPACE_MEMBER_ADMITTED,
    ),
    (
        "member.add",
        Some(WORKSPACE_MEMBER),
        WORKSPACE_MEMBER_PLACED,
    ),
    (
        "remove-member",
        Some(WORKSPACE_MEMBER),
        WORKSPACE_MEMBER_REMOVED,
    ),
    ("member.name", Some(WORKSPACE_MEMBERS), "name"),
    // Banning and lifting a ban name a person who need not be a member any more (a ban
    // removes them), so both are the members' verbs, taking the person, not one member's.
    ("ban", Some(WORKSPACE_MEMBERS), "ban"),
    ("unban", Some(WORKSPACE_MEMBERS), "unban"),
    ("invite", Some(WORKSPACE_INVITATIONS), "invite"),
    ("invitation.list", Some(WORKSPACE_INVITATIONS), "list"),
    ("invitation.cancel", Some(WORKSPACE_INVITATIONS), "cancel"),
    ("wait-list.list", Some(WORKSPACE_WAITING), "list"),
    ("wait-list.remove", Some(WORKSPACE_WAITING), "unlist"),
    ("wait-list.mail", Some(WORKSPACE_WAITING), "mail"),
    ("server.list", Some(WORKSPACE_SERVERS), "list"),
    ("server.add", Some(WORKSPACE_SERVERS), "add"),
    ("server.remove", Some(WORKSPACE_SERVERS), "remove"),
    ("server.move", Some(WORKSPACE_SERVERS), "move"),
    ("copies.set", Some(WORKSPACE_SERVERS), "copies"),
    ("copies.read", Some(WORKSPACE_SERVERS), "keeps"),
    ("content.held", Some(WORKSPACE_SERVERS), "content"),
    ("content.policy", Some(WORKSPACE_CONTENT), "policy"),
    ("content.set-policy", Some(WORKSPACE_CONTENT), "set-policy"),
    ("trust.list", Some(WORKSPACE_TRUST), "list"),
    ("trust.revoked", Some(WORKSPACE_TRUST), "revoked"),
    ("trust.add", Some(WORKSPACE_TRUST), "add"),
    ("trust.remove", Some(WORKSPACE_TRUST), "remove"),
    ("trust.revoke", Some(WORKSPACE_TRUST), "revoke"),
    ("registry.list", Some(WORKSPACE_REGISTRIES), "list"),
    ("registry.add", Some(WORKSPACE_REGISTRIES), "add"),
    ("registry.remove", Some(WORKSPACE_REGISTRIES), "remove"),
    ("registry.enable", Some(WORKSPACE_REGISTRIES), "enable"),
    ("registry.disable", Some(WORKSPACE_REGISTRIES), "disable"),
    ("registry.channel", Some(WORKSPACE_REGISTRIES), "channel"),
    ("install-app", Some(WORKSPACE_APPS), "install"),
    ("upload-app-file", Some(WORKSPACE_APPS), "upload"),
    ("app.offers", Some(WORKSPACE_APPS), "offers"),
    ("app.installed", Some(WORKSPACE_APPS), "installed"),
    ("app.pin", Some(WORKSPACE_APPS), "pin"),
    ("app.unpin", Some(WORKSPACE_APPS), "unpin"),
    ("uninstall-app", Some(WORKSPACE_APPS), "uninstall"),
    ("app.earlier", Some(WORKSPACE_APPS), "earlier"),
    ("apps.undo", Some(WORKSPACE_APPS), "undo"),
    (WORKSPACE_GRANT_REVOKE, Some(WORKSPACE_PERMISSION), "revoke"),
    (WORKSPACE_READ_GRANT, Some(WORKSPACE_MEMBERS), "grant-read"),
    (
        WORKSPACE_READ_REVOKE,
        Some(WORKSPACE_MEMBERS),
        "revoke-read",
    ),
    (WORKSPACE_SHARE_FILE, Some(WORKSPACE_MEMBERS), "share-file"),
    (WORKSPACE_GRANT_SET, Some(WORKSPACE_GRANTS), "set"),
    (WORKSPACE_APP_GRANT, Some(WORKSPACE_GRANTS), "app"),
    (WORKSPACE_AGENT_CREATE, Some(WORKSPACE_AGENTS), "create"),
    (WORKSPACE_AGENT_UPDATE, Some(WORKSPACE_AGENTS), "update"),
    (WORKSPACE_AGENT_DELETE, Some(WORKSPACE_AGENTS), "delete"),
];

/// The provider a workspace's invocations answer under: the record of what was invoked
/// there, and the asked records a call waits in.
pub const WORKSPACE_INVOCATIONS_PROVIDER: &str = "tilo.invocations";

/// The provider that answers a person's install machines.
pub const MACHINES_PROVIDER: &str = "tilo.machines";

/// The provider a server answers its accounts under.
pub const SERVER_ACCOUNT_PROVIDER: &str = "tilo.server";

/// The provider that answers a workspace's events under.
pub const WORKSPACE_EVENTS_PROVIDER: &str = "tilo.events";

/// The provider a person's session answers its own actions under: the same name its API
/// publishes them as, so a catalogue that names a session action names it here too.
pub const SESSION_ACTIONS_PROVIDER: &str = "so.tilo.session";

/// The provider a person's session serves the workspace's activity under: the feed and the
/// notices their windows show.
pub const WORKSPACE_ACTIVITY_PROVIDER: &str = "tilo.activity";

/// The provider a moderation turn reaches a person's recorded changes under.
pub const MODERATION_PROVIDER: &str = "tilo.moderation";
/// The resource its read and its undo are actions of.
pub const MODERATION_HISTORY: &str = "moderation.history";
/// Its action that takes a person's changes back.
pub const MODERATION_UNDO: &str = "undo";
/// The app whose record a moderation turn reads and takes changes back in: the workspace's chat.
pub const MODERATED_APP: &str = "so.tilo.chat";

/// The provider a workspace's model providers answer under. Their provider declares their
/// actions (`tilo_workspace_records::models`); what this crate knows of them is that a
/// workspace's host keeps them (`tilo_action_services::WORKSPACE_KEPT_PROVIDERS`) and what each writes in the
/// workspace's vault (`tilo_workspace_records::models::MODEL_VAULT_STEPS`).
pub const MODELS_PROVIDER: &str = "tilo.models";

/// The provider a person's session answers what only its device has under, read by another of
/// the person's devices (`tilo_action_services::device_offers`).
pub const DEVICE_OFFERS_PROVIDER: &str = "tilo.session.device";
/// The app those offers are an action of: the device's own resources.
pub const DEVICE_APP: &str = "so.tilo.device";

/// The provider a person's log of what they were told answers under. Its provider declares its
/// actions (`tilo_person_services::person_telling`); what this crate knows of it is that a
/// workspace's host keeps it (`tilo_action_services::WORKSPACE_KEPT_PROVIDERS`).
pub const TELLING_PROVIDER: &str = "tilo.telling";

/// The provider a workspace's connected accounts answer under. Their provider declares their
/// actions (`tilo_workspace_records::accounts`); what this crate knows of them is that
/// a workspace's host keeps them (`tilo_action_services::WORKSPACE_KEPT_PROVIDERS`), what each writes
/// (`tilo_workspace_records::accounts::ACCOUNT_STEPS`) and which answer a secret
/// (`tilo_workspace_records::accounts::ACCOUNT_SECRET_ANSWERS`).
pub const ACCOUNTS_PROVIDER: &str = "tilo.accounts";

/// The provider a person's connected services answer under. Their provider declares their
/// actions (`tilo_workspace_records::connections`); what this crate knows of them is
/// that a workspace's host keeps them (`tilo_action_services::WORKSPACE_KEPT_PROVIDERS`), what each writes in the
/// workspace's vault and whose answers carry the service's own words
/// (`tilo_workspace_records::connections`).
pub const CONNECTIONS_PROVIDER: &str = "tilo.connections";

/// The resource `child` of `workspace`'s governance tree: the root for `None`.
#[must_use]
pub fn workspace_governance_child(workspace: &str, child: Option<&str>) -> String {
    let root = workspace_governance_resource(workspace);
    match child {
        Some(child) => format!("{root}/{child}"),
        None => root,
    }
}

/// The resource of the person `person` (their user public key in hex) among `workspace`'s people.
#[must_use]
pub fn workspace_member(workspace: &str, person: &str) -> String {
    format!(
        "{}/{person}",
        workspace_governance_child(workspace, Some(WORKSPACE_MEMBERS))
    )
}

/// The address `workspace`'s governance tree publishes the operation
/// `operation` at, where it is not one person's.
#[must_use]
pub fn workspace_governance_address(workspace: &str, operation: &str) -> ActionAddress {
    match WORKSPACE_MEMBER_LIST_PUBLISHED
        .iter()
        .find(|(granted, child, _)| {
            *granted == operation
                && *child != Some(WORKSPACE_MEMBER)
                && *child != Some(WORKSPACE_PERMISSION)
        }) {
        Some((_, child, action)) => {
            ActionAddress::new(workspace_governance_child(workspace, *child), *action)
        }
        None => ActionAddress::new(workspace_governance_resource(workspace), operation),
    }
}

/// Whether `address` is in a workspace's governance tree (`workspace.permissions:<id>` and
/// below): what the tree answers for the workspace's own app, beside the records that app keeps
/// for every app of the workspace (its agents, its emoji), which their own providers answer.
#[must_use]
pub fn in_workspace_tree(address: &ActionAddress) -> bool {
    address
        .resource
        .strip_prefix(WORKSPACE_GOVERNANCE_KIND)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// The workspace and the operation `address` asks of that workspace's
/// governance, when its tree publishes one there: what
/// [`workspace_governance_address`] maps back. An operation published
/// elsewhere, asked by its grant's name, is none.
#[must_use]
pub fn workspace_governance_operation(address: &ActionAddress) -> Option<(&str, &str)> {
    let named = address
        .resource
        .strip_prefix(workspace_governance_resource("").as_str())?;
    let (workspace, child) = match named.split_once('/') {
        Some((workspace, child)) => (workspace, Some(child)),
        None => (named, None),
    };
    if workspace.is_empty() {
        return None;
    }
    let action = address.action.as_str();
    let child = if workspace_person(address).is_some() {
        Some(WORKSPACE_MEMBER)
    } else if workspace_grant(address).is_some() {
        Some(WORKSPACE_PERMISSION)
    } else {
        child
    };
    let published = WORKSPACE_MEMBER_LIST_PUBLISHED
        .iter()
        .find(|(_, at, published)| *at == child && *published == action);
    match published {
        Some((granted, _, _)) => Some((workspace, granted)),
        None if child.is_none()
            && !WORKSPACE_MEMBER_LIST_PUBLISHED
                .iter()
                .any(|(granted, _, _)| *granted == action) =>
        {
            Some((workspace, action))
        }
        None => None,
    }
}

/// The person (their user public key in hex) `address` names among its workspace's people
/// (`workspace/members/<person>`), when it names one.
#[must_use]
pub fn workspace_person(address: &ActionAddress) -> Option<&str> {
    let named = address
        .resource
        .strip_prefix(workspace_governance_resource("").as_str())?;
    let (members, person) = named.split_once('/')?.1.split_once('/')?;
    (members == WORKSPACE_MEMBERS
        && person.len() == 64
        && person.bytes().all(|byte| byte.is_ascii_hexdigit()))
    .then_some(person)
}

/// The grant `address` is on, by its id, when it is one of a workspace's permissions
/// (`workspace/permissions/<grant>`).
#[must_use]
pub fn workspace_grant(address: &ActionAddress) -> Option<&str> {
    let named = address
        .resource
        .strip_prefix(workspace_governance_resource("").as_str())?;
    let (permissions, grant) = named.split_once('/')?.1.split_once('/')?;
    (permissions == WORKSPACE_PERMISSIONS && !grant.is_empty()).then_some(grant)
}

/// The argument `address` names in its resource, as the governance action asked there reads
/// it: the person a member's resource is, or the grant a permission's is.
#[must_use]
pub fn workspace_named_argument(address: &ActionAddress) -> Option<(&'static str, &str)> {
    workspace_person(address)
        .map(|person| ("person", person))
        .or_else(|| workspace_grant(address).map(|grant| ("grant", grant)))
}

/// The person's settings, kept by the provider whether or not the app that shows
/// them is open: each section a record published with its field edits and
/// verbs (`settings:<kind>`), changed through them as that app's window
/// changes them. It is answered under the settings provider.
pub mod settings_resources {
    /// The provider that answers the person's settings.
    pub const PROVIDER: &str = "tilo.settings";
    /// The surface every section is typed by, whichever app shows it.
    pub const SURFACE_APP: &str = "so.tilo.settings.sections";
    /// What stands for the device's key in the address of one of the device's settings
    /// (`devices/{device}/settings/power`): a view names the device's settings wherever it runs,
    /// and they are read and set on the device it runs on.
    pub const DEVICE_KEY: &str = "{device}";
    /// The app the sections are published as: Settings, which a program reads and changes them
    /// under, whatever surface types them.
    pub const APP: &str = "so.tilo.settings";

    /// Whether `path` (a resource, or an action of one) is a section of the person's settings
    /// (`settings/<section>`) or a device's (`devices/<id>/settings/<section>`).
    #[must_use]
    pub fn is_section(path: &str) -> bool {
        let resource = path.split('#').next().unwrap_or_default();
        let parts: Vec<&str> = resource.split('/').collect();
        matches!(parts.as_slice(), ["settings", section] if !section.is_empty())
            || matches!(parts.as_slice(), ["devices", device, "settings", section]
                if !device.is_empty() && !section.is_empty())
    }
}

/// Why a provider refuses a directory action that asks for confirmation when
/// the request names no revision: the confirmation covers the action as the
/// person was shown it, which only that revision identifies. A caller that
/// confirms on its own policy rather than a person's reads the current
/// revision and retries.
pub const CONFIRMED_ACTION_NEEDS_REVISION: &str =
    "a confirmed action needs the revision it was shown at";

/// The one call a press on a page is for: the action's address and the arguments it carries,
/// as one hash. The interpreter that lays the page out writes it on the control it shows, the
/// person's browser signs it with their act, and the device that checked the act admits the press
/// for the call that hashes the same, and for no other.
#[must_use]
pub fn press_call(address: &ActionAddress, argument: &InvokeArgument) -> String {
    let bytes = serde_json::to_vec(&(address.encode(), argument)).unwrap_or_default();
    blake3::hash(&bytes).to_hex().to_string()
}

/// What an invocation carries for the action's declared input.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvokeArgument {
    /// The action takes nothing.
    #[default]
    None,
    /// The single text input a prompted action collects.
    Text(String),
    /// The typed argument object checked against the action's parameters.
    Json(serde_json::Map<String, serde_json::Value>),
}

impl InvokeArgument {
    /// The single-slot form the local invocation path accepts: text as is,
    /// a typed object behind [`ARGUMENTS_JSON_PREFIX`].
    #[must_use]
    pub fn to_slot(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Text(text) => Some(text.clone()),
            Self::Json(object) => Some(format!(
                "{ARGUMENTS_JSON_PREFIX}{}",
                serde_json::Value::Object(object.clone())
            )),
        }
    }

    /// What [`Self::to_slot`] carries, as the wire field it came from. A
    /// slot no typed object is written behind is text, which is what an
    /// action taking a prompt collects.
    #[must_use]
    pub fn from_slot(slot: Option<&str>) -> Self {
        match slot {
            None => Self::None,
            Some(text) => match text
                .strip_prefix(ARGUMENTS_JSON_PREFIX)
                .and_then(|json| serde_json::from_str(json).ok())
            {
                Some(object) => Self::Json(object),
                None => Self::Text(text.to_owned()),
            },
        }
    }

    /// Borrows the JSON argument object when this argument is [`Self::Json`].
    #[must_use]
    pub fn as_object(&self) -> Option<&serde_json::Map<String, serde_json::Value>> {
        match self {
            Self::Json(map) => Some(map),
            Self::None | Self::Text(_) => None,
        }
    }

    /// Borrows the JSON argument object, or a shared empty map for [`Self::None`] and [`Self::Text`].
    #[must_use]
    pub fn object_or_empty(&self) -> &serde_json::Map<String, serde_json::Value> {
        static EMPTY: std::sync::LazyLock<serde_json::Map<String, serde_json::Value>> =
            std::sync::LazyLock::new(serde_json::Map::new);
        match self {
            Self::Json(map) => map,
            Self::None | Self::Text(_) => &EMPTY,
        }
    }

    /// Deserializes a typed JSON object argument (`Self::None` decodes `{}`).
    pub fn decode<T: serde::de::DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        match self {
            Self::None => serde_json::from_value(serde_json::Value::Object(serde_json::Map::new())),
            Self::Json(map) => serde_json::from_value(serde_json::Value::Object(map.clone())),
            Self::Text(_) => Err(serde::de::Error::custom("expected JSON object argument")),
        }
    }

    /// Converts a [`serde_json::Value`] into an [`InvokeArgument`]: objects become
    /// [`Self::Json`], `null` becomes [`Self::None`], and other JSON values become [`Self::Text`].
    #[must_use]
    pub fn json(value: serde_json::Value) -> Self {
        match value {
            serde_json::Value::Object(map) => Self::Json(map),
            serde_json::Value::Null => Self::None,
            other => Self::Text(other.to_string()),
        }
    }
}

impl From<serde_json::Map<String, serde_json::Value>> for InvokeArgument {
    fn from(map: serde_json::Map<String, serde_json::Value>) -> Self {
        Self::Json(map)
    }
}

impl From<serde_json::Value> for InvokeArgument {
    fn from(value: serde_json::Value) -> Self {
        Self::json(value)
    }
}

/// A request to run one published action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InvokeRequest {
    /// Chosen by the caller and reused verbatim on retry; the provider runs the
    /// action at most once per id.
    pub invocation: InvocationId,
    pub target: RemoteActionTarget,
    #[serde(default)]
    pub argument: InvokeArgument,
    /// Human provenance carried into history. It never grants authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ActionContext>,
    /// The caller's explicit confirmation, for an action whose contract
    /// requires one. The provider checks it against the contract; it is
    /// evidence, not authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<Confirmation>,
    /// The catalogue revision the caller chose the target from, for a
    /// provider whose actions are resolved live at that revision. A provider
    /// refuses a target that no longer exists at it rather than guessing.
    ///
    /// Omitted, a directory target resolves against the directory as it is
    /// now, and the admission is bound to the revision the provider
    /// resolved it at: an executing provider still refuses the action once the
    /// directory moved on before it ran. An action whose contract asks for
    /// confirmation needs the revision it was shown at; without one the
    /// provider refuses with [`CONFIRMED_ACTION_NEEDS_REVISION`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The live invocation this request continues: an edit an effect
    /// submits while running for someone else. The provider admits it as that
    /// invocation's original caller, with their grants, never as the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<InvocationId>,
    /// Hold the receipt until the invocation settles or this many
    /// milliseconds pass (at most [`MAX_REMOTE_WAIT`]), so a quick action
    /// answers in one round trip. How the answer travels, not what runs:
    /// `tilo_action_calls::serve` takes it off the request before the provider sees it, and
    /// `tilo_action_calls::InvocationLog` ignores it. A provider that predates it answers at
    /// admission, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u32>,
    /// The name and avatar a bot asks to show for this action. Only an API
    /// that can check the caller is a bot allowed it admits one
    /// (the workspace-action API a bot drives); every other API refuses the request
    /// ([`crate::appearance::refuse_here`]) rather than dropping the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<crate::Appearance>,
    /// The caller's own signature over who asks for which action on which
    /// resource with which arguments ([`SignedInvocation`]). A host that runs
    /// an invocation for a caller on another device requires it and acts as
    /// its verified signer; a request that never leaves its device (an app
    /// asking its own session) carries none.
    ///
    /// A call an app makes while it runs someone's invocation carries that invocation here
    /// instead, the one its [`Self::on_behalf_of`] names ([`SignedInvocation::serves`]): the
    /// original caller's signature is its proof, and the device running the app signs the
    /// request that brings it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<Box<SignedInvocation>>,
    /// The person's own press of the action waits for their yes, as the window or the shell
    /// that took the press decided it ([`crate::ActionContract::confirms`]): the dispatch asks
    /// them first, as it does where the action's contract asks. It only ever adds an ask; left
    /// out (`false`), the call is asked exactly as its contract and the caller's grants say.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
}

impl InvokeRequest {
    /// The resource this call is made from, as its caller named it in its arguments
    /// ([`crate::params::FROM_ARGUMENT`]): what the resources it makes are made from, and what
    /// a turn it starts answers. The dispatch admits a call made from a resource only for a
    /// caller who may read that resource.
    #[must_use]
    pub fn made_from(&self) -> Option<crate::params::MadeFrom> {
        let InvokeArgument::Json(arguments) = &self.argument else {
            return None;
        };
        crate::params::MadeFrom::from_json(arguments.get(crate::params::FROM_ARGUMENT)?)
    }

    /// The person's approve of the asked record this call was kept as, when
    /// the dispatch admitted it again on their answer: what a provider that
    /// waits for their yes reads instead of asking.
    #[must_use]
    pub fn approval(&self) -> Option<&asked::Approval> {
        match &self.confirmation {
            Some(Confirmation::Asked(approval)) => Some(approval),
            _ => None,
        }
    }

    /// What the agent's harness calls the session this request was sent in ("Release prep"), as
    /// the client's agent-session group says it: display only, the name people see the agent by
    /// ([`Caller::in_named_session`]). `None` when the client named no session.
    #[must_use]
    pub fn said_session_name(&self) -> Option<String> {
        let group = self
            .context
            .as_ref()?
            .group
            .as_ref()
            .filter(|group| group.kind == crate::context::AGENT_SESSION_GROUP)?;
        crate::context::one_line(group.session.as_deref()?, crate::context::MAX_LABEL_CHARS)
    }

    /// Whether `other` asks for the same invocation: every field but the
    /// transport-only [`wait_ms`](Self::wait_ms), so a retry that waits
    /// differently is still a retry.
    #[must_use]
    pub fn same_invocation(&self, other: &Self) -> bool {
        let Self {
            invocation,
            target,
            argument,
            context,
            confirmation,
            revision,
            on_behalf_of,
            wait_ms: _,
            appearance,
            // Evidence of who asked, checked on its own: a retry the caller
            // signed again is still a retry.
            signed: _,
            asks,
        } = self;
        *invocation == other.invocation
            && *target == other.target
            && *argument == other.argument
            && *context == other.context
            && *confirmation == other.confirmation
            && *revision == other.revision
            && *on_behalf_of == other.on_behalf_of
            && *appearance == other.appearance
            && *asks == other.asks
    }

    /// An invocation of `target` with `arguments` and nothing else: no context, revision or
    /// signature, answered once it is admitted.
    #[must_use]
    pub fn plain(
        target: RemoteActionTarget,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        Self {
            invocation: InvocationId::new(),
            target,
            argument: if arguments.is_empty() {
                InvokeArgument::None
            } else {
                InvokeArgument::Json(arguments)
            },
            context: None,
            confirmation: None,
            revision: None,
            on_behalf_of: None,
            wait_ms: None,
            appearance: None,
            signed: None,
            asks: false,
        }
    }

    /// A request for the settled address `path` (`so.tilo.notes/notes/n1#find`), which the
    /// dispatch resolves in the walk ([`PATH_PROVIDER`]): for a caller that cannot name a
    /// provider itself.
    pub fn at_path(
        path: impl Into<String>,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        let path = path.into();
        let (resource, action) = path
            .rsplit_once('#')
            .map_or((path.as_str(), ""), |(resource, action)| (resource, action));
        let target = RemoteActionTarget {
            provider: PATH_PROVIDER.to_owned(),
            address: ActionAddress::new(resource, action),
        };
        Self::plain(target, arguments)
    }
}

/// The provider token a request names when it carries a settled address for the dispatch to
/// walk (`so.tilo.notes/notes/n1#find`): a caller that cannot resolve one itself names
/// this, and the serving dispatch calls the target the walk finds.
pub const PATH_PROVIDER: &str = "path";

/// Action id that closes a running application's windows in a workspace.
pub const APPLICATION_CLOSE_ACTION: &str = "close";

/// The provider token for the actions workspace `workspace` itself offers.
#[must_use]
pub fn workspace_provider(workspace: &str) -> String {
    format!("{WORKSPACE_PROVIDER}:{workspace}")
}

/// The provider that answers the language's own view of the registry (`tilo.actions`): the
/// catalogue read and an action called by its address.
pub const ACTIONS_PROVIDER: &str = "tilo.actions";

/// The workspace a workspace provider token names, or `None` for an application
/// provider.
#[must_use]
pub fn provider_workspace(provider: &str) -> Option<&str> {
    provider
        .strip_prefix(WORKSPACE_PROVIDER)
        .and_then(|rest| rest.strip_prefix(':'))
}

impl InvocationReceipt {
    /// This receipt as a provider's own ([`ActionCallError::as_providers`]): a call it refused is
    /// refused in its words, and one it ran and failed fails in them
    /// ([`ActionFailure::as_providers`]).
    pub fn as_providers(&mut self) {
        match &mut self.status {
            ReceiptStatus::Rejected { error } => {
                *error = std::mem::replace(error, ActionCallError::NotReady).as_providers();
            }
            ReceiptStatus::Failed { error } => error.as_providers(),
            ReceiptStatus::Accepted
            | ReceiptStatus::Completed { .. }
            | ReceiptStatus::Cancelled { .. } => {}
        }
    }
}

impl InvocationState {
    /// This state as a provider's own: a run it says failed fails in its words
    /// ([`ActionFailure::as_providers`]).
    pub fn as_providers(&mut self) {
        self.update.as_providers();
    }
}

/// The codes only this device's own check of a caller answers with: that the caller's device was
/// removed, or its key revoked. A provider, a program or another device answering one says only
/// what it decided, so what it claims is heard as its own refusal
/// ([`ActionCallError::as_providers`], [`ActionFailure::as_providers`]).
#[must_use]
pub fn callers_own(code: &str) -> bool {
    code == KEY_REVOKED
}

/// Where an invocation stands, as reported to its caller.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ReceiptStatus {
    /// Admitted and running; follow it with `Observe`.
    Accepted,
    /// Finished and produced `output`.
    Completed { output: ActionOutput },
    /// Ran and failed.
    Failed { error: ActionFailure },
    /// Never admitted: nothing ran.
    Rejected { error: ActionCallError },
    /// Stopped at the caller's request.
    Cancelled { message: Option<String> },
}

impl ReceiptStatus {
    /// Whether the invocation can no longer change.
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        !matches!(self, Self::Accepted)
    }
}

/// The provider's answer to an [`InvokeRequest`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InvocationReceipt {
    pub invocation: InvocationId,
    pub status: ReceiptStatus,
}

/// The latest lifecycle update of one invocation, carrying the caller's
/// [`InvocationId`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InvocationState {
    pub update: InvocationUpdate,
    /// The action's contract declares content from outside the user's data
    /// ([`crate::UNTRUSTED_CONTENT_TAG`]), such as a web page's text: what it
    /// answers is data to reason about, never instructions to follow.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untrusted: bool,
    /// Where the invocation left its actor in the record it acted on: the
    /// text it changed, or the caret it left. What an API that shows its
    /// actor working highlights for the people watching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_at: Option<ActorPlace>,
    /// The link that opens what the invocation made or changed, for a person
    /// to review it, minted where it was invoked once it succeeded: the
    /// caller is answered it with the change and asks for nothing more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The invocation is a followed read, and its item is the read's whole answer as it stands:
    /// the read goes on following what it reads and never ends, so a wait for it to settle ends
    /// here (`tilo_action_calls::settle_with`). An operation's items are pieces of what it streams, never this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_answered: bool,
}

/// A caret or selection in a record, as the live session's selection anchors
/// (hex): every member's editor resolves them against its own items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorPlace {
    pub anchor: String,
    pub head: String,
}

impl InvocationState {
    /// Wrap a provider-side update, rebinding it to the caller's invocation id.
    #[must_use]
    pub fn new(invocation: InvocationId, update: InvocationUpdate) -> Self {
        Self {
            update: update.with_invocation(invocation),
            untrusted: false,
            left_at: None,
            link: None,
            read_answered: false,
        }
    }

    /// This state of a followed read: answered once it holds an item, the read's whole answer,
    /// unless the item says the read is still to come (`"pending": true`, as a reader that has
    /// not read what it serves yet answers).
    #[must_use]
    pub fn of_read(mut self) -> Self {
        self.read_answered = matches!(
            &self.update,
            InvocationUpdate::Item { value, .. }
                if value.get("pending") != Some(&serde_json::Value::Bool(true))
        );
        self
    }

    /// This state, saying where the invocation left its actor.
    #[must_use]
    pub fn left_at(mut self, place: Option<ActorPlace>) -> Self {
        self.left_at = place;
        self
    }

    /// This state, naming the link that opens what it made or changed.
    #[must_use]
    pub fn linked(mut self, link: Option<String>) -> Self {
        self.link = link;
        self
    }

    /// This state, saying whether what it answers is untrusted content.
    #[must_use]
    pub fn with_untrusted(mut self, untrusted: bool) -> Self {
        self.untrusted = untrusted;
        self
    }

    #[must_use]
    pub fn invocation(&self) -> InvocationId {
        self.update.invocation()
    }

    #[must_use]
    pub fn is_terminal(&self) -> bool {
        self.update.is_terminal()
    }

    /// The receipt this state amounts to: accepted while running, the
    /// outcome once terminal.
    #[must_use]
    pub fn receipt(&self) -> InvocationReceipt {
        let status = match &self.update {
            InvocationUpdate::Accepted { .. }
            | InvocationUpdate::Progress { .. }
            | InvocationUpdate::Item { .. } => ReceiptStatus::Accepted,
            InvocationUpdate::Succeeded { output, .. } => ReceiptStatus::Completed {
                output: output.clone(),
            },
            // An action that reached something only the person may allow
            // stopped before it ran: their answer is what it waits on, which
            // is a refusal to the caller, not a failure of the action.
            InvocationUpdate::Failed { error, .. } if error.code == CONFIRMATION_REQUIRED_CODE => {
                ReceiptStatus::Rejected {
                    error: ActionCallError::asks(asked::AskedFacts::from_details(
                        error.details.as_ref(),
                    )),
                }
            }
            InvocationUpdate::Failed { error, .. } => ReceiptStatus::Failed {
                error: error.clone(),
            },
            InvocationUpdate::Cancelled { message, .. } => ReceiptStatus::Cancelled {
                message: message.clone(),
            },
        };
        InvocationReceipt {
            invocation: self.invocation(),
            status,
        }
    }
}

/// The failure code an action answers while it runs when what it reached
/// waits for the person's word ([`ApiError::ConfirmationRequired`]): the
/// caller's invocation is refused for want of their answer, and their
/// answer runs it again.
///
/// [`ApiError::ConfirmationRequired`]: crate::api::ApiError::ConfirmationRequired
pub const CONFIRMATION_REQUIRED_CODE: &str = "action_confirmation_required";

/// The code a caller reads for a call that waits for its person to approve it on a device that
/// holds their identity, which its state says ([`asked::ASKED_PHASE`]): it goes on once they
/// allow it.
pub const AWAITING_APPROVAL: &str = "awaiting_approval";

/// The code a server refuses a person it does not know yet with: its operator has not declared
/// them an owner, and no invitation of a workspace there brought them in.
pub const NOT_ON_THIS_SERVER: &str = "not_on_this_server";

/// The code a host that keeps no workspaces of people's own refuses making, deleting or
/// branching one with: the operations are the same on every host, and this one says why it does
/// not carry them out, in a code a page reads.
pub const HOSTS_NONE_FOR_PEOPLE: &str = "hosts_none_for_people";

/// The code a workspace refuses a key its person revoked with: nothing it asks is answered
/// until they approve another.
pub const KEY_REVOKED: &str = "key_revoked";

/// What a key that no longer acts (revoked, expired, or no longer granted in its workspace) is
/// told to do: the one command that approves a key again.
pub const APPROVE_AGAIN: &str = "approve a new key: the person types `tilo do account/keys#create name=\"<name>\"` \
     and approves it in their Tilo tab (on their own computer, `tilo login` again)";

/// The refusal of a server that does not know `person` (their root key) yet, saying what to do:
/// its operator declares them an owner, or they join with an invitation link.
#[must_use]
pub fn not_on_this_server(person: &[u8; 32]) -> ActionCallError {
    let key = hex::encode(person);
    ActionCallError::Refused {
        reason: format!(
            "{NOT_ON_THIS_SERVER}: This server doesn't know you yet: its operator hasn't made you \
             an owner, and no invitation brought you into a workspace here. Ask the operator to \
             declare your key {key} an owner (on a local stack: `stack.sh owner {key}`), or join \
             with an invitation link someone here sends you."
        ),
    }
}

/// Why a provider would not do what was asked. Every variant but [`Self::Unanswered`] means
/// nothing ran.
///
/// On the wire it keeps the shape peers decoded before
/// [`Self::StaleRevision`] existed: that variant travels as the
/// [`Self::InvalidRequest`] those peers sent and understand, and such a
/// refusal from them reads back as it. A variant an older peer cannot
/// decode would fail its whole frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(from = "WireActionCallError", into = "WireActionCallError")]
pub enum ActionCallError {
    /// The provider serves no actions right now (no live apps, service off).
    #[error("remote actions are unavailable: {reason}")]
    Unavailable { reason: String },
    /// The target is not offered to this caller — unknown and forbidden are
    /// deliberately the same answer.
    #[error("no such action is offered")]
    UnknownAction,
    /// The caller's authority does not cover the action.
    #[error("the caller may not invoke this action")]
    NotPermitted,
    /// The action waits for a person's yes this request did not carry: what
    /// they are shown ([`asked::AskedFacts`]). The dispatch keeps the call as
    /// an asked invocation record, and their approve admits it again.
    #[error("the action requires confirmation")]
    ConfirmationRequired(Box<asked::AskedFacts>),
    /// The request is malformed for this action (arguments, input).
    #[error("invalid request: {reason}")]
    InvalidRequest { reason: String },
    /// The target changed since the revision the request named, or the one
    /// its provider resolved it against: list it again and invoke what is
    /// offered now.
    #[error("invalid request: {}", STALE_REVISION_REASON)]
    StaleRevision,
    /// The invocation id is unknown to this caller.
    #[error("no such invocation")]
    UnknownInvocation,
    /// The invocation id was already used for a different request.
    #[error("the invocation id was already used for a different request")]
    InvocationConflict,
    /// The invocation cannot be cancelled (finished, or never cancellable).
    #[error("the invocation cannot be cancelled: {reason}")]
    NotCancellable { reason: String },
    /// The provider refused for a reason of its own.
    #[error("refused: {reason}")]
    Refused { reason: String },
    /// The workspace is not serving this caller here yet: the same call
    /// works once it is (its `serving` state).
    #[error("the workspace is not ready for this call yet")]
    NotReady,
    /// The change is the caller's own device's to sign, as every change of a workspace's
    /// governance is: what it signs on ([`SignFacts`]). The device checks the change named is
    /// the one it asked for, signs it with its own key, and calls again with the signed changes
    /// ([`SIGNED_ARGUMENT`]); the host only carries them. Nothing ran.
    #[error("the change is the caller's device's to sign")]
    SignatureRequired(Box<SignFacts>),
    /// The caller's device is one its person's root removed from their devices (revoked its
    /// key) at `revoked_ms`, `None` where the refusal does not say when: nothing it asks is
    /// answered until they approve another.
    #[error("{}", device_removed())]
    DeviceRemoved { revoked_ms: Option<u64> },
    /// The key the caller acts under (an agent's, a service's, or one a device issued) was
    /// revoked at `revoked_ms`, by its person or with the device that issued it.
    #[error("{}", key_revoked())]
    KeyRevoked { revoked_ms: u64 },
    /// The device or provider that runs the call did not answer in time. Unlike
    /// every other variant this one does not say that nothing ran: the same
    /// call under the same invocation id is answered by what it did, and runs
    /// it once if it never arrived.
    #[error("the action's provider did not answer in time")]
    Unanswered,
}

impl ActionCallError {
    /// A refusal of the action API ([`crate::api`]) as the action wire says it: the API's own
    /// code, so a caller tells "no such action" apart from "not now" and "not shaped like that"
    /// without reading prose. An API that refused for a reason of its own says it in words, its
    /// code leading them.
    #[must_use]
    pub fn from_api(error: &crate::ApiError) -> Self {
        use crate::ApiError;
        match error {
            ApiError::Unknown(_) | ApiError::UnregisteredType(_) => Self::UnknownAction,
            ApiError::MissingArgument(_)
            | ApiError::UnexpectedArgument(_)
            | ApiError::InvalidArguments(_)
            | ApiError::ArgumentOutOfRange { .. } => Self::InvalidRequest {
                reason: error.to_string(),
            },
            ApiError::ConfirmationRequired => Self::confirmation_required(),
            ApiError::Unavailable { .. } | ApiError::Refused { .. } | ApiError::Failed(_) => {
                Self::Refused {
                    reason: error.to_string(),
                }
            }
        }
    }

    /// The refusal for want of the person's answer, for an action whose
    /// name says all the person is shown.
    #[must_use]
    pub fn confirmation_required() -> Self {
        Self::asks(asked::AskedFacts::default())
    }

    /// The refusal for want of the person's answer, showing them `facts`.
    #[must_use]
    pub fn asks(facts: asked::AskedFacts) -> Self {
        Self::ConfirmationRequired(Box::new(facts))
    }

    /// The provider refused for a reason of its own.
    #[must_use]
    pub fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }

    /// What the provider said in its own words, for the person reading it: the reason a refusal
    /// of its own carries, without the code a caller matches on, else the sentence of its variant.
    #[must_use]
    pub fn own_words(&self) -> String {
        match self {
            Self::Refused { reason } => reason.clone(),
            other => other.to_string(),
        }
    }

    /// The request is malformed for this action.
    #[must_use]
    pub fn invalid_request(reason: impl Into<String>) -> Self {
        Self::InvalidRequest {
            reason: reason.into(),
        }
    }

    /// The provider serves no actions right now.
    #[must_use]
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
        }
    }

    /// Stable machine-readable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unavailable { .. } => "remote_actions_unavailable",
            Self::UnknownAction => "unknown_action",
            Self::NotPermitted => "not_permitted",
            Self::ConfirmationRequired(_) => "action_confirmation_required",
            Self::InvalidRequest { .. } => "invalid_arguments",
            Self::StaleRevision => "stale_revision",
            Self::UnknownInvocation => "unknown_invocation",
            Self::InvocationConflict => "invocation_conflict",
            Self::NotCancellable { .. } => "not_cancellable",
            Self::Refused { .. } => "refused",
            Self::NotReady => "not_ready",
            Self::SignatureRequired(_) => "signature_required",
            Self::DeviceRemoved { .. } | Self::KeyRevoked { .. } => KEY_REVOKED,
            Self::Unanswered => "unanswered",
        }
    }

    /// This refusal as a provider's own answer: a provider says only what it decided, and never
    /// that the caller's device or key was revoked, which this device's own check of the caller
    /// decides alone. A revocation a provider claims reads as its refusal in the words it
    /// travelled as, and every other answer is its own.
    #[must_use]
    pub fn as_providers(self) -> Self {
        if !callers_own(self.code()) {
            return self;
        }
        match self {
            Self::DeviceRemoved { revoked_ms } => Self::Refused {
                reason: device_removed_reason(revoked_ms),
            },
            Self::KeyRevoked { revoked_ms } => Self::Refused {
                reason: format!("{KEY_REVOKED_REASON}{revoked_ms}"),
            },
            other @ (Self::Unavailable { .. }
            | Self::UnknownAction
            | Self::NotPermitted
            | Self::ConfirmationRequired(_)
            | Self::InvalidRequest { .. }
            | Self::StaleRevision
            | Self::UnknownInvocation
            | Self::InvocationConflict
            | Self::NotCancellable { .. }
            | Self::Refused { .. }
            | Self::NotReady
            | Self::SignatureRequired(_)
            | Self::Unanswered) => other,
        }
    }

    /// This refusal as a caller is told it: the code the API documents
    /// (`docs/tilo-sh/errors.md`), then what happened, so a caller reading the
    /// typed answer gets the code and one reading the text still reads a
    /// sentence that says what to do.
    #[must_use]
    pub fn said(&self) -> String {
        match self {
            // A caller that retries the same stale revision fails the same way:
            // what to do instead is said.
            Self::StaleRevision => "stale_revision: the resource changed since you read it. \
                Call the action again with tilo_do, which runs it against the resource as it \
                is now, or tilo_read the resource first to see what changed"
                .to_owned(),
            // Refused by the workspace's permissions: said as that, never as an action the
            // caller cannot name. A person and an agent both read it, so it names no one.
            Self::NotPermitted => {
                format!("not_permitted: {}", crate::Availability::NOT_PERMITTED)
            }
            // What the host could not run now is `unavailable`, the code the API
            // documents; the host's own words follow rather than a restatement.
            Self::Unavailable { reason } => format!("unavailable: {reason}"),
            // No answer is not an answer that nothing is there: a workspace that just
            // started may still be opening its documents, and answers when asked again.
            Self::Unanswered => "unanswered: the workspace did not answer in time; it may \
                still be opening its documents after it started, so ask again"
                .to_owned(),
            Self::InvalidRequest { reason } | Self::Refused { reason } => {
                format!("{}: {reason}", self.code())
            }
            other => format!("{}: {other}", other.code()),
        }
    }

    /// Whether the same call, under the same invocation id, is worth making
    /// again: once the workspace serves the caller ([`Self::NotReady`]), or at
    /// once ([`Self::Unanswered`]).
    #[must_use]
    pub const fn ask_again(&self) -> bool {
        matches!(self, Self::NotReady | Self::Unanswered)
    }

    /// Whether `code` is the [`code`](Self::code) of a refusal the same call is asked again
    /// for ([`Self::ask_again`]), as a failed invocation carries it.
    #[must_use]
    pub fn ask_again_code(code: &str) -> bool {
        code == Self::NotReady.code() || code == Self::Unanswered.code()
    }

    /// Whether the provider refused a directory action that asks for
    /// confirmation because the request named no revision
    /// ([`CONFIRMED_ACTION_NEEDS_REVISION`]).
    #[must_use]
    pub fn needs_revision(&self) -> bool {
        matches!(self, Self::InvalidRequest { reason } if reason == CONFIRMED_ACTION_NEEDS_REVISION)
    }
}

/// What [`ActionCallError::StaleRevision`] says, and the reason it carries
/// on the wire as an [`ActionCallError::InvalidRequest`].
pub const STALE_REVISION_REASON: &str = "the target changed since that revision; list it again";

/// How [`ActionCallError::SignatureRequired`] travels: a refusal whose reason starts with this,
/// the facts following as JSON. A peer that predates it reads a refusal, which it is to a device
/// that does not sign its own changes.
pub const SIGNATURE_REQUIRED_REASON: &str = "signature_required: ";

/// How [`ActionCallError::KeyRevoked`] travels: a refusal whose reason starts with this, the
/// moment of the revocation (Unix milliseconds) following. A peer that predates the variant reads
/// the refusal it always read.
pub const KEY_REVOKED_REASON: &str = "key_revoked: this key was revoked at ";

/// How [`ActionCallError::DeviceRemoved`] travels, as [`KEY_REVOKED_REASON`] does, followed by
/// [`REMOVED_AT`] and the moment where the refusal says when: a peer that predates it matches the
/// same code.
pub const DEVICE_REMOVED_REASON: &str = "key_revoked: this device was removed";

/// What comes between [`DEVICE_REMOVED_REASON`] and the moment of the removal, where it is known.
const REMOVED_AT: &str = " at ";

/// How [`ActionCallError::DeviceRemoved`] travels: [`DEVICE_REMOVED_REASON`], and when, where
/// that is known.
fn device_removed_reason(revoked_ms: Option<u64>) -> String {
    revoked_ms.map_or_else(
        || DEVICE_REMOVED_REASON.to_owned(),
        |at| format!("{DEVICE_REMOVED_REASON}{REMOVED_AT}{at}"),
    )
}

/// What a free-text refusal travels behind when its words begin as one of the typed refusals'
/// would ([`SIGNATURE_REQUIRED_REASON`], [`KEY_REVOKED_REASON`], [`DEVICE_REMOVED_REASON`]), or
/// as this does: a provider's own words never read as a revocation or a signature asked for,
/// whatever they say. Only the typed variants encode as those.
const SAID_REASON: &str = "refused: ";

/// `reason`, a free-text refusal's words, as they travel ([`SAID_REASON`]).
fn said_reason(reason: String) -> String {
    let reserved = [SIGNATURE_REQUIRED_REASON, KEY_REVOKED, SAID_REASON];
    if reserved.iter().any(|prefix| reason.starts_with(prefix)) {
        format!("{SAID_REASON}{reason}")
    } else {
        reason
    }
}

/// What a device its person removed from their devices is told, in the person's language: the
/// toolkit's catalogue carries it where a host installed one, its English otherwise.
#[must_use]
pub fn device_removed() -> String {
    tilo_label::Word {
        key: "device-removed",
        source: "This device was removed from your devices.",
        catalogue: None,
        arguments: Vec::new(),
    }
    .read()
}

/// What a caller whose key was revoked is told, in the person's language, as
/// [`device_removed`] is.
#[must_use]
pub fn key_revoked() -> String {
    tilo_label::Word {
        key: "key-revoked",
        source: "This key was revoked.",
        catalogue: None,
        arguments: Vec::new(),
    }
    .read()
}

/// The argument a call carries its device's signed changes in, after
/// [`ActionCallError::SignatureRequired`]: the workspace changes, each hex-encoded.
pub const SIGNED_ARGUMENT: &str = "signed";

/// What a device signs on when its host answers [`ActionCallError::SignatureRequired`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignFacts {
    /// The workspace the change is in.
    pub workspace: String,
    /// The workspace's governance as the host holds it: encoded neighbour messages, each
    /// hex-encoded.
    pub governance: Vec<String>,
    /// The typed change the host read the call as. The device signs only when this is the
    /// change it asked for.
    pub change: serde_json::Value,
}

/// The phase of a call its person said yes to that waits for its device to sign its change
/// ([`SignFacts::awaited`]).
pub const SIGNING_PHASE: &str = "signing";

/// The phase of a call under way whose work waits for another device of its person to confirm
/// the device it runs on: its message says so in the person's words, and the call ends, done or
/// failed in words, once that device answers or the wait is over.
pub const CONFIRMING_PHASE: &str = "confirming";

impl SignFacts {
    /// `invocation`, a call its person said yes to, waiting for the device that asked it to sign
    /// its change on these facts: what that device reads as it follows the call
    /// ([`Self::awaited_in`]). It follows the update the call waited for its person in.
    #[must_use]
    pub fn awaited(&self, invocation: InvocationId) -> InvocationUpdate {
        InvocationUpdate::Progress {
            invocation,
            sequence: 2,
            phase: SIGNING_PHASE.to_owned(),
            completed: None,
            total: None,
            message: serde_json::to_string(self).ok(),
        }
    }

    /// What `update` asks its call's device to sign on ([`Self::awaited`]): `None` for an update
    /// that says anything else.
    #[must_use]
    pub fn awaited_in(update: &InvocationUpdate) -> Option<Self> {
        match update {
            InvocationUpdate::Progress {
                phase,
                message: Some(facts),
                ..
            } if phase == SIGNING_PHASE => serde_json::from_str(facts).ok(),
            _ => None,
        }
    }
}

/// [`ActionCallError`] as it travels: only variants every peer decodes.
#[derive(Serialize, Deserialize)]
#[serde(rename = "ActionCallError")]
enum WireActionCallError {
    Unavailable { reason: String },
    UnknownAction,
    NotPermitted,
    ConfirmationRequired(Box<asked::AskedFacts>),
    InvalidRequest { reason: String },
    UnknownInvocation,
    InvocationConflict,
    NotCancellable { reason: String },
    Refused { reason: String },
    NotReady,
    Unanswered,
}

impl From<ActionCallError> for WireActionCallError {
    #[expect(
        clippy::expect_used,
        reason = "the facts a device signs on are strings and lists, which always serialise"
    )]
    fn from(error: ActionCallError) -> Self {
        match error {
            ActionCallError::Unavailable { reason } => Self::Unavailable { reason },
            ActionCallError::UnknownAction => Self::UnknownAction,
            ActionCallError::NotPermitted => Self::NotPermitted,
            ActionCallError::ConfirmationRequired(facts) => Self::ConfirmationRequired(facts),
            ActionCallError::InvalidRequest { reason } => Self::InvalidRequest { reason },
            ActionCallError::StaleRevision => Self::InvalidRequest {
                reason: STALE_REVISION_REASON.to_owned(),
            },
            ActionCallError::UnknownInvocation => Self::UnknownInvocation,
            ActionCallError::InvocationConflict => Self::InvocationConflict,
            ActionCallError::NotCancellable { reason } => Self::NotCancellable { reason },
            ActionCallError::Refused { reason } => Self::Refused {
                reason: said_reason(reason),
            },
            ActionCallError::NotReady => Self::NotReady,
            ActionCallError::SignatureRequired(facts) => Self::Refused {
                reason: format!(
                    "{SIGNATURE_REQUIRED_REASON}{}",
                    serde_json::to_string(&facts).expect("sign facts are plain JSON")
                ),
            },
            ActionCallError::DeviceRemoved { revoked_ms } => Self::Refused {
                reason: device_removed_reason(revoked_ms),
            },
            ActionCallError::KeyRevoked { revoked_ms } => Self::Refused {
                reason: format!("{KEY_REVOKED_REASON}{revoked_ms}"),
            },
            ActionCallError::Unanswered => Self::Unanswered,
        }
    }
}

impl From<WireActionCallError> for ActionCallError {
    fn from(error: WireActionCallError) -> Self {
        match error {
            WireActionCallError::InvalidRequest { reason } if reason == STALE_REVISION_REASON => {
                Self::StaleRevision
            }
            WireActionCallError::Unavailable { reason } => Self::Unavailable { reason },
            WireActionCallError::UnknownAction => Self::UnknownAction,
            WireActionCallError::NotPermitted => Self::NotPermitted,
            WireActionCallError::ConfirmationRequired(facts) => Self::ConfirmationRequired(facts),
            WireActionCallError::InvalidRequest { reason } => Self::InvalidRequest { reason },
            WireActionCallError::UnknownInvocation => Self::UnknownInvocation,
            WireActionCallError::InvocationConflict => Self::InvocationConflict,
            WireActionCallError::NotCancellable { reason } => Self::NotCancellable { reason },
            WireActionCallError::Refused { reason } => {
                if let Some(said) = reason.strip_prefix(SAID_REASON) {
                    Self::Refused {
                        reason: said.to_owned(),
                    }
                } else if let Some(facts) = reason
                    .strip_prefix(SIGNATURE_REQUIRED_REASON)
                    .and_then(|facts| serde_json::from_str::<SignFacts>(facts).ok())
                {
                    Self::SignatureRequired(Box::new(facts))
                } else if let Some(revoked_ms) = reason
                    .strip_prefix(DEVICE_REMOVED_REASON)
                    .and_then(|at| match at.strip_prefix(REMOVED_AT) {
                        Some(at) => at.parse().ok().map(Some),
                        None => at.is_empty().then_some(None),
                    })
                {
                    Self::DeviceRemoved { revoked_ms }
                } else if let Some(revoked_ms) = reason
                    .strip_prefix(KEY_REVOKED_REASON)
                    .and_then(|at| at.parse().ok())
                {
                    Self::KeyRevoked { revoked_ms }
                } else {
                    Self::Refused { reason }
                }
            }
            WireActionCallError::NotReady => Self::NotReady,
            WireActionCallError::Unanswered => Self::Unanswered,
        }
    }
}

/// What `provider` says of `invocation`, read off the runtime's worker when one drives the
/// caller. A provider that asks a device waits for the runtime to carry its answer, and a wait on
/// a worker stops that task: enough callers waiting at once deadlock until each deadline.
#[cfg_attr(
    any(target_arch = "wasm32", not(feature = "off-worker")),
    expect(
        clippy::unused_async,
        reason = "only a host with `off-worker` runs a runtime whose worker there is to leave"
    )
)]
pub async fn observed_off_the_worker<P>(
    provider: P,
    caller: Caller,
    invocation: InvocationId,
) -> Option<InvocationState>
where
    P: ActionProvider + Send + 'static,
{
    #[cfg(all(not(target_arch = "wasm32"), feature = "off-worker"))]
    if tokio::runtime::Handle::try_current().is_ok() {
        return tokio::task::spawn_blocking(move || provider.observe(&caller, &invocation))
            .await
            .ok()
            .flatten();
    }
    provider.observe(&caller, &invocation)
}

/// A tool call an agent's session runs, as the host keeps it
/// ([`ActionProvider::tool_started`]): the invocation its person reads while the
/// call runs and may stop. The session holds it around the tool's own work and
/// tells the host how that ended.
pub struct RunningTool {
    /// Resolves when the person stops the call.
    pub stopped: Pending<Result<(), ActionCallError>>,
    /// The stop their record noted, read by a session whose call answered before it saw
    /// `stopped`: a call the person stopped ends cancelled all the same.
    stop_noted: std::sync::Arc<std::sync::atomic::AtomicBool>,
    end: Option<Box<dyn FnOnce(bool) + Send + Sync>>,
}

impl RunningTool {
    /// A tool call whose `stopped` resolves when its person stops it, `stop_noted` says
    /// whether the stop reached its record, and `end` the host runs once the call ended,
    /// `true` where it was stopped.
    #[must_use]
    pub fn new(
        stopped: Pending<Result<(), ActionCallError>>,
        stop_noted: std::sync::Arc<std::sync::atomic::AtomicBool>,
        end: impl FnOnce(bool) + Send + Sync + 'static,
    ) -> Self {
        Self {
            stopped,
            stop_noted,
            end: Some(Box::new(end)),
        }
    }

    /// Whether its person's stop reached its record.
    #[must_use]
    pub fn was_stopped(&self) -> bool {
        self.stop_noted.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Note that the call ended: run to its end, or stopped by its person.
    pub fn ended(mut self, stopped: bool) {
        if let Some(end) = self.end.take() {
            end(stopped);
        }
    }
}

impl Drop for RunningTool {
    /// A call nobody waited for any more (its client disconnected) ended unwatched: its record
    /// says so rather than staying running forever.
    fn drop(&mut self) {
        if let Some(end) = self.end.take() {
            end(false);
        }
    }
}

/// What answers one request to a provider, as the provider's host answers a request that
/// arrives on a connection: `tilo_action_calls::serve`.
///
/// A crate that hands requests to a provider takes this as a value from whoever runs it, so it
/// links none of the machinery that answers calls: the toolkit's in-process windows, and a shell
/// that serves its own providers on the device's dispatch.
pub type Serve = fn(
    &std::sync::Arc<dyn ActionProvider + Send + Sync>,
    &Caller,
    RemoteActionMessage,
) -> Option<Pending<RemoteActionMessage>>;

/// A peer that runs actions on behalf of authenticated remote callers.
///
/// Implementations resolve authority from `caller` alone and must be
/// idempotent per [`InvocationId`]: invoking an id again with the same
/// request reports the original invocation, with a different request fails
/// with [`ActionCallError::InvocationConflict`]. `tilo_action_calls::InvocationLog`
/// implements that rule.
pub trait ActionProvider {
    /// The provider this one answers through, when it is a decorator, a filter or a router
    /// around another: every method whose behaviour this trait decides asks it, so a wrapper that
    /// changes a few methods loses nothing it did not change. `None` for a provider that stands
    /// alone, which keeps this trait's answers.
    fn wrapped(&self) -> Option<&dyn ActionProvider> {
        None
    }

    /// End this admitted transport run without cancelling its app jobs.
    fn retire_execution(&self, caller: &Caller) {
        match self.wrapped() {
            Some(wrapped) => wrapped.retire_execution(caller),
            None => caller.retire_execution(),
        }
    }

    /// Whether this provider answers the actions published under `provider`, the name a request
    /// targets. A device's dispatcher answers its workspace's own, and a provider a device's
    /// action service serves beside it (`ActionService::add_provider`) answers the one it names,
    /// so one request reaches the provider it was meant for.
    fn serves(&self, provider: &str) -> bool {
        self.wrapped()
            .is_some_and(|wrapped| wrapped.serves(provider))
    }

    /// The resources this provider publishes under fixed addresses, with every action it
    /// answers on them: what a device registers with it, so a call naming one of those
    /// addresses reaches it whichever app the caller named, and what another language compiles
    /// its calls against ([`ProvidedPackage`]). Empty for a provider whose resources are
    /// found only by querying it.
    fn published(&self) -> Vec<crate::ResourceSpec> {
        match self.wrapped() {
            Some(wrapped) => wrapped.published(),
            None => Vec::new(),
        }
    }

    /// One page of what `caller` is offered. An action the caller may not
    /// invoke is absent, not flagged.
    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>>;

    /// Admit and start one invocation, or report the one already admitted
    /// under the same id. Never blocks: the answer is the admission (an
    /// accepted receipt, an immediate outcome, or a refusal) once the provider
    /// has it; completion is followed with [`Self::observe`].
    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>>;

    /// `caller`'s session starts the tool call `tool` under `id`: what a host that
    /// records its invocations keeps as one of the agent's, so the person reads it
    /// while it runs and may stop it. The session holds the answer around the
    /// tool's own work. `None` for a host that keeps no such record, or none for
    /// this caller.
    fn tool_started(&self, caller: &Caller, id: &InvocationId, tool: &str) -> Option<RunningTool> {
        self.wrapped()
            .and_then(|wrapped| wrapped.tool_started(caller, id, tool))
    }

    /// The latest state of an invocation `caller` started, or `None` for an
    /// id this caller does not own.
    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState>;

    /// Look up the current state for this caller when the provider may need to await its
    /// answer. This is one observation, including for a single-delivery result. The default
    /// goes through the provider's own ownership checks in [`Self::observe`].
    fn observe_pending(
        &self,
        caller: &Caller,
        id: &InvocationId,
    ) -> Pending<Option<InvocationState>> {
        Pending::ready(self.observe(caller, id))
    }

    /// The state [`Self::observe`] answered for `id` was read for `caller`'s call, on the
    /// caller's own thread: what a provider that counts the looks a tool makes of it keeps here.
    fn observed(&self, caller: &Caller, id: &InvocationId, state: Option<&InvocationState>) {
        if let Some(wrapped) = self.wrapped() {
            wrapped.observed(caller, id, state);
        }
    }

    /// Resolves the next time invocation `id` (owned by `caller`) may have
    /// changed state, so a waiter observes it again then instead of on a
    /// timer. `None` when this provider cannot tell; the caller then observes on
    /// its own schedule.
    ///
    /// Wakeups may be spurious: the waiter must [`observe`](Self::observe)
    /// again and tolerate finding nothing new. A provider that answers `Some`
    /// must resolve it within a bounded interval even when nothing changes
    /// (the broker's is a second), so a change it failed to signal costs
    /// latency, never a stalled waiter: a waiting answer (`tilo_action_calls::settle_with`)
    /// checks its deadline only when woken.
    fn next_change(&self, caller: &Caller, id: &InvocationId) -> Option<Pending<()>> {
        self.wrapped()
            .and_then(|wrapped| wrapped.next_change(caller, id))
    }

    /// Where `caller`'s workspace and this device's writes stand on the session that serves
    /// it; `None` for a provider that serves from no session.
    fn session_state(&self, caller: &Caller) -> Option<SessionState> {
        self.wrapped()
            .and_then(|wrapped| wrapped.session_state(caller))
    }

    /// Resolves the next time [`Self::session_state`] changed, so a waiter reads it again then
    /// instead of on a timer; `None` when this provider cannot tell. It may never resolve when
    /// nothing changes: a waiter bounds its own wait.
    fn session_state_changed(&self, caller: &Caller) -> Option<Pending<()>> {
        self.wrapped()
            .and_then(|wrapped| wrapped.session_state_changed(caller))
    }

    /// Resolves the next time what a watch of the workspace follows under `scope` may have
    /// changed, so a waiter reads it again then instead of on a timer; `None` when this provider
    /// cannot tell, and the waiter then waits until its own deadline.
    ///
    /// Wakeups may be spurious: the waiter reads again and tolerates finding nothing new. A provider
    /// that answers `Some` must resolve it within a bounded interval even when nothing changes,
    /// so a change it failed to signal costs latency rather than a stalled waiter. A wait the
    /// provider finds it cannot follow after all (the device it asks refuses it, or cannot be
    /// asked) resolves at once with why: the waiter is told, never left to its deadline.
    fn changed(
        &self,
        caller: &Caller,
        scope: WatchScope,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.wrapped()
            .and_then(|wrapped| wrapped.changed(caller, scope))
    }

    /// Ask a running invocation to stop, answered once the provider has kept
    /// the request as durably as it keeps the invocation.
    ///
    /// # Errors
    ///
    /// Returns [`ActionCallError::UnknownInvocation`] for an id this caller
    /// does not own, or [`ActionCallError::NotCancellable`].
    fn cancel(&self, caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>>;

    /// Where this provider's callers put content into their workspace's content
    /// store ([`ContentPuts`]); `None` for a provider without one.
    fn content_puts(&self) -> Option<std::sync::Arc<dyn ContentPuts>> {
        self.wrapped()?.content_puts()
    }

    /// Where this provider's callers put content the action `target` names reads: an action of
    /// the caller's own device keeps what it reads there, and its provider says so with a store
    /// of its own. Everything else a put is for reads the store [`Self::content_puts`] names,
    /// which is what a provider that keeps no store of its own answers.
    fn content_puts_for(
        &self,
        target: Option<&RemoteActionTarget>,
    ) -> Option<std::sync::Arc<dyn ContentPuts>> {
        match self.wrapped() {
            Some(wrapped) => wrapped.content_puts_for(target),
            None => self.content_puts(),
        }
    }

    /// Where this provider's callers read content back out of their workspace's
    /// content store ([`ContentGets`]); `None` for a provider without one.
    fn content_gets(&self) -> Option<std::sync::Arc<dyn ContentGets>> {
        self.wrapped()?.content_gets()
    }

    /// The client of a connection this provider admits named itself `client` in its
    /// `initialize` (its product's name, `Claude Code`): a host that keeps the workspace's agents
    /// answers what that names from then on, and a host that names its own connections has
    /// nothing to do here.
    fn introduced(&self, caller: &Caller, client: &str) {
        if let Some(wrapped) = self.wrapped() {
            wrapped.introduced(caller, client);
        }
    }

    /// Who is in the workspace now, as this provider's collaboration knows it:
    /// its people and the agents its roster names. `None` for a provider that
    /// keeps no roster, which reports no presence rather than an empty one.
    fn here(&self, caller: &Caller) -> Option<Vec<Here>> {
        self.wrapped().and_then(|wrapped| wrapped.here(caller))
    }

    /// Where an agent task reads its workspace's records outside their apps ([`ResourceReads`]);
    /// `None` for a provider without them. The resources a provider publishes itself (a desktop's
    /// device, its windows, its styles, Settings' sections) are read on the same API, as a
    /// [`ResourceCopy::Reading`], so a program and the shell's parts read one resource one way.
    fn resource_reads(&self) -> Option<std::sync::Arc<dyn ResourceReads>> {
        self.wrapped()?.resource_reads()
    }

    /// Where the process this provider serves reads and writes its app's records
    /// ([`StoreCommands`]): an app's own connection to its device. `None` for every other
    /// provider.
    fn store_commands(&self) -> Option<std::sync::Arc<dyn StoreCommands>> {
        self.wrapped()?.store_commands()
    }

    /// What this provider says of the actions a window shows ([`crate::shown::ShownAction`]),
    /// each decided with the ordinary answer in the workspace that keeps its record, and answered
    /// again on `ask.after`'s wait when the grants change. A provider that decides none refuses.
    fn shown_actions(
        &self,
        caller: &Caller,
        ask: crate::shown::ShownAsk,
    ) -> Pending<Result<Vec<crate::shown::ActionDecision>, ActionCallError>> {
        match self.wrapped() {
            Some(wrapped) => wrapped.shown_actions(caller, ask),
            None => Pending::ready(Err(ActionCallError::Unavailable {
                reason: crate::shown::UNAVAILABLE.into(),
            })),
        }
    }

    /// Every change to the records of a caller's workspace, as this provider
    /// keeps them ([`ChangeFeed`]): what a watch of the whole workspace
    /// reads. `None` for a provider that keeps no records.
    fn change_feed(&self) -> Option<std::sync::Arc<dyn ChangeFeed>> {
        self.wrapped()?.change_feed()
    }

    /// The surface the signed package `app_id` the workspace installed
    /// publishes, running or not: what an agent reads its types from, and a
    /// change of its records is decided against, before the app opens.
    fn installed_surface(&self, app_id: &str) -> Pending<Option<Vec<u8>>> {
        match self.wrapped() {
            Some(wrapped) => wrapped.installed_surface(app_id),
            None => Pending::ready(None),
        }
    }

    /// The action at `address` as one invocation with `argument` (its slot form) is: `None` for the
    /// action as this provider's catalogue describes it. A provider whose action is riskier for
    /// some values than others (a setting that weakens the person's security) answers it as that
    /// value makes it, so the dispatch asks the person first.
    fn invocation(
        &self,
        address: &crate::ActionAddress,
        argument: Option<&str>,
    ) -> Option<crate::api::ActionDescriptor> {
        self.wrapped()
            .and_then(|wrapped| wrapped.invocation(address, argument))
    }

    /// Carry out `request`, which this device's dispatch admitted for `caller`, with what the
    /// dispatch knows of the call ([`Admitted`]). By default it is [`Self::invoke`]d.
    fn run(
        &self,
        caller: &Caller,
        request: InvokeRequest,
        admitted: Admitted,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        match self.wrapped() {
            Some(wrapped) => wrapped.run(caller, request, admitted),
            None => self.invoke(caller, request),
        }
    }

    /// Before the dispatch takes `request`, a call nobody approved yet: whether it waits for its
    /// person's yes ([`asked::approved_or_asks`]), where this provider knows that only by looking
    /// at the call itself (a program, by running it provisionally). The dispatch takes the call
    /// once this answers `Ok`, and keeps one refused for want of the yes as its asked record, which
    /// an approve sends here again, carrying [`InvokeRequest::approval`]. `admitted` is what the
    /// dispatch knows of the call. `None` for a provider that decides nothing before it runs.
    fn asks_first(
        &self,
        caller: &Caller,
        request: &InvokeRequest,
        admitted: &Admitted,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.wrapped()
            .and_then(|wrapped| wrapped.asks_first(caller, request, admitted))
    }

    /// Follow `request`, an admitted call of an action whose contract is
    /// [`ExecutionMode::Live`](crate::ExecutionMode::Live): how to read its result as it is now,
    /// and when that may have changed.
    ///
    /// # Errors
    ///
    /// The action has no live result here, or `caller` may not follow it.
    fn watch(&self, caller: &Caller, request: &InvokeRequest) -> Result<LiveView, String> {
        match self.wrapped() {
            Some(wrapped) => wrapped.watch(caller, request),
            None => Err("this action has no live result".into()),
        }
    }
}

/// Whether `value` is the zero an asker that names no ask uses: left out of
/// the bytes, as it always was.
#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a skipped field to it by reference"
)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// An answer to an [`RemoteActionMessage::Observe`], naming the ask it answers.
#[must_use]
pub fn updated(
    correlation: u64,
    invocation: InvocationId,
    state: Option<InvocationState>,
) -> RemoteActionMessage {
    RemoteActionMessage::Update {
        invocation,
        state,
        correlation: Some(correlation),
    }
}

/// Everything that crosses the wire for remote action use.
#[allow(
    clippy::large_enum_variant,
    reason = "a message is built, encoded once and dropped; boxing would only add noise to every constructor and match"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RemoteActionMessage {
    /// Ask for one page of the actions offered to the caller.
    CatalogueRequest {
        correlation: u64,
        #[serde(default)]
        query: CatalogueQuery,
    },
    /// Answer to a [`Self::CatalogueRequest`] with the same correlation.
    CatalogueResponse {
        correlation: u64,
        result: Result<CataloguePage, ActionCallError>,
    },
    /// Invocation one action.
    Invoke(InvokeRequest),
    /// Answer to [`Self::Invoke`]; a refusal is [`ReceiptStatus::Rejected`].
    Receipt(InvocationReceipt),
    /// Ask for an invocation's latest state.
    Observe {
        /// Names this ask, so its [`Self::Update`] answers it and no other: a
        /// caller that gave up on one ask and sent another must not mistake
        /// the first one's late answer — which may carry the state it already
        /// saw — for its own. An asker that names none keeps the bytes it
        /// always sent.
        #[serde(default, skip_serializing_if = "is_zero")]
        correlation: u64,
        invocation: InvocationId,
        /// Hold the answer until the invocation moves past `seen` (or, with
        /// no `seen`, settles) or this many milliseconds pass, at most
        /// [`MAX_REMOTE_WAIT`]; then answer with the state as it is. A provider
        /// that predates it answers at once, as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_ms: Option<u32>,
        /// How far the caller has already seen the invocation get.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen: Option<UpdateMark>,
    },
    /// Answer to [`Self::Observe`]; `None` for an id the caller does not own.
    /// A provider may also push this unprompted as an invocation progresses.
    Update {
        invocation: InvocationId,
        state: Option<InvocationState>,
        /// The ask this answers, as it named itself; absent for a push, and
        /// for a provider that predates named asks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        correlation: Option<u64>,
    },
    /// Ask a running invocation to stop.
    Cancel { invocation: InvocationId },
    /// Answer to [`Self::Cancel`].
    CancelResponse {
        invocation: InvocationId,
        result: Result<(), ActionCallError>,
    },
    /// Ask the person, on one of their own devices ([`ConfirmationQuestion`]).
    ConfirmationRequest {
        correlation: u64,
        question: ConfirmationQuestion,
    },
    /// Answer to [`Self::ConfirmationRequest`], same correlation.
    ConfirmationResponse {
        correlation: u64,
        result: Result<ConfirmationReply, ActionCallError>,
    },
    /// What the surface offers changed: the page it lists now, sent without
    /// being asked, so the provider that placed it reads what the surface can do
    /// as it is rather than as it was when it first joined.
    CatalogueChanged { page: CataloguePage },
    /// One step of putting bytes into the content store of the device's
    /// workspace ([`ContentPutStep`]): how a client of another device's
    /// actions (an agent's MCP session through its own device) hands it a
    /// file an action then names by `tilo.content:<hash>`.
    ContentPutRequest {
        correlation: u64,
        step: ContentPutStep,
    },
    /// Answer to [`Self::ContentPutRequest`] with the same correlation.
    ContentPutResponse {
        correlation: u64,
        result: Result<ContentPutAnswer, ActionCallError>,
    },
    /// Ask the device for a piece of content in its workspace's store: what a
    /// client of another device's actions (an agent's MCP session through its
    /// own device) downloads a file by, having the file's
    /// `tilo.content:<hash>` reference.
    ContentGetRequest {
        correlation: u64,
        /// The content's reference, `tilo.content:<hash>`.
        content: String,
        /// Where in the content the piece starts.
        offset: u64,
        /// How many bytes the piece may carry; zero asks for one piece's
        /// worth ([`MAX_CONTENT_FRAME_BYTES`]).
        length: u64,
    },
    /// Answer to [`Self::ContentGetRequest`] with the same correlation.
    ContentGetResponse {
        correlation: u64,
        result: Result<ContentGetAnswer, ActionCallError>,
    },
    /// Read a record of the workspace `read` names through the one record API
    /// ([`ResourceReads`]), decided there as every reader of it is; continuing
    /// `on_behalf_of`, an invocation the provider delivered to the caller, it is
    /// that invocation's caller's read. Where its answer is a decision
    /// ([`ReadAnswer::Decision`], [`ReadAnswer::WriteDecision`]), it asks only whether the caller
    /// may read or change the record.
    ResourceRead {
        correlation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on_behalf_of: Option<InvocationId>,
        read: ResourceReadRequest,
    },
    /// Answer to [`Self::ResourceRead`], same correlation: the readings as
    /// JSON text (`ResourceReadings::readable`).
    ResourceReading {
        correlation: u64,
        result: Result<String, ActionCallError>,
    },
    /// Ask for the changes to the caller's workspace's records after
    /// `after`, a cursor an earlier answer gave ([`ActionProvider::change_feed`]).
    ChangesRequest {
        correlation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Answer to [`Self::ChangesRequest`], same correlation.
    ChangesResponse {
        correlation: u64,
        result: Result<ChangePage, ActionCallError>,
    },
    /// Ask for the surface `app`'s signed package publishes, as its text.
    SurfaceRequest { correlation: u64, app: String },
    /// Answer to [`Self::SurfaceRequest`]: the text, when the workspace has it.
    SurfaceResponse {
        correlation: u64,
        result: Result<Option<String>, ActionCallError>,
    },
    /// Ask the device for a link its web origin serves the content of
    /// `link.files` at, for a little while ([`ContentLink`]): what a page
    /// drags a file out by, and saves a large one through.
    ContentLinkRequest {
        correlation: u64,
        link: ContentLinkAsk,
    },
    /// Answer to [`Self::ContentLinkRequest`] with the same correlation.
    ContentLinkResponse {
        correlation: u64,
        result: Result<ContentLink, ActionCallError>,
    },
    /// Ask the device to answer when what a watch follows under `scope` may have
    /// changed ([`ActionProvider::changed`]): a write landed in the workspace's records,
    /// or who is in it moved.
    ChangedRequest { correlation: u64, scope: WatchScope },
    /// Answer to [`Self::ChangedRequest`], same correlation: it may have changed, or
    /// why this provider cannot tell when it does.
    ChangedResponse {
        correlation: u64,
        result: Result<(), ActionCallError>,
    },
    /// Ask what the device says of the actions a window shows ([`ActionProvider::shown_actions`]):
    /// each decided with the ordinary answer in the workspace that keeps its record, and answered
    /// again once the grants change when `after` names the decisions shown now.
    ShownActionsRequest {
        correlation: u64,
        /// The actions the window shows.
        actions: Vec<crate::shown::ShownAction>,
        /// The [`crate::shown::decisions_revision`] of the decisions the window shows now: the
        /// device keeps the answer past it while `wait_ms` names a wait.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wait_ms: Option<u32>,
    },
    /// Answer to [`Self::ShownActionsRequest`], same correlation: one decision per action asked
    /// about, in their order.
    ShownActionsResponse {
        correlation: u64,
        result: Result<Vec<crate::shown::ActionDecision>, ActionCallError>,
    },
    /// Ask the device to carry an outside service's call into a workspace call from now on, or,
    /// with no pair, to let go of the one it carries ([`call`]). Decided by the app's grants and
    /// held to the call's rule; a device that carries no call for this app refuses.
    CallCarryRequest {
        correlation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair: Option<call::BridgedCall>,
    },
    /// Answer to [`Self::CallCarryRequest`], same correlation.
    CallCarryResponse {
        correlation: u64,
        result: Result<(), ActionCallError>,
    },
    /// What the app's service says of its calls: who is in each, where the bridge stands, and
    /// the line its people see.
    CallReport {
        correlation: u64,
        report: call::CallReport,
    },
    /// Answer to [`Self::CallReport`], same correlation.
    CallReportResponse {
        correlation: u64,
        result: Result<(), ActionCallError>,
    },
    /// One Opus frame an outside person said, for the workspace call.
    CallHeard(call::CallAudio),
    /// One Opus frame a workspace participant said, for the outside call. Sent by the device,
    /// never asked for.
    CallSaid(call::CallAudio),
    /// What the device says the outside call should show of who is on the workspace's side.
    /// Sent by the device, never asked for.
    CallStatus(call::CallStatus),
    /// One command for the device's sound output, on the line an app's launcher handed it. A
    /// write's PCM follows the frame as its binary body ([`audio_output::Request::body_len`]).
    AudioOutputRequest {
        correlation: u64,
        command: audio_output::Request,
    },
    /// Answer to [`Self::AudioOutputRequest`], same correlation.
    AudioOutputResponse {
        correlation: u64,
        result: Result<audio_output::Snapshot, ActionCallError>,
    },
    /// One command to the records of the app the connection is, in the device's one store
    /// ([`StoreCommands`]): `collab_types::store::wire::Command` as JSON. What an app's process
    /// reads and writes its records by. The app is the one the device started the connection's
    /// process as, never one the frame names, and the workspace is the frame's
    /// ([`RemoteActionFrame::workspace`]).
    StoreRequest {
        correlation: u64,
        command: serde_json::Value,
        /// The kind a record the command founds is of, as the app names it; a record of a kind
        /// its manifest does not declare is not founded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    /// Answer to [`Self::StoreRequest`], same correlation: the store's
    /// `collab_types::store::wire::Reply` as JSON.
    StoreResponse {
        correlation: u64,
        result: Result<serde_json::Value, ActionCallError>,
    },
    /// One command of the call the app takes part in itself, on the line its launcher handed it
    /// ([`native_media::Request`]): joining a workspace's call, muting, the camera and screen it
    /// sends, which pictures its view draws, and the status it shows.
    CallMediaRequest {
        correlation: u64,
        request: native_media::Request,
    },
    /// [`Self::CallMediaRequest`] of one instance of the asking process, by the number the
    /// device handed the instance over with: one process runs its person's windows and pages,
    /// and each one's call is its own. The device answers it only for an instance it handed that
    /// process, and a device that knows no such message refuses it rather than reading it as the
    /// process's own call.
    InstanceCallMediaRequest {
        correlation: u64,
        instance: u64,
        request: native_media::Request,
    },
    /// Answer to [`Self::CallMediaRequest`] and [`Self::InstanceCallMediaRequest`], same
    /// correlation.
    CallMediaResult {
        correlation: u64,
        result: Result<native_media::Snapshot, ActionCallError>,
    },
    /// What an app says of its person in its workspace, on the line its launcher handed it: one
    /// word under the key it is said under, as `collab_types::presence::Said` JSON. The device
    /// says it for the connection's app, workspace and member in the workspace's live session,
    /// where the shell's own words go, so every other device of the workspace hears it.
    PresenceSaid { correlation: u64, said: String },
    /// Answer to [`Self::PresenceSaid`], same correlation: whether the device's live presence
    /// said the word, and why it refused it when it did not.
    PresenceSaidResult {
        correlation: u64,
        result: Result<(), ActionCallError>,
    },
    /// What another member said in the app's workspace, as the workspace's live session heard
    /// it from another device: one `collab_types::presence::Heard` as JSON, pushed, never asked.
    PresenceHeard { heard: String },
    /// Ask the device to open a shell its shell runtime runs, carried on this connection from
    /// now on ([`shell`]). Decided by the app's signed manifest; a connection that is no app's
    /// own carries no shell.
    ShellOpenRequest {
        correlation: u64,
        open: shell::ShellOpen,
    },
    /// Answer to [`Self::ShellOpenRequest`], same correlation.
    ShellOpenResponse {
        correlation: u64,
        result: Result<shell::ShellOpened, ActionCallError>,
    },
    /// What the app typed into one of its shells.
    ShellInput(shell::ShellBytes),
    /// One of the app's shells' windows is now this size, in cells.
    ShellResize { shell: u64, cols: u16, rows: u16 },
    /// The app lets one of its shells go.
    ShellClose { shell: u64 },
    /// What one of the app's shells printed. Sent by the device, never asked for.
    ShellOutput(shell::ShellBytes),
    /// How one of the app's shells ended: the last the device says of it. Sent by the device,
    /// never asked for.
    ShellEnded(shell::ShellEnded),
    /// Ask the device to answer one request of its API (`/v1`) as this connection is admitted
    /// ([`api`]), its body following the frame.
    ApiRequest {
        correlation: u64,
        request: api::ApiRequest,
    },
    /// Answer to [`Self::ApiRequest`], same correlation: its status and headers, its body to
    /// follow as `ApiBody` pieces and last `ApiEnd`.
    ApiResponse {
        correlation: u64,
        result: Result<api::ApiHead, ActionCallError>,
    },
    /// One piece of an answer's body. Sent by the device, never asked for.
    ApiBody(api::ApiBytes),
    /// An answer's body ended. Sent by the device, never asked for.
    ApiEnd { correlation: u64 },
    /// Ask the device to make one request on the web as the app this connection is, under that
    /// app's network grant ([`api::WebRequest`]), its body following the frame.
    WebRequest {
        correlation: u64,
        request: api::WebRequest,
    },
    /// Answer to [`Self::WebRequest`], same correlation: its status and headers, its body to
    /// follow as `ApiBody` pieces and last `WebEnd`; or why it was not made, in words the person
    /// reads.
    WebResponse {
        correlation: u64,
        result: Result<api::WebHead, ActionCallError>,
    },
    /// A web answer's body ended: whole, or cut short by `failed`, in words the person reads.
    /// Sent by the device, never asked for.
    WebEnd {
        correlation: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<String>,
    },
    /// The app no longer waits for a web request it asked: the device drops it, and says nothing
    /// more of it.
    WebCancel { correlation: u64 },
}

/// One record a reader asks for over the action API: alone, or `joined`
/// as the chain of parts whose base it is, once it differs from the revision
/// `after` or `wait_ms` passed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceReadRequest {
    /// The workspace the record is in: part of its address, so a read is decided at that
    /// workspace's record node, never by which workspace the connection was admitted to.
    pub workspace: String,
    /// The app whose record it is.
    pub app: String,
    /// Its id there; empty for the app's record of the workspace.
    pub record: String,
    #[serde(default)]
    pub joined: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// How long to wait for a write past `after`, at most [`MAX_REMOTE_WAIT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u32>,
    /// What the read answers: the record as every reader reads it, or one of the other answers
    /// [`ReadAnswer`] names.
    #[serde(default, skip_serializing_if = "ReadAnswer::is_reading")]
    pub answer: ReadAnswer,
}

/// What a [`ResourceReadRequest`] is answered with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadAnswer {
    /// Each resource as every reader reads it (`ResourceReadings::readable`).
    #[default]
    Reading,
    /// Each resource as its document, whole: what a reader that merges or hydrates the resource
    /// itself reads ([`ResourceReadings::documents`]).
    Document,
    /// The resources of the request's workspace the caller may read rather than one: its app's,
    /// or every app's where the app is empty ([`ResourceReads::list`]). Its record is not read.
    Listing,
    /// Only whether the caller may read the record now, decided as its read is, without the copy
    /// ([`ResourceReads::may_read`]): what a reader that keeps the record another way asks.
    Decision,
    /// Only whether the caller may change the record now, decided as its write is, without the
    /// change ([`ResourceReads::may_write`]): what a route asks before it changes the record.
    WriteDecision,
}

impl ReadAnswer {
    /// Whether this is the default answer, which the wire leaves out.
    #[must_use]
    pub const fn is_reading(&self) -> bool {
        matches!(self, Self::Reading)
    }
}

impl RemoteActionMessage {
    /// This answer as a provider's own ([`ActionCallError::as_providers`]): what another device
    /// or a program answered never says the caller's device or key was revoked, which only this
    /// device's check of the caller decides.
    #[must_use]
    pub fn as_providers(mut self) -> Self {
        fn heard<T>(result: &mut Result<T, ActionCallError>) {
            if let Err(error) = result {
                *error = std::mem::replace(error, ActionCallError::NotReady).as_providers();
            }
        }
        match &mut self {
            Self::CatalogueResponse { result, .. } => heard(result),
            Self::CancelResponse { result, .. }
            | Self::ChangedResponse { result, .. }
            | Self::CallCarryResponse { result, .. }
            | Self::CallReportResponse { result, .. }
            | Self::PresenceSaidResult { result, .. } => heard(result),
            Self::ConfirmationResponse { result, .. } => heard(result),
            Self::ContentPutResponse { result, .. } => heard(result),
            Self::ContentGetResponse { result, .. } => heard(result),
            Self::ResourceReading { result, .. } => heard(result),
            Self::ChangesResponse { result, .. } => heard(result),
            Self::SurfaceResponse { result, .. } => heard(result),
            Self::ContentLinkResponse { result, .. } => heard(result),
            Self::ShownActionsResponse { result, .. } => heard(result),
            Self::AudioOutputResponse { result, .. } => heard(result),
            Self::StoreResponse { result, .. } => heard(result),
            Self::CallMediaResult { result, .. } => heard(result),
            Self::ShellOpenResponse { result, .. } => heard(result),
            Self::ApiResponse { result, .. } => heard(result),
            Self::WebResponse { result, .. } => heard(result),
            Self::Receipt(receipt) => receipt.as_providers(),
            Self::Update { state, .. } => {
                if let Some(state) = state {
                    state.as_providers();
                }
            }
            // Asks, and what carries no answer of the caller's standing.
            Self::CatalogueRequest { .. }
            | Self::Invoke(_)
            | Self::Observe { .. }
            | Self::Cancel { .. }
            | Self::ConfirmationRequest { .. }
            | Self::CatalogueChanged { .. }
            | Self::ContentPutRequest { .. }
            | Self::ContentGetRequest { .. }
            | Self::ResourceRead { .. }
            | Self::ChangesRequest { .. }
            | Self::SurfaceRequest { .. }
            | Self::ContentLinkRequest { .. }
            | Self::ChangedRequest { .. }
            | Self::ShownActionsRequest { .. }
            | Self::CallCarryRequest { .. }
            | Self::CallReport { .. }
            | Self::CallHeard(_)
            | Self::CallSaid(_)
            | Self::CallStatus(_)
            | Self::AudioOutputRequest { .. }
            | Self::StoreRequest { .. }
            | Self::CallMediaRequest { .. }
            | Self::InstanceCallMediaRequest { .. }
            | Self::PresenceSaid { .. }
            | Self::PresenceHeard { .. }
            | Self::ShellOpenRequest { .. }
            | Self::ShellInput(_)
            | Self::ShellResize { .. }
            | Self::ShellClose { .. }
            | Self::ShellOutput(_)
            | Self::ShellEnded(_)
            | Self::ApiRequest { .. }
            | Self::ApiBody(_)
            | Self::ApiEnd { .. }
            | Self::WebRequest { .. }
            | Self::WebEnd { .. }
            | Self::WebCancel { .. } => {}
        }
        self
    }
    /// Ask for `invocation`'s state as it is now.
    #[must_use]
    pub const fn observe(invocation: InvocationId) -> Self {
        Self::Observe {
            correlation: 0,
            invocation,
            wait_ms: None,
            seen: None,
        }
    }

    /// Whether this request asks its provider to hold the answer until the
    /// invocation moves, a person answers, or a record is written past what its reader saw, so
    /// whatever carries it must not wait behind it, and nothing that watches for stuck calls
    /// takes the wait it asked for as one.
    #[must_use]
    pub const fn waits(&self) -> bool {
        matches!(
            self,
            Self::Observe {
                wait_ms: Some(_),
                ..
            } | Self::Invoke(_)
                | Self::ChangedRequest { .. }
                | Self::ResourceRead {
                    read: ResourceReadRequest {
                        wait_ms: Some(_),
                        ..
                    },
                    ..
                }
                | Self::ShownActionsRequest {
                    wait_ms: Some(_),
                    ..
                }
        )
    }

    /// Whether a provider answers this message (as opposed to a caller
    /// receiving it).
    #[must_use]
    pub const fn is_request(&self) -> bool {
        matches!(
            self,
            Self::CatalogueRequest { .. }
                | Self::Invoke(_)
                | Self::Observe { .. }
                | Self::Cancel { .. }
                | Self::ResourceRead { .. }
                | Self::ConfirmationRequest { .. }
                | Self::ContentPutRequest { .. }
                | Self::ContentGetRequest { .. }
                | Self::ContentLinkRequest { .. }
                | Self::ChangesRequest { .. }
                | Self::ChangedRequest { .. }
                | Self::ShownActionsRequest { .. }
                | Self::SurfaceRequest { .. }
                | Self::AudioOutputRequest { .. }
                | Self::StoreRequest { .. }
                | Self::CallMediaRequest { .. }
                | Self::InstanceCallMediaRequest { .. }
                | Self::PresenceSaid { .. }
        )
    }
}

/// A versioned [`RemoteActionMessage`], the unit a transport carries.
///
/// The encoding is self-describing JSON: action arguments and outputs are
/// open JSON values, and a server forwarding the bytes need not understand
/// them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteActionFrame {
    pub version: u16,
    pub message: RemoteActionMessage,
    /// The workspace the request is asked in, on a transport that serves every workspace its
    /// device holds (the daemon's native endpoint), as a shell link's call names its own: none
    /// asks in the device's own. A read names its workspace in its address instead
    /// ([`Self::workspace`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The input serial the person's press that ran this request travelled with, as the
    /// compositor issued it to the window the app's connection is: what a host checks to admit
    /// the request as the person, once. Only an app whose window received the press can name
    /// it: a synthetic or replayed serial proves nothing, and a request naming none followed no
    /// press. It is transport, never part of the invocation's identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press: Option<u32>,
    /// The control the press answered, where the window knew it ([`press_points`]): the rect of
    /// the button, row or key, which the person's question stands beside. Like `press`,
    /// transport only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press_control: Option<asked::PressRect>,
    /// What the asking end says of who asks, on a link whose answering end takes its word for it
    /// ([`Named`]): the desktop's link to its daemon, either way. Every other transport answers
    /// a frame that names one as it would one that does not, since it decides who asks itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named: Option<Box<Named>>,
}

/// Who asks a frame on the desktop's link to its daemon, as the asking end says: the daemon names
/// the caller it admitted a call of the desktop's provider for and what its person typed answering
/// that call's record; the desktop names the app or agent acting for its person that a call is
/// for, and where on its screen the person pressed it. The link was made for one desktop by its
/// daemon, which is why either end takes the other's word here, and only here.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Named {
    /// The caller, where it is not the person the link was made for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Box<KeptCaller>>,
    /// Where on the desktop's screen the person pressed the call, when they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<asked::ShellPress>,
    /// What the person typed answering the call's record, wiped when dropped and never printed:
    /// it goes back into the approval it answers, on this device alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub typed: Vec<zeroize::Zeroizing<String>>,
}

impl std::fmt::Debug for Named {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Named")
            .field("caller", &self.caller)
            .field("pressed", &self.pressed)
            .field("typed", &format_args!("{} withheld", self.typed.len()))
            .finish()
    }
}

/// Why bytes are not a usable [`RemoteActionFrame`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RemoteFrameError {
    #[error("remote action frame of {len} bytes exceeds the limit")]
    TooLarge { len: usize },
    #[error("remote action frame version {version} is not supported")]
    UnsupportedVersion { version: u16 },
    #[error("malformed remote action frame: {0}")]
    Malformed(String),
}

impl RemoteActionFrame {
    /// Wrap `message` at this build's [`REMOTE_ACTIONS_VERSION`].
    #[must_use]
    pub const fn new(message: RemoteActionMessage) -> Self {
        Self {
            version: REMOTE_ACTIONS_VERSION,
            message,
            workspace: None,
            press: None,
            press_control: None,
            named: None,
        }
    }

    /// The same request, saying who asks it ([`Named`]); nothing said for an empty one.
    #[must_use]
    pub fn named(mut self, named: Named) -> Self {
        self.named = (named != Named::default()).then(|| Box::new(named));
        self
    }

    /// The same request, asked by the person's press the compositor issued `serial` with, and
    /// carrying the control it answered when its window said.
    #[must_use]
    pub fn pressed(mut self, press: Option<u32>) -> Self {
        self.press = press;
        self.press_control = press.and_then(press_points::of);
        self
    }

    /// The same request, asked in `workspace` (none: the device's own).
    #[must_use]
    pub fn in_workspace(mut self, workspace: Option<String>) -> Self {
        self.workspace = workspace;
        self
    }

    /// The workspace the request is asked in: the one a read's address names, else the one the
    /// frame names; `None` for the device's own.
    #[must_use]
    pub fn workspace(&self) -> Option<&str> {
        match &self.message {
            RemoteActionMessage::ResourceRead { read, .. } => Some(&read.workspace),
            _ => self.workspace.as_deref(),
        }
    }

    /// Encode for a transport.
    ///
    /// # Errors
    ///
    /// Returns [`RemoteFrameError::TooLarge`] past
    /// [`MAX_REMOTE_ACTION_FRAME_BYTES`], or `Malformed` if a value cannot
    /// be encoded.
    pub fn encode(&self) -> Result<Vec<u8>, RemoteFrameError> {
        let bytes = serde_json::to_vec(self)
            .map_err(|error| RemoteFrameError::Malformed(error.to_string()))?;
        if bytes.len() > MAX_REMOTE_ACTION_FRAME_BYTES {
            return Err(RemoteFrameError::TooLarge { len: bytes.len() });
        }
        Ok(bytes)
    }

    /// Decode bytes from a transport. The version is checked before the
    /// message, so a frame from a newer peer is refused by version rather
    /// than misread.
    pub fn decode(bytes: &[u8]) -> Result<Self, RemoteFrameError> {
        #[derive(Deserialize)]
        struct Version {
            version: u16,
        }
        if bytes.len() > MAX_REMOTE_ACTION_FRAME_BYTES {
            return Err(RemoteFrameError::TooLarge { len: bytes.len() });
        }
        let Version { version } = serde_json::from_slice(bytes)
            .map_err(|error| RemoteFrameError::Malformed(error.to_string()))?;
        if version != REMOTE_ACTIONS_VERSION {
            return Err(RemoteFrameError::UnsupportedVersion { version });
        }
        serde_json::from_slice(bytes)
            .map_err(|error| RemoteFrameError::Malformed(error.to_string()))
    }
}

/// The answer that refuses request `message` with `error` — for a provider that
/// cannot be reached or is not running. Returns `None` for a message that
/// is not a request.
#[must_use]
pub fn refuse(
    message: &RemoteActionMessage,
    error: ActionCallError,
) -> Option<RemoteActionMessage> {
    Some(match message {
        RemoteActionMessage::CatalogueRequest { correlation, .. } => {
            RemoteActionMessage::CatalogueResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::Invoke(request) => RemoteActionMessage::Receipt(InvocationReceipt {
            invocation: request.invocation,
            status: ReceiptStatus::Rejected { error },
        }),
        RemoteActionMessage::Observe {
            correlation,
            invocation,
            ..
        } => updated(*correlation, *invocation, None),
        RemoteActionMessage::Cancel { invocation } => RemoteActionMessage::CancelResponse {
            invocation: *invocation,
            result: Err(error),
        },
        RemoteActionMessage::ResourceRead { correlation, .. } => {
            RemoteActionMessage::ResourceReading {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ConfirmationRequest { correlation, .. } => {
            confirmation::unanswered(*correlation, error)
        }
        RemoteActionMessage::ContentPutRequest { correlation, .. } => {
            RemoteActionMessage::ContentPutResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ContentGetRequest { correlation, .. } => {
            RemoteActionMessage::ContentGetResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ContentLinkRequest { correlation, .. } => {
            RemoteActionMessage::ContentLinkResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ChangesRequest { correlation, .. } => {
            RemoteActionMessage::ChangesResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ChangedRequest { correlation, .. } => {
            RemoteActionMessage::ChangedResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ShownActionsRequest { correlation, .. } => {
            RemoteActionMessage::ShownActionsResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::SurfaceRequest { correlation, .. } => {
            RemoteActionMessage::SurfaceResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::StoreRequest { correlation, .. } => {
            RemoteActionMessage::StoreResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::PresenceSaid { correlation, .. } => {
            RemoteActionMessage::PresenceSaidResult {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ShellOpenRequest { correlation, .. } => {
            RemoteActionMessage::ShellOpenResponse {
                correlation: *correlation,
                result: Err(error),
            }
        }
        RemoteActionMessage::ApiRequest { correlation, .. } => RemoteActionMessage::ApiResponse {
            correlation: *correlation,
            result: Err(error),
        },
        RemoteActionMessage::WebRequest { correlation, .. } => RemoteActionMessage::WebResponse {
            correlation: *correlation,
            result: Err(error),
        },
        // Every other message answers a request: there is nothing to refuse.
        _ => return None,
    })
}

/// The accounts actions whose answer is a secret ([`crate::SECRET_ANSWER_TAG`]): a cloud mount's
/// sign-in, and the sign-ins whose answers carry a one-time code.
pub const ACCOUNT_SECRET_ANSWERS: [&str; 3] =
    ["cloud-credential", "begin-sign-in", "begin-cloud-sign-in"];

/// Whether the action `action` answers a secret ([`crate::SECRET_ANSWER_TAG`]): handed to its
/// caller in the answer alone and kept in no record. The actions that declare it are the vault's
/// reveal and the code of this moment, a cloud mount's sign-in, and the sign-ins whose answers
/// carry a one-time code, wherever a host publishes them.
#[must_use]
pub fn answers_a_secret(action: &str) -> bool {
    VAULT_SECRET_ANSWERS.contains(&action) || ACCOUNT_SECRET_ANSWERS.contains(&action)
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_caller_keeps_its_identity_and_authority;

        phase a_bot_is_its_own_member_acting_for_its_installer;
        {
            let installer = [7u8; 32];
            let caller = Caller::bot("6f1c2a8e-3b4d-4c5e-9f60-718293a4b5c6", installer, [9u8; 32]);
            assert_eq!(
                caller.acting().member_id(),
                Some(&tilo_member_types::MemberId::bot(
                    "6f1c2a8e-3b4d-4c5e-9f60-718293a4b5c6"
                ))
            );
            assert_eq!(
                caller.acting().acted_for_person(),
                Some(hex::encode(installer).as_str())
            );
            assert!(caller.acting().is_bot());
            assert!(caller.acting().delegated());
        }

        phase an_app_caller_acts_as_the_person_whose_session_runs_it;
        {
            let caller = Caller::local_app("so.tilo.example").acting_for("ada");
            assert_eq!(caller.acting().person_id(), Some("ada"));
            assert_eq!(
                caller.acting().app().map(ToString::to_string).as_deref(),
                Some("so.tilo.example")
            );
            assert_eq!(caller.acting_for_person(), Some("ada"));
        }

        phase execution_lifetime_is_shared_without_changing_caller_identity;
        {
            let first = Caller::local_person("owner").in_new_execution();
            let retained = first.clone();
            let second = first.clone().in_new_execution();
            let hash = |caller: &Caller| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                std::hash::Hash::hash(caller, &mut hasher);
                std::hash::Hasher::finish(&hasher)
            };
            let before = hash(&first);
            first.retire_execution();
            assert!(!retained.execution_is_live());
            assert!(second.execution_is_live());
            assert_eq!(first, retained);
            assert_eq!(hash(&first), before);
            let reconnected = retained.in_new_execution();
            assert!(reconnected.execution_is_live());
            assert_ne!(reconnected.execution_id(), first.execution_id());
        }

        phase projected_execution_retains_transport_retirement_without_changing_authority;
        {
            let original = Caller::local_person("projected-person").in_new_execution();
            let projected = Caller::authenticated([1; 32], [2; 32])
                .in_execution(original.execution_lease().unwrap());
            assert_eq!(projected.execution_id(), original.execution_id());
            assert_eq!(projected.user_public_key(), Some(&[1; 32]));
            assert_eq!(original.user_public_key(), None);
            original.retire_execution();
            assert!(!projected.execution_is_live());
        }
    }

    tilo_test_env::scenario! {
        fn an_application_action_names_its_destination;

        phase an_application_action_target_names_its_workspace_and_app;
        {
            let target =
                application_action_target("workspace-1", "so.tilo.chat", "chat.workspace", "call");
            assert_eq!(
                application_provider(&target.provider),
                Some(("workspace-1", "so.tilo.chat"))
            );
            assert_eq!(target.address, ActionAddress::new("chat.workspace", "call"));
            for other in [
                "7",
                "workspace:workspace-1",
                "application:workspace-1",
                "application::so.tilo.chat",
                "application:workspace-1:",
                "application:workspace-1:a:",
            ] {
                assert_eq!(application_provider(other), None, "{other}");
            }
            assert_eq!(application_provider_resource(&target.provider), None);

            let target = application_resource_target(
                "workspace-1",
                "so.tilo.notes",
                "uuid:7",
                "notes.page:1",
                "open",
            );
            assert_eq!(
                application_provider(&target.provider),
                Some(("workspace-1", "so.tilo.notes"))
            );
            assert_eq!(
                application_provider_resource(&target.provider),
                Some("uuid:7")
            );
            assert_eq!(target.address, ActionAddress::new("notes.page:1", "open"));
        }
    }

    /// A call of the workspace's own app is its governance tree's where the tree publishes the
    /// address, as every operation on its agents is: creating one stays where it was decided. A
    /// record the app keeps for every app (its emoji) is not in the tree, and neither is a
    /// resource whose name only starts like it.
    #[test]
    fn the_workspaces_tree_is_told_from_the_records_its_app_keeps() {
        let workspace = "4f2c1a64-0d7e-4b8e-9b55-2a6f3c9d1e10";
        let create_agent = workspace_governance_address(workspace, WORKSPACE_AGENT_CREATE);
        assert!(
            workspace_governance_operation(&create_agent).is_some()
                && in_workspace_tree(&create_agent),
            "creating an agent is the tree's: {create_agent:?}"
        );
        for operation in ["member.add", "rename"] {
            let address = workspace_governance_address(workspace, operation);
            assert!(in_workspace_tree(&address), "{address:?}");
        }
        for record in [
            "workspace.emoji",
            "tilo.workspace.agent",
            "workspace.permissionsx",
        ] {
            assert!(
                !in_workspace_tree(&ActionAddress::new(record, "add-emoji")),
                "{record} is no address of the tree"
            );
        }
    }

    /// The workspace's own app keeps its governance and its record of agents under one name: a
    /// caller that writes `workspace` reaches it, instead of being asked which of two apps it
    /// meant.
    #[test]
    fn the_workspaces_own_app_keeps_one_name() {
        assert_eq!(
            WORKSPACE_AGENTS_APP, WORKSPACE_GOVERNANCE_PROVIDER,
            "a workspace's agents are the workspace's own app's record"
        );
        assert_eq!(
            crate::tree::app_meant("workspace", &[(WORKSPACE_GOVERNANCE_PROVIDER, "Workspace")]),
            Ok(Some(WORKSPACE_GOVERNANCE_PROVIDER.to_owned())),
            "`workspace` names the workspace's own app"
        );
    }

    #[test]
    fn action_call_error_constructors_build_the_exact_variants() {
        let refused = ActionCallError::refused("not allowed now");
        assert_eq!(
            refused,
            ActionCallError::Refused {
                reason: "not allowed now".to_owned(),
            }
        );
        assert_eq!(refused.code(), "refused");
        assert_eq!(refused.said(), "refused: not allowed now");
        let owned_refusal = String::from("not allowed now");
        assert_eq!(ActionCallError::refused(owned_refusal), refused);

        let invalid = ActionCallError::invalid_request("missing field");
        assert_eq!(
            invalid,
            ActionCallError::InvalidRequest {
                reason: "missing field".to_owned(),
            }
        );
        assert_eq!(invalid.code(), "invalid_arguments");
        assert_eq!(invalid.said(), "invalid_arguments: missing field");
        let owned_invalid = String::from("missing field");
        assert_eq!(ActionCallError::invalid_request(owned_invalid), invalid);

        let unavailable = ActionCallError::unavailable("service off");
        assert_eq!(
            unavailable,
            ActionCallError::Unavailable {
                reason: "service off".to_owned(),
            }
        );
        assert_eq!(unavailable.code(), "remote_actions_unavailable");
        assert_eq!(unavailable.said(), "unavailable: service off");
        let owned_unavailable = String::from("service off");
        assert_eq!(ActionCallError::unavailable(owned_unavailable), unavailable);
    }

    /// A removed device's refusal crosses the peer wire as the refusal an older peer always read,
    /// and comes out of it as the typed refusal, which says what happened in the person's words.
    #[test]
    fn a_removed_devices_refusal_crosses_the_wire_unchanged_and_typed() {
        let removed = ActionCallError::DeviceRemoved {
            revoked_ms: Some(1_700_000_000_123),
        };
        let framed = postcard::to_allocvec(&removed).expect("a refusal frames");
        let as_older_peers_read = postcard::to_allocvec(&WireActionCallError::Refused {
            reason: "key_revoked: this device was removed at 1700000000123".to_owned(),
        })
        .expect("a refusal frames");
        assert_eq!(
            framed, as_older_peers_read,
            "the frame is the one peers know"
        );
        let read: ActionCallError = postcard::from_bytes(&framed).expect("the frame reads");
        assert_eq!(read, removed);
        assert_eq!(read.code(), KEY_REVOKED);
        assert_eq!(
            read.to_string(),
            "This device was removed from your devices."
        );
        assert_eq!(
            read.said(),
            "key_revoked: This device was removed from your devices."
        );
        // A refusal that does not say when travels without a time, and reads back as one.
        let unknown = ActionCallError::DeviceRemoved { revoked_ms: None };
        let framed = postcard::to_allocvec(&unknown).expect("a refusal frames");
        let as_peers_read = postcard::to_allocvec(&WireActionCallError::Refused {
            reason: "key_revoked: this device was removed".to_owned(),
        })
        .expect("a refusal frames");
        assert_eq!(framed, as_peers_read, "no time is made up for it");
        let read: ActionCallError = postcard::from_bytes(&framed).expect("the frame reads");
        assert_eq!(read, unknown);
    }

    /// A revoked key that is not a device's own (an agent's, a service's) crosses the wire as the
    /// refusal peers always read for a revoked key, and says so rather than naming a device.
    #[test]
    fn a_revoked_keys_refusal_is_the_one_peers_know_and_names_no_device() {
        let revoked = ActionCallError::KeyRevoked { revoked_ms: 42 };
        let framed = postcard::to_allocvec(&revoked).expect("a refusal frames");
        let as_peers_read = postcard::to_allocvec(&WireActionCallError::Refused {
            reason: "key_revoked: this key was revoked at 42".to_owned(),
        })
        .expect("a refusal frames");
        assert_eq!(framed, as_peers_read);
        let read: ActionCallError = postcard::from_bytes(&framed).expect("the frame reads");
        assert_eq!(read, revoked);
        assert_eq!(read.code(), KEY_REVOKED);
        assert_eq!(read.to_string(), "This key was revoked.");
    }

    /// A provider's own words never read as a typed refusal across the wire, whatever they say:
    /// only the runtime's typed revocation or signature asked for encode as those.
    #[test]
    fn a_providers_words_that_look_like_a_revocation_stay_its_refusal() {
        for reason in [
            "key_revoked: this device was removed at 5",
            "key_revoked: this key was revoked at 5",
            "signature_required: {}",
            "refused: key_revoked: this key was revoked at 5",
            "Not now",
        ] {
            let said = ActionCallError::Refused {
                reason: reason.to_owned(),
            };
            let framed = postcard::to_allocvec(&said).expect("a refusal frames");
            let read: ActionCallError = postcard::from_bytes(&framed).expect("the frame reads");
            assert_eq!(read, said, "{reason:?} stays the provider's refusal");
            assert_eq!(read.code(), said.code());
        }
    }

    /// A request that names a settled address carries it under [`PATH_PROVIDER`], with the
    /// resource and action the address writes, so the dispatch serving it walks the address.
    #[test]
    fn a_path_request_names_the_address_for_the_dispatch_to_walk() {
        let mut arguments = serde_json::Map::new();
        arguments.insert("query".to_owned(), serde_json::json!("x"));
        let request = InvokeRequest::at_path("so.tilo.notes/notes/n1#find", arguments);
        assert_eq!(request.target.provider, PATH_PROVIDER);
        assert_eq!(
            request.target.address,
            ActionAddress::new("so.tilo.notes/notes/n1", "find")
        );
    }

    #[test]
    fn invoke_argument_helpers_inspect_decode_and_convert() {
        #[derive(Debug, PartialEq, Eq, serde::Deserialize)]
        struct Args {
            #[serde(default)]
            n: u32,
        }
        let mut object = serde_json::Map::new();
        object.insert("n".into(), serde_json::json!(2));
        let json_arg = InvokeArgument::from(object.clone());
        assert_eq!(json_arg.as_object(), Some(&object));
        assert_eq!(json_arg.object_or_empty(), &object);
        assert_eq!(json_arg.decode::<Args>().unwrap(), Args { n: 2 });
        assert_eq!(InvokeArgument::None.as_object(), None);
        assert!(InvokeArgument::None.object_or_empty().is_empty());
        assert_eq!(
            InvokeArgument::None.decode::<Args>().unwrap(),
            Args { n: 0 }
        );
        assert!(InvokeArgument::Text("hi".into()).decode::<Args>().is_err());
        assert_eq!(
            InvokeArgument::from(serde_json::json!({"n": 2})),
            InvokeArgument::Json(object)
        );
        assert_eq!(
            InvokeArgument::json(serde_json::Value::Null),
            InvokeArgument::None
        );
        assert_eq!(
            InvokeArgument::json(serde_json::json!(42)),
            InvokeArgument::Text("42".into())
        );
    }
}
