//! A record a connection's call names: what the host keeps for it on that connection, decided
//! when the connection first names it, for the app, workspace and person the connection was
//! admitted as.

use super::*;

impl AppConnection {
    /// What this connection holds on `record`: the person it acts for is admitted in the
    /// record's workspace (a workspace still being joined or placed is waited for), the app's
    /// reach of the record and the agent its launch names are decided, and the record's route is
    /// held and published.
    #[expect(
        clippy::too_many_lines,
        reason = "one ordered admission of a record: identity, reach, ownership and hold"
    )]
    pub(super) async fn open_record(&self, record: Record) -> Result<JoinedChannel, BrokerError> {
        let state = self.state.clone();
        let peer_id = self.peer_id;
        let mut phases = OpenPhases::start();
        let Record {
            key: channel_id,
            kind: resource_type,
        } = record;
        let identity = self.identity.as_ref().ok_or_else(|| {
            BrokerError::failed(
                "this connection was admitted as no app, and names no record; start it with \
                 `tilo-runtime --run-app <app>`, so this computer launches it"
                    .into(),
            )
        })?;
        let route = CrdtRoute::from_channel_key(&channel_id);
        // A workspace still being joined or placed on its host holds the record until apps can
        // open documents in it, whichever client asks.
        if let Some(memberships) = state.services.workspace_memberships.clone() {
            let mut status = memberships.workspace_status(&route.cluster_id);
            while matches!(status, runtime_collab::WorkspaceStatus::Waiting { .. }) {
                status = memberships
                    .workspace_status_change(&route.cluster_id, status)
                    .await;
            }
            if let runtime_collab::WorkspaceStatus::Refused(reason) = status {
                return Err(BrokerError::failed(reason));
            }
        }
        let mut verified_identity =
            admitted_in(&state, identity, &route).map_err(BrokerError::failed)?;
        phases.mark("verify");
        let resource_route = route.clone();
        // An attested launch holds its own route; another app's only to read a record whose
        // kinds it declared it reads, as the device's one reader lets it read it.
        let reach = match self.lease.local_media.as_ref() {
            Some(app) => {
                let own_workspace = verified_identity
                    .verified
                    .owns_person_workspace(&route.cluster_id);
                // An app reaches the workspace it was launched into, and the person's own for
                // the records of theirs it declares; no other workspace the device is in.
                if route.cluster_id != app.workspace_id && !own_workspace {
                    return Err(BrokerError::failed(format!(
                        "{} was launched into another workspace than the record's",
                        app.app_id
                    )));
                }
                let reach = app_reach(&app.app_id, &session::route_address(&route), own_workspace)
                    .map_err(BrokerError::failed)?;
                if reach == AppReach::Reads {
                    state
                        .app_reads_record(&verified_identity, &app.app_id, &route)
                        .await
                        .map_err(BrokerError::failed)?;
                }
                reach
            }
            None => AppReach::Changes,
        };
        // The app a person's launcher started is the worker of that app's routes on this device:
        // the launcher verified which app it released and who it released it for, which is the
        // same durable admission a host-mounted worker's private descriptor carries. Decided
        // here, before the route is held, so a durable broker refuses an unattested application
        // instead of admitting it and withdrawing it. The app is the worker of its own route
        // whichever actor it acts for. An app reading another app's record it declares it reads
        // is no worker of that route: it changes nothing there and publishes nothing on it.
        let packaged_app = self
            .worker
            .is_none()
            .then(|| {
                host_workers::packaged_app_registration(
                    self.app_worker.as_ref(),
                    &route,
                    &verified_identity,
                )
            })
            .flatten();
        if let Some(worker) = &self.worker {
            if resource_route != worker.route
                || verified_identity.certificate.as_ref() != Some(&worker.certificate)
            {
                return Err(BrokerError::failed(
                    "worker descriptor route or certificate mismatch".into(),
                ));
            }
            if let Some(registration) = &worker.registration {
                if registration.route != route
                    || verified_identity.certificate.as_ref() != Some(&registration.certificate)
                {
                    return Err(BrokerError::failed(
                        "registered worker exact certificate changed".into(),
                    ));
                }
                verified_identity.worker_registration = Some(registration.clone());
            }
        } else if state.durable_owner_required
            && !route.app_id.is_empty()
            && reach == AppReach::Changes
            && packaged_app.is_none()
            && !kept_for_every_app_of_the_workspace(&resource_route)
        {
            return Err(BrokerError::failed(
                "application requires host-owned worker descriptor admission".into(),
            ));
        }
        let resource_type = route_resource_type(
            &resource_route,
            joined_resource_type(resource_type.as_deref().unwrap_or_default())?,
        )?;
        let launcher_attested = packaged_app.is_some();
        if let Some(registration) = packaged_app {
            verified_identity.worker_registration = Some(registration);
        }
        // A connection holding a worker descriptor (a host authority's process, or a
        // host-mounted worker) never acts for an agent: its authority is the person's own. A
        // packaged app's launcher attestation is not that — it only says which app's route this
        // connection speaks for — so the workspace's own agent its launch names acts on its
        // package's route through its record (`admit_listed_agent`) like any app's.
        let descriptor_worker =
            verified_identity.worker_registration.is_some() && !launcher_attested;
        if let Some(member) = &identity.member {
            if descriptor_worker {
                return Err(BrokerError::failed(
                    "host worker cannot delegate an agent identity".into(),
                ));
            }
            admit_launch_agent(&state, &route.cluster_id, &mut verified_identity, member)
                .map_err(BrokerError::failed)?;
        }
        phases.mark("admit");
        let ensured = channel_id.clone();
        let retained = verified_identity.clone();
        let hold = self.holds.hold(&state, &self.directories, peer_id, &route);
        phases.mark("hold");
        let hold_id = hold.id();
        let handle = JoinedChannel {
            state: state.clone(),
            directories: Rc::clone(&self.directories),
            channel_id,
            peer_id: hold_id,
            connection_id: peer_id,
            verified_identity,
            resource_type,
            lease: Some(Rc::clone(&self.lease)),
            _hold: Some(hold),
        };
        // Refused, the handle and its hold drop here and withdraw again.
        state.retain_host_worker(hold_id, &route, &retained)?;
        phases.mark("retain-worker");
        state.ensure_channel(&ensured);
        phases.mark("ensure-channel");
        phases.report(&ensured);
        Ok(handle)
    }
}

/// Who `identity` is admitted as in `route`'s workspace: the certificate it acts under there,
/// verified, and let in as the workspace decides.
pub(super) fn admitted_in(
    state: &AppBrokerState,
    identity: &ConnectionIdentity,
    route: &CrdtRoute,
) -> Result<AdmittedJoinIdentity, String> {
    let certificate = (identity.certificate)(&route.cluster_id)
        .map_err(|error| format!("this device has no identity in the workspace: {error}"))?;
    let trusted = state
        .trusted_devices
        .as_ref()
        .map(|devices| devices.as_slice());
    let authority = state.certificate_authority.get().map(Arc::as_ref);
    admit_device_certificate(
        route,
        certificate,
        state.membership.as_ref(),
        trusted,
        authority,
    )
    .map_err(|error| format!("collaboration identity rejected: {error}"))
}

/// `admitted`, acting from here on as the workspace agent `member` a launch named in
/// `workspace`: refused unless the workspace's record of its agents admits it there.
pub(super) fn admit_launch_agent(
    state: &AppBrokerState,
    workspace: &str,
    admitted: &mut AdmittedJoinIdentity,
    member: &str,
) -> Result<(), String> {
    // This names the exact workspace actor. Normalize as enrollment does, then validate its byte
    // bound; truncation can silently select another admitted agent that shares the same display
    // prefix. Bound allocation before Unicode case normalization; every normalized character
    // consumes at least one byte.
    let member = member.trim();
    if member.chars().take(129).count() > 128 {
        return Err("invalid canonical workspace agent identifier".into());
    }
    let member = member.to_lowercase();
    tilo_peer_state::workspace_membership::valid_agent_id(&member)?;
    let roster = state.services.agents.as_deref();
    let roster = roster.ok_or_else(|| "this host reads no workspace's agents".to_owned())?;
    admit_listed_agent(roster, workspace, admitted, &member)
        .map_err(|error| format!("the launch's agent was not admitted: {error}"))
}

/// Whether `route` names a record every app of its workspace opens
/// ([`collab_types::workspace_document`]): the workspace keeps it rather than the app that
/// writes it, so any admitted app of the workspace holds its route, and
/// the device's one reader lets it change the record as the workspace's grants on the owner
/// decide.
fn kept_for_every_app_of_the_workspace(route: &CrdtRoute) -> bool {
    collab_types::shared_workspace_document(&route.app_id, &route.document_id).is_some()
}

impl AppBrokerState {
    /// Whether the app `app`, acting as the person `identity` certifies, may read `route`'s
    /// record, another app's it opens to read: as the device's one reader decides, and where the
    /// person is to be asked first, once they answer the read's asked record
    /// ([`tilo_actions::remote::asked::AskedReads`]).
    pub(super) async fn app_reads_record(
        &self,
        identity: &AdmittedJoinIdentity,
        app: &str,
        route: &CrdtRoute,
    ) -> Result<(), String> {
        use tilo_actions::remote::ActionCallError;
        use tilo_actions::remote::asked::AskedFacts;
        let refused = || {
            format!(
                "the person may not read the record of {} that {app} reads",
                route.app_id
            )
        };
        let reads = self.records().ok_or_else(refused)?;
        let caller = identity
            .certified_caller(&route.cluster_id, false)
            .through_app(app);
        let address = session::route_address(route);
        let decided = reads.may_read(&caller, &address).await;
        let facts = match decided {
            Ok(()) => return Ok(()),
            Err(ActionCallError::ConfirmationRequired(facts)) => *facts,
            Err(ActionCallError::Refused { reason }) => {
                return Err(format!("{}: {reason}", refused()));
            }
            _ => return Err(refused()),
        };
        let asked = self.asked_reads().ok_or_else(refused)?;
        let facts = AskedFacts {
            verb: if facts.verb.is_empty() {
                tilo_actions::remote::asked::READ.to_owned()
            } else {
                facts.verb
            },
            on: facts.on.or_else(|| Some(route.document_id.clone())),
            ..facts
        };
        match asked.ask_read(&caller, app, &address, facts).await {
            Some(Ok(())) => Ok(()),
            Some(Err(why)) => Err(format!("{}: {why}", refused())),
            None => Err(refused()),
        }
    }
}
