//! A governance change a device makes in a workspace another device keeps: that host answers the
//! first ask with what the device signs it on ([`ActionCallError::SignatureRequired`]), the
//! device signs the change it asked for itself and nothing else, and asks again with it.

use collab_types::signer::DeviceSigner;
use tilo_actions::InvocationId;
use tilo_actions::remote::{
    ActionCallError, InvocationReceipt, InvokeArgument, InvokeRequest, ReceiptStatus,
    RemoteActionFrame, RemoteActionMessage, SIGNED_ARGUMENT, SignFacts,
};
use tilo_user_identity::DeviceCert;
use web_time::SystemTime;

use crate::own_admission::NOT_ASKED;
use crate::workspace_membership::WorkspaceMembershipCommand;

/// How long a device has to sign a change its host asks it for: a signer that answers outside it
/// (a passkey, a hardware key) has this long. A call its person said yes to waits as long for the
/// device that asked it, and ends in [`NOT_SIGNED_IN_TIME`] after.
pub const SIGN_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// What a person reads when the device did not sign in time.
pub const NOT_SIGNED_IN_TIME: &str =
    "This device didn't sign the change in time, so nothing changed. Try again.";

/// What `receipt`, a host's answer, asks its device to sign, when it asks it.
#[must_use]
pub fn sign_asked(receipt: &InvocationReceipt) -> Option<&SignFacts> {
    match &receipt.status {
        ReceiptStatus::Rejected {
            error: ActionCallError::SignatureRequired(facts),
        } => Some(facts),
        _ => None,
    }
}

/// [`sign_asked`] of a host's answer as it travels.
#[must_use]
pub fn sign_asked_in(frame: &[u8]) -> Option<(InvocationId, SignFacts)> {
    let RemoteActionMessage::Receipt(receipt) = RemoteActionFrame::decode(frame).ok()?.message
    else {
        return None;
    };
    sign_asked(&receipt)
        .cloned()
        .map(|facts| (receipt.invocation, facts))
}

/// Whether `frame`, a host's answer to `request`, accepted a change its device signs without
/// answering it yet: one that waits for its person's yes, after which the host asks the device to
/// sign it ([`SignFacts::awaited`](tilo_actions::remote::SignFacts::awaited)).
#[must_use]
pub fn accepted_change(request: &InvokeRequest, frame: &[u8]) -> bool {
    let accepted = matches!(
        RemoteActionFrame::decode(frame).map(|frame| frame.message),
        Ok(RemoteActionMessage::Receipt(InvocationReceipt {
            status: ReceiptStatus::Accepted,
            ..
        }))
    );
    accepted
        && (tilo_actions::remote::workspace_governance_operation(&request.target.address).is_some()
            || request.target.address.action
                == tilo_server_protocol::workspaces::ADMINISTER_WORKSPACES)
}

/// `request` again, as a new invocation carrying the change it asks for, which `signer` signs on
/// `facts`. The change the host names must be the one `request` asks for: a device signs nothing
/// it did not ask for. A person's yes to a delete that waited for them carries the deletion this
/// device signs ([`DeletionAsked`](tilo_server_protocol::ended::DeletionAsked)). A request that
/// carried the device's signature carries it again, for the same scope.
///
/// # Errors
/// `request` asks no change a device makes, the host named another ([`NOT_ASKED`]), or the
/// device could not sign it.
pub async fn signed_again(
    request: &InvokeRequest,
    facts: &SignFacts,
    (cert, signer): (&DeviceCert, &dyn DeviceSigner),
    now: SystemTime,
) -> Result<InvokeRequest, String> {
    let mut arguments = match &request.argument {
        InvokeArgument::Json(arguments) => arguments.clone(),
        _ => serde_json::Map::new(),
    };
    if let Some(asked) = tilo_server_protocol::ended::DeletionAsked::of(&facts.change) {
        let deletion =
            deletion_signed(request, &arguments, facts, &asked, (cert, signer), now).await?;
        arguments.insert(
            SIGNED_ARGUMENT.to_owned(),
            serde_json::Value::Array(vec![serde_json::Value::String(deletion)]),
        );
        return asked_again(request, arguments, (cert, signer)).await;
    }
    let answered: WorkspaceMembershipCommand =
        serde_json::from_value(facts.change.clone()).map_err(|_| NOT_ASKED.to_owned())?;
    // A grant a device signs is its own person's to give.
    let theirs = match &answered {
        WorkspaceMembershipCommand::Grant { grant } => {
            grant.granted_by
                == tilo_action_policy::Grantee::person(hex::encode(cert.user_public_key))
        }
        _ => true,
    };
    if !theirs || !asked_for(request, &arguments, &answered)? {
        return Err(NOT_ASKED.to_owned());
    }
    let changes = signed_on(facts, &answered, (cert, signer), now)
        .await
        .map_err(String::from)?;
    arguments.insert(
        SIGNED_ARGUMENT.to_owned(),
        serde_json::Value::Array(
            changes
                .iter()
                .map(|change| serde_json::Value::String(hex::encode(change)))
                .collect(),
        ),
    );
    asked_again(request, arguments, (cert, signer)).await
}

/// `request` as a new invocation with `arguments`, carrying what its device signed in them.
async fn asked_again(
    request: &InvokeRequest,
    arguments: serde_json::Map<String, serde_json::Value>,
    (cert, signer): (&DeviceCert, &dyn DeviceSigner),
) -> Result<InvokeRequest, String> {
    let mut again = request.clone();
    again.invocation = InvocationId::new();
    again.argument = InvokeArgument::Json(arguments);
    // It names a new invocation and carries new arguments: the signature the first ask carried
    // covers neither.
    if let Some(scope) = again
        .signed
        .take()
        .map(|signed| signed.statement().workspace.clone())
    {
        again.signed = Some(Box::new(
            tilo_server_protocol::invocation::sign_invocation(
                &scope,
                &again,
                cert,
                signer,
                tilo_clock::unix_now_ns(),
            )
            .await
            .map_err(|error| format!("this device could not sign the request: {error}"))?,
        ));
    }
    Ok(again)
}

/// The deletion this device signs, hex-encoded, for `request`, its person's yes (with
/// `arguments`) to a delete that waited for them, as its host asks on `facts`: only for an
/// approve, of the workspace the host names, by a device of the person's own that may delete
/// their workspaces, whose deletion their members act on.
///
/// # Errors
/// `request` is no approve ([`NOT_ASKED`]), its card showed another workspace ([`NOT_SHOWN`]),
/// this device signs no deletion, or it could not sign.
async fn deletion_signed(
    request: &InvokeRequest,
    arguments: &serde_json::Map<String, serde_json::Value>,
    facts: &SignFacts,
    asked: &tilo_server_protocol::ended::DeletionAsked,
    (cert, signer): (&DeviceCert, &dyn DeviceSigner),
    now: SystemTime,
) -> Result<String, String> {
    use tilo_actions::remote::asked::{Offer, Resolve};
    use tilo_server_protocol::ended::WorkspaceDeletion;
    let approves = tilo_actions::remote::asked::is_resolve(&request.target)
        && serde_json::from_value::<Resolve>(serde_json::Value::Object(arguments.clone()))
            .is_ok_and(|answer| answer.resolution != Offer::Decline);
    let named = tilo_server_protocol::WorkspaceId::parse(&facts.workspace);
    if !approves || named != Some(asked.delete_workspace) {
        return Err(NOT_ASKED.to_owned());
    }
    // The person said yes to the card this device showed them: it signs the deletion of the
    // workspace that card named, and nothing a host names in its place.
    let record = &request.target.address.resource;
    let shown = tilo_actions::remote::asked::shown_of(record);
    if shown
        .as_ref()
        .and_then(|shown| shown.workspace.as_deref())
        .and_then(tilo_server_protocol::WorkspaceId::parse)
        .is_none_or(|workspace| workspace != asked.delete_workspace)
    {
        tracing::warn!(
            %record,
            asked = %asked.delete_workspace,
            shown = ?shown,
            "a host asked this device to sign the deletion of a workspace its person was not \
             shown: nothing signed"
        );
        return Err(NOT_SHOWN.to_owned());
    }
    if !cert.signs_endings() || !cert.capabilities.can_own_workspaces {
        return Err(NOT_A_DEVICE_OF_YOURS.to_owned());
    }
    let at = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
    let bytes = WorkspaceDeletion::signing_bytes(asked.delete_workspace, at, cert)
        .map_err(|error| error.to_string())?;
    let signature = signer
        .sign(bytes)
        .await
        .map_err(|error| format!("this device could not sign the deletion: {error}"))?;
    WorkspaceDeletion {
        workspace: asked.delete_workspace,
        deleted_at_ns: at,
        signer: cert.clone(),
        signature,
    }
    .to_hex()
    .map_err(|error| error.to_string())
}

/// What a person reads whose yes a host would have this device sign the deletion of a workspace
/// their card did not show.
pub const NOT_SHOWN: &str =
    "This device signs the deletion only of the workspace it showed you. Nothing was deleted.";

/// What a person reads who said yes to a delete on a device that signs no deletion: their
/// workspace's members act only on one a device of their own signed.
pub const NOT_A_DEVICE_OF_YOURS: &str =
    "Only a device of your own can delete this workspace for everyone in it. Say yes there.";

/// The changes `signer` signs for `request` on `facts`, checked as [`signed_again`] checks them,
/// as [`SIGNED_ARGUMENT`] carries them: what a device that asked through a host of another
/// device's (a browser tab, whose page a workspace's device serves) hands that host to ask again.
///
/// # Errors
/// As [`signed_again`].
pub async fn signed_changes(
    request: &InvokeRequest,
    facts: &SignFacts,
    device: (&DeviceCert, &dyn DeviceSigner),
    now_ns: u64,
) -> Result<serde_json::Value, String> {
    let now = crate::join::system_time(now_ns);
    let again = signed_again(request, facts, device, now).await?;
    Ok(match again.argument {
        InvokeArgument::Json(mut arguments) => {
            arguments.remove(SIGNED_ARGUMENT).unwrap_or_default()
        }
        _ => serde_json::Value::Null,
    })
}

/// Whether `answered` is the change `request`, with `arguments`, asks for: a workspace's
/// governance action ([`WorkspaceMembershipCommand::asked_by`]), or a page's `/workspaces`
/// request to its host ([`WorkspaceMembershipCommand::of_page_request`]).
fn asked_for(
    request: &InvokeRequest,
    arguments: &serde_json::Map<String, serde_json::Value>,
    answered: &WorkspaceMembershipCommand,
) -> Result<bool, String> {
    if let Some((_, verb)) =
        tilo_actions::remote::workspace_governance_operation(&request.target.address)
    {
        // What the action's address names (`members/<person>#remove`) is one of its arguments.
        let mut arguments = arguments.clone();
        if let Some((name, value)) =
            tilo_actions::remote::workspace_named_argument(&request.target.address)
        {
            arguments.insert(name.to_owned(), value.into());
        }
        return answered.asked_by(verb, &arguments);
    }
    if tilo_actions::remote::asked::is_resolve(&request.target) {
        return answered.asked_by(tilo_actions::remote::asked::RESOLVE, arguments);
    }
    if request.target.provider == tilo_action_services::vault::VAULT_PROVIDER
        && request.target.address.action == crate::signed_actions::VAULT_TAKE_BACK
    {
        return answered.asked_by(crate::signed_actions::VAULT_TAKE_BACK, arguments);
    }
    if request.target.address.action == tilo_server_protocol::workspaces::ADMINISTER_WORKSPACES {
        let asked = tilo_server_protocol::workspaces::administered_request(arguments)?;
        return Ok(WorkspaceMembershipCommand::of_page_request(&asked).as_ref() == Some(answered));
    }
    Ok(false)
}

/// `command`, checked to be the change its device asked for, signed by that device on `facts`,
/// the member list the host answered with ([`crate::own_admission::sign_command`]).
///
/// # Errors
/// The member list does not read, or the device could not sign the change.
pub async fn signed_on(
    facts: &SignFacts,
    command: &WorkspaceMembershipCommand,
    device: (&DeviceCert, &dyn DeviceSigner),
    now: SystemTime,
) -> Result<Vec<Vec<u8>>, crate::own_admission::SignRefusal> {
    let governance = facts
        .governance
        .iter()
        .map(hex::decode)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "the host's member list does not read".to_owned())?;
    crate::own_admission::sign_command(&facts.workspace, &governance, command, device, now).await
}

/// `frame`, the host's answer to the invocation asked again ([`signed_again`]), as its answer to
/// `invocation`, the one first asked: the one its asker waits on.
#[must_use]
pub fn answered_as(frame: Vec<u8>, invocation: InvocationId) -> Vec<u8> {
    let Ok(mut decoded) = RemoteActionFrame::decode(&frame) else {
        return frame;
    };
    match &mut decoded.message {
        RemoteActionMessage::Receipt(receipt) => receipt.invocation = invocation,
        _ => return frame,
    }
    decoded.encode().unwrap_or(frame)
}

/// The host's answer to `invocation` refused in `reason`'s words: what its asker reads when the
/// device did not sign the change it was asked to.
#[must_use]
pub fn refused_frame(invocation: InvocationId, reason: String) -> Option<Vec<u8>> {
    RemoteActionFrame::new(RemoteActionMessage::Receipt(InvocationReceipt {
        invocation,
        status: ReceiptStatus::Rejected {
            error: ActionCallError::refused(reason),
        },
    }))
    .encode()
    .ok()
}
