//! A person's computer joining a workspace through its open entry: the device asks the
//! workspace's host, signs its own admission under the entry the workspace records with its own
//! key, and takes the workspace in once the host carried that admission to it. The host signs
//! nothing for it; every refusal the entry gives comes back in the entry's own words.

use std::sync::Arc;
use std::time::Duration;

use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::entering::{Entered, Entering, Through};
use tilo_server_protocol::web::PageHost;
use tilo_workspace_join::{JoinError, TransportHint};

use super::holds_copies;
use crate::workspaces::Workspaces;

/// How long one ask of the entry may take, its host signing nothing and answering at once.
const ENTRY_ANSWER_WITHIN: Duration = Duration::from_secs(30);

impl Workspaces {
    /// Join `workspace` through its open entry at `host`, as the person `name` (else this
    /// device's label), and keep it here: its id. A device the workspace already admitted asks
    /// again and is answered in, so a second join holds what the first did.
    ///
    /// # Errors
    ///
    /// The entry refused the person (in its own words: not public, a role it does not give, a
    /// device of theirs already in), the host is not reached or is another than the entry
    /// names, or the copy could not be kept.
    pub async fn join_entry(
        &self,
        workspace: WorkspaceId,
        host: &PageHost,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        Box::pin(self.join_entry_inner(workspace, host, name)).await
    }

    /// [`Self::join_entry`]'s steps.
    async fn join_entry_inner(
        &self,
        workspace: WorkspaceId,
        host: &PageHost,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        // What the entry needs here, under the device's gate and released before any wait: a
        // host that never answers holds no other join and no take-in.
        {
            let _one_join = self.inner.member.entering.lock().await;
            if self.member_link_up(workspace)
                && self.holds_as_this_device(&workspace.to_string()).await
            {
                return Ok(workspace);
            }
        }
        let device = self.member_identity().map_err(JoinError::device)?;
        holds_copies(&device.cert).map_err(JoinError::new)?;
        if workspace.is_nil() {
            return Err(JoinError::new("the entry names no workspace"));
        }
        let address = host
            .address
            .as_ref()
            .ok_or_else(|| JoinError::new("the entry's host names nowhere it is reached"))?;
        let remote = Arc::new(self.action_service().remote(
            &self.inner.host.endpoint,
            &address.endpoint_addr,
            tilo_server_protocol::workspaces::ENTRY_SCOPE,
        ));
        let entering = Entering {
            workspace: workspace.to_string(),
            name: name
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("")
                .to_owned(),
            request_id: rand::random(),
            through: Through::Entry,
            admission: Vec::new(),
        };
        // The host answers its member list again where it moved on while this device signed:
        // the device signs on it, a bounded number of times.
        let mut entered = ask(&remote, &device.cert, &entering).await?;
        // The member list as this device holds it, its own admission on it once the host took
        // that: what its proof of membership below is sent only the rest of.
        let mut list = Vec::new();
        for _ in 0..tilo_server_protocol::entering::SIGN_TRIES {
            let Entered::Sign {
                governance,
                through,
                host: list_at,
            } = entered
            else {
                break;
            };
            // Whether it takes the list from the host's join service: only a host that serves it
            // there sends a proof only what the device lacks of it.
            let taken = list_at.is_some() && governance.is_empty();
            list = self
                .entry_list(
                    &device,
                    (workspace, entering.request_id, &host.server_cert),
                    (governance, list_at),
                    &list,
                )
                .await
                .map_err(JoinError::device)?;
            let (answered, admission) = self
                .sign_and_ask(&remote, &device, &entering, (workspace, &list), through)
                .await?;
            entered = answered;
            if matches!(entered, Entered::Admitted { .. }) {
                list = if taken {
                    tilo_peer_state::member_list_since::with_own(&list, &admission)
                        .map_err(JoinError::device)?
                } else {
                    Vec::new()
                };
            }
        }
        self.land_entry(&device, (workspace, entered, list), host, name)
            .await
    }

    /// The entry admitted this device as `entered`: take the address its host gave, prove the
    /// membership at the device serving the workspace, and keep the copy here.
    async fn land_entry(
        &self,
        device: &super::MemberDevice,
        (workspace, entered, list): (WorkspaceId, Entered, Vec<Vec<u8>>),
        host: &PageHost,
        name: Option<&str>,
    ) -> Result<WorkspaceId, JoinError> {
        let hint = match entered {
            Entered::Admitted {
                host: Some(hint), ..
            } => hint,
            Entered::Admitted { host: None, .. } => {
                return Err(JoinError::new(
                    "the workspace's host keeps no address to take it in from",
                ));
            }
            // The entry's own refusal, in its words, coded as a refusal: never this computer
            // failing to reach the host.
            Entered::Refused(refusal) => {
                return Err(JoinError::new(tilo_peer_state::membership::refused(
                    refusal.reason(),
                )));
            }
            Entered::Sign { .. } => {
                // The entry's list moved while this device signed it: transient, not a
                // refusal. Joining again helps.
                return Err(JoinError::device(
                    tilo_server_protocol::entering::KEPT_CHANGING,
                ));
            }
        };
        let hint: TransportHint = postcard::from_bytes(&hint).map_err(|error| {
            JoinError::device(format!(
                "the host's address for the workspace does not read: {error}"
            ))
        })?;
        if hint.host.device_public_key != host.server_cert.device_public_key {
            return Err(JoinError::new(
                "the workspace is kept by another host than its entry names",
            ));
        }
        let (served, _) = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::authenticate_transport_hint(&hint)
            .map_err(|error| {
                JoinError::device(tilo_peer_state::membership::fit(&error.to_string()))
            })?;
        let bootstrap = self
            .prove_own(device, &served.endpoint_addr, workspace, &list)
            .await?;
        let joined = self
            .keep_joined(device, &bootstrap, &hint)
            .await
            .map_err(JoinError::device);
        if joined.is_ok() {
            self.name_entered((&served.endpoint_addr, workspace), device, name)
                .await;
        }
        joined
    }

    /// Have `device`'s person go by the name they gave themselves in `workspace`, else the one
    /// their profile keeps, as the device signs it at `at`, whatever the workspace called them.
    async fn name_entered(
        &self,
        (at, workspace): (&iroh::EndpointAddr, WorkspaceId),
        device: &super::MemberDevice,
        name: Option<&str>,
    ) {
        let kept = self.kept_person_name(device.cert.user_public_key);
        if let Some(own) = name
            .or(kept.as_deref())
            .map(str::trim)
            .filter(|own| !own.is_empty())
            && let Err(why) = self.name_at(at, workspace, own).await
        {
            tracing::debug!(%why, "the person is not named in the workspace they entered");
        }
    }
}

impl Workspaces {
    /// The member list this device signs its own admission into `workspace` on, as the entry's
    /// answer to its request `request_id` at the host `entry_host` gives it: the list it carries,
    /// from a host or for a device that asks so; else taken from the join service at `list_at`,
    /// that host's signed address, binary, and only what `held`, the list this device took for an
    /// earlier answer of the same entry, lacks.
    async fn entry_list(
        &self,
        device: &super::MemberDevice,
        (workspace, request_id, entry_host): (
            WorkspaceId,
            [u8; 32],
            &tilo_user_identity::DeviceCert,
        ),
        (governance, list_at): (Vec<Vec<u8>>, Option<Vec<u8>>),
        held: &[Vec<u8>],
    ) -> Result<Vec<Vec<u8>>, String> {
        // A host with no address for the workspace sends the list in the answer, and so does a
        // host from before the join service gave it (Protocol 71 inline list).
        let Some(list_at) = list_at.filter(|_| governance.is_empty()) else {
            return Ok(governance);
        };
        let hint: TransportHint = postcard::from_bytes(&list_at).map_err(|error| {
            format!("the host's address for the workspace does not read: {error}")
        })?;
        if hint.host.device_public_key != entry_host.device_public_key {
            return Err("the workspace is kept by another host than its entry names".into());
        }
        let (served, _) = tilo_delivery_protocol::workspace_join::WorkspaceDeviceHintV1::authenticate_transport_hint(&hint)
            .map_err(|error| error.to_string())?;
        tilo_peer_state::owner::enroll::entry_list(
            &tilo_peer_state::join_transport::WorkspaceJoinClient::new(
                self.inner.host.endpoint.clone(),
            ),
            &served.endpoint_addr,
            (workspace, request_id),
            &device.cert,
            device.signer.as_ref(),
            held,
        )
        .await
    }

    /// Sign this device's own admission on `governance`, as the entry answered `entering`, on
    /// top of what it signed into the workspace before, and ask the entry again with it, coming
    /// `through` the way the entry said: the entry's last answer, and the admission it signed.
    async fn sign_and_ask(
        &self,
        remote: &Arc<tilo_peer_state::actions::RemoteDevice>,
        device: &super::MemberDevice,
        entering: &Entering,
        (workspace, governance): (WorkspaceId, &[Vec<u8>]),
        through: Through,
    ) -> Result<(Entered, Vec<Vec<u8>>), JoinError> {
        let invitation = match &through {
            Through::Invitation { invitation, .. } => Some(invitation.as_slice()),
            Through::Entry => None,
        };
        let key = device.cert.device_public_key;
        // What the device signed into the workspace before comes first: it never signs a second
        // change under a number it gave one already, after a restart either.
        let turn = tilo_peer_state::own_admission::signing_turn(&entering.workspace, key).await;
        let own = self.own_admissions(workspace, &key);
        // This device signs its own admission, the entry the workspace records its authority:
        // the host carries it to the workspace unchanged.
        let admission = tilo_peer_state::own_admission::sign_entry(
            &entering.workspace,
            (governance, &own),
            (invitation, entering.request_id),
            Some(entering.name.as_str()),
            (&device.cert, device.signer.as_ref()),
            tilo_clock::wall(),
        )
        .await
        .map_err(|reason| device_fault("sign its own admission", &reason.to_string()))?;
        // Kept before it leaves: a hand-over of the workspace that reaches this device before
        // the host's answer signs on top of it.
        self.keep_own_admission(workspace, &key, &admission)
            .map_err(|reason| device_fault("keep its own admission", &reason))?;
        let signed = Entering {
            through,
            admission,
            ..entering.clone()
        };
        let answered = ask(remote, &device.cert, &signed).await;
        // A refused row leaves nothing of it in the workspace, so the next try signs its first
        // change again rather than one every copy would refuse. The turn is held until the row
        // is kept or forgotten: no other signer of this workspace may build on a row this
        // entry is about to drop.
        if !matches!(answered, Ok(Entered::Admitted { .. })) {
            self.forget_own_admission(workspace, &key);
        }
        drop(turn);
        Ok((answered?, signed.admission))
    }
}

/// What this device failing at `what` reads: this computer's, never the workspace's refusal.
fn device_fault(what: &str, reason: &str) -> JoinError {
    JoinError::device(format!("this device could not {what}: {reason}"))
}

/// One ask of the entry at `remote` for `entering`, as the device `cert`: the entry's answer.
async fn ask(
    remote: &Arc<tilo_peer_state::actions::RemoteDevice>,
    cert: &tilo_user_identity::DeviceCert,
    entering: &Entering,
) -> Result<Entered, JoinError> {
    let request = tilo_server_protocol::workspaces::entry_invoke(
        entering,
        cert,
        tilo_actions::InvocationId::new(),
    )
    .map_err(JoinError::device)?;
    match Arc::clone(remote)
        .invoke_until_settled(request, ENTRY_ANSWER_WITHIN)
        .await
    {
        Some(Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. })) => {
            tilo_server_protocol::workspaces::entered_reply(&output.value.unwrap_or_default())
                .map_err(JoinError::device)
        }
        // What the entry's provider answered: a refusal of this device is the entry's to say,
        // in words fit to show, never this computer's connection to check.
        Some(Err(tilo_actions::remote::ActionCallError::Refused { reason })) => Err(
            JoinError::new(tilo_peer_state::membership::refused(&reason)),
        ),
        Some(Err(tilo_actions::remote::ActionCallError::NotPermitted)) => Err(JoinError::new(
            "the workspace's entry does not admit this device",
        )),
        Some(Err(tilo_actions::remote::ActionCallError::UnknownAction)) => {
            Err(JoinError::new("this host offers no entry to join through"))
        }
        // The provider's own words when it failed: fit to show, said as this computer's
        // because no decision of the workspace's is named.
        Some(Ok(tilo_actions::InvocationUpdate::Failed { error, .. })) => Err(JoinError::device(
            tilo_peer_state::membership::fit(&error.message),
        )),
        Some(Ok(_)) => Err(JoinError::device(
            "the workspace's host did not answer the entry in time",
        )),
        Some(Err(error)) => Err(JoinError::device(tilo_peer_state::membership::fit(
            &error.to_string(),
        ))),
        None => Err(JoinError::device("the workspace's host is not reached")),
    }
}
