//! A local provider retaining an existing signed workspace admission, never a new grant.
use super::{AppBrokerState, Arc, VerifiedActionCaller, published_invocation::InvocationCaller};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeRequest, Pending, PendingPoll,
};

#[derive(Clone)]
struct CertifiedLocalActionProvider {
    state: Arc<AppBrokerState>,
    // Exact transport-owned session, including its shared execution lifetime.
    caller: Caller,
    effective: Caller,
    admission: VerifiedActionCaller,
    /// Only the protected native-device entrypoint supplies physical intent.
    native_projection: Option<Caller>,
}

impl AppBrokerState {
    /// Resolve a native device's projected Person through protected host ownership.
    /// `None` means this broker has no native device (and grants no certificate
    /// ownership); a configured service's refusal is never a compatibility fallback.
    pub fn native_local_person_certificate(
        &self,
        caller: &Caller,
    ) -> Result<Option<tilo_user_identity::DeviceCert>, String> {
        let Some(service) = self.services.local_person.as_ref() else {
            return Ok(None);
        };
        if !self.is_accepting()
            || (caller.execution_id().is_some() && !caller.execution_is_live())
            || caller.is_foreign_device()
            || caller.acting_for_person().is_some()
            || caller.acting().is_automation()
            || caller.user_public_key().is_some()
            || caller.device_public_key().is_some()
        {
            return Err("native person execution unavailable".into());
        }
        let person = caller
            .acting()
            .person_id()
            .ok_or("native person required")?;
        let workspace = caller.workspace().ok_or("native own workspace required")?;
        let certificate = service.certificate(workspace, person)?;
        if super::person_id_for_root(certificate.user_public_key) != *person {
            return Err("native person certificate mismatch".into());
        }
        self.current_native_person(workspace, &certificate)?;
        Ok(Some(certificate))
    }

    /// Invoke through the native device's existing palette/control provider.
    ///
    /// Its callers are the device's own control apis — the owner's control socket, whose peer is
    /// the account whose desktop this is, and the development test-control socket that drives
    /// the device as the person — and the palette itself. Network, MCP and app transports never
    /// reach it: an agent, or a person acting over one of them, invokes through
    /// [`Self::action_invoke`] as itself, so the broker's per-action and per-role permissions
    /// decide, and ownership is refused to anything but a person at the native device.
    pub fn action_invoke_local_person(
        self: &Arc<Self>,
        caller: &Caller,
        request: &InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Err(refused) = tilo_actions::appearance::refuse_here(request) {
            return Pending::ready(Err(refused));
        }
        if request.on_behalf_of.is_some()
            || caller.is_foreign_device()
            || !caller.acting().is_person()
        {
            return Pending::ready(Err(ActionCallError::NotPermitted));
        }
        // Hosts without a native-device service retain the pre-existing ordinary
        // action api. It supplies no original certificate ownership, so no
        // privileged continuation can mistake it for native-person evidence.
        // An installed service that refuses NEVER takes this compatibility path.
        if self.services.local_person.is_none() {
            return self.action_invoke(caller, None, None, request);
        }
        let origin = (|| {
            // Every way the device's own action is refused says which one it was: the person is
            // shown a refusal, and what the session logged is what anyone can look at afterwards.
            let refused = |why: &str| {
                tracing::warn!(why, "a person's action at their shell was refused");
                ActionCallError::NotPermitted
            };
            if !self.is_accepting() || request.on_behalf_of.is_some() || caller.is_foreign_device()
            {
                return Err(refused(
                    "this shell's broker is not serving the person at it",
                ));
            }
            let person = caller
                .acting()
                .person_id()
                .ok_or_else(|| refused("the caller is not a person at this shell"))?;
            let workspace = caller
                .workspace()
                .ok_or_else(|| ActionCallError::Unavailable {
                    reason: "no workspace is in front on this shell yet".into(),
                })?;
            // The identity this device signs in with in a workspace is read where it is kept, so a
            // session that has not been told it yet answers `unavailable`, never "not allowed": the
            // person's own authority is not in question, the session simply has nothing to act as
            // until its identity is set up. A host whose identity is still being read holds the
            // action here and answers it once the identity names the person, so the first click of
            // a login is served rather than refused.
            let certificate = self
                .services
                .local_person
                .as_ref()
                .ok_or_else(|| refused("this shell has no native identity to act under"))?
                .certificate_when_named(workspace, person)
                .map_err(|error| {
                    tracing::warn!(%error, "this device's identity is not ready for an action yet");
                    // The identity's own words: an action that cannot be taken as the person
                    // says what stopped it, not that something did.
                    ActionCallError::Unavailable { reason: error }
                })?;
            if caller
                .user_public_key()
                .is_some_and(|key| key != &certificate.user_public_key)
                || caller
                    .device_public_key()
                    .is_some_and(|key| key != &certificate.device_public_key)
            {
                return Err(refused(
                    "the caller's keys are not the shell's certificate's",
                ));
            }
            self.current_native_person(workspace, &certificate)
                .map_err(|error| {
                    tracing::warn!(
                        %error,
                        "a person's action at their shell was refused: the certificate is not current"
                    );
                    ActionCallError::NotPermitted
                })?;
            if super::person_id_for_root(certificate.user_public_key) != *person {
                return Err(refused("the certificate belongs to another person"));
            }
            let time = self
                .registered_policy_time()
                .map_err(|error| {
                    tracing::warn!(
                        %error,
                        "a person's action at their shell was refused: the policy clock"
                    );
                    ActionCallError::NotPermitted
                })?
                .ok_or_else(|| refused("this shell's policy clock has no time to decide at"))?;
            Ok(InvocationCaller::NativePerson {
                invocation: request.invocation,
                workspace: workspace.into(),
                certificate: Box::new(certificate),
                time,
            })
        })();
        match origin {
            Ok(origin) => {
                match self.host_action_replay(caller, &origin, request) {
                    Ok(Some(receipt)) => return Pending::ready(Ok(receipt)),
                    Err(error) => return Pending::ready(Err(error)),
                    Ok(None) => {}
                }
                self.action_invoke_with_origin(caller, None, None, Some(&origin), request)
            }
            Err(error) => Pending::ready(Err(error)),
        }
    }

    pub(super) fn current_native_person(
        &self,
        workspace: &str,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        if !self.is_accepting() {
            return Err("native person provider retired".into());
        }
        let time = self
            .registered_policy_time()?
            .ok_or("native person policy origin unavailable")?;
        tilo_user_identity::verify_device_cert_at(
            certificate,
            time.now_ns().map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let Some(service) = self.services.local_person.as_ref() else {
            return self.current_device_person(workspace, certificate);
        };
        let current = service.certificate(
            workspace,
            &super::person_id_for_root(certificate.user_public_key),
        )?;
        if current != *certificate {
            return Err("native person identity replaced".into());
        }
        Ok(())
    }

    /// [`Self::current_native_person`] on the device's own host, whose sessions reach it as their
    /// person through its link: the person stands there under this device's own certificate, the
    /// one their root signed for it, while `workspace` admits this device now. Another device's
    /// certificate, however current, never stands for a person here.
    fn current_device_person(
        &self,
        workspace: &str,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> Result<(), String> {
        let authority = self
            .certificate_authority
            .get()
            .ok_or("native person authority unavailable")?;
        if authority.device() != Some(certificate.device_public_key) {
            return Err("native person is another device's".into());
        }
        let workspace =
            uuid::Uuid::parse_str(workspace).map_err(|_| "native person workspace is not exact")?;
        authority.authorize(workspace, certificate)
    }

    /// Bind one host-issued execution to an existing signed, workspace-bound presentation.
    /// The verifier, not the caller's labels or UUID, establishes authority.
    pub fn certified_local_action_provider(
        self: &Arc<Self>,
        caller: &Caller,
        presentation: &[u8],
        own_connection: bool,
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, String> {
        Ok(self.checked_local_host(caller, presentation, own_connection)?)
    }

    /// The calls of `agent`, which the workspace's record lists, acting for its person: the one
    /// admission every agent's run goes through. `person` admits that person, by the signed
    /// admission their device presented for `caller`, them ([`AgentsPerson::Presented`]), or by
    /// the agent's key the link that carries `caller`, the agent, verified
    /// ([`AgentsPerson::Key`]). The run carries that admission with the agent's delegation as its
    /// origin, so a host action is owned by this agent acting for this person and nobody else,
    /// decided by what the person may now, capped as their device or the key is. The delegation
    /// is checked again, against the record, on every revalidation; the agent's own signature
    /// never stands in for it. No device is enrolled and no grant is minted.
    ///
    /// # Errors
    /// The admission does not verify or names another caller, or the record lists no such
    /// agent, or the person's device or the key is one the workspace caps and `grant`, the agent
    /// key's certificate, is no grant their root signed for that agent here.
    pub fn certified_agent_run<'a>(
        self: &Arc<Self>,
        caller: &Caller,
        person: impl Into<AgentsPerson<'a>>,
        (agent, grant): (&str, Option<&tilo_user_identity::DeviceCert>),
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, String> {
        let (workspace, mut admitted, time) = match person.into() {
            AgentsPerson::Presented(presentation) => {
                let checked = self.checked_local_host(caller, presentation, false)?;
                // A foreign device's agent is capped as the device is, as `certified_origin`
                // caps it.
                let mut admitted = checked.admission.admitted.clone();
                admitted.verified.capped |= checked.effective.is_foreign_device();
                (
                    checked.admission.workspace.clone(),
                    admitted,
                    checked.admission.policy_time.clone(),
                )
            }
            AgentsPerson::Key(certificate) => {
                // The agent its key's certificate names, acting for the person whose root
                // certified it, as the link verified the key: its calls carry the key's own
                // signature, which the client holding the key makes.
                let workspace = caller
                    .workspace()
                    .ok_or("an exact admitted workspace is required")?;
                let person = super::person_id_for_root(certificate.user_public_key);
                // A key a device made for an agent it runs signs that agent's calls on that
                // device; it never enters a workspace as an agent of its own. The check below
                // refuses such a key too: this one only says why.
                if certificate.capabilities.agent.is_some()
                    && !tilo_member_types::is_key_agent(agent, &certificate.device_public_key)
                {
                    return Err(
                        "this key was made by a device for an agent that device runs, \
                                so it acts only through that device"
                            .into(),
                    );
                }
                if certificate.capabilities.agent.is_none()
                    || grant != Some(certificate)
                    || caller
                        .acting()
                        .agent_id()
                        .map(tilo_member_types::bare_agent_id)
                        != Some(tilo_member_types::bare_agent_id(agent))
                    || !tilo_member_types::is_key_agent(agent, &certificate.device_public_key)
                    || caller.acting().acted_for_person() != Some(person.as_str())
                    || caller.user_public_key() != Some(&certificate.user_public_key)
                    || caller.device_public_key() != Some(&certificate.device_public_key)
                {
                    return Err("caller is not the agent its link verified".into());
                }
                let time = self
                    .registered_policy_time()?
                    .ok_or("original policy clock unavailable")?;
                let admitted = self
                    .admit_certificate(
                        &super::CrdtRoute::cluster(workspace),
                        certificate,
                        caller.is_foreign_device(),
                    )
                    .map_err(|error| error.to_string())?;
                (workspace.to_owned(), admitted, Some(time))
            }
        };
        admitted.agent_grant = grant.cloned();
        let roster = self
            .services
            .agents
            .as_deref()
            .ok_or("this host reads no workspace's agents")?;
        super::agent_cert::admit_listed_agent(roster, &workspace, &mut admitted, agent)?;
        let origin = InvocationCaller::Local {
            route: super::CrdtRoute::cluster(&workspace),
            admitted: Box::new(admitted),
            time,
            pressed: false,
        };
        Ok(Arc::new(super::action_provider::BrokerApi::for_run(
            Arc::clone(self),
            Some(origin),
        )))
    }

    /// The calls of the person whose key `certificate` certifies, as the link that carries them
    /// verified it: a run of that member's in `caller`'s workspace, carrying them and the
    /// certificate as its origin, so a host action it reaches is owned by that member on that
    /// key and decided on their grants, capped as `caller` is. This host's own identity never
    /// stands in for them. The certificate and the member's place in the workspace are checked
    /// again on every revalidation; no device is enrolled and no grant is minted.
    ///
    /// # Errors
    /// `caller` is not the person the certificate names on its key, or the workspace does not
    /// admit them now.
    pub fn certified_key_run(
        self: &Arc<Self>,
        caller: &Caller,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, String> {
        // An agent's key acts as its agent, through the one admission of agents' runs
        // ([`Self::certified_agent_run`]): here the person alone, whom the agent never is.
        let origin = self.certified_origin(caller, certificate, false)?;
        Ok(Arc::new(super::action_provider::BrokerApi::for_run(
            Arc::clone(self),
            Some(origin),
        )))
    }

    /// The origin a call of the person whose key `certificate` certifies carries, as the link
    /// that carries their calls verified it ([`Self::certified_key_run`]): them on that key in
    /// `caller`'s workspace, `pressed` when their own press asked for it.
    ///
    /// # Errors
    /// `caller` is not the person the certificate names on its key, or the workspace does not
    /// admit them now.
    pub(super) fn certified_origin(
        &self,
        caller: &Caller,
        certificate: &tilo_user_identity::DeviceCert,
        pressed: bool,
    ) -> Result<InvocationCaller, String> {
        let workspace = caller
            .workspace()
            .ok_or("an exact admitted workspace is required")?;
        let person = super::person_id_for_root(certificate.user_public_key);
        if caller.acting().person_id() != Some(person.as_str())
            || caller.user_public_key() != Some(&certificate.user_public_key)
            || caller.device_public_key() != Some(&certificate.device_public_key)
        {
            return Err("caller is not the person its link verified".into());
        }
        acts_as_person(certificate)?;
        let time = self
            .registered_policy_time()?
            .ok_or("original policy clock unavailable")?;
        let route = super::CrdtRoute::cluster(workspace);
        let admitted = self
            .admit_certificate(&route, certificate, caller.is_foreign_device())
            .map_err(|error| error.to_string())?;
        Ok(InvocationCaller::Local {
            route,
            admitted: Box::new(admitted),
            time: Some(time),
            pressed,
        })
    }

    /// The caller and origin of a call a press made that a member signed on a page, on the device
    /// `certificate` names, in the window of the app `app`: that member, admitted to `workspace`
    /// now as a current, unrevoked key of theirs, held to the cap that certificate carries, never
    /// to the one of the link that carried the page, and acting through the app, so the call is
    /// what both may. They are a member on another of their devices, never the person at this
    /// one.
    ///
    /// # Errors
    /// The certificate is no longer valid, its key was revoked, or the workspace does not admit
    /// its person now.
    pub(super) fn signed_press(
        &self,
        workspace: &str,
        app: &str,
        (certificate, act): (
            &tilo_user_identity::DeviceCert,
            Option<&std::sync::Arc<tilo_actions::remote::SignedCall>>,
        ),
    ) -> Result<(Caller, InvocationCaller), String> {
        let time = self
            .registered_policy_time()?
            .ok_or("original policy clock unavailable")?;
        let route = super::CrdtRoute::cluster(workspace);
        let mut admitted = self
            .admit_certificate(&route, certificate, false)
            .map_err(|error| error.to_string())?;
        // A press signed with an agent's key is that agent's, listed and capped as every
        // agent's run is, never its person's.
        if let Some(agent) = tilo_workspace_service::workspace_access::certified_agent(certificate)?
        {
            admitted.agent_grant = Some(certificate.clone());
            let roster = self
                .services
                .agents
                .as_deref()
                .ok_or("this host reads no workspace's agents")?;
            super::agent_cert::admit_listed_agent(roster, workspace, &mut admitted, &agent)?;
        }
        let mut caller = admitted
            .certified_caller(workspace, false)
            .through_app(app.to_owned());
        // The act they signed goes with the call, and with each call it makes: what it changes
        // of their own view keeps it, for every holder to check.
        if let Some(act) = act {
            caller = caller.pressed_with(std::sync::Arc::clone(act));
        }
        let origin = InvocationCaller::Local {
            route,
            admitted: Box::new(admitted),
            time: Some(time),
            pressed: true,
        };
        Ok((caller, origin))
    }

    /// Preserve native physical intent without dropping the signed session.
    /// Network, app and delegated-MCP servers never select this entrypoint.
    #[allow(
        clippy::significant_drop_tightening,
        reason = "the checked provider is a value moved into the answer, not a guard"
    )]
    pub fn certified_native_action_provider(
        self: &Arc<Self>,
        caller: &Caller,
        presentation: &[u8],
    ) -> Result<Arc<dyn ActionProvider + Send + Sync>, String> {
        let mut checked = (*self.checked_local_host(caller, presentation, false)?).clone();
        if checked.effective.is_foreign_device() {
            return Err("native action requires this device's person".into());
        }
        let person = caller
            .acting()
            .person_id()
            .ok_or("native action requires a person")?;
        let mut projection =
            Caller::local_person(person).in_workspace(&checked.admission.workspace);
        if let Some(lease) = caller.execution_lease() {
            projection = projection.in_execution(lease);
        }
        let certificate = self
            .native_local_person_certificate(&projection)?
            .ok_or("native device identity unavailable")?;
        if checked.admission.admitted.certificate.as_ref() != Some(&certificate) {
            let admitted = checked.admission.admitted.certificate.as_ref();
            tracing::debug!(
                same_device = admitted.map(|cert| cert.device_public_key) == Some(certificate.device_public_key),
                same_person = admitted.map(|cert| cert.user_public_key) == Some(certificate.user_public_key),
                admitted_issued_ns = admitted.map(|cert| cert.issued_at_ns),
                device_issued_ns = certificate.issued_at_ns,
                admitted_expires_ns = ?admitted.and_then(|cert| cert.expires_at_ns),
                device_expires_ns = ?certificate.expires_at_ns,
                admitted_label = admitted.map(|cert| cert.device_label.as_str()),
                device_label = %certificate.device_label,
                "native device certificate differs from the session's admission"
            );
            return Err("native device differs from original certified admission".into());
        }
        checked.admission.native_projection_verified = true;
        checked.effective = projection.clone();
        checked.native_projection = Some(projection);
        Ok(Arc::new(checked))
    }

    /// Retain the exact certificate owner for the native Jobs projection.
    /// Every read and control revalidates the original session admission.
    ///
    /// # Errors
    /// Refuses the same invalid or expired ownership as `certified_local_action_provider`.
    pub fn certified_action_lifecycle(
        self: &Arc<Self>,
        caller: &Caller,
        presentation: &[u8],
    ) -> Result<CertifiedActionLifecycle, String> {
        Ok(CertifiedActionLifecycle(self.checked_local_host(
            caller,
            presentation,
            false,
        )?))
    }

    fn checked_local_host(
        self: &Arc<Self>,
        caller: &Caller,
        presentation: &[u8],
        own_connection: bool,
    ) -> Result<Arc<CertifiedLocalActionProvider>, String> {
        // The caller is the person the certificate names, never an agent acting for them: an
        // agent's calls are its own run (`certified_agent_run`), decided as
        // the agent the workspace's record lists, and never on a person's admission, whichever
        // key presented it.
        if caller.acting().agent_id().is_some() {
            return Err("an agent acts in its own run, never on the person's admission".into());
        }
        // This api never falls back to the legacy wall clock during verification.
        self.registered_policy_time()?
            .ok_or("original policy clock unavailable")?;
        let workspace = caller
            .workspace()
            .ok_or("an exact admitted workspace is required")?;
        let admission = self.verify_action_caller(workspace, presentation)?;
        if admission.policy_time.is_none() {
            return Err("original policy clock unavailable".into());
        }
        let certificate = admission
            .admitted
            .certificate
            .as_ref()
            .ok_or("original certificate unavailable")?;
        acts_as_person(certificate)?;
        if caller.acting().person_id() != Some(admission.admitted.actor_key.as_str())
            || caller.user_public_key() != Some(&certificate.user_public_key)
            || caller.device_public_key() != Some(&certificate.device_public_key)
        {
            return Err("caller does not match the certified workspace admission".into());
        }
        // Never remove a caller's existing foreign-device restriction, and never
        // let an omitted caller flag erase the signed certificate's restriction.
        let effective = caller
            .clone()
            .from_foreign_device(caller.is_foreign_device() || certificate.capabilities.foreign);
        // The person on their own device's daemon connection: what the broker decides their
        // calls with is the person's own act.
        let effective = if own_connection {
            effective.on_own_connection()
        } else {
            effective
        };
        let provider = Arc::new(CertifiedLocalActionProvider {
            state: self.clone(),
            caller: caller.clone(),
            effective,
            admission,
            native_projection: None,
        });
        // The presentation was verified against current membership and
        // policy above, with this clock sample; only the lease is new.
        provider
            .check_lease(caller)
            .map_err(|error| error.to_string())?;
        Ok(provider)
    }
}

/// Owner-aware lifecycle access under an existing certified session.
#[derive(Clone)]
pub struct CertifiedActionLifecycle(Arc<CertifiedLocalActionProvider>);

impl CertifiedActionLifecycle {
    /// The owner this session's invocations are read and cancelled under: the
    /// person, or the agent their device delegated this session to. An
    /// admission that cannot name it reads nothing: never the person's.
    fn owner(&self) -> Option<super::InvocationOwner> {
        self.0.admission.owner().ok()
    }

    pub fn statuses(&self) -> Vec<(u64, tilo_actions::InvocationUpdate)> {
        let (Ok(_), Some(owner)) = (self.0.check(&self.0.caller), self.owner()) else {
            return Vec::new();
        };
        self.0
            .state
            .invocation_statuses_for_owner(super::invocation::Asking::Session(&owner))
            .into_iter()
            .filter(|(id, _)| self.status(*id).is_some())
            .collect()
    }

    /// Invocation `id`, when it is one this session's person or agent may cancel: one it started
    /// in this session's workspace, or one an agent of the person runs there.
    pub fn status(&self, id: u64) -> Option<tilo_actions::InvocationUpdate> {
        self.0.check(&self.0.caller).ok()?;
        let owner = self.owner()?;
        let (started, update) = self
            .0
            .state
            .owned_status(id, super::invocation::Asking::Session(&owner))?;
        self.permitted_job(id, update.invocation(), started)
            .then_some(update)
    }

    pub fn can_cancel(&self, id: u64) -> bool {
        self.status(id).is_some()
            && self.owner().is_some_and(|owner| {
                self.0
                    .state
                    .can_cancel_for_owner(id, super::invocation::Asking::Session(&owner))
            })
    }

    /// Answered once the request is durable: blocks the calling thread for
    /// that write, so never call it on the broker's loop.
    pub fn cancel(&self, id: u64) -> Result<(), String> {
        self.status(id)
            .ok_or("the invocation is unavailable in this session")?;
        let owner = self.owner().ok_or("the session cannot name its owner")?;
        self.0
            .state
            .request_cancellation_for_owner(id, super::invocation::Asking::Session(&owner))?
            .wait_blocking()
    }

    /// Whether job `id` is the invocation `owner` started under `invocation` in this session's
    /// workspace, as the journal keeps it.
    fn permitted_job(
        &self,
        id: u64,
        invocation: tilo_actions::InvocationId,
        owner: super::InvocationOwner,
    ) -> bool {
        let Ok(guard) = self.0.state.journal.lock() else {
            return false;
        };
        let Ok(Some(journal)) = guard.as_ref() else {
            return false;
        };
        let key = super::InvocationKey {
            host: journal.host(),
            workspace: self.0.admission.workspace.clone(),
            owner,
            invocation,
        };
        journal
            .lookup(&key)
            .ok()
            .flatten()
            .is_some_and(|row| row.wire_id == id)
    }
}

/// Existing signed personal-device admission, retained with its real execution
/// and original policy clock. No public constructor, serialized token, key,
/// device enrolment or account grant is exposed by this projection.
#[derive(Clone)]
pub struct CertifiedPersonContext {
    actor: String,
    device: String,
    checked: Arc<CertifiedLocalActionProvider>,
}
impl CertifiedPersonContext {
    pub fn actor(&self) -> &str {
        &self.actor
    }
    pub fn device(&self) -> &str {
        &self.device
    }
    pub fn revalidate(&self) -> Result<(), String> {
        self.checked
            .check(&self.checked.caller)
            .map(|_| ())
            .map_err(|_| "personal device admission unavailable".into())
    }
}
impl AppBrokerState {
    /// Project only an already admitted person's own workspace on a non-foreign
    /// device. This does not delegate account credentials or mint permissions.
    pub fn certified_person_context(
        self: &Arc<Self>,
        caller: &Caller,
        presentation: &[u8],
    ) -> Result<CertifiedPersonContext, String> {
        let checked = self.checked_local_host(caller, presentation, false)?;
        let certificate = checked
            .admission
            .admitted
            .certificate
            .as_ref()
            .ok_or("personal device certificate unavailable")?;
        let workspace = uuid::Uuid::parse_str(&checked.admission.workspace)
            .map_err(|_| "own workspace unavailable")?;
        if !collab_types::is_person_workspace(&certificate.user_public_key, &workspace)
            || checked.effective.is_foreign_device()
            || checked.admission.admitted.agent_id.is_some()
        {
            return Err(
                "native credentials require this person's own admitted device workspace".into(),
            );
        }
        let actor = checked.admission.admitted.actor_key.clone();
        let device = hex::encode(certificate.device_public_key);
        Ok(CertifiedPersonContext {
            actor,
            device,
            checked,
        })
    }
}

impl CertifiedLocalActionProvider {
    fn invocation_origin(&self) -> InvocationCaller {
        InvocationCaller::Certified {
            caller: Box::new(self.admission.clone()),
            foreign_restriction: self.effective.is_foreign_device(),
        }
    }

    /// The exact caller, its live execution, an accepting host and the
    /// original policy clock. No verification of the presentation.
    fn check_lease(&self, caller: &Caller) -> Result<(), ActionCallError> {
        if caller != &self.caller
            || caller.execution_id().is_none()
            || !caller.execution_is_live()
            || !self.state.is_accepting()
            || self.admission.policy_time.is_none()
        {
            return Err(ActionCallError::NotPermitted);
        }
        // Native ownership was acquired at admission. Lifecycle reads must not
        // resolve the device's identity files again; `check` below validates the
        // retained admission against current revocation and membership state.
        if self.native_projection.as_ref().is_some_and(|projection| {
            projection.execution_id().is_some() && !projection.execution_is_live()
        }) {
            return Err(ActionCallError::NotPermitted);
        }
        Ok(())
    }

    /// Whether `provider` is one this dispatch serves: a form that keeps the original dispatch
    /// and admission ownership, or a provider registered on this device, whose call the host's
    /// own admission decides under the application its registration names
    /// ([`AppBrokerState::invoke_registered`]).
    fn serves(&self, provider: &str, address: Option<&tilo_actions::ActionAddress>) -> bool {
        match address {
            None => certified_provider(provider) || self.state.registered(provider).is_some(),
            Some(address) => {
                certified_target(provider, address)
                    || self
                        .state
                        .answering(&tilo_actions::remote::RemoteActionTarget {
                            provider: provider.to_owned(),
                            address: address.clone(),
                        })
                        .is_some()
            }
        }
    }

    /// `page` with only the rows and providers this dispatch serves ([`Self::serves`]): a
    /// provider registered on this device lists what it offers here, as its calls are taken.
    fn certified_page(&self, page: CataloguePage) -> CataloguePage {
        certified_page(page, |provider| self.state.registered(provider).is_some())
    }

    /// [`Self::check_lease`], then the presentation verified again against
    /// current certificate, fleet, membership and policy.
    fn check(&self, caller: &Caller) -> Result<super::AdmittedJoinIdentity, ActionCallError> {
        self.check_lease(caller)?;
        self.state
            .current_action_caller(&self.admission)
            .map_err(|_| ActionCallError::NotPermitted)
    }
}

impl ActionProvider for CertifiedLocalActionProvider {
    /// Who is in the workspace, as its membership names them: the same
    /// roster the desktop's people panel draws, read for a caller this
    /// api admits.
    fn here(&self, caller: &Caller) -> Option<Vec<tilo_actions::remote::Here>> {
        self.check(caller).ok()?;
        self.state.here(&self.effective)
    }

    fn query(
        &self,
        caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        if let Err(error) = self.check(caller) {
            return Pending::ready(Err(error));
        }
        // Allow only apis that retain original ownership through application
        // dispatch or the host-side admission barrier.
        if query
            .provider
            .as_ref()
            .is_some_and(|provider| !self.serves(provider, query.target.as_ref()))
        {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        let mut answer = self.state.action_query_with_origin(
            &self.effective,
            Some(&self.invocation_origin()),
            &query,
        );
        // An answer this call produced is covered by the check above; one
        // that arrives later is checked again when it does.
        if let PendingPoll::Ready(page) = answer.poll_ready() {
            return Pending::ready(page.map(|page| self.certified_page(page)));
        }
        let (complete, pending) = tilo_actions::remote::pending();
        let provider = self.clone();
        answer.then(move |page| {
            let result = provider
                .check(&provider.caller)
                .and_then(|_| {
                    page.unwrap_or_else(|| {
                        Err(ActionCallError::Unavailable {
                            reason: "catalogue closed".into(),
                        })
                    })
                })
                .map(|page| provider.certified_page(page));
            complete.complete(result);
        });
        pending
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        if let Err(refused) = tilo_actions::appearance::refuse_here(&request) {
            return Pending::ready(Err(refused));
        }
        // A new application admission is queued onto the broker. Validate its
        // lease here, but verify live certificate/policy there, not twice across
        // an asynchronous boundary. Replies still verify here because they may
        // return retained private data without another dispatch.
        let deferred = self
            .state
            .remote_job(&self.effective, &request.invocation)
            .is_none();
        let admitted = if deferred {
            if let Err(error) = self.check_lease(caller) {
                return Pending::ready(Err(error));
            }
            self.admission.admitted.clone()
        } else {
            match self.check(caller) {
                Ok(admitted) => admitted,
                Err(error) => return Pending::ready(Err(error)),
            }
        };
        // A provider registered on this device — the shell's questions and windows, the host's
        // own steps — is called as any registered provider is, on the admission this api
        // retains for the call. Only a form neither it nor a registration knows is refused here.
        if !self.serves(&request.target.provider, Some(&request.target.address)) {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        match self
            .state
            .host_action_replay(&self.effective, &self.invocation_origin(), &request)
        {
            Ok(Some(receipt)) => return Pending::ready(Ok(receipt)),
            Err(error) => return Pending::ready(Err(error)),
            Ok(None) => {}
        }
        // Only lend a live admission to synchronous work. A newly queued
        // dispatch verifies its original ownership on the broker turn instead.
        let invoke = || {
            self.state.action_invoke_with_origin(
                &self.effective,
                None,
                None,
                Some(&self.invocation_origin()),
                &request,
            )
        };
        if deferred {
            invoke()
        } else {
            super::admission_memo::with_admitted_now(&self.admission, admitted, invoke)
        }
    }

    fn observe(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<InvocationState> {
        self.check(caller).ok()?;
        self.state.action_observe(&self.effective, id)
    }

    fn next_change(&self, caller: &Caller, id: &tilo_actions::InvocationId) -> Option<Pending<()>> {
        self.check(caller).ok()?;
        self.state
            .action_next_change(&self.effective, id, self.state.invocation_changes())
    }

    /// The next time something an admission decision reads may have changed, which is what the
    /// workspace's roster — its people's governance, its agents' grants, the fleet certifying
    /// them — is read from. `None` for the records: the apps keep them, and this broker is not
    /// told when one is written.
    fn changed(
        &self,
        caller: &Caller,
        scope: tilo_actions::remote::WatchScope,
    ) -> Option<Pending<Result<(), ActionCallError>>> {
        self.check(caller).ok()?;
        match scope {
            tilo_actions::remote::WatchScope::Records => None,
            tilo_actions::remote::WatchScope::Here => Some(self.state.policy_changed().map(Ok)),
        }
    }

    fn cancel(
        &self,
        caller: &Caller,
        id: &tilo_actions::InvocationId,
    ) -> tilo_actions::remote::Pending<Result<(), ActionCallError>> {
        let staged = self.check(caller).and_then(|_| {
            let owner = self
                .admission
                .owner()
                .map_err(|_| ActionCallError::NotPermitted)?;
            // What this connection asked is found by its own log; what an agent of the person
            // runs is found by its key, and the one rule decides whether they may stop it.
            let asking = super::invocation::Asking::Session(&owner);
            match self.state.remote_job(&self.effective, id) {
                Some(job) => self
                    .state
                    .request_cancellation_for_owner(job, asking)
                    .map_err(|reason| ActionCallError::NotCancellable { reason }),
                None => self
                    .state
                    .cancel_by_key(&self.admission.workspace, *id, asking),
            }
        });
        super::action_provider::answered_when_durable(staged)
    }
}

/// `page` without rows or providers outside this api.
fn certified_page(mut page: CataloguePage, registered: impl Fn(&str) -> bool) -> CataloguePage {
    let serves = |provider: &str| certified_provider(provider) || registered(provider);
    page.rows.retain(|row| serves(&row.provider));
    page.providers.retain(|provider| serves(&provider.provider));
    page
}

// Registered workspace services now all retain original host admission. The
// live dispatcher, not this syntactic provider check, resolves the descriptor.
fn certified_target(provider: &str, _address: &tilo_actions::ActionAddress) -> bool {
    certified_provider(provider)
}

// Only provider forms with preserved original dispatch/admission ownership.
// Workspace tokens are browsable, but their rows and requests need target checks.
fn certified_provider(provider: &str) -> bool {
    // This is only api classification. The action host independently looks
    // up the opaque token and revalidates its live registration/ownership.
    if provider.starts_with(super::canonical_route::PROVIDER_PREFIX) {
        return true;
    }
    matches!(
        provider,
        // The device's own answers, and the dispatch's own: the language's actions, and the
        // workspace's invocations its calls that wait for a person are answered in. Each is
        // admitted under the ownership the host retained for the call.
        tilo_server_protocol::device_tickets::PROVIDER
            | tilo_actions::remote::SERVER_ACCOUNT_PROVIDER
            | tilo_action_services::own_device::PROVIDER
            | tilo_actions::remote::ACTIONS_PROVIDER
            | tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER
    ) || provider.parse::<u64>().is_ok()
        || tilo_actions::remote::application_provider(provider).is_some()
        || super::launchable::is_launchable_provider(provider)
        // An app's record, named by its app and its path: the app's own dispatch decides it.
        || tilo_actions::remote::names_app(provider)
        || tilo_actions::remote::provider_workspace(provider).is_some()
}

#[cfg(test)]
mod device_person_tests {
    use super::super::provided::signed_test_support::Fixture;
    use std::sync::atomic::Ordering;

    /// A host with no session of its own is the device: the person stands there under this
    /// device's own certificate while the workspace admits it, and under nobody else's.
    #[test]
    fn the_person_stands_on_the_device_they_use_and_nowhere_else() {
        let fixture = Fixture::new(crate::services::ProcessServices::default(), true);
        let (_, own) = tilo_identity::trusted_device::current(&fixture.workspace).unwrap();
        fixture
            .state
            .current_native_person(&fixture.workspace, &own)
            .expect("the person stands under this device's own certificate");

        // A second person's certificate for this same device key, signed by their own root and
        // valid as a certificate, in a workspace that admits only the first person: the workspace
        // refuses it, so it stands for no one.
        let stranger = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let mut theirs = tilo_user_identity::DeviceCert {
            user_public_key: stranger.verifying_key().to_bytes(),
            ..own.clone()
        };
        tilo_user_identity::sign_device_cert(&mut theirs, &stranger).unwrap();
        tilo_user_identity::verify_device_cert(&theirs)
            .expect("the second person's certificate is a valid one of their own");
        assert_eq!(theirs.device_public_key, own.device_public_key);
        assert_ne!(theirs.user_public_key, own.user_public_key);
        assert_eq!(
            fixture
                .state
                .current_native_person(&fixture.workspace, &theirs),
            Err("device is no longer enrolled".to_owned()),
            "the workspace that admits only the first person refuses the second's certificate"
        );

        // The same certificate on a host that is another computer: that device's grant is not
        // this one's.
        fixture.authority.elsewhere.store(true, Ordering::SeqCst);
        assert!(
            fixture
                .state
                .current_native_person(&fixture.workspace, &own)
                .is_err(),
            "another computer's certificate stands for no one here"
        );
        fixture.authority.elsewhere.store(false, Ordering::SeqCst);

        // The workspace no longer admits the device: its person stands there no more.
        fixture.authority.revoked.store(true, Ordering::SeqCst);
        assert!(
            fixture
                .state
                .current_native_person(&fixture.workspace, &own)
                .is_err(),
            "a device the workspace stopped admitting stands for no one"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::remote::{CatalogueProvider, CatalogueRow, workspace_provider};
    use tilo_actions::{ActionAddress, ActionDescriptor};

    fn workspace_targets() -> (Vec<ActionAddress>, Vec<ActionAddress>) {
        (
            vec![
                ActionAddress::new("app.so.tilo.notes", "open"),
                ActionAddress::new("app.so.tilo.notes", "close"),
                ActionAddress::new(
                    tilo_automation::shortcut_resource_id("test-shortcut"),
                    tilo_automation::SHORTCUT_RUN_ACTION,
                ),
                ActionAddress::new("workspace", "grant"),
                ActionAddress::new("workspace", "preset.assign"),
                ActionAddress::new(crate::automation::LIBRARY_RESOURCE, "create"),
                ActionAddress::new(crate::automation::LIBRARY_RESOURCE, "list"),
                ActionAddress::new("keyboard-shortcuts", "list"),
                ActionAddress::new("keyboard-shortcut:show-overview", "rebind"),
            ],
            vec![],
        )
    }

    #[test]
    fn workspace_requests_leave_descriptor_resolution_to_the_live_dispatcher() {
        let provider = workspace_provider("workspace");
        assert!(certified_provider(&provider));
        let (allowed, blocked) = workspace_targets();
        for address in allowed {
            assert!(certified_target(&provider, &address), "{address:?}");
        }
        for address in blocked {
            assert!(!certified_target(&provider, &address), "{address:?}");
        }
        // A bare name is an app's provider, so one this device does not serve is named in a
        // token's form, which names no app.
        assert!(!certified_provider("untrusted:provider"));
        assert!(!certified_target(
            "untrusted:provider",
            &ActionAddress::new("app.so.tilo.notes", "open")
        ));
        assert!(certified_target("42", &ActionAddress::new("note", "edit")));
        // An app's record is a provider this device serves like its workspace: a key's call
        // reaches a built-in app's actions by the app and the record's path.
        assert!(certified_provider("so.tilo.chat"));
        assert!(certified_target(
            "so.tilo.chat",
            &ActionAddress::new("tl:so.tilo.chat:root", "send")
        ));
    }

    fn row(provider: &str, address: ActionAddress) -> CatalogueRow {
        CatalogueRow::for_action(
            provider,
            "test-app",
            ActionDescriptor {
                did: None,
                state: tilo_actions::ActionState::default(),
                semantic_identity: None,
                address,
                resource_kind: "test-resource".into(),
                resource_label: "Test resource".into(),
                action_label: "Test action".into(),
                keywords: Vec::new(),
                icon: None,
                description: None,
                locus: tilo_actions::ExecutionLocus::default(),
                kind: tilo_actions::OperationKind::Effect,
                contract: tilo_actions::ActionContract::view(),
                input: tilo_actions::InputSpec::None,
                params: Vec::new(),
                view: None,
            },
        )
    }

    #[test]
    fn workspace_page_keeps_registered_service_actions_and_resource_rows() {
        let provider = workspace_provider("workspace");
        let (allowed, blocked) = workspace_targets();
        let mut rows: Vec<_> = allowed
            .iter()
            .chain(&blocked)
            .cloned()
            .map(|address| row(&provider, address))
            .collect();
        let mut resource_only = row(&provider, ActionAddress::new("shortcuts", "list"));
        resource_only.action = None;
        rows.push(resource_only);
        rows.push(row("42", ActionAddress::new("note", "edit")));
        // A bare name is an app's provider (a record is called by its app and the path it
        // publishes, a3cc2d29bd2), so an unknown provider is one in a token's form, which names
        // no app: what this page must leave out.
        rows.push(row(
            "untrusted:provider",
            ActionAddress::new("note", "edit"),
        ));
        rows.push(row(
            "registered",
            ActionAddress::new("appearance", "set-dark-mode"),
        ));
        let providers = [provider.as_str(), "42", "untrusted:provider", "registered"]
            .into_iter()
            .map(|provider| CatalogueProvider {
                provider: provider.into(),
                app_id: "test-app".into(),
                workspace: "workspace".into(),
                document_id: String::new(),
                browsable: true,
                live: false,
            })
            .collect();
        let page = certified_page(
            CataloguePage {
                revision: "revision".into(),
                rows,
                providers,
                next_cursor: vec![1],
                ..CataloguePage::default()
            },
            |provider| provider == "registered",
        );
        assert_eq!(page.rows.len(), allowed.len() + 3);
        assert!(page.rows[allowed.len()].action.is_none());
        assert_eq!(
            page.rows[..allowed.len()]
                .iter()
                .map(|row| row.action.as_ref().unwrap().address.clone())
                .collect::<Vec<_>>(),
            allowed
        );
        // A provider this device registered lists what it offers; an unknown one does not.
        assert_eq!(
            page.rows[allowed.len() + 1..]
                .iter()
                .map(|row| row.provider.as_str())
                .collect::<Vec<_>>(),
            ["42", "registered"]
        );
        assert_eq!(
            page.providers
                .iter()
                .map(|p| p.provider.as_str())
                .collect::<Vec<_>>(),
            [provider.as_str(), "42", "registered"]
        );
        assert_eq!(page.revision, "revision");
        assert_eq!(page.next_cursor, [1]);
    }
}

/// What admits the person an agent's run acts for ([`AppBrokerState::certified_agent_run`]).
#[derive(Clone, Copy, Debug)]
pub enum AgentsPerson<'a> {
    /// The person's own signed workspace admission, which their device presented: the run's
    /// caller is them.
    Presented(&'a [u8]),
    /// The agent's key, as the link that carries its calls verified it: the run's caller is the
    /// agent the key is, and the key's certificate is the grant its person's root signed for it.
    Key(&'a tilo_user_identity::DeviceCert),
}

impl<'a> From<&'a [u8]> for AgentsPerson<'a> {
    fn from(presentation: &'a [u8]) -> Self {
        Self::Presented(presentation)
    }
}

/// That `certificate` may act as its person: any key but one that acts as an agent
/// ([`tilo_workspace_service::workspace_access::certified_agent`]), a key its person made for
/// their own programs included when its grant names an agent. Such a key is never its person,
/// whichever route presents it (a run's presentation, a page's evidence, a link).
fn acts_as_person(certificate: &tilo_user_identity::DeviceCert) -> Result<(), String> {
    match tilo_workspace_service::workspace_access::certified_agent(certificate)? {
        None => Ok(()),
        Some(_) => Err("an agent's key acts in its agent's own run, never as its person".into()),
    }
}
