//! The person's devices, as every device of theirs manages them through its daemon's `devices`
//! actions: [`RENAME`] and [`REVOKE`] are the ticket server's, which every device of
//! theirs answers alike, and [`UPDATE`] is carried out by the device it names.
//!
//! A call naming another device goes to that device as an ordinary action over the action service
//! between devices (`tilo-actions/1`), signed with this device's key. That device's copy of the
//! workspace admits it by the person's grants there, as it admits every provided action, and it
//! answers it itself ([`OnThisDevice`]).

use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use iroh::{EndpointAddr, EndpointId};
use serde_json::{Map, Value, json};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, InvocationReceipt,
    InvocationState, InvokeArgument, InvokeRequest, Pending, RemoteActionTarget,
};
use tilo_actions::{InvocationId, InvocationUpdate};
use tilo_device_identity::login::{
    APPROVE, PENDING, PROVIDER, RENAME, REPORTED, RESOURCE, REVOKE, UPDATE,
};
use tilo_lock::MutexRecover as _;
use tilo_peer_state::actions::{ActionService, NoActions};
use tilo_server_protocol::device_tickets;

use std::sync::Arc;

use crate::device::issuing::{Issuer, Role, Root};
use collab_types::signer::DeviceSigner;
use ed25519_dalek::SigningKey;
use futures_util::future::BoxFuture;
use iroh::Endpoint;
use tilo_desktop_model::WorkspaceId;
use tilo_device_identity::login::{Entry, Reached};
use tilo_user_identity::DeviceCert;
use tilo_workspace_service::workspaces::Workspaces;

use super::super::workspaces::ServiceWorkspaces;
use super::{RootSource, Tickets, catalogue_of, failed, plan_entry, server_entry, succeeded};

/// How long another device is given to answer what it was asked.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// What starts this device's update; `Err` says why it could not.
pub(crate) type UpdateStart = std::sync::Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

impl Tickets {
    /// Answer `action`, one of [`RENAME`], [`REVOKE`] and [`UPDATE`], asked with `args`.
    pub(super) async fn manage(&self, action: &str, args: &Value) -> Result<Value> {
        match action {
            RENAME => self.0.fleet.rename(args).await.map_err(anyhow::Error::msg),
            REVOKE => self.0.fleet.revoke(args).await.map_err(anyhow::Error::msg),
            UPDATE => self.update(args).await,
            _ => bail!("{action} is no action of the person's devices"),
        }
    }

    /// Hand `then`, for a call only the person's root signs, the record `workspace` keeps of the
    /// call `invocation` already, where it was handed on before: once it is read.
    pub(crate) fn root_only_call(
        &self,
        workspace: String,
        invocation: tilo_actions::InvocationId,
        then: impl FnOnce(Option<tilo_actions::remote::asked::KeptAsk>) + Send + 'static,
    ) {
        let workspaces = self.0.workspaces.clone();
        self.0.runtime.spawn(async move {
            let Some(workspaces) = workspaces else {
                return then(None);
            };
            then(
                workspaces
                    .copies()
                    .asked_record(&workspace, invocation)
                    .await,
            );
        });
    }

    /// Certify the key `args` names, for what they name, with the caller's root kept here.
    pub(super) fn certify_key(
        &self,
        args: &Value,
        root: super::super::signing::Rooted,
    ) -> Result<Value> {
        let answering = super::super::signing::Answering {
            device: self.this(),
            endpoint: Some(self.0.endpoint.addr()),
        };
        Ok(super::super::signing::certify_key(
            self.0.workspaces.as_ref(),
            args,
            root,
            &answering,
        )?)
    }

    /// This device's key.
    pub(super) fn this(&self) -> [u8; 32] {
        self.0.key.verifying_key().to_bytes()
    }

    /// The workspace this daemon serves, where it asks the person's other devices.
    async fn workspace(&self) -> Option<String> {
        let here = self.here().await;
        here.map(|here| here.workspace).or_else(|| {
            self.0
                .first
                .as_ref()
                .and_then(|first| first.get().map(str::to_owned))
        })
    }

    /// Update the device `args` names: this one here, another by asking it.
    async fn update(&self, args: &Value) -> Result<Value> {
        match device_tickets::device_in(args).map_err(anyhow::Error::msg)? {
            Some(device) if device != self.this() => {
                self.ask_device(device, (RESOURCE, UPDATE), args, None)
                    .await
            }
            _ => self.update_here(),
        }
    }

    /// Start this device's update, and say it runs.
    fn update_here(&self) -> Result<Value> {
        match self.0.update.get() {
            Some(start) => start(),
            None => start_update(),
        }
        .map_err(anyhow::Error::msg)?;
        Ok(json!({ "device": hex::encode(self.this()), "updating": true }))
    }

    /// Ask the person's device `device` `action` of `resource` with `args`, and `confirmation`
    /// where its person confirmed it, in this daemon's
    /// workspace, as this device: its answer, or why it gave none. `args` may name where it is
    /// reached (`at`, its endpoint as JSON), as a server's entry does.
    pub(super) async fn ask_device(
        &self,
        device: [u8; 32],
        (resource, action): (&str, &str),
        args: &Value,
        confirmation: Option<tilo_actions::remote::Confirmation>,
    ) -> Result<Value> {
        let workspace = self
            .workspace()
            .await
            .context("this device is in no workspace to reach its other devices from")?;
        let id = EndpointId::from_bytes(&device)
            .map_err(|_| anyhow!("{} is not a device key", hex::encode(device)))?;
        let named = args
            .get("at")
            .and_then(Value::as_str)
            .and_then(|at| serde_json::from_str::<EndpointAddr>(at).ok());
        let addr = named
            .or_else(|| self.0.reach.lock_recover().get(&device).cloned())
            .unwrap_or_else(|| EndpointAddr::new(id));
        let Value::Object(argument) = args.clone() else {
            bail!("a device action asks with its arguments");
        };
        let service = ActionService::new(self.0.key.clone(), std::sync::Arc::new(NoActions));
        let remote = std::sync::Arc::new(service.remote(&self.0.endpoint, &addr, &workspace));
        let request = InvokeRequest {
            asks: false,
            on_behalf_of: None,
            invocation: InvocationId::new(),
            target: RemoteActionTarget {
                provider: PROVIDER.to_owned(),
                address: tilo_actions::ActionAddress::new(resource, action),
            },
            argument: InvokeArgument::Json(argument),
            context: None,
            confirmation,
            revision: None,
            wait_ms: None,
            appearance: None,
            signed: None,
        };
        match remote.invoke_until_settled(request, ANSWER_WAIT).await {
            Some(Ok(InvocationUpdate::Succeeded { output, .. })) => {
                Ok(output.value.unwrap_or(Value::Null))
            }
            Some(Ok(InvocationUpdate::Failed { error, .. })) => bail!("{}", error.message),
            Some(Err(ActionCallError::Refused { reason })) => bail!("{reason}"),
            Some(Err(error)) => bail!("that device refused: {error:?}"),
            Some(Ok(_)) | None => {
                bail!("that device did not answer: it may be off or away from its network")
            }
        }
    }

    /// Start this device's updates with `start` rather than `tilo update`.
    #[cfg(test)]
    pub(crate) fn update_with(&self, start: UpdateStart) {
        let _ = self.0.update.set(start);
    }

    /// Reach the person's device `device` at `addr`, where no lookup finds it.
    #[cfg(test)]
    pub(crate) fn reach_at(&self, device: [u8; 32], addr: EndpointAddr) {
        self.0.reach.lock_recover().insert(device, addr);
    }
}

/// Start `tilo update` on this device, followed to its end in the log.
fn start_update() -> Result<(), String> {
    let mut child = std::process::Command::new("tilo")
        .args(["update", "--yes"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("`tilo update` could not start on this device: {error}"))?;
    std::thread::spawn(move || match child.wait() {
        Ok(status) if status.success() => tracing::info!("this device is updated"),
        Ok(status) => {
            tracing::warn!(%status, "this device's update failed: `tilo update` on it says why");
        }
        Err(error) => tracing::warn!(%error, "this device's update was not followed"),
    });
    Ok(())
}

/// What this device answers the person's other devices on its action service: the device
/// actions that are its own to carry out, and the calls about a ticket it serves, which the
/// device's one set of tickets answers ([`tilo_device_identity::new_device::Tickets`]). Their caller
/// was admitted by the workspace's grants before a request reaches it.
pub(crate) struct OnThisDevice(pub(crate) Tickets);

impl OnThisDevice {
    /// Why `caller` is refused what this device is to its person: another member's device, which
    /// a workspace this device holds admits by that workspace's grants, reaches neither the
    /// device's own actions nor the tickets that let a device in.
    fn refused(&self, caller: &Caller) -> Option<ActionCallError> {
        caller
            .user_public_key()
            .is_some_and(|person| *person != self.0.0.cert.user_public_key)
            .then(|| ActionCallError::Refused {
                reason: crate::personal_devices::Refusal::OtherPerson.reason(),
            })
    }

    fn keep(&self, invocation: InvocationId, update: InvocationUpdate) -> InvocationReceipt {
        let state = InvocationState::new(invocation, update);
        let receipt = state.receipt();
        self.0.0.calls.lock_recover().insert(invocation, state);
        receipt
    }
}

impl ActionProvider for OnThisDevice {
    fn serves(&self, provider: &str) -> bool {
        provider == PROVIDER
    }

    fn query(
        &self,
        _caller: &Caller,
        query: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(catalogue_of(&query, |action| {
            matches!(action, super::INFO | UPDATE | PENDING | APPROVE | REPORTED)
                || crate::device::keep::operations::ACTIONS.contains(&action)
        })))
    }

    /// Every device action as the catalogue describes it, those this device hands on to one
    /// that keeps the person's root among them: what a call of one that waits for the person
    /// keeps of its arguments is read from it, so a certificate this device asks for reaches
    /// that device whole.
    fn invocation(
        &self,
        address: &tilo_actions::ActionAddress,
        _argument: Option<&str>,
    ) -> Option<tilo_actions::api::ActionDescriptor> {
        super::described(address)
    }

    fn invoke(
        &self,
        caller: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        // The machine's controls decide their own callers: its person and the administrators of
        // the workspaces it serves alone.
        if request.target.address.resource != super::SERVER
            && let Some(refused) = self.refused(caller)
        {
            return Pending::ready(Err(refused));
        }
        // A ticket this device serves, shown to, approved by or reported to a device of the
        // person's: the device's tickets answer it, as they do on a device without a daemon.
        if tilo_device_identity::new_device::Tickets::answers_certified(&request) {
            return self
                .0
                .0
                .service
                .tickets()
                .certified_invoke(caller, &request);
        }
        let invocation = request.invocation;
        if let Some(state) = self.0.0.calls.lock_recover().get(&invocation) {
            return Pending::ready(Ok(state.receipt()));
        }
        let address = &request.target.address;
        let args = match &request.argument {
            InvokeArgument::Json(argument) => Value::Object(argument.clone()),
            _ => Value::Object(Map::new()),
        };
        // The machine's controls, to the person it belongs to and the administrators of the
        // workspaces it serves alone.
        if address.resource == super::SERVER {
            return self.0.control(&request, Some(caller.clone()));
        }
        // What this device is, to another device of its person's: how one that needs this device
        // (to ask the person on it) learns that it answers now.
        if address.resource == RESOURCE
            && address.action == super::INFO
            && caller.user_public_key() == Some(&self.0.0.cert.user_public_key)
        {
            let info = super::device_info(&self.0.0.place, &self.0.0.key);
            return Pending::ready(Ok(self.keep(invocation, succeeded(invocation, info))));
        }
        if address.resource != RESOURCE || address.action != UPDATE {
            return Pending::ready(Err(ActionCallError::UnknownAction));
        }
        let update = match device_tickets::device_in(&args) {
            Ok(Some(device)) if device != self.0.this() => {
                return Pending::ready(Err(ActionCallError::refused(
                    "this device carries out only what is asked of itself",
                )));
            }
            Ok(_) => match self.0.update_here() {
                Ok(value) => succeeded(invocation, value),
                Err(error) => failed(invocation, &format!("{error:#}")),
            },
            Err(error) => {
                return Pending::ready(Err(ActionCallError::refused(error)));
            }
        };
        Pending::ready(Ok(self.keep(invocation, update)))
    }

    fn observe(&self, caller: &Caller, id: &InvocationId) -> Option<InvocationState> {
        let state = self.0.0.calls.lock_recover().get(id).cloned();
        if let Some(state) = state {
            return Some(state);
        }
        self.0.0.service.tickets().certified_observe(caller, id)
    }

    fn cancel(&self, _caller: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Err(match self.0.0.calls.lock_recover().get(id) {
            Some(_) => ActionCallError::NotCancellable {
                reason: "an update, once started, runs to its end".into(),
            },
            None => ActionCallError::UnknownInvocation,
        }))
    }
}

/// This device, as the person's devices are added, named and revoked from it: its key, the
/// person's root when it holds it, the server it enters through (once it knows one), and the
/// workspace service a certified computer's entry is written through.
pub(super) struct Fleet {
    pub key: SigningKey,
    pub cert: DeviceCert,
    pub endpoint: Endpoint,
    /// Where this device enters its person's workspaces, once it knows a server of theirs.
    pub home: Option<Arc<super::super::home::Home>>,
    pub root: RootSource,
    /// The person's workspace here: on a computer no ticket made, the one a computer it adds
    /// enters. `None` where this computer holds none another computer can enter.
    pub first: Option<Arc<super::super::first_workspace::FirstWorkspace>>,
    pub workspaces: Option<Arc<ServiceWorkspaces>>,
    pub service: ActionService,
}

impl Fleet {
    /// Where a computer this device adds enters: the server this device enters through when this
    /// device currently reaches it (or holds no copy of the person's workspace itself); otherwise,
    /// when this device holds the person's workspace locally, this daemon's own endpoint; or, on
    /// one no ticket made, the person's workspace here through this daemon's endpoint. A computer
    /// that holds no copy of it adds nobody.
    async fn entered(&self) -> Result<Entry, String> {
        if let Some(home) = &self.home
            && let Some(here) = home.get().await
        {
            if let Some(service) = &self.workspaces
                && service.session().is_none()
                && tilo_workspace_service::workspaces::person_workspace::holds_person_workspace(
                    service.copies(),
                )
                .await
            {
                let workspace = tilo_workspace_service::workspaces::person_workspace::workspace_id(
                    service.copies(),
                );
                let name = WorkspaceId::parse(&workspace)
                    .and_then(|id| service.workspace(id))
                    .map(|described| described.name)
                    .unwrap_or_default();
                let server_cert = service.copies().device_cert().clone();
                return Ok(tilo_api::daemon::enter::founded_entry(
                    &self.endpoint,
                    reached_here(&self.endpoint),
                    (workspace, name),
                    server_cert,
                ));
            }
            return tilo_api::daemon::enter::login_entry(&here);
        }
        let first = self.first.as_ref().ok_or_else(|| {
            "This computer holds no workspace another computer can enter.".to_owned()
        })?;
        // A computer enters the workspace this device holds, never a settling of it: a ticket is
        // issued with the workspace here, whatever its apps are still installing.
        let workspace = first.held().await?;
        let name = self
            .workspaces
            .as_ref()
            .zip(WorkspaceId::parse(&workspace))
            .and_then(|(workspaces, id)| workspaces.workspace(id))
            .map(|described| described.name)
            .unwrap_or_default();
        // The session a computer enters over proves the certificate the workspace service
        // serves under: the device's own, whose one key its service signs with.
        let server_cert = self.workspaces.as_ref().map_or_else(
            || self.cert.clone(),
            |service| service.copies().device_cert().clone(),
        );
        Ok(tilo_api::daemon::enter::founded_entry(
            &self.endpoint,
            reached_here(&self.endpoint),
            (workspace, name),
            server_cert,
        ))
    }
}

/// Where `endpoint` reaches `cert`'s, as a server this device takes in answers there: from its
/// own view, and none where it knows no address of it — the entry then keeps the server's key
/// alone, as one that has not started yet is entered.
async fn reached_of(endpoint: &Endpoint, cert: &DeviceCert) -> Option<iroh::EndpointAddr> {
    tilo_workspace_service::workspaces::servers::reached(endpoint, &cert.device_public_key)
        .await
        .ok()
}

/// Whether `ip` is the link-local kind a neighbour may reach and a network usually cannot.
fn link_local(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => ip.is_link_local(),
        std::net::IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

/// The address a ticket or login entry names for this device: where it published itself and each
/// of this host's interfaces at its port, never loopback and link-local only when there is no
/// other, so a computer beside it dials it directly instead of waiting for a relay.
fn reached_here(endpoint: &Endpoint) -> Reached {
    let mut reached = tilo_api::daemon::enter::reached_of(&endpoint.addr());
    if let Some(port) = endpoint
        .bound_sockets()
        .first()
        .map(std::net::SocketAddr::port)
    {
        let mut addrs: Vec<_> = if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .map(|interface| std::net::SocketAddr::new(interface.addr.ip(), port))
            .filter(|address| !address.ip().is_loopback())
            .collect();
        if addrs.iter().any(|address| !link_local(address.ip())) {
            addrs.retain(|address| !link_local(address.ip()));
        }
        let known: std::collections::BTreeSet<_> = reached.direct.iter().copied().collect();
        reached
            .direct
            .extend(addrs.into_iter().filter(|address| !known.contains(address)));
    }
    reached
}

impl Issuer for Fleet {
    fn serving(&self) -> Result<(Reached, ActionService), String> {
        Ok((reached_here(&self.endpoint), self.service.clone()))
    }

    fn device(&self) -> Result<(DeviceCert, Arc<dyn DeviceSigner>), String> {
        Ok((self.cert.clone(), Arc::new(self.key.clone())))
    }

    fn root(&self) -> Result<Option<Root>, String> {
        // The call runs as the account that made it: their root signs it where this computer
        // keeps it, and the device's own root answers what the person it serves asks.
        if let Some(person) = super::super::services::root_caller() {
            let record =
                super::super::services::root_record_for_person(person).map_err(|error| {
                    format!("this computer keeps no root of this person's: {error}")
                })?;
            return tilo_identity::store::load_from_path(record)
                .map(|root| Some(Arc::new(root) as Root))
                .map_err(|error| error.to_string());
        }
        (self.root)()
            .map(|root| root.map(|root| Arc::new(root) as Root))
            .map_err(|error| format!("{error:#}"))
    }

    fn entry(&self) -> BoxFuture<'_, Result<Entry, String>> {
        Box::pin(self.entered())
    }

    /// A member device asks its host to write the entry, through its session; one that holds the
    /// person's Servers workspace writes it itself.
    fn admit<'a>(
        &'a self,
        role: &'a Role,
        cert: &'a DeviceCert,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let service = self.workspaces.as_ref().ok_or_else(|| {
                "this computer holds no workspace service to take a computer in".to_owned()
            })?;
            let session = service.session();
            match role {
                // Entered where this device reaches it, as the exchange runs: the address is
                // this device's own view of the server, never one the server claims.
                Role::Server => {
                    let reached = reached_of(&self.endpoint, cert).await;
                    server_entry(service.copies(), (session.as_ref(), cert), reached).await
                }
                Role::Plan(plan) => {
                    plan_entry(service.copies(), session.as_ref(), plan, cert).await
                }
            }
        })
    }

    fn servers(&self) -> Option<Workspaces> {
        self.workspaces
            .as_ref()
            .map(|service| service.copies().clone())
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a fixture that cannot start is the test's failure"
)]
mod tests {
    use super::*;
    use tilo_workspace_service::workspaces::{person_workspace, servers};

    /// The entry the person's servers keep of `key`, as the exchange wrote it.
    async fn entry_of(workspaces: &Workspaces, key: &SigningKey) -> Option<servers::Server> {
        servers::read(workspaces)
            .await
            .expect("the person's servers read")
            .servers
            .get(&tilo_resource::Id::from_raw(hex::encode(
                key.verifying_key().to_bytes(),
            )))
            .cloned()
    }

    /// A server a ticket takes in is entered among the person's servers where this device
    /// reaches it, as `server.admit` enters it, and taking it in again writes nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_server_taken_in_is_entered_where_this_device_reaches_it() {
        let (issuer, directory, issuer_key, issuer_cert, _daemon) =
            crate::device::workspaces::ServiceWorkspaces::test_of_person().await;
        let person = issuer_cert.user_public_key;
        person_workspace::found_named_by_the_fixture(issuer.copies())
            .await
            .expect("the person's own workspace is founded");
        let root = (super::super::super::ticket_tests::root_in(directory.path().to_path_buf()))()
            .expect("the person's root is kept")
            .expect("the person's root is there");
        let server_key =
            SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
        let mut server_cert = DeviceCert {
            user_public_key: person,
            device_public_key: server_key.verifying_key().to_bytes(),
            device_label: "attic".to_owned(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: tilo_clock::unix_now_ns().saturating_sub(1_000_000_000),
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut server_cert, &root)
            .expect("the person's root signs a server's certificate");
        // This device answers a join on its endpoint, as a daemon serves one, and the server's
        // endpoint reached it as the exchange that admits it does.
        let _served =
            super::super::super::ticket_tests::serve(&issuer, issuer.copies().action_service());
        let server_endpoint = super::super::super::ticket_tests::endpoint(&server_key).await;
        let _joined = server_endpoint
            .connect(
                issuer.endpoint().addr(),
                tilo_delivery_protocol::workspace_join::WORKSPACE_JOIN_ALPN,
            )
            .await
            .expect("the server reaches this device");
        // The address is discovered just after the handshake, as it is by the time a join's
        // challenge and proof have gone over the connection.
        let mut reached = None;
        for _ in 0..100 {
            if let Some(named) = reached_of(&issuer.endpoint(), &server_cert)
                .await
                .filter(|named| named.ip_addrs().next().is_some())
            {
                reached = Some(named);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let reached = reached.expect("this device learned where the server is reached");
        let fleet = Fleet {
            key: issuer_key,
            cert: issuer_cert,
            endpoint: issuer.endpoint(),
            home: None,
            root: super::super::super::ticket_tests::root_in(directory.path().to_path_buf()),
            first: None,
            workspaces: Some(Arc::clone(&issuer)),
            service: issuer.copies().action_service(),
        };
        fleet
            .admit(&Role::Server, &server_cert)
            .await
            .expect("the server is taken in among the person's servers");
        let entry = entry_of(issuer.copies(), &server_key)
            .await
            .expect("the server is entered among the person's servers");
        let named: iroh::EndpointAddr =
            serde_json::from_str(&entry.endpoint).expect("the entry names an endpoint");
        assert_eq!(
            named, reached,
            "the entry names where this device reaches it, not what the server claims"
        );
        let before = servers::read(issuer.copies())
            .await
            .expect("the person's servers read");
        fleet
            .admit(&Role::Server, &server_cert)
            .await
            .expect("the server is taken in again");
        assert_eq!(
            servers::read(issuer.copies())
                .await
                .expect("the person's servers read"),
            before,
            "a server already taken in writes nothing a second time"
        );
    }

    /// When a device holds the person's workspace locally and has no live session to its remote
    /// home server, a computer it adds enters through this device itself rather than the
    /// unreachable remote home.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn unreachable_home_falls_back_to_issuer_when_issuer_holds_person_workspace() {
        let (issuer, directory, issuer_key, issuer_cert, _daemon) =
            crate::device::workspaces::ServiceWorkspaces::test_of_person().await;
        let person = issuer_cert.user_public_key;
        person_workspace::found_named_by_the_fixture(issuer.copies())
            .await
            .expect("the person's own workspace is founded");
        let root = (super::super::super::ticket_tests::root_in(directory.path().to_path_buf()))()
            .expect("the person's root is kept")
            .expect("the person's root is there");
        let away_key =
            SigningKey::generate(&mut getrandom::rand_core::UnwrapErr(getrandom::SysRng));
        let mut away_cert = DeviceCert {
            user_public_key: person,
            device_public_key: away_key.verifying_key().to_bytes(),
            device_label: "away-cloud".to_owned(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: tilo_clock::unix_now_ns().saturating_sub(1_000_000_000),
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut away_cert, &root)
            .expect("the person's root signs the away server's certificate");
        let away_id = iroh::PublicKey::from_bytes(&away_cert.device_public_key)
            .expect("away server key is a valid iroh public key");
        let away_login = tilo_device_identity::login::Device {
            site: "https://tilo.sh/".to_owned(),
            host_origin: "https://tilo.sh".to_owned(),
            workspace: person_workspace::workspace_id(issuer.copies()),
            workspace_name: None,
            agent: "Your agent".to_owned(),
            cert: issuer_cert.clone(),
            server_cert: away_cert.clone(),
            server_address: Some(tilo_device_identity::login::ServerAddress {
                relay_url: Some("https://live-eu1.tilo.sh/".to_owned()),
                endpoint_addr: iroh::EndpointAddr::new(away_id),
                web: None,
            }),
        };
        let home = Arc::new(crate::device::home::Home::new(
            Arc::clone(&issuer),
            issuer_cert.clone(),
            Some(away_login),
        ));
        let fleet = Fleet {
            key: issuer_key,
            cert: issuer_cert.clone(),
            endpoint: issuer.endpoint(),
            home: Some(home),
            root: super::super::super::ticket_tests::root_in(directory.path().to_path_buf()),
            first: None,
            workspaces: Some(Arc::clone(&issuer)),
            service: issuer.copies().action_service(),
        };
        assert!(
            issuer.session().is_none(),
            "fixture has no live session to the unreachable remote home"
        );
        let entry = fleet
            .entered()
            .await
            .expect("issuer holding the person's workspace provides an entry");
        assert_eq!(
            entry.server_cert.device_public_key,
            issuer.copies().device_cert().device_public_key,
            "entry names the issuing device, not the unreachable remote home"
        );
        assert_eq!(
            entry.workspace,
            person_workspace::workspace_id(issuer.copies()),
            "entry names the person's workspace held locally"
        );
    }
}
