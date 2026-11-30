//! A call on a member's own shell record, carried from the computer that shows their page to
//! their own devices.
//!
//! A member who opens their desktop page on someone else's computer sees their own desktop,
//! which the shell keeps in a record of their own workspace, on their own devices alone. Their
//! browser signs each read or write of that record ([`crate::key_sessions::Pages`]); this device
//! dials their devices, whose keys the page's workspace lists, and hands them the signed call
//! exactly as it was signed. Those devices decide it by the signature alone, never as this
//! device, and their answer comes back as it was given. Nothing of the call or its answer is kept
//! here: the call is made, answered and dropped.

use std::sync::{Arc, Weak};

use iroh::{EndpointAddr, EndpointId};
use tilo_actions::remote::{
    ActionCallError, ActionProvider as _, InvocationReceipt, InvokeArgument, InvokeRequest,
    Pending, SignedCall,
};

use super::workspaces::ServiceWorkspaces;

/// Carries a member's signed calls on their own shell record to their devices.
pub(crate) struct MembersDevices {
    pub(crate) workspaces: Weak<ServiceWorkspaces>,
}

impl crate::key_sessions::OwnRecords for MembersDevices {
    fn carry(
        &self,
        desktop: &str,
        call: SignedCall,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let Some(workspaces) = self.workspaces.upgrade() else {
            return Pending::ready(Err(unreachable_devices()));
        };
        let (completer, answer) = tilo_actions::remote::pending();
        let desktop = desktop.to_owned();
        tilo_rt::part().handle().spawn(async move {
            completer.complete(carried(&workspaces, &desktop, call).await);
        });
        answer
    }
}

/// What a member whose devices could not be reached is told.
fn unreachable_devices() -> ActionCallError {
    ActionCallError::Unavailable {
        reason: "none of your devices answered".into(),
    }
}

/// `call`, signed by a browser of a member of `desktop`, handed to that member's devices as the
/// page's workspace lists them, one after another until one answers: what it answered. A device
/// that refuses the call answers for all of them, since each decides it alike.
async fn carried(
    workspaces: &Arc<ServiceWorkspaces>,
    desktop: &str,
    call: SignedCall,
) -> Result<InvocationReceipt, ActionCallError> {
    let statement = call.signed.statement().clone();
    let signer: tilo_user_identity::DeviceCert = postcard::from_bytes(call.signed.signer_cert())
        .map_err(|_| ActionCallError::InvalidRequest {
            reason: "the call names no certificate of its signer".into(),
        })?;
    let person = signer.user_public_key;
    if statement.workspace != tilo_action_policy::roles::person_workspace_id(&person)
        || collab_types::shell_own_record_call(&statement.target).is_none()
    {
        return Err(ActionCallError::Refused {
            reason: "only a call on its signer's own desktop is carried".into(),
        });
    }
    // Their devices, as the page's workspace lists them: the plain devices of theirs, not the
    // browser that signed, which keeps no workspace of theirs.
    let devices: Vec<[u8; 32]> = workspaces
        .copies()
        .state(desktop)
        .await
        .map(|state| {
            state
                .certificates()
                .into_iter()
                .filter(|listed| {
                    listed.user_public_key == person
                        && listed.device_public_key != signer.device_public_key
                        && listed.capabilities.agent.is_none()
                        && listed.capabilities.records.is_none()
                })
                .map(|listed| listed.device_public_key)
                .collect()
        })
        .unwrap_or_default();
    let request = InvokeRequest {
        asks: false,
        invocation: statement.invocation,
        target: statement.target.clone(),
        argument: call.argument.clone().unwrap_or(InvokeArgument::None),
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: Some(Box::new(call.signed)),
    };
    let caller = tilo_workspace_service::service::local_caller(&workspaces.device_cert());
    let actions = workspaces.copies().action_service();
    let mut last = unreachable_devices();
    for device in devices {
        let Ok(id) = EndpointId::from_bytes(&device) else {
            continue;
        };
        let remote = actions.remote(
            &workspaces.endpoint(),
            &EndpointAddr::new(id),
            &statement.workspace,
        );
        match remote.invoke(&caller, request.clone()).await {
            Some(Ok(receipt)) => return Ok(receipt),
            Some(Err(
                refused @ (ActionCallError::Refused { .. } | ActionCallError::NotPermitted),
            )) => {
                return Err(refused);
            }
            Some(Err(error)) => last = error,
            None => {}
        }
    }
    Err(last)
}
