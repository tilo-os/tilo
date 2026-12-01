//! Port delegating self-service iMessage pairing (`so.tilo.assistant/assistant.imessage`).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;
use tilo_actions::remote::person_imessage::{
    BEGIN_LINK, BeginLink, CANCEL_LINK, CONFIRM_CLAIM, ClaimPreview, ClaimToken, DISCONNECT,
    IMessageStatus, INSPECT_CLAIM, MAX_CLAIM_TOKEN_BYTES, PROVIDER, RESOURCE, STATUS,
};
use tilo_actions::remote::{ActionCallError, Caller, CatalogueRow, InvokeRequest};
use tilo_lock::RwLockRecover as _;
use tilo_server_protocol::WorkspaceId;

use crate::PersonServices;
use crate::person_caller::{CallerAuth, PersonCaller, argument_or_default};
use crate::person_settings::{answer, argument};

pub trait IMessagePort: Send + Sync {
    fn status(&self, person: [u8; 32])
    -> Pin<Box<dyn Future<Output = IMessageStatus> + Send + '_>>;
    fn begin_link(
        &self,
        person: [u8; 32],
        workspace: String,
    ) -> Pin<Box<dyn Future<Output = Result<IMessageStatus, String>> + Send + '_>>;
    fn cancel_pairing(&self, person: [u8; 32]) -> IMessageStatus;
    fn inspect_claim(&self, token: &str) -> Result<ClaimPreview, String>;
    fn confirm_claim(
        &self,
        person: [u8; 32],
        workspace: String,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Result<IMessageStatus, String>> + Send + '_>>;
    fn disconnect(&self, person: [u8; 32]) -> IMessageStatus;
}

fn valid_claim_token(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= MAX_CLAIM_TOKEN_BYTES
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn caller_may_imessage(who: &PersonCaller, action: &str, auth: CallerAuth<'_>) -> bool {
    match who {
        PersonCaller::Person { .. } => matches!(auth, CallerAuth::Device(Some(_))),
        PersonCaller::Agent { own, .. } => match action {
            STATUS => true,
            BEGIN_LINK | CANCEL_LINK => *own,
            _ => false,
        },
    }
}

impl PersonServices {
    pub fn set_imessage(&self, port: Arc<dyn IMessagePort>) {
        *self.inner.imessage.write_recover() = Some(port);
    }

    #[must_use]
    pub fn imessage(&self) -> Option<Arc<dyn IMessagePort>> {
        self.inner.imessage.read_recover().clone()
    }

    pub(crate) async fn imessage_catalogue_rows(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Vec<CatalogueRow> {
        if self.imessage().is_none() {
            return Vec::new();
        }
        let Ok(resolved) = self.resolve_person_caller(workspace_id, caller, auth).await else {
            return Vec::new();
        };
        let Some(own) = resolved.caller.agent_own() else {
            return Vec::new();
        };
        Self::filter_hosted_rows(
            auth,
            resolved.caller.workspace(),
            crate::actions::imessage::agent_rows(own),
            |_| true,
        )
    }

    pub fn disconnect_person_imessage(
        &self,
        caller: &Caller,
    ) -> Result<IMessageStatus, ActionCallError> {
        let person = caller
            .user_public_key()
            .filter(|_| caller.acting().is_person())
            .ok_or(ActionCallError::UnknownAction)?;
        let port = self.imessage().ok_or_else(|| ActionCallError::Refused {
            reason: "iMessage is not enabled on this server".to_owned(),
        })?;
        Ok(port.disconnect(*person))
    }

    pub(crate) async fn imessage_invoke(
        &self,
        workspace_id: Option<WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let resolved = self
            .authorize_person_target(
                workspace_id,
                caller,
                auth,
                request,
                (PROVIDER, RESOURCE),
                |r, a| caller_may_imessage(&r.caller, a, auth),
            )
            .await?;
        let (action, person, current_ws) = (
            request.target.address.action.as_str(),
            *resolved.caller.person(),
            resolved.caller.workspace().to_owned(),
        );
        let refused = |r: &str| ActionCallError::Refused {
            reason: r.to_owned(),
        };
        let Some(port) = self.imessage() else {
            return match action {
                STATUS => answer(&Ok::<_, String>(IMessageStatus::default())),
                BEGIN_LINK | CANCEL_LINK | INSPECT_CLAIM | CONFIRM_CLAIM | DISCONNECT => {
                    Err(refused("iMessage is not enabled on this server"))
                }
                _ => Err(ActionCallError::UnknownAction),
            };
        };
        let target_ws = |explicit: Option<&str>| -> Result<String, ActionCallError> {
            if let Some(ws) = explicit.map(str::trim).filter(|w| !w.is_empty()) {
                return self
                    .person_is_member(&person, ws)
                    .then(|| ws.to_owned())
                    .ok_or_else(|| refused("you do not belong to that workspace"));
            }
            self.own_workspace_of(&person)
                .or_else(|| (!current_ws.is_empty()).then(|| current_ws.clone()))
                .ok_or_else(|| refused("create your personal workspace first"))
        };
        let claim_arg = || -> Result<ClaimToken, ActionCallError> {
            let arg: ClaimToken = argument(request, "a claim token")?;
            if !valid_claim_token(arg.token.trim()) {
                return Err(refused("that link is no longer valid"));
            }
            Ok(arg)
        };
        match action {
            STATUS => answer(&Ok::<_, String>(port.status(person).await)),
            BEGIN_LINK => {
                let arg: BeginLink = argument_or_default(request, "an optional workspace")?;
                answer(
                    &port
                        .begin_link(person, target_ws(arg.workspace.as_deref())?)
                        .await,
                )
            }
            CANCEL_LINK => answer(&Ok::<_, String>(port.cancel_pairing(person))),
            INSPECT_CLAIM => answer(&port.inspect_claim(claim_arg()?.token.trim())),
            CONFIRM_CLAIM => {
                let arg = claim_arg()?;
                answer(
                    &port
                        .confirm_claim(
                            person,
                            target_ws(arg.workspace.as_deref())?,
                            arg.token.trim().to_owned(),
                        )
                        .await,
                )
            }
            DISCONNECT => answer(&Ok::<_, String>(port.disconnect(person))),
            _ => Err(ActionCallError::UnknownAction),
        }
    }
}
