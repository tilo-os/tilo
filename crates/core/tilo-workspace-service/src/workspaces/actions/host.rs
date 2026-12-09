//! The host's own operations as actions: creating, listing and entering the
//! workspaces this server hosts, and letting an app author one of them
//! (provider [`HOST_ACTIONS_PROVIDER`]).
//!
//! No workspace decides them: they are the server's person's alone
//! ([`ServiceOperation`]), and [`Workspaces::authorize`] says so for every entry,
//! but for making a person's own workspace, which a host that keeps them
//! offers anyone ([`CREATE_OWN_WORKSPACE`]).
//! The catalogue asks the same decision, so a device of anyone else is
//! offered nothing, and invoking one is the same `UnknownAction` as invoking
//! one that does not exist. The device is the one whose certificate the
//! server's handshake verified, which entering a workspace admits.
//!
//! Creating a workspace may issue its first invitation, and entering one answers
//! the invitation the device redeems to hold it: a device shares a workspace
//! or follows its host's workspaces without asking any workspace's governance before
//! it holds the workspace.

use serde_json::Value;
use tilo_action_policy::{Answer, roles};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_actions::{ActionDescriptor, ActionKind, ActionParam, ParamType};
use tilo_server_protocol::workspaces::BRANCH_OWN_WORKSPACE;
use tilo_server_protocol::workspaces::{
    ActionInvitation, AdminRefusal, CREATE_OWN_WORKSPACE, CREATE_WORKSPACE, CreatedWorkspace,
    DELETE_WORKSPACE, ENTER_WORKSPACE, EnteredWorkspace, HOST_ACTIONS_PROVIDER, HOST_FRAMES,
    HOST_WORKSPACE, HOST_WORKSPACES_RESOURCE, LIST_WORKSPACES, ROOT_HERE, ROOT_HERE_GENERATION,
    UNHOST_WORKSPACE, WEB_SERVE, WorkspaceHosted, WorkspaceLabels, WorkspaceListing,
    administered_answer, administered_request, check_labels, labelled, root_here_statement,
};
use tilo_user_identity::DeviceCert;
use tilo_workspace_join::Role;

use super::{
    Args, DEFAULT_INVITATION_HOURS, HOUR_NS, Publisher, ROLES, SECOND_NS, Verb, agents, request_id,
};
use crate::service_authority::ServiceOperation;
use crate::workspaces::authority::WorkspaceOp;
use crate::workspaces::blocked::Blocked;
use crate::workspaces::collaboration::{InvitedAt, Issuing};
use crate::workspaces::providers::Answered;
use crate::workspaces::{IssueInvitationRequest, WorkspaceSummary, Workspaces};
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_join::TransportHint;

mod founding;
mod machine;

/// Who founds a person's workspaces, as a host knows it from their own workspace's governance.
enum Founding {
    /// This host: it founded their own workspace.
    Here,
    /// Another device, the one named where the governance names it, or this host is no device
    /// of theirs.
    Elsewhere(Option<[u8; 32]>),
    /// This host, a device of theirs, holds no copy of their own workspace yet.
    NotKnownYet,
}

/// Whether `caller` is `device`'s person's own device asking itself, or a key they made for their
/// own programs: an agent's grant from their consent is neither.
fn persons_own((caller, device): (&Caller, &DeviceCert)) -> bool {
    caller.device_public_key() == Some(&device.device_public_key)
        && !device.capabilities.stand_in
        && if device.capabilities.agent.is_none() {
            caller.acting().is_person()
        } else {
            device.capabilities.own_key_in("all")
        }
}

/// The host's own operations.
pub(super) const ACCOUNT: Publisher = Publisher {
    provider: HOST_ACTIONS_PROVIDER,
    kind: HOST_WORKSPACES_RESOURCE,
};

/// What the host's workspaces resource is called.
const LABEL: &str = "Workspaces";

/// How long the invitation a device entering a workspace, or its person's
/// own, redeems stays redeemable when it does not say.
const OWN_INVITATION_SECONDS: u64 = 600;

/// The part a person takes in a workspace of their own, as a listing names
/// it: they made it and administer it.
const OWNER_ROLE: &str = "owner";

/// The host's operation at `address` as its row describes it: a read of it spends none of its
/// caller's changes where the action service answering it asks.
pub(crate) fn described(address: &tilo_actions::ActionAddress) -> Option<ActionDescriptor> {
    let (verb, _) = ACCOUNT_VERBS
        .iter()
        .find(|(verb, _)| verb.id == address.action)?;
    (address.resource == HOST_WORKSPACES_RESOURCE)
        .then(|| verb.row(ACCOUNT, HOST_WORKSPACES_RESOURCE, LABEL).action)?
}

/// The host's operations in catalogue order, each with the
/// [`ServiceOperation`] it is.
pub(super) const ACCOUNT_VERBS: [(Verb, ServiceOperation); 20] = [
    (
        Verb {
            id: CREATE_WORKSPACE,
            label: "Create workspace",
            check: CREATE_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: create_params,
        },
        ServiceOperation::CreateWorkspace,
    ),
    (
        Verb {
            id: CREATE_OWN_WORKSPACE,
            label: "Create your own workspace",
            check: CREATE_OWN_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: create_own_params,
        },
        ServiceOperation::CreateOwnWorkspace,
    ),
    (
        Verb {
            id: DELETE_WORKSPACE,
            label: "Delete your workspace",
            check: DELETE_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: delete_params,
        },
        ServiceOperation::DeleteOwnWorkspace,
    ),
    (
        Verb {
            id: BRANCH_OWN_WORKSPACE,
            label: "Branch your workspace",
            check: BRANCH_OWN_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: branch::params,
        },
        ServiceOperation::BranchOwnWorkspace,
    ),
    (
        Verb {
            id: LIST_WORKSPACES,
            label: "List workspaces",
            check: LIST_WORKSPACES,
            kind: ActionKind::Read,
            params: Vec::new,
        },
        ServiceOperation::ListWorkspaces,
    ),
    (
        Verb {
            id: BLOCK,
            label: "Block a device or a person on this host",
            check: BLOCK,
            kind: roles::GOVERNANCE_KIND,
            params: block_params,
        },
        ServiceOperation::Block,
    ),
    (
        Verb {
            id: UNBLOCK,
            label: "Stop blocking a device or a person on this host",
            check: UNBLOCK,
            kind: roles::GOVERNANCE_KIND,
            params: block_params,
        },
        ServiceOperation::Unblock,
    ),
    (
        Verb {
            id: ENTER_WORKSPACE,
            label: "Enter workspace",
            check: ENTER_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: enter_params,
        },
        ServiceOperation::EnterWorkspace,
    ),
    (
        Verb {
            id: HOST_WORKSPACE,
            label: "Serve a workspace another host hands over",
            check: HOST_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: host_workspace_params,
        },
        ServiceOperation::HostWorkspace,
    ),
    (
        Verb {
            id: UNHOST_WORKSPACE,
            label: "Stop serving a workspace another host handed over",
            check: UNHOST_WORKSPACE,
            kind: roles::GOVERNANCE_KIND,
            params: workspace_params,
        },
        ServiceOperation::UnhostWorkspace,
    ),
    (
        Verb {
            id: HOST_FRAMES,
            label: "Take in a workspace's frames from a device keeping it",
            check: HOST_FRAMES,
            kind: roles::GOVERNANCE_KIND,
            params: frames_params,
        },
        ServiceOperation::HostFrames,
    ),
    (
        Verb {
            id: PLAN_MACHINE,
            label: "Plan a machine",
            check: PLAN_MACHINE,
            kind: roles::GOVERNANCE_KIND,
            params: plan_machine_params,
        },
        ServiceOperation::PlanMachine,
    ),
    (
        Verb {
            id: LIST_MACHINES,
            label: "List the machines you planned",
            check: LIST_MACHINES,
            kind: ActionKind::Read,
            params: Vec::new,
        },
        ServiceOperation::ListMachines,
    ),
    (
        Verb {
            id: SHOW_MACHINE,
            label: "Show a machine you planned",
            check: SHOW_MACHINE,
            kind: ActionKind::Read,
            params: machine_params,
        },
        ServiceOperation::ShowMachine,
    ),
    (
        Verb {
            id: LIST_SERVERS,
            label: "List your servers",
            check: LIST_SERVERS,
            kind: ActionKind::Read,
            params: Vec::new,
        },
        ServiceOperation::ListServers,
    ),
    (
        Verb {
            id: ADMIT_MACHINE,
            label: "Take a planned machine in",
            check: ADMIT_MACHINE,
            kind: roles::GOVERNANCE_KIND,
            params: admit_machine_params,
        },
        ServiceOperation::AdmitMachine,
    ),
    (
        Verb {
            id: ADMIT_SERVER,
            label: "Take a server into your servers",
            check: ADMIT_SERVER,
            kind: roles::GOVERNANCE_KIND,
            params: admit_server_params,
        },
        ServiceOperation::AdmitServer,
    ),
    (
        Verb {
            id: KEEP_RECOVERY_KEY,
            label: "Keep this machine's disk recovery key",
            check: KEEP_RECOVERY_KEY,
            kind: ActionKind::Undoable,
            params: keep_recovery_key_params,
        },
        ServiceOperation::KeepRecoveryKey,
    ),
    (
        Verb {
            id: RECOVERY_KEYS,
            label: "Read your machines' disk recovery keys",
            check: RECOVERY_KEYS,
            kind: ActionKind::Read,
            params: Vec::new,
        },
        ServiceOperation::ListRecoveryKeys,
    ),
    (
        Verb {
            id: WEB_SERVE,
            label: "Serve this server's web UI",
            check: WEB_SERVE,
            kind: roles::GOVERNANCE_KIND,
            params: web_serve_params,
        },
        ServiceOperation::ServeWeb,
    ),
];

/// Plan a machine: the plan document the person's window or command wrote,
/// under the name the person sees it by, and where the token file it names is
/// written, for the command it answers.
pub(super) const PLAN_MACHINE: &str = "machine.plan";
/// The machines the person planned and has not installed.
pub(super) const LIST_MACHINES: &str = "machine.list";
/// The person's servers, as their workspace's document names them.
pub(super) const LIST_SERVERS: &str = "machine.servers";
/// One of them, by its plan.
pub(super) const SHOW_MACHINE: &str = "machine.show";
/// Take a machine that enrolled with a plan's token into its entry under its
/// device key.
pub(super) const ADMIT_MACHINE: &str = "machine.admit";
/// Take a server in among the person's servers, by the certificate its ticket's login answered
/// with and where its endpoint is dialled.
pub(super) const ADMIT_SERVER: &str = "server.admit";
/// Keep the disk recovery key of the machine that asks.
pub(super) const KEEP_RECOVERY_KEY: &str = tilo_action_services::machines::KEEP_RECOVERY_KEY;
/// The disk recovery keys of the person's machines.
pub(super) const RECOVERY_KEYS: &str = tilo_action_services::machines::RECOVERY_KEYS;
/// Block a device, or every device of a person, on this host.
pub(super) const BLOCK: &str = "host.block";
/// Lift a block the operator set.
pub(super) const UNBLOCK: &str = "host.unblock";

fn block_params() -> Vec<ActionParam> {
    vec![
        ActionParam::optional(
            "device",
            ParamType::Text,
            "The device's public key, 64 lowercase hex characters. Give this or a person's key.",
        ),
        ActionParam::optional(
            "user",
            ParamType::Text,
            "A person's root public key, 64 lowercase hex characters: every device of theirs. Give \
             this or a device's key.",
        ),
    ]
}

fn keep_recovery_key_params() -> Vec<ActionParam> {
    vec![ActionParam::required(
        "key",
        ParamType::Text,
        "The disk recovery key this machine installed with.",
    )]
}

fn admit_server_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "cert",
            ParamType::Text,
            "The certificate the ticket's login answered with, in hex.",
        ),
        ActionParam::required(
            "endpoint",
            ParamType::Text,
            "Where the server is dialled, as its endpoint advertises it (JSON).",
        ),
    ]
}

fn web_serve_params() -> Vec<ActionParam> {
    vec![ActionParam::required(
        "serving",
        ParamType::Boolean,
        "Whether this server serves its own web UI.",
    )]
}

fn plan_machine_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "plan",
            ParamType::Text,
            "The plan document, as the command or the window wrote it (JSON).",
        ),
        ActionParam::required(
            "label",
            ParamType::Text,
            "The name you see the machine by, 1 to 80 bytes.",
        ),
        ActionParam::required(
            "token_file",
            ParamType::Text,
            "Where the token file the medium carries is, which the answer names.",
        ),
        ActionParam::optional(
            "installer_url",
            ParamType::Text,
            "Where the installer is served, for the command the answer prints.",
        ),
    ]
}

fn machine_params() -> Vec<ActionParam> {
    vec![ActionParam::required(
        "plan",
        ParamType::Text,
        "The plan's id, as listing the machines prints it.",
    )]
}

fn admit_machine_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "device",
            ParamType::Text,
            "The machine's device key, 64 lowercase hex characters.",
        ),
        ActionParam::required(
            "nonce",
            ParamType::Text,
            "The token's nonce, 32 lowercase hex characters.",
        ),
        ActionParam::optional(
            "drives",
            ParamType::Text,
            "The drives the machine reported, as JSON; none when it has not reported.",
        ),
        ActionParam::optional(
            "ask",
            ParamType::Text,
            "The choices the machine asks about, choice to reason, as JSON.",
        ),
    ]
}

fn frames_params() -> Vec<ActionParam> {
    let mut params = workspace_params();
    params.extend([
        ActionParam::required(
            "upload",
            ParamType::Text,
            "The round of frames the piece belongs to, as its sender names it.",
        ),
        ActionParam::required(
            "offset",
            ParamType::Integer,
            "Where in the round the piece starts, in bytes.",
        ),
        ActionParam::required("bytes", ParamType::Text, "The piece, in hex."),
        ActionParam::optional(
            "last",
            ParamType::Boolean,
            "Whether the round ends with this piece.",
        ),
    ]);
    params
}

/// The deletion a device of the workspace's owner signed, as a delete asks with it (`deletion`).
fn deletion_of(
    args: &Args,
) -> Result<Option<tilo_server_protocol::ended::WorkspaceDeletion>, ActionCallError> {
    args.text("deletion")?
        .map(|signed| {
            tilo_server_protocol::ended::WorkspaceDeletion::from_hex(signed).ok_or_else(|| {
                ActionCallError::invalid_request(
                    "`deletion` is a signed workspace deletion, as hex",
                )
            })
        })
        .transpose()
}

impl Workspaces {
    /// Delete the workspace `args` names, as `device` asked in `request`, already permitted to:
    /// with the deletion its members' devices act on, carried or signed here.
    async fn delete_invoke(
        &self,
        device: &DeviceCert,
        request: &InvokeRequest,
        args: &Args,
    ) -> Result<Value, ActionCallError> {
        let workspace = args.required_text("workspace")?;
        let deletion = match deletion_of(args)? {
            // Carried only as it verifies: whoever put it in the call, an agent's own arguments or
            // a yes another device answered, the members' devices act on its signature alone.
            Some(deletion) => {
                self.deletion_verifies_here(workspace, &deletion).await?;
                Some(deletion)
            }
            // This device deletes it itself, or its person said yes on it to a delete asked for
            // them ([`Self::deletion_asked_with_yes`]): it signs the deletion when it is a device
            // of theirs.
            None if request.approval().is_some()
                || device.device_public_key == self.device_cert().device_public_key =>
            {
                self.deletion_signed_here(workspace).await?
            }
            None => None,
        };
        self.delete(workspace, device.user_public_key, deletion)
            .await
            .map_err(ActionCallError::refused)?;
        Ok(serde_json::json!({ "deleted": workspace }))
    }

    /// Refused unless `deletion` ends `workspace` as its members' devices judge it: it names the
    /// workspace, a device of the owner's own that was never revoked or taken back signed it,
    /// and the signature is that device's.
    async fn deletion_verifies_here(
        &self,
        workspace: &str,
        deletion: &tilo_server_protocol::ended::WorkspaceDeletion,
    ) -> Result<(), ActionCallError> {
        let id = WorkspaceId::parse(workspace)
            .ok_or_else(|| ActionCallError::refused("this device does not have that workspace"))?;
        let held = self
            .held(id)
            .await
            .ok_or_else(|| ActionCallError::refused("this device does not have that workspace"))?;
        let (owner, revocations, taken_back) = {
            let peer = held.lock().await.peer().clone();
            let governance = peer.governance();
            (
                governance.owner_user_public_key(),
                governance.revocations(),
                governance.revoked_key(&deletion.signer.device_public_key),
            )
        };
        if taken_back {
            return Err(ActionCallError::refused(
                tilo_server_protocol::ended::DeletionError::Revoked.to_string(),
            ));
        }
        deletion
            .verify(id, &owner, &revocations, tilo_clock::unix_now_ns())
            .map_err(|error| ActionCallError::refused(error.to_string()))
    }

    /// The deletion of `workspace` this device signs, as its person deletes it here or says yes
    /// to a delete asked for them: `None` where this device is not one of the workspace's owner's
    /// own, whose deletion its members' devices act on. Its members then keep their copies,
    /// marked as ones the host no longer admits them to.
    async fn deletion_signed_here(
        &self,
        workspace: &str,
    ) -> Result<Option<tilo_server_protocol::ended::WorkspaceDeletion>, ActionCallError> {
        let device = self.device_cert();
        let Some(id) = WorkspaceId::parse(workspace) else {
            return Ok(None);
        };
        let Some(held) = self.held(id).await else {
            return Ok(None);
        };
        let owner = held
            .lock()
            .await
            .peer()
            .governance()
            .owner_user_public_key();
        if owner != device.user_public_key
            || !device.signs_endings()
            || !device.capabilities.can_own_workspaces
        {
            return Ok(None);
        }
        let at = tilo_clock::unix_now_ns();
        let bytes = tilo_server_protocol::ended::WorkspaceDeletion::signing_bytes(id, at, device)
            .map_err(|error| ActionCallError::unavailable(error.to_string()))?;
        let signature = self
            .signer()
            .sign(bytes)
            .await
            .map_err(|error| ActionCallError::unavailable(error.0))?;
        Ok(Some(tilo_server_protocol::ended::WorkspaceDeletion {
            workspace: id,
            deleted_at_ns: at,
            signer: device.clone(),
            signature,
        }))
    }
}

impl Workspaces {
    /// What the device `answering` answers on signs with its person's yes to `request`, where
    /// `request` deletes a workspace with no deletion of its own: the deletion, which this device
    /// signs only when it is the one they answer on ([`Self::deletion_signed_here`]). A host that
    /// is none of the person's devices (a hosting provider's server) never signs one, so the
    /// members end their copies on the deletion the person's own device signed. Asked of that
    /// device until `signed` holds it; then the delete's arguments, carrying it as `deletion`.
    pub(in crate::workspaces) fn deletion_asked_with_yes(
        &self,
        request: &InvokeRequest,
        answering: &Caller,
        signed: &[String],
    ) -> Option<Result<serde_json::Map<String, Value>, ActionCallError>> {
        if request.target.provider != HOST_ACTIONS_PROVIDER
            || request.target.address.action != DELETE_WORKSPACE
        {
            return None;
        }
        let tilo_actions::remote::InvokeArgument::Json(arguments) = &request.argument else {
            return None;
        };
        if arguments.contains_key("deletion")
            || answering.device_public_key() == Some(&self.device_cert().device_public_key)
        {
            return None;
        }
        let workspace = arguments.get("workspace")?.as_str()?;
        let id = WorkspaceId::parse(workspace)?;
        let Some(deletion) = signed.first() else {
            return Some(Err(ActionCallError::SignatureRequired(Box::new(
                tilo_actions::remote::SignFacts {
                    workspace: workspace.to_owned(),
                    governance: Vec::new(),
                    change: tilo_server_protocol::ended::DeletionAsked {
                        delete_workspace: id,
                    }
                    .change(),
                },
            ))));
        };
        if tilo_server_protocol::ended::WorkspaceDeletion::from_hex(deletion)
            .is_none_or(|deletion| deletion.workspace != id)
        {
            return Some(Err(ActionCallError::invalid_request(
                "the yes carries no signed deletion of this workspace",
            )));
        }
        let mut arguments = arguments.clone();
        arguments.insert("deletion".to_owned(), Value::String(deletion.clone()));
        Some(Ok(arguments))
    }
}

/// Deleting a workspace: the workspace, and the deletion its owner's device signed, which the host
/// keeps and hands to the devices of the people it had.
fn delete_params() -> Vec<ActionParam> {
    let mut params = workspace_params();
    params.push(ActionParam::optional(
        "deletion",
        ParamType::Text,
        "The deletion a device of the workspace's owner signed, as hex: its members' devices let \
         their copies go on it. Without one, they keep what they hold.",
    ));
    params
}

fn workspace_params() -> Vec<ActionParam> {
    vec![ActionParam::required(
        "workspace",
        ParamType::Text,
        "The workspace, as listing workspaces names it.",
    )]
}

/// Which of a person's workspaces a listing reads: those labelled with every
/// one of `labels`, and only `workspace` when it names one. Every one for
/// the default.
#[derive(Default)]
pub(in crate::workspaces) struct Listed {
    pub(in crate::workspaces) labels: WorkspaceLabels,
    pub(in crate::workspaces) workspace: Option<String>,
}

impl Listed {
    /// Whether the listing reads `workspace` at all, by its id.
    fn names(&self, workspace: &str) -> bool {
        self.workspace
            .as_deref()
            .is_none_or(|only| only == workspace)
    }
}

fn host_workspace_params() -> Vec<ActionParam> {
    vec![
        workspace_params().remove(0),
        ActionParam::required(
            "workspace_id",
            ParamType::Integer,
            "The workspace's transport shard.",
        ),
        ActionParam::optional(
            "holder_hint",
            ParamType::Text,
            "The handing holder's signed address for the workspace, postcard in hex: with \
             `bootstrap`, the hand-over.",
        ),
        ActionParam::optional(
            "bootstrap",
            ParamType::Text,
            "The workspace as a joining member gets it, this host's device admitted, postcard in \
             hex. Without it, the host answers the address it signs for the workspace and takes \
             nothing in.",
        ),
        ActionParam::optional(
            "asks_grant",
            ParamType::Text,
            "The person's grant of the workspace's record of asked calls to this host, which is \
             none of theirs, postcard in hex: where it keeps what an agent asks for their root.",
        ),
    ]
}

/// `value`, postcard in hex, as the host operations carry signed values.
fn hex_postcard(value: &impl serde::Serialize) -> Result<String, ActionCallError> {
    postcard::to_stdvec(value)
        .map(hex::encode)
        .map_err(|error| ActionCallError::refused(error.to_string()))
}

fn create_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "name",
            ParamType::Text,
            "The workspace's name, 1 to 80 printable characters.",
        ),
        ActionParam::optional(
            "invite_role",
            ParamType::Text,
            "Issue the workspace's first invitation, with this role; `administrator` gives \
             them an editor's part and the administrator grants.",
        )
        .with_choices(ROLES),
        ActionParam::optional(
            "invite_recipient",
            ParamType::Text,
            "Only this person (user root key, 64 hex characters) may redeem the first invitation; anyone holding it when omitted.",
        ),
        ActionParam::optional(
            "invitee_name",
            ParamType::Text,
            "How the first invitation names its recipient to them.",
        ),
        ActionParam::optional(
            "inviter_name",
            ParamType::Text,
            "The name the inviting person gives, recorded in the first invitation.",
        ),
        ActionParam::optional(
            "invite_expires_in_seconds",
            ParamType::Integer,
            "How long the first invitation stays redeemable: 7 days when omitted, at most 30.",
        ),
        ActionParam::optional(
            "workspace",
            ParamType::Text,
            "The workspace it is, when one moves here from the device that made it: its identity (a UUID) stays its own. A new workspace when omitted.",
        ),
    ]
}

fn create_own_params() -> Vec<ActionParam> {
    vec![
        ActionParam::optional(
            "name",
            ParamType::Text,
            "The new workspace's name, 1 to 80 printable characters. Naming one makes another; omitting it answers the first you made.",
        ),
        ActionParam::optional(
            "language",
            ParamType::Text,
            "The language a workspace you do not name is named in, as a tag such as `de-DE`; English when omitted.",
        ),
        ActionParam::optional(
            "workspace",
            ParamType::Text,
            "One of your workspaces, or one you were invited into, to enter (a UUID); with a `name`, the id a new workspace is made under, so a retried create answers the one it made. An id that names none of these is refused.",
        ),
        ActionParam::optional(
            "labels",
            ParamType::Object,
            "What you label it with, for your programs to find it by: names (a-z, 0-9, `_`, `-`, `.`) to values, at most 16, which only you read. Given for one of yours, in place of its labels.",
        ),
        ActionParam::optional(
            ROOT_HERE,
            ParamType::Text,
            "Your root's signature that this site keeps your own workspace, which a page keeping your root gives as it makes your identity.",
        ),
        ActionParam::optional(
            ROOT_HERE_GENERATION,
            ParamType::Integer,
            "When your root gave that signature, in milliseconds: a word you took back never stands again.",
        ),
    ]
}

fn enter_params() -> Vec<ActionParam> {
    vec![
        ActionParam::required(
            "workspace",
            ParamType::Text,
            "The workspace, as listing workspaces names it.",
        ),
        ActionParam::optional(
            "expires_in_seconds",
            ParamType::Integer,
            "How long the invitation this device redeems to hold the workspace stays redeemable: 600 seconds when omitted.",
        ),
    ]
}

/// `summary`, as the host's actions answer a workspace.
fn listing(summary: &WorkspaceSummary) -> WorkspaceListing {
    WorkspaceListing {
        workspace: summary.workspace.clone(),
        workspace_id: summary.workspace_id,
        name: summary.name.clone(),
        generation: summary.generation,
        role: None,
        labels: tilo_server_protocol::workspaces::WorkspaceLabels::new(),
        unattended: false,
        made_at_ms: None,
    }
}

fn answer(value: &impl serde::Serialize) -> Result<Value, ActionCallError> {
    serde_json::to_value(value).map_err(|error| ActionCallError::refused(error.to_string()))
}

/// When an invitation issued at `now` for `seconds` stops being redeemable.
const fn expiry(now: u64, seconds: u64) -> u64 {
    now.saturating_add(seconds.saturating_mul(SECOND_NS))
}

/// The terms of a workspace's first invitation, when its creation asks for
/// one, and whether it makes its holder an administrator.
fn first_invitation(
    args: &Args,
    request_id: [u8; 32],
    now: u64,
) -> Result<Option<(IssueInvitationRequest, bool)>, ActionCallError> {
    if args.text("invite_role")?.is_none() {
        return Ok(None);
    }
    let expires_at_ns = match args.integer("invite_expires_in_seconds")? {
        Some(seconds) => expiry(now, seconds),
        None => now.saturating_add(DEFAULT_INVITATION_HOURS.saturating_mul(HOUR_NS)),
    };
    let (role, makes_administrator) = args.invitation_role_at("invite_role")?;
    Ok(Some((
        IssueInvitationRequest {
            request_id,
            role,
            recipient_user_public_key: args.key("invite_recipient")?,
            invitee_name: args.text("invitee_name")?.map(str::to_owned),
            expires_at_ns,
            inviter_name: args.text("inviter_name")?.map(str::to_owned),
        },
        makes_administrator,
    )))
}

impl Workspaces {
    /// The host's operations `caller`, on `device`, may run, asked in the
    /// workspace `workspace_id` carries: what its person may, and of that
    /// what the grants there do not refuse their agent.
    pub(super) async fn account_rows(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        device: &DeviceCert,
    ) -> Vec<CatalogueRow> {
        let now = tilo_clock::unix_now_ns();
        let person = device.user_public_key == self.inner.host.cert.user_public_key;
        let grants = if agents::is_the_person(caller, device, workspace_id) {
            None
        } else {
            Some(self.agent_grants(workspace_id, caller).await)
        };
        let mut rows = Vec::new();
        for (verb, operation) in &ACCOUNT_VERBS {
            let offered = (person || !operation.decided_by_its_workspace())
                && self.permits(device, None, WorkspaceOp::Host(*operation), now)
                && grants.as_ref().is_none_or(|grants| {
                    grants.answer(&verb.operation(ACCOUNT), now) != Answer::Deny
                });
            if offered {
                rows.push(verb.row(ACCOUNT, HOST_WORKSPACES_RESOURCE, LABEL));
            }
        }
        rows
    }

    /// Hand `device` an invitation of its own to the workspace `args` names, to
    /// redeem there: its device signs its own admission with it.
    async fn enter_invoke(
        &self,
        device: &DeviceCert,
        args: &Args,
        request_id: [u8; 32],
        now: u64,
    ) -> Result<Value, ActionCallError> {
        let workspace = args.required_text("workspace")?;
        let seconds = args
            .integer("expires_in_seconds")?
            .unwrap_or(OWN_INVITATION_SECONDS);
        // The invitation is the entering device's own: its person's role, an Editor's at most,
        // and no grant to invite.
        let address = self.invitation_addr_for(device).await;
        let issued = self
            .own_invitation(
                workspace,
                device,
                (request_id, expiry(now, seconds)),
                &address,
            )
            .await
            .map_err(|error| ActionCallError::refused(error.to_string()))?;
        answer(&EnteredWorkspace {
            invitation: ActionInvitation::of(&issued),
        })
    }

    /// Serve this device's own web UI as `serving` asks, and keep the choice in `device`'s
    /// entry among its person's servers, which every device of theirs reads and which its
    /// next start follows. A device with no entry there serves or stops all the same: the
    /// choice is only kept where the document names it.
    async fn serve_web_invoke(
        &self,
        device: &DeviceCert,
        serving: bool,
    ) -> Result<Value, ActionCallError> {
        self.serve_web(serving).map_err(ActionCallError::refused)?;
        // Stopping aborts the listener's tasks; letting them run drops what answers on the
        // address before this answers, so a page that asks now is not served.
        tokio::task::yield_now().await;
        let device_key = device.device_public_key;
        let kept = crate::workspaces::servers::read(self)
            .await
            .is_ok_and(|servers| {
                servers
                    .servers
                    .get(&crate::workspaces::servers::device_id(&device_key))
                    .is_some()
            });
        if kept {
            let served = if serving {
                String::new()
            } else {
                crate::workspaces::servers::WEB_SERVED[1].to_owned()
            };
            crate::workspaces::servers::apply(
                self,
                crate::workspaces::servers::Servers::SET_WEB
                    .with((crate::workspaces::servers::device_id(&device_key), served)),
            )
            .await
            .map_err(ActionCallError::refused)?;
        }
        Ok(serde_json::json!({ "serving": serving }))
    }

    /// Run the host operation `request` names for `caller` on `device`, the
    /// certificate the server's handshake verified for it, asked in the
    /// workspace `workspace_id` carries: an agent's call as its grants there
    /// answer ([`agents`]).
    pub(super) async fn account_invoke(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        device: &DeviceCert,
        request: &InvokeRequest,
    ) -> Result<Answered, ActionCallError> {
        let (verb, operation) = self.account_operation(device, request)?;
        let now = tilo_clock::unix_now_ns();
        let args = Args::of(&request.argument)?;
        let request_id = request_id(&device.user_public_key, request.invocation);
        // A new workspace a device of theirs asks of this server, which does not found theirs, is
        // their founding device's to found: it places it here and lists it with their others.
        if matches!(
            operation,
            ServiceOperation::CreateWorkspace | ServiceOperation::CreateOwnWorkspace
        ) && let Some(handed) = self
            .found_at_their_root((caller, device), request, (&args, now))
            .await?
        {
            return Ok(handed);
        }
        // What needs no answer from an agent's person is checked first; they
        // are asked last, so their yes is never refused after.
        self.check_account(device, operation, &args, request_id, now)
            .await?;
        self.admit_account(workspace_id, caller, device, verb, request)
            .await?;
        let answered = match operation {
            ServiceOperation::CreateWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                self.create_invoke((caller, device), &args, request_id, now)
                    .await
            }
            ServiceOperation::CreateOwnWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                if args.text(ROOT_HERE)?.is_some() {
                    self.keep_persons_own((caller, device), &args).await
                } else {
                    self.create_own_invoke((caller, device), &args, now).await
                }
            }
            ServiceOperation::ListWorkspaces => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                answer(&self.listed(device, &Listed::default()).await)
            }
            ServiceOperation::DeleteOwnWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                self.delete_invoke(device, request, &args).await
            }
            ServiceOperation::BranchOwnWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                Box::pin(self.branch_own_invoke(device, &args, now)).await
            }
            ServiceOperation::EnterWorkspace => {
                self.enter_invoke(device, &args, request_id, now).await
            }
            ServiceOperation::Block | ServiceOperation::Unblock => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                self.blocking_invoke(operation, &args).await
            }
            operation if operation.decided_by_its_workspace() => {
                Box::pin(self.serving_invoke(device, operation, &args, now)).await
            }
            operation if operation.of_machines() => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                Box::pin(machine::invoke(self, device, operation, &args)).await
            }
            ServiceOperation::AdmitServer => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                Box::pin(machine::admit_server(self, &args)).await
            }
            ServiceOperation::ServeWeb => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                let serving = args
                    .boolean("serving")?
                    .ok_or_else(|| ActionCallError::invalid_request("`serving` is required"))?;
                self.serve_web_invoke(device, serving).await
            }
            _ => Err(ActionCallError::UnknownAction),
        };
        answered.map(Answered::Value)
    }

    /// Enter through the host action for redemption on this same endpoint.
    pub(crate) async fn enter_here(
        &self,
        device: &DeviceCert,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        if &device.device_public_key != self.endpoint_addr().id.as_bytes()
            || request.target.provider != HOST_ACTIONS_PROVIDER
            || request.target.address.action != ENTER_WORKSPACE
        {
            return Err(ActionCallError::UnknownAction);
        }
        let caller = crate::service::local_caller(device);
        match Box::pin(self.account_invoke(None, &caller, device, request)).await? {
            Answered::Value(value) => Ok(value),
            Answered::Live(_) => Err(ActionCallError::invalid_request(
                "an entry is answered at once",
            )),
        }
    }

    /// Answer the page's administration request the host action carries
    /// ([`tilo_server_protocol::workspaces::ADMINISTER_WORKSPACES`]) as
    /// `device`, the caller's own device: each request inside it is decided as
    /// the workspace it names (or the host, where it names none) decides it,
    /// exactly as the same request on a page's own session is.
    ///
    /// # Errors
    /// The arguments name no request, the reply does not encode, or a request
    /// an agent's grant leaves to its person answers
    /// [`ActionCallError::ConfirmationRequired`], which the dispatch keeps as
    /// the record they are shown.
    pub(super) async fn administer_invoke(
        &self,
        caller: &Caller,
        device: &DeviceCert,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let args = Args::of(&request.argument)?;
        let asked = administered_request(&args.0)
            .map_err(|error| ActionCallError::InvalidRequest { reason: error })?;
        let reply = Self::signed_change(Ok(self
            .answer_administration(
                device,
                caller,
                asked,
                request.approval().is_some(),
                args.signed()?,
            )
            .await?))?;
        administered_answer(&reply).map_err(|reason| ActionCallError::Refused { reason })
    }

    /// The operation `request` names, which `device` may carry out. An
    /// operation the host does not publish is unknown; one it publishes, which
    /// `device` may not carry out, is refused with the reason why: the
    /// operations are the same on every host, so saying so tells nobody more.
    fn account_operation(
        &self,
        device: &DeviceCert,
        request: &InvokeRequest,
    ) -> Result<(&'static Verb, ServiceOperation), ActionCallError> {
        let address = &request.target.address;
        let (verb, operation) = ACCOUNT_VERBS
            .iter()
            .find(|(verb, _)| verb.id == address.action)
            .filter(|_| address.resource == HOST_WORKSPACES_RESOURCE)
            .ok_or(ActionCallError::UnknownAction)?;
        self.authorize(
            device,
            None,
            WorkspaceOp::Host(*operation),
            tilo_clock::unix_now_ns(),
        )
        .map_err(|error| ActionCallError::refused(error.to_string()))?;
        Ok((verb, *operation))
    }

    /// What the operation `operation` with `args` by `device` is held to
    /// beyond who may ask for it: a workspace one deletes is theirs, the site let
    /// in whoever makes a workspace of their own or keeps a list here, and an
    /// agent's own grant invites nobody but its person into a workspace it
    /// makes.
    async fn check_account(
        &self,
        device: &DeviceCert,
        operation: ServiceOperation,
        args: &Args,
        request_id: [u8; 32],
        now: u64,
    ) -> Result<(), ActionCallError> {
        let person = device.user_public_key;
        let entering = match operation {
            ServiceOperation::CreateWorkspace => {
                // An agent's grant decides nothing, so it invites nobody: the
                // first invitation of a workspace it makes is for its own
                // person (their runtime joins with it).
                if device.capabilities.agent.is_some()
                    && first_invitation(args, request_id, now)?
                        .is_some_and(|(terms, _)| terms.recipient_user_public_key != Some(person))
                {
                    return Err(ActionCallError::refused(
                        "an agent's grant invites only its own person to a workspace it makes",
                    ));
                }
                false
            }
            ServiceOperation::DeleteOwnWorkspace => {
                // A workspace is deleted by the person its governance names as its owner, and by
                // nobody else: the host's own person owns nothing it hosts for another person.
                // What this device is shown is answered from memory first, so a stranger's call
                // wakes nothing; only then is its governance asked, which wakes one that sleeps
                // here.
                let workspace = args.required_text("workspace")?;
                let theirs = if self.lists_to(device, workspace) {
                    self.owner_of(workspace, true)
                        .await
                        .map_err(ActionCallError::refused)?
                        .is_some_and(|owner| owner == person)
                } else {
                    false
                };
                if !theirs {
                    return Err(ActionCallError::refused(
                        AdminRefusal::NotYourOwn.to_reason(),
                    ));
                }
                false
            }
            // A new workspace of a person's own is made for a person the site
            // let in: what is theirs already they enter as they are. What a grant for one
            // workspace asks beyond it waits for a device that keeps its person's root, unless a
            // yes there could not carry it out ([`Self::refused_at_root`]).
            ServiceOperation::CreateOwnWorkspace => {
                let makes = device
                    .capabilities
                    .agent
                    .as_ref()
                    .is_none_or(tilo_user_identity::AgentScope::makes_workspaces);
                let moving = args.text("workspace")?;
                let name = args.text("name")?;
                let labels: Option<WorkspaceLabels> = args.object("labels")?;
                if !makes && Self::a_grant_asks_for_more(device, (name, moving), labels.as_ref()) {
                    self.refused_at_root(device, (name, moving), now).await?;
                    false
                } else {
                    makes
                        && self.own().is_some_and(|own| {
                            if name.is_some() {
                                !moving.is_some_and(|moving| own.is_of(&person, moving))
                            } else {
                                moving.is_none() && !own.any_of(&person)
                            }
                        })
                }
            }
            _ => false,
        };
        // Anyone can make a root, so a certificate alone is nobody's way past
        // the site's entry: they hear the entry's own refusal, with its wait
        // list.
        if entering && !self.let_in(&person, now).await {
            return Err(ActionCallError::refused(
                self.not_let_in().await.to_reason(),
            ));
        }
        Ok(())
    }

    /// Let `caller` on `device` have the operation `verb` asks for carried out
    /// ([`Self::account_invoke`]): asking for one's own workspace that is there
    /// already enters it, and makes nothing, as every key of the person's does
    /// to work in it; anything else as [`Self::admit_operation`] lets it.
    async fn admit_account(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        device: &DeviceCert,
        verb: &Verb,
        request: &InvokeRequest,
    ) -> Result<(), ActionCallError> {
        let arguments = super::arguments_of(request);
        let named = arguments
            .get("workspace")
            .and_then(Value::as_str)
            .and_then(WorkspaceId::parse);
        let entering = match named {
            // What a grant for one workspace asks beyond it is asked of its person, wherever the
            // workspace it names is held.
            Some(id)
                if verb.id == CREATE_OWN_WORKSPACE
                    && !crate::workspaces::at_root::kept_for_root(Some(device), request) =>
            {
                self.held(id).await.is_some()
            }
            _ => false,
        };
        if entering {
            return Ok(());
        }
        // A disk's recovery key opens it with nothing else: only the person, on a device of
        // their own, keeps or reads one. No agent is asked on their behalf, and a stand-in is
        // no device of theirs.
        if matches!(verb.id, KEEP_RECOVERY_KEY | RECOVERY_KEYS) {
            return if caller.acting().is_person()
                && !device.capabilities.stand_in
                && caller.device_public_key() == Some(&device.device_public_key)
            {
                Ok(())
            } else {
                Err(ActionCallError::UnknownAction)
            };
        }
        // A block is the operator's own: only their person, on a device of
        // their own keeps or lifts one. No agent is asked on their behalf, and
        // a stand-in is no device of theirs.
        if matches!(verb.id, BLOCK | UNBLOCK) {
            return if caller.acting().is_person()
                && !device.capabilities.stand_in
                && caller.device_public_key() == Some(&device.device_public_key)
            {
                Ok(())
            } else {
                Err(ActionCallError::UnknownAction)
            };
        }
        // A machine's own record, written when the person certified the machine with their root:
        // their device asks it as itself (the session's agent is that device's run), so no agent
        // is asked on their behalf.
        if matches!(verb.id, SHOW_MACHINE | ADMIT_MACHINE | ADMIT_SERVER)
            && !device.capabilities.stand_in
            && caller.user_public_key() == Some(&device.user_public_key)
            && caller.device_public_key() == Some(&device.device_public_key)
        {
            return Ok(());
        }
        self.admit_operation(
            workspace_id,
            caller,
            device,
            &verb.operation(ACCOUNT),
            (&arguments, request.approval().is_some()),
        )
        .await
    }

    /// Block or unblock the key `args` names, as this host's operator: the
    /// operator's own record of it, which every host they run refuses
    /// ([`crate::workspaces::blocked`]). One key is named: a device's, or a
    /// person's root key, whose every device is refused.
    async fn blocking_invoke(
        &self,
        operation: ServiceOperation,
        args: &Args,
    ) -> Result<Value, ActionCallError> {
        let (device, key) = match (args.text("device")?, args.text("user")?) {
            (Some(device), None) => (true, device),
            (None, Some(user)) => (false, user),
            _ => {
                return Err(ActionCallError::invalid_request(
                    "name one key to block or unblock: a device or a person's user key",
                ));
            }
        };
        let key = crate::workspaces::blocked::key_bytes(key).ok_or_else(|| {
            ActionCallError::invalid_request("a key is 32 bytes in lowercase hex")
        })?;
        let key = hex::encode(key);
        let action = match (operation, device) {
            (ServiceOperation::Block, true) => Blocked::BLOCK_DEVICE.with(key.clone()),
            (ServiceOperation::Block, false) => Blocked::BLOCK_USER.with(key.clone()),
            (ServiceOperation::Unblock, true) => Blocked::UNBLOCK_DEVICE.with(key.clone()),
            (ServiceOperation::Unblock, false) => Blocked::UNBLOCK_USER.with(key.clone()),
            _ => return Err(ActionCallError::UnknownAction),
        };
        self.apply_blocked(action)
            .await
            .map_err(ActionCallError::refused)?;
        // What the operator asked of the key is its state now; the record of
        // it, and its history, is the operator's.
        Ok(serde_json::json!({
            "blocked": operation == ServiceOperation::Block,
            "key": key,
        }))
    }

    /// Make the workspace `args` names, as `device`, already permitted to,
    /// with its first invitation when asked.
    async fn create_invoke(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        args: &Args,
        request_id: [u8; 32],
        now: u64,
    ) -> Result<Value, ActionCallError> {
        let name = args.required_text("name")?;
        let workspace = args.text("workspace")?;
        let first = first_invitation(args, request_id, now)?;
        // An agent's grant decides nothing: the server issues the first
        // invitation of a workspace it makes, to its own person
        // ([`Self::check_account`]), as the workspace's host.
        let inviter = if device.capabilities.agent.is_some() {
            &self.inner.host.cert
        } else {
            device
        };
        // The workspace is its maker's: their person owns it from the step
        // that makes it, and this host administers it for them. Recorded as one
        // of their own now, so their listings, their branches of it and this
        // host's member lists know it before the next start claims what this
        // device keeps.
        let (summary, _) = self.found_for((caller, device), name, workspace).await?;
        if let Some(own) = self.own() {
            own.record(&device.user_public_key, &summary.workspace)
                .map_err(ActionCallError::refused)?;
        }
        let invitation = match first {
            Some((terms, makes_administrator)) => Some(ActionInvitation::of(
                &self
                    .issue_as(&summary.workspace, inviter, terms, makes_administrator)
                    .await
                    .map_err(|error| ActionCallError::refused(error.to_string()))?,
            )),
            None => None,
        };
        answer(&CreatedWorkspace {
            workspace: listing(&summary),
            invitation,
        })
    }

    /// The workspaces `device` lists on this host, optionally restricted to `workspace`.
    pub async fn listed_workspaces(
        &self,
        device: &DeviceCert,
        workspace: Option<&str>,
    ) -> Vec<WorkspaceListing> {
        let only = Listed {
            workspace: workspace.map(str::to_owned),
            ..Listed::default()
        };
        self.listed(device, &only).await
    }

    /// The workspaces `device` lists on this host, each with the part their
    /// person takes in it: the host's person every one, anyone else the ones
    /// of their own and the ones they were invited into, found by their person
    /// so a host with many workspaces answers a person with a few of them in
    /// the time those few take. With `only`, only the workspaces it names,
    /// the others never read.
    async fn listed(&self, device: &DeviceCert, only: &Listed) -> Vec<WorkspaceListing> {
        let labels = &only.labels;
        let person = device.user_public_key;
        // The person's own workspace holds what is theirs alone, and is never one of the
        // workspaces their shell shows them: it is left out of the list as the shell leaves it
        // out of what it takes in.
        let their_own = tilo_server_protocol::servers::person_workspace_id(&person);
        if person != self.inner.host.cert.user_public_key {
            let own = self.own().map(|own| own.of(&person)).unwrap_or_default();
            let now = tilo_clock::unix_now_ns();
            // A workspace they were invited into carries none of their labels. Every one the
            // list may name is read in one pass over the registry, however many they keep: the
            // list is built as often as it changes, and a lock per workspace would cost more
            // the more workspaces they have.
            let mut invited = if labels.is_empty() {
                self.inner.memberships.of(&person)
            } else {
                Vec::new()
            };
            invited.retain(|workspace| !own.contains(workspace));
            let wanted: std::collections::HashSet<String> = own
                .iter()
                .chain(&invited)
                .filter(|workspace| {
                    **workspace != their_own
                        && only.names(workspace)
                        && self.lists_to(device, workspace)
                })
                .cloned()
                .collect();
            let mut kept = self.listings_of(&wanted).await;
            let mut listed: Vec<WorkspaceListing> = Vec::new();
            for workspace in &own {
                if !wanted.contains(workspace) {
                    continue;
                }
                let ownership = self.ownership(workspace).await.unwrap_or_default();
                if !labelled(&ownership.labels, labels) {
                    continue;
                }
                if let Some(mut one) = kept.remove(workspace) {
                    one.role = Some(OWNER_ROLE.to_owned());
                    one.labels = ownership.labels;
                    one.unattended = ownership.unattended;
                    listed.push(one);
                }
            }
            for workspace in invited {
                if !wanted.contains(&workspace) {
                    continue;
                }
                let Some(role) = self.role_of(&workspace, person, now).await else {
                    continue;
                };
                if let Some(mut one) = kept.remove(&workspace) {
                    one.role = Some(role.key().to_owned());
                    listed.push(one);
                }
            }
            listed.sort_by(|a, b| {
                a.name
                    .cmp(&b.name)
                    .then_with(|| a.workspace.cmp(&b.workspace))
            });
            return listed;
        }
        // The person who owns this server lists what it hosts: each workspace's own
        // listing answers when it was made, which no summary carries.
        let mut listed: Vec<WorkspaceListing> = Vec::new();
        for summary in self.list().await {
            if summary.workspace == their_own
                || !only.names(&summary.workspace)
                || !self.lists_to(device, &summary.workspace)
            {
                continue;
            }
            let ownership = self.ownership(&summary.workspace).await.unwrap_or_default();
            let mut one = WorkspaceListing {
                role: Some(OWNER_ROLE.to_owned()),
                labels: ownership.labels,
                unattended: ownership.unattended,
                ..listing(&summary)
            };
            one.made_at_ms = self
                .listing_of(&summary.workspace)
                .await
                .ok()
                .and_then(|listing| listing.made_at_ms);
            if labelled(&one.labels, labels) {
                listed.push(one);
            }
        }
        listed
    }

    /// The workspace of `device`'s person's own it asks for, already permitted
    /// to, with an invitation into it: the one own workspace at the id their key
    /// names when the computer that founds it holds it, else the first they made
    /// when the ask names none (made now if they have none), one of theirs or
    /// one they were invited into by its id, or another made for a `name`. Every
    /// other id is refused: the host never answers a workspace the ask did not
    /// name.
    async fn create_own_invoke(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        args: &Args,
        now: u64,
    ) -> Result<Value, ActionCallError> {
        let person = device.user_public_key;
        let name = args.text("name")?;
        let language = args.text("language")?;
        let moving = args.text("workspace")?;
        let labels: Option<WorkspaceLabels> = args.object("labels")?;
        if let Some(labels) = &labels {
            check_labels(labels).map_err(ActionCallError::invalid_request)?;
        }
        let Some(own) = self.own() else {
            return self.enter_host_persons(device, name, moving).await;
        };
        // A grant for one workspace enters that one, already made: it makes no other, and labels
        // none, labels being its person's for their programs: what it asks beyond that waits for
        // a device that keeps its person's root ([`crate::workspaces::at_root`]).
        let makes = device
            .capabilities
            .agent
            .as_ref()
            .is_none_or(tilo_user_identity::AgentScope::makes_workspaces);
        if !makes && Self::a_grant_asks_for_more(device, (name, moving), labels.as_ref()) {
            return Err(ActionCallError::refused(
                AdminRefusal::NotYourOwn.to_reason(),
            ));
        }
        // A plain ask for "my workspace" on the computer that founds it answers their one own
        // workspace, at the id their key names, when this computer holds it. Only the device that
        // made their identity founds it; one that holds their identity but not their workspace
        // says how to add this computer instead. It makes no second one beside it.
        if name.is_none()
            && moving.is_none()
            && labels.is_none()
            && !matches!(self.founder_of(&person).await, Founding::Elsewhere(_))
        {
            let workspace = tilo_server_protocol::servers::person_workspace_id(&person);
            let summary = self.summary(&workspace).await.map_err(|_| {
                ActionCallError::refused(crate::workspaces::person_workspace::not_held())
            })?;
            return self.own_person_enters(summary, device).await;
        }
        // A backend that keeps a workspace per customer labels each with its own id for that
        // customer: asking again with the same labels when a call is retried answers the
        // workspace labelled so, not another one beside it.
        if let Some(existing) = self
            .own_labelled_for(person, (name, moving), labels.as_ref(), own)
            .await
        {
            let summary = self
                .summary(&existing)
                .await
                .map_err(|error| ActionCallError::refused(error.to_string()))?;
            return self.own_person_enters(summary, device).await;
        }
        // What could be made twice at once waits for the first: a workspace
        // the ask names (a retried create answers the one the first made),
        // and a person's own workspace asked for by no name (two of their
        // devices asking at once get one). A named new workspace has a fresh
        // identity of its own, so a backend's hundreds are made side by side.
        let making = Self::own_making(own, (moving, name), person).await;
        let theirs = moving.filter(|moving| own.is_of(&person, moving));
        // A key the workspace keeps as revoked is told so, and invited no more.
        self.refuse_revoked_agent_key(device, moving).await?;
        let mut placed = None;
        let summary = if let Some(moving) = theirs {
            // One of theirs: a device of theirs entering it, or a grant's
            // parent asking for the invitation into it.
            self.summary(moving)
                .await
                .map_err(|error| ActionCallError::refused(error.to_string()))?
        } else if let Some(joined) = moving.filter(|_| name.is_none())
            && self.role_of(joined, person, now).await.is_some()
        {
            // Another's, which the person was invited into or was handed: another device of
            // theirs (their key) enters it as them, at the place the member list gives them.
            drop(making);
            let summary = self
                .summary(joined)
                .await
                .map_err(|error| ActionCallError::refused(error.to_string()))?;
            return self.own_person_enters(summary, device).await;
        } else if name.is_none() && moving.is_some() {
            // A workspace that is not theirs: another's, or one this host has
            // never made. The host makes a person's own workspace under an id
            // of its own choosing, so an id it does not know is never theirs,
            // and it is never read as some other workspace they have.
            return Err(ActionCallError::refused(
                AdminRefusal::NotYourOwn.to_reason(),
            ));
        } else {
            // A plain ask for "my workspace" answers the person's own where this host keeps one:
            // the id their key names, else the first they made. Neither found, it is made below.
            let own_id = tilo_action_policy::roles::person_workspace_id(&person);
            let plain = name.is_none() && labels.is_none();
            let mut answered = if plain {
                self.summary(&own_id).await.ok()
            } else {
                None
            };
            if plain
                && answered.is_none()
                && let Some(first) = own.of(&person).first()
            {
                answered = Some(
                    self.summary(first)
                        .await
                        .map_err(|error| ActionCallError::refused(error.to_string()))?,
                );
            }
            if let Some(theirs) = answered {
                theirs
            } else {
                let (made, at) = self
                    .make_persons_workspace((caller, device), (name, moving, language), own)
                    .await?;
                placed = at;
                made
            }
        };
        if let Some(labels) = labels {
            self.label(&summary.workspace, &labels).await?;
        }
        drop(making);
        self.own_person_enters_at(summary, device, placed).await
    }

    /// The wait that makes a workspace two asks at once would make one by the name the ask gives,
    /// or by its person where it names none; a named new workspace is fresh, so it waits for none.
    async fn own_making(
        own: &crate::workspaces::own::OwnWorkspaces,
        (moving, name): (Option<&str>, Option<&str>),
        person: [u8; 32],
    ) -> Option<tokio::sync::OwnedMutexGuard<()>> {
        match (moving, name) {
            (Some(workspace), _) => Some(own.making(workspace.to_owned()).await),
            (None, None) => Some(own.making(hex::encode(person)).await),
            (None, Some(_)) => None,
        }
    }

    /// A key the workspace keeps as revoked is told so, and invited no more.
    async fn refuse_revoked_agent_key(
        &self,
        device: &DeviceCert,
        moving: Option<&str>,
    ) -> Result<(), ActionCallError> {
        if device.capabilities.agent.is_some()
            && let Some(moving) = moving
        {
            self.refuse_revoked_key(moving, device).await?;
        }
        Ok(())
    }

    /// `device`'s person's new workspace, made under `name` or the one its language names, and
    /// recorded as theirs ([`Self::found_for`]), with the address the device that carried the
    /// call signed for it, where it was placed.
    async fn make_persons_workspace(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        (name, moving, language): (Option<&str>, Option<&str>, Option<&str>),
        own: &crate::workspaces::own::OwnWorkspaces,
    ) -> Result<(WorkspaceSummary, Option<TransportHint>), ActionCallError> {
        let name = name.map_or_else(|| crate::i18n::workspace_name(language), str::to_owned);
        let (summary, placed) = self.found_for((caller, device), &name, moving).await?;
        own.record(&device.user_public_key, &summary.workspace)
            .map_err(ActionCallError::refused)?;
        Ok((summary, placed))
    }

    /// Keep `device`'s person's own workspace here, at the id their key names, as the page that
    /// keeps their root asks while it makes their identity: the ask's [`ROOT_HERE`] is their
    /// root's word that this host's device keeps it for them ([`root_here_statement`]), which the
    /// workspace keeps as theirs to take back. No device of theirs can hold it while their
    /// tabs are closed, so this host founds it, called in the language they read, and keeps it as
    /// every workspace it makes for them; their list, their devices record, their agents and their keys
    /// read it here. A person whose root a computer keeps has their own workspace there and signs
    /// nothing here, so no second one is founded for them. Answers it, with this device let in.
    async fn keep_persons_own(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        args: &Args,
    ) -> Result<Value, ActionCallError> {
        let person = device.user_public_key;
        let unsigned = |error: &dyn std::fmt::Display| {
            ActionCallError::refused(format!("{ROOT_HERE}: {error}"))
        };
        let proof = hex::decode(args.text(ROOT_HERE)?.unwrap_or_default())
            .map_err(|error| unsigned(&error))?;
        let generation = args.integer(ROOT_HERE_GENERATION)?.unwrap_or_default();
        let signature =
            ed25519_dalek::Signature::from_slice(&proof).map_err(|error| unsigned(&error))?;
        ed25519_dalek::VerifyingKey::from_bytes(&person)
            .and_then(|root| {
                let site = self.device_cert().device_public_key;
                root.verify_strict(&root_here_statement(&person, &site, generation), &signature)
            })
            .map_err(|error| unsigned(&error))?;
        let own = self
            .own()
            .filter(|_| person != self.device_cert().user_public_key)
            .ok_or_else(|| ActionCallError::refused(AdminRefusal::NotYourOwn.to_reason()))?;
        let own_id = tilo_server_protocol::servers::person_workspace_id(&person);
        // Two asks at once found it once.
        let making = own.making(format!("own {own_id}")).await;
        let word = (generation, hex::encode(signature.to_bytes()));
        let language = args.text("language")?;
        let kept = self.keeps_own_again(&own_id, word.clone(), language);
        let (summary, placed) = if kept.await.map_err(ActionCallError::refused)? {
            // Kept here already, or let go of when they took their word back, a later word has it
            // keep it again: read once it does, as this site reads nothing of it without one.
            let kept = self.summary(&own_id).await;
            (
                kept.map_err(|error| ActionCallError::refused(error.to_string()))?,
                None,
            )
        } else {
            // Not recorded among the workspaces they keep here: it holds what is theirs alone,
            // is never deleted as one of them, and no listing of theirs names it.
            let name = crate::i18n::workspace_name(args.text("language")?);
            // Their root's word goes in with the founding, as it hands them the workspace: this
            // host keeps it for them from the first change on which it is theirs.
            let words = self.kept::<crate::workspaces::ownership::RootWords>();
            let held = || tilo_lock::MutexRecover::lock_recover(&words.0);
            held().insert(own_id.clone(), word);
            let founded = self.found_for((caller, device), &name, Some(&own_id)).await;
            held().remove(&own_id);
            founded?
        };
        drop(making);
        self.own_person_enters_at(summary, device, placed).await
    }

    /// Found the workspace `device` asks for, called `name` (under `workspace` when given), for
    /// its person. The device that founded their own workspace (or one of theirs where they have
    /// none yet) founds it as theirs for them and their agents: it places the workspace at their
    /// server and lists it ([`Workspaces::found`]). Any other host founds one for this device's
    /// own code, asked in process, for a device of the person's asking itself and for a key they
    /// made for their own programs; an agent their consent let in is refused: their person's
    /// device founds theirs.
    async fn found_for(
        &self,
        (caller, device): (&Caller, &DeviceCert),
        name: &str,
        workspace: Option<&str>,
    ) -> Result<(WorkspaceSummary, Option<TransportHint>), ActionCallError> {
        let person = device.user_public_key;
        let theirs = person == self.device_cert().user_public_key;
        // Founding the person's own workspace is what names the device that founds theirs:
        // nothing names one before it.
        let first =
            workspace == Some(tilo_server_protocol::servers::person_workspace_id(&person).as_str());
        // A device of the person's own founds any other workspace of theirs only where their own
        // workspace names it the founder, which it waits for where it holds none yet: any other
        // device of theirs has the founding one make it ([`Self::found_at_their_root`]), however
        // the make reached it, and founds nothing here.
        let founding = if theirs && !first {
            self.founding_here_once_known(&person).await
        } else {
            self.founding_here(&person).await
        };
        match founding {
            Ok(()) => self
                .found(name, workspace)
                .await
                .map(|summary| (summary, None)),
            // Pages and hosted agents can't found on their own device yet; this path goes once
            // they can: a host that is no device of the person's founds theirs for them.
            // The host that makes the workspace lists it in the person's list, where it keeps
            // their own workspace for them ([`Workspaces::list_for`]).
            Err(_)
                if (first || !theirs)
                    && (caller.is_in_process() || persons_own((caller, device))) =>
            {
                // The make lists the workspace in the person's list itself, where this host
                // keeps their own workspace: listing it again here would open and lock the
                // workspace just made for the row the make already wrote.
                self.create_for(name, workspace, person)
                    .await
                    .map(|summary| (summary, None))
            }
            Err(refused) => return Err(refused),
        }
        .map_err(ActionCallError::refused)
    }

    /// Who founds `person`'s workspaces, as the governance of their own workspace held here
    /// names its founder. Not known yet while this host, a device of theirs, holds no copy of
    /// it: a server they just added is handed it after it already answers them.
    async fn founder_of(&self, person: &[u8; 32]) -> Founding {
        let here = self.device_cert();
        let founder = self
            .state(&tilo_server_protocol::servers::person_workspace_id(person))
            .await
            .and_then(|theirs| theirs.governance().founder());
        match founder {
            Some(founder)
                if *person == here.user_public_key && founder == here.device_public_key =>
            {
                Founding::Here
            }
            None if *person == here.user_public_key => Founding::NotKnownYet,
            founder => Founding::Elsewhere(founder),
        }
    }

    /// [`Self::founder_of`] once it is known: as soon as the person's own workspace reaches this
    /// host and names its founder, or still not known after `within`.
    async fn founder_known(&self, person: &[u8; 32], within: std::time::Duration) -> Founding {
        use tokio::sync::broadcast::error::RecvError;
        // Subscribed before the first look, so the copy arriving in between is not missed.
        let mut governance = self.governance_changes();
        let mut holds = self.holds_changed();
        let known = async {
            loop {
                let founding = self.founder_of(person).await;
                if !matches!(founding, Founding::NotKnownYet) {
                    return founding;
                }
                tokio::select! {
                    heard = governance.recv() => if matches!(heard, Err(RecvError::Closed)) {
                        std::future::pending::<()>().await;
                    },
                    moved = holds.changed() => if moved.is_err() {
                        std::future::pending::<()>().await;
                    },
                }
            }
        };
        tokio::time::timeout(within, known)
            .await
            .unwrap_or(Founding::NotKnownYet)
    }

    /// Whether this host founds `person`'s workspaces, being theirs and the device their own
    /// workspace names as its founder; else the refusal naming that device, where known.
    async fn founding_here(&self, person: &[u8; 32]) -> Result<(), ActionCallError> {
        let devices = match self.founder_of(person).await {
            Founding::Here => return Ok(()),
            Founding::Elsewhere(founder) => founder.iter().map(hex::encode).collect(),
            Founding::NotKnownYet => Vec::new(),
        };
        Err(ActionCallError::refused(
            tilo_action_services::server_account::Refusal::found_on_your_device(devices)
                .to_reason(),
        ))
    }

    /// Why a make `device`'s grant for one workspace asks beyond it, naming `name` and
    /// `moving`, is refused here before its person is asked, as no yes could carry it out (a
    /// host that keeps no workspaces of people's own refused it before, as it refuses every
    /// such ask):
    /// - this host is not the person's founding device, and keeps workspaces only for people
    ///   its entry let in, and has not let them in: its entry's own refusal;
    /// - it enters a workspace by id that is neither theirs nor one they are a member of;
    /// - the workspace it names keeps the key as revoked.
    async fn refused_at_root(
        &self,
        device: &DeviceCert,
        (name, moving): (Option<&str>, Option<&str>),
        now: u64,
    ) -> Result<(), ActionCallError> {
        let person = device.user_public_key;
        if self.founding_here(&person).await.is_err() && !self.let_in(&person, now).await {
            return Err(ActionCallError::refused(
                self.not_let_in().await.to_reason(),
            ));
        }
        if name.is_none()
            && let Some(moving) = moving
            && !self.owns(&person, moving)
            && self.role_of(moving, person, now).await.is_none()
        {
            return Err(ActionCallError::refused(
                AdminRefusal::NotYourOwn.to_reason(),
            ));
        }
        self.refuse_revoked_agent_key(device, moving).await
    }

    /// What a make the device that keeps the person's root carried out answers the agent that
    /// asked: `summary`, and where `entry` names the agent's certificate and where the workspace
    /// was placed, the agent's entry into it there ([`Self::own_person_enters_at`]).
    pub(crate) async fn made_at_root(
        &self,
        summary: WorkspaceSummary,
        entry: Option<(&DeviceCert, Option<TransportHint>)>,
    ) -> Result<Value, ActionCallError> {
        match entry {
            Some((device, placed)) => self.own_person_enters_at(summary, device, placed).await,
            None => answer(&CreatedWorkspace {
                workspace: listing(&summary),
                invitation: None,
            }),
        }
    }

    /// The workspace `person` already has under exactly `labels`, which an ask naming no
    /// workspace and retried with the same labels answers rather than making another. Read where
    /// the caller runs: a create asks this of every one of the person's workspaces.
    async fn own_labelled_for(
        &self,
        person: [u8; 32],
        (name, moving): (Option<&str>, Option<&str>),
        labels: Option<&WorkspaceLabels>,
        own: &crate::workspaces::own::OwnWorkspaces,
    ) -> Option<String> {
        if moving.is_some() || name.is_none() {
            return None;
        }
        let labels = labels.filter(|labels| !labels.is_empty())?;
        for workspace in own.of(&person) {
            let ownership = self.ownership(&workspace).await.unwrap_or_default();
            if ownership.labels == *labels {
                return Some(workspace);
            }
        }
        None
    }

    /// Have the host's own person (`device` is theirs) enter the workspace
    /// `workspace` hosted here, as a host that keeps no workspaces of anyone
    /// else's answers `workspace.create-own`: every workspace it hosts is
    /// theirs, so another device of theirs, or a key of theirs whose scope
    /// reaches it, enters it as them, by a row of its own
    /// ([`Self::own_person_enters`]). It makes none: that is `workspace.create`.
    /// An ask that names no workspace, as a page their computer signed in asks
    /// for "my workspace", is answered with the person's own workspace.
    async fn enter_host_persons(
        &self,
        device: &DeviceCert,
        name: Option<&str>,
        workspace: Option<&str>,
    ) -> Result<Value, ActionCallError> {
        let their_own = tilo_server_protocol::servers::person_workspace_id(&device.user_public_key);
        let workspace = match (name, workspace) {
            (None, Some(workspace)) if self.lists_to(device, workspace) => workspace,
            (None, None) if self.lists_to(device, &their_own) => their_own.as_str(),
            _ => {
                return Err(ActionCallError::refused(
                    AdminRefusal::NotYourOwn.to_reason(),
                ));
            }
        };
        let summary = self
            .summary(workspace)
            .await
            .map_err(|error| ActionCallError::refused(error.to_string()))?;
        self.own_person_enters(summary, device).await
    }

    /// Whether `device`'s grant, which reaches one workspace already made, is asked for more
    /// than that: a name, a label, or a workspace it does not reach.
    pub(crate) fn a_grant_asks_for_more(
        device: &DeviceCert,
        (name, moving): (Option<&str>, Option<&str>),
        labels: Option<&WorkspaceLabels>,
    ) -> bool {
        name.is_some()
            || labels.is_some()
            || !moving.is_some_and(|workspace| {
                device
                    .capabilities
                    .agent
                    .as_ref()
                    .is_some_and(|scope| scope.reaches(workspace))
            })
    }

    /// The role `person` holds in `workspace` now, a member it has not
    /// removed; `None` for anyone else, and for a workspace not hosted
    /// here.
    async fn role_of(&self, workspace: &str, person: [u8; 32], now: u64) -> Option<Role> {
        let hosted = self.workspace(workspace).await.ok()?;
        let hosted = hosted.lock().await;
        hosted
            .peer()
            .governance()
            .member_list(crate::workspaces::system_time(now))
            .ok()?
            .members
            .into_iter()
            .find(|member| member.root() == Some(person) && !member.removed)
            .and_then(|member| member.role)
    }

    /// Whether `workspace`, kept here, holds `device`'s certificate among the devices it lets in
    /// now: a device the workspace admitted once is in it, whichever way it came in.
    async fn holds_device(&self, workspace: &str, device: &DeviceCert) -> bool {
        let Ok(hosted) = self.workspace(workspace).await else {
            return false;
        };
        let hosted = hosted.lock().await;
        hosted
            .peer()
            .permissions(device.device_public_key, tilo_clock::wall())
            .is_ok()
    }

    /// Answer `summary`, a workspace `device`'s person is in, for `device` to enter: a device of
    /// the person's comes in through the workspace's entry by a row it signs itself
    /// ([`Self::member_device`]), at the place the member list gives its person, so no host
    /// invites a person into what is theirs. A key that is no device of theirs (an agent's, a
    /// program's) comes in by an invitation instead, which records it within its certificate's
    /// scope: the host invites it as an Editor. A key the workspace holds already needs no
    /// invitation: it enters by the row it signed, and the answer names none.
    async fn own_person_enters(
        &self,
        summary: WorkspaceSummary,
        device: &DeviceCert,
    ) -> Result<Value, ActionCallError> {
        self.own_person_enters_at(summary, device, None).await
    }

    /// [`Self::own_person_enters`], where a key's invitation names `placed`, the address the
    /// device the workspace was placed at signed for it, where that key enters it.
    async fn own_person_enters_at(
        &self,
        summary: WorkspaceSummary,
        device: &DeviceCert,
        placed: Option<TransportHint>,
    ) -> Result<Value, ActionCallError> {
        let person = device.user_public_key;
        // A device this workspace admitted already is not invited again: it enters by a row it
        // signs itself, and an invitation issued for it a second time is a change to the
        // workspace's governance published to everyone here, on every ask a device that holds no
        // copy yet makes.
        let invitation = if crate::workspace_access::person_device(device)
            || self.holds_device(&summary.workspace, device).await
        {
            None
        } else {
            let terms = IssueInvitationRequest {
                request_id: rand::random(),
                role: Role::Editor,
                recipient_user_public_key: Some(person),
                invitee_name: None,
                expires_at_ns: expiry(tilo_clock::unix_now_ns(), OWN_INVITATION_SECONDS),
                inviter_name: None,
            };
            let at = match placed {
                Some(hint) => InvitedAt::There(Box::new(hint)),
                None => InvitedAt::Here(self.invitation_addr_for(device).await),
            };
            let issued = self
                .issue_from(
                    &summary.workspace,
                    &self.inner.host.cert,
                    (terms, false),
                    Issuing::Alone,
                    at,
                )
                .await
                .map_err(|error| ActionCallError::refused(error.to_string()))?;
            Some(ActionInvitation::of(&issued))
        };
        let mut workspace = listing(&summary);
        if let Some(own) = self.own()
            && own.is_of(&person, &summary.workspace)
        {
            let ownership = self.ownership(&summary.workspace).await.unwrap_or_default();
            workspace.labels = ownership.labels;
            workspace.unattended = ownership.unattended;
        }
        answer(&CreatedWorkspace {
            workspace,
            invitation,
        })
    }

    /// Whom this host takes the workspace `request` hands over for, as
    /// `caller`, its host, asks: nobody when its work setting takes it
    /// anyway, else its owner, when that is not this host's own person and
    /// this host keeps workspaces for them ([`Workspaces::keeps_for_owner`]).
    ///
    /// # Errors
    ///
    /// The host keeps it not for its owner: why.
    async fn kept_for(
        &self,
        caller: &DeviceCert,
        request: &super::super::HostWorkspaceRequest,
        now: u64,
    ) -> Result<Option<[u8; 32]>, String> {
        let host = &self.inner.host;
        let work = tilo_lock::RwLockRecover::read_recover(&*host.work).clone();
        if super::super::work_takes(&work, caller, &host.cert, request) {
            return Ok(None);
        }
        // A workspace of its own person's was taken above, whatever the work
        // setting; this host keeps another's only for an owner it keeps
        // workspaces for.
        let owner = super::super::owner(request)?;
        if owner == host.cert.user_public_key {
            return Err(
                "this host keeps a workspace another host serves only for its owner".into(),
            );
        }
        self.keeps_for_owner(&owner, now).await?;
        Ok(Some(owner))
    }

    /// A piece of a round of a workspace's frames a device keeping it sends
    /// ([`HOST_FRAMES`]), when `device` may send it.
    async fn frames_invoke(
        &self,
        device: &DeviceCert,
        args: &Args,
        now: u64,
    ) -> Result<Value, ActionCallError> {
        self.authorize(
            device,
            None,
            WorkspaceOp::Host(ServiceOperation::HostFrames),
            now,
        )
        .map_err(|error| ActionCallError::refused(error.to_string()))?;
        #[cfg(any(test, feature = "test-support"))]
        if self.takes_no_frames_now() {
            return Err(ActionCallError::UnknownAction);
        }
        let workspace = args.required_text("workspace")?;
        let upload = args.required_text("upload")?;
        let offset = args
            .integer("offset")?
            .and_then(|offset| usize::try_from(offset).ok())
            .ok_or_else(|| ActionCallError::invalid_request("`offset` is a count of bytes"))?;
        let bytes = hex::decode(args.required_text("bytes")?).map_err(|error| {
            ActionCallError::invalid_request(format!("`bytes` is no hex: {error}"))
        })?;
        let piece = crate::workspaces::hosts::FramePiece {
            upload: upload.to_owned(),
            offset,
            bytes,
            last: args.flag("last")?,
        };
        let taken = self
            .take_frames_from(device, workspace, piece)
            .await
            .map_err(ActionCallError::refused)?;
        Ok(serde_json::json!({ "taken": taken }))
    }

    /// What a host about to keep a workspace in `role` answers with its address: its signed
    /// request for the keys of the workspace's own group, and one for each of the reader sets'
    /// groups the handing device named in `args`' `groups`, each postcard in hex. A host that is
    /// in a group already, or keeps no groups, asks for none of it.
    ///
    /// # Errors
    /// `groups` names something other than groups, or a request does not encode.
    async fn access_requests(
        &self,
        role: tilo_peer_state::CopyRole,
        workspace_id: collab_types::WorkspaceId,
        args: &super::Args,
    ) -> Result<(String, Vec<String>), ActionCallError> {
        let (tilo_peer_state::CopyRole::KeyHolder, Some(keys)) = (role, self.device_keys()) else {
            return Ok((String::new(), Vec::new()));
        };
        let own = match keys.access_request(workspace_id).await {
            Some(request) => hex_postcard(&request)?,
            None => String::new(),
        };
        let mut groups = Vec::new();
        for group in args.texts("groups")? {
            let group = collab_types::WorkspaceId::parse(&group)
                .ok_or_else(|| ActionCallError::invalid_request("`groups` names groups"))?;
            if let Some(request) = keys.access_request(group).await {
                groups.push(hex_postcard(&request)?);
            }
        }
        Ok((own, groups))
    }

    /// The host operations that have one host of the person serve a workspace
    /// another device hosts ([`super::super::holding`]), already permitted to `device`.
    async fn serving_invoke(
        &self,
        device: &DeviceCert,
        operation: ServiceOperation,
        args: &Args,
        now: u64,
    ) -> Result<Value, ActionCallError> {
        match operation {
            ServiceOperation::HostWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                let workspace_id = WorkspaceId::parse(args.required_text("workspace_id")?)
                    .ok_or_else(|| {
                        ActionCallError::invalid_request("`workspace_id` is a workspace id")
                    })?;
                let role = serde_json::from_value::<tilo_peer_state::CopyRole>(Value::String(
                    args.required_text("role")?.to_owned(),
                ))
                .map_err(|_| {
                    ActionCallError::invalid_request("`role` is `key_holder` or `store`")
                })?;
                // Asked with no hand-over, the call names no workspace to keep: it
                // asks the address this host signs for it, which the owner's device
                // names it by in the change it hands over with.
                let Some(bootstrap) = args.text("bootstrap")? else {
                    if args.text("holder_hint")?.is_some() {
                        return Err(ActionCallError::invalid_request(
                            "a hand-over names both `holder_hint` and `bootstrap`",
                        ));
                    }
                    let hint = self
                        .host_address(workspace_id, role)
                        .map_err(|error| ActionCallError::refused(error.to_string()))?;
                    // A host about to keep the workspace's keys asks for them with its address:
                    // the handing device commits it into the group and hands the commit over
                    // with the workspace.
                    let (access_request, group_requests) =
                        self.access_requests(role, workspace_id, args).await?;
                    return answer(&WorkspaceHosted {
                        host_hint: hex_postcard(&hint)?,
                        kept: Vec::new(),
                        own_row: String::new(),
                        access_request,
                        group_requests,
                    });
                };
                let request = super::super::HostWorkspaceRequest {
                    workspace: args.required_text("workspace")?.to_owned(),
                    workspace_id,
                    holder_hint: super::super::decode_hex(args.required_text("holder_hint")?)
                        .map_err(|error| {
                            ActionCallError::invalid_request(format!("`holder_hint`: {error}"))
                        })?,
                    bootstrap: super::super::decode_hex(bootstrap).map_err(|error| {
                        ActionCallError::invalid_request(format!("`bootstrap`: {error}"))
                    })?,
                    role,
                    keys: match args.text("keys")? {
                        Some(keys) => super::super::decode_hex(keys).map_err(|error| {
                            ActionCallError::invalid_request(format!("`keys`: {error}"))
                        })?,
                        None => Vec::new(),
                    },
                };
                let asks_grant = asks_grant(args)?;
                Box::pin(self.kept_for(device, &request, now))
                    .await
                    .map_err(ActionCallError::refused)?;
                let (hint, kept, row) = Box::pin(self.hold(device, &request))
                    .await
                    .map_err(ActionCallError::refused)?;
                self.keep_granted_asks(&request.workspace, workspace_id, asks_grant)?;
                answer(&WorkspaceHosted {
                    host_hint: hex_postcard(&hint)?,
                    kept,
                    own_row: if row.is_empty() {
                        String::new()
                    } else {
                        hex_postcard(&row)?
                    },
                    access_request: String::new(),
                    group_requests: Vec::new(),
                })
            }
            ServiceOperation::UnhostWorkspace => {
                self.authorize(device, None, WorkspaceOp::Host(operation), now)
                    .map_err(|error| ActionCallError::refused(error.to_string()))?;
                let workspace = args.required_text("workspace")?;
                if args.boolean("hand_on")?.unwrap_or(false) {
                    let handed = self
                        .hand_on_before_leaving(device, workspace)
                        .await
                        .map_err(ActionCallError::refused)?;
                    return Ok(serde_json::json!({ "handed": handed }));
                }
                let stopped = self
                    .unhold(device, workspace)
                    .await
                    .map_err(ActionCallError::refused)?;
                Ok(serde_json::json!({ "stopped": stopped }))
            }
            ServiceOperation::HostFrames => self.frames_invoke(device, args, now).await,
            _ => Err(ActionCallError::UnknownAction),
        }
    }
}

mod branch;

/// The grant of the workspace's record of asked calls a hand-over carries
/// (`asks_grant`), when it carries one.
fn asks_grant(args: &Args) -> Result<Option<DeviceCert>, ActionCallError> {
    args.text("asks_grant")?
        .map(|grant| {
            super::super::decode_hex(grant)
                .map_err(|error| ActionCallError::invalid_request(format!("`asks_grant`: {error}")))
        })
        .transpose()
}

impl Workspaces {
    /// Keep `grant`, the person's grant of `workspace`'s record of asked calls to this host,
    /// which is none of theirs ([`super::super::asks_placed`]). A browser keeps no workspace for
    /// another operator's person.
    fn keep_granted_asks(
        &self,
        workspace: &str,
        workspace_id: WorkspaceId,
        grant: Option<DeviceCert>,
    ) -> Result<(), ActionCallError> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(grant) = grant {
            self.keep_asks_grant(workspace, workspace_id, grant)
                .map_err(ActionCallError::refused)?;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (workspace, workspace_id, grant);
        Ok(())
    }
}

#[cfg(all(test, feature = "agents"))]
mod mail_turn_tests;
#[cfg(test)]
mod own_tests;
#[cfg(test)]
mod tests;
