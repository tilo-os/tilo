//! Unified caller authentication and argument decoding for per-person server providers.
//! Unknown and forbidden callers always receive [`ActionCallError::UnknownAction`].

use std::collections::BTreeSet;

use serde::de::DeserializeOwned;
use tilo_actions::remote::{
    ActionCallError, Caller, CatalogueRow, InvokeArgument, InvokeRequest, RemoteActionTarget,
};
use tilo_user_identity::DeviceCert;

use crate::PersonServices;
use crate::hosted_use::{AskedTurn, HostedTurn};
use crate::person_settings::argument;

pub(crate) struct PersonDevice<'a> {
    pub(crate) person: [u8; 32],
    pub(crate) certificate: &'a DeviceCert,
    pub(crate) workspace: collab_types::WorkspaceId,
}

#[derive(Clone, Copy)]
pub(crate) enum CallerAuth<'a> {
    Device(Option<&'a DeviceCert>),
    HostedTurn(&'a HostedTurn<'a>),
}

pub(crate) struct ResolvedPersonCaller {
    pub(crate) caller: PersonCaller,
    #[allow(
        dead_code,
        reason = "read by vault and connection providers enforcing delegation secret scopes"
    )]
    pub(crate) secrets: Option<BTreeSet<String>>,
    pub(crate) is_hosted_turn: bool,
}

pub(crate) enum PersonCaller {
    Person {
        person: [u8; 32],
        workspace: String,
    },
    Agent {
        person: [u8; 32],
        #[allow(
            dead_code,
            reason = "agent identifier retained for audit and future scoping"
        )]
        id: String,
        name: String,
        workspace: String,
        own: bool,
    },
}

impl PersonCaller {
    #[must_use]
    pub(crate) const fn person(&self) -> &[u8; 32] {
        match self {
            Self::Person { person, .. } | Self::Agent { person, .. } => person,
        }
    }

    #[must_use]
    pub(crate) fn workspace(&self) -> &str {
        match self {
            Self::Person { workspace, .. } | Self::Agent { workspace, .. } => workspace.as_str(),
        }
    }

    #[must_use]
    pub(crate) fn writer_name(&self) -> Option<&str> {
        match self {
            Self::Person { .. } => None,
            Self::Agent { name, .. } => Some(name.as_str()),
        }
    }

    #[must_use]
    pub(crate) const fn is_person(&self) -> bool {
        matches!(self, Self::Person { .. })
    }

    #[must_use]
    pub(crate) const fn agent_own(&self) -> Option<bool> {
        match self {
            Self::Person { .. } => None,
            Self::Agent { own, .. } => Some(*own),
        }
    }

    #[must_use]
    pub(crate) fn from_asked_turn(using: &AskedTurn, own: bool) -> Self {
        Self::Agent {
            person: using.person,
            id: using.by().to_owned(),
            name: using.name.clone(),
            workspace: using.workspace.clone(),
            own,
        }
    }
}

fn certified_device<'a>(
    caller: &Caller,
    certificate: Option<&'a DeviceCert>,
) -> Option<&'a DeviceCert> {
    certificate.filter(|c| {
        caller.device_public_key() == Some(&c.device_public_key)
            && caller.user_public_key() == Some(&c.user_public_key)
    })
}

impl PersonServices {
    /// Whose personal services this host may provide in this workspace. Callers
    /// publishing private material must also check current workspace membership.
    #[must_use]
    pub fn owns_for_person(&self, person: &[u8; 32], workspace: &str) -> bool {
        if self.keeps_own_workspaces() {
            self.owns(person, workspace)
        } else {
            self.device_cert().user_public_key == *person
        }
    }

    /// Personal settings and decisions can arrive on a verified workspace
    /// connection too. A named key, program, app, or scoped service is not
    /// the person at their own device. Never infer this from an owner id alone.
    #[must_use]
    pub fn direct_person_device(
        call: tilo_workspace_service::workspaces::providers::WorkspaceCall<'_>,
    ) -> Option<[u8; 32]> {
        let caller = call.caller;
        let device = Self::require_person_device(caller, call.certificate, call.workspace).ok()?;
        (device.certificate.is_root_signed_device()
            && caller.key().is_none()
            && caller.handed_program().is_none()
            && caller.launched_app().is_none()
            && caller.turn().is_none()
            && !caller.is_session_delegated()
            && !caller.is_system()
            && caller.acting().acted_for.is_empty()
            && caller.acting().agent_session.is_none()
            && caller.acting().person_id() == Some(hex::encode(device.person).as_str()))
        .then_some(device.person)
    }

    pub(crate) fn require_person_device<'a>(
        caller: &Caller,
        certificate: Option<&'a DeviceCert>,
        workspace_id: Option<collab_types::WorkspaceId>,
    ) -> Result<PersonDevice<'a>, ActionCallError> {
        let workspace = workspace_id.ok_or(ActionCallError::UnknownAction)?;
        if !caller.acting().is_person() || caller.acting().app().is_some() {
            return Err(ActionCallError::UnknownAction);
        }
        let certificate =
            certified_device(caller, certificate).ok_or(ActionCallError::UnknownAction)?;
        Ok(PersonDevice {
            person: certificate.user_public_key,
            certificate,
            workspace,
        })
    }

    pub(crate) fn person_caller(
        &self,
        caller: &Caller,
        certificate: Option<&DeviceCert>,
        workspace_id: Option<collab_types::WorkspaceId>,
    ) -> Result<PersonCaller, ActionCallError> {
        if let Ok(device) = Self::require_person_device(caller, certificate, workspace_id) {
            return Ok(PersonCaller::Person {
                person: device.person,
                workspace: device.workspace.to_string(),
            });
        }
        let workspace = workspace_id.ok_or(ActionCallError::UnknownAction)?;
        let (Some(agent), Some(person_hex)) = (
            caller.acting().agent_id(),
            caller.acting().acted_for_person(),
        ) else {
            return Err(ActionCallError::UnknownAction);
        };
        let person: [u8; 32] = hex::decode(person_hex)
            .ok()
            .and_then(|k| k.try_into().ok())
            .ok_or(ActionCallError::UnknownAction)?;
        if certified_device(caller, certificate).is_none_or(|c| c.user_public_key != person) {
            return Err(ActionCallError::UnknownAction);
        }
        let workspace = workspace.to_string();
        let own = self.owns_for_person(&person, &workspace);
        Ok(PersonCaller::Agent {
            person,
            id: agent.to_owned(),
            name: caller.agent_name().unwrap_or(agent).to_owned(),
            workspace,
            own,
        })
    }

    async fn resolve_with_device(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        auth: CallerAuth<'_>,
        device_fn: impl FnOnce(Option<&DeviceCert>) -> Result<PersonCaller, ActionCallError>,
    ) -> Result<ResolvedPersonCaller, ActionCallError> {
        match auth {
            CallerAuth::Device(cert) => Ok(ResolvedPersonCaller {
                caller: device_fn(cert)?,
                secrets: None,
                is_hosted_turn: false,
            }),
            CallerAuth::HostedTurn(turn) => {
                if workspace_id.is_some_and(|ws| ws != turn.workspace) {
                    return Err(ActionCallError::UnknownAction);
                }
                let using = self.asked_turn(turn).await?;
                let own = self.owns_for_person(&using.person, &using.workspace);
                Ok(ResolvedPersonCaller {
                    caller: PersonCaller::from_asked_turn(&using, own),
                    secrets: None,
                    is_hosted_turn: true,
                })
            }
        }
    }

    pub(crate) async fn resolve_person_caller(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
    ) -> Result<ResolvedPersonCaller, ActionCallError> {
        self.resolve_with_device(workspace_id, auth, |cert| {
            self.person_caller(caller, cert, workspace_id)
        })
        .await
    }

    pub(crate) async fn authorize_person_target(
        &self,
        workspace_id: Option<collab_types::WorkspaceId>,
        caller: &Caller,
        auth: CallerAuth<'_>,
        request: &InvokeRequest,
        expected: (&str, &str),
        may: impl FnOnce(&ResolvedPersonCaller, &str) -> bool,
    ) -> Result<ResolvedPersonCaller, ActionCallError> {
        let target = &request.target;
        if target.provider != expected.0 || target.address.resource != expected.1 {
            return Err(ActionCallError::UnknownAction);
        }
        let resolved = self
            .resolve_person_caller(workspace_id, caller, auth)
            .await?;
        if !may(&resolved, target.address.action.as_str()) {
            return Err(ActionCallError::UnknownAction);
        }
        if let CallerAuth::HostedTurn(turn) = auth
            && !turn.may_take(resolved.caller.workspace(), target)
        {
            return Err(ActionCallError::NotPermitted);
        }
        Ok(resolved)
    }

    pub(crate) fn filter_hosted_rows(
        auth: CallerAuth<'_>,
        workspace: &str,
        rows: Vec<CatalogueRow>,
        allow: impl Fn(&str) -> bool,
    ) -> Vec<CatalogueRow> {
        match auth {
            CallerAuth::Device(_) => rows,
            CallerAuth::HostedTurn(turn) => rows
                .into_iter()
                .filter(|row| {
                    row.action.as_ref().is_some_and(|a| {
                        allow(a.address.action.as_str())
                            && turn.may_take(
                                workspace,
                                &RemoteActionTarget {
                                    provider: row.provider.clone(),
                                    address: a.address.clone(),
                                },
                            )
                    })
                })
                .collect(),
        }
    }
}

pub(crate) fn argument_or_default<T: DeserializeOwned + Default>(
    request: &InvokeRequest,
    what: &str,
) -> Result<T, ActionCallError> {
    if matches!(request.argument, InvokeArgument::None) {
        Ok(T::default())
    } else {
        argument(request, what)
    }
}

pub(crate) fn redacted_argument<T: DeserializeOwned>(
    request: &InvokeRequest,
    what: &str,
) -> Result<T, ActionCallError> {
    let invalid = || ActionCallError::InvalidRequest {
        reason: what.to_owned(),
    };
    if request.argument.as_object().is_none() {
        return Err(invalid());
    }
    request.argument.decode().map_err(|_| invalid())
}
