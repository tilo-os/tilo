//! An agent of this login working on another of the person's devices: a `--connect --device`
//! client is served MCP here, and every request it makes goes to that device over the one action
//! frame between devices, signed by the agent's own key this device made for it
//! ([`tilo_app_host::agents::agent_keys`]). The device that answers checks the signature
//! as that agent's, for the person, under the agent's grants there. The desktop session and the
//! device's daemon serve such clients alike.

use std::sync::{Arc, Weak};
use std::time::Duration;
use tilo_socket::Stream;

use collab_types::signer::DeviceSigner;
use iroh::{EndpointAddr, EndpointId};
use tilo_app_host::agents::agent_keys::{AgentKeys, AgentSigner, Signed};
use tilo_server_protocol::WorkspaceId;
use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert, RevocationList};

use crate::device::services::{Daemon, MCP_CLIENT};
use crate::i18n::{t, t_args};

/// How long a forwarded client's connection to the device may take to open.
const CONNECT_DEADLINE: Duration = Duration::from_secs(20);

/// What a host knows of where the person's other devices are.
pub trait Whereabouts: Send + Sync {
    /// The workspaces this device holds, whose rosters name the person's devices.
    fn workspaces(&self) -> Vec<String>;

    /// Where the device `id` is reached.
    fn addr(&self, id: EndpointId) -> EndpointAddr {
        EndpointAddr::new(id)
    }

    /// The device endpoint that already knows how to reach its peers.
    /// The agent dials separately, under its own key.
    fn discovery(&self) -> Option<iroh::Endpoint> {
        None
    }

    /// The certificates `workspace`'s roster keeps here: its members as this device holds them.
    fn devices(&self, workspace: &str) -> Vec<DeviceCert>;
}

/// A route is a hint for the exact endpoint in the person's roster. Neither
/// an address nor a discovery result can select a different device.
async fn route(places: &dyn Whereabouts, id: EndpointId) -> Option<EndpointAddr> {
    use futures_util::StreamExt as _;
    let given = places.addr(id);
    if given.id != id {
        return None;
    }
    if !given.is_empty() {
        return Some(given);
    }
    let here = places.discovery()?;
    let known = tilo_workspace_service::workspaces::servers::reached(&here, id.as_bytes())
        .await
        .ok()?;
    if !known.is_empty() {
        return Some(known);
    }
    // The endpoint an agent opens has no discovery of its own. Ask the
    // device's configured lookups when it has not reached this peer yet.
    let results = here.address_lookup().ok()?.resolve(id);
    tokio::pin!(results);
    while let Some(result) = results.next().await {
        let Ok(Ok(item)) = result else { continue };
        let found = item.into_endpoint_addr();
        if found.id == id && !found.is_empty() {
            return Some(found);
        }
    }
    None
}

/// The person's other devices, as this device asks them over the one action frame between
/// devices.
#[derive(Clone)]
pub struct OtherDevices(Arc<Inner>, Arc<Source>);

/// Authority belongs to the local endpoint or the program its shell admitted.
/// A stdio relay cannot identify the program on the other end of its stdin.
pub(crate) enum Sender {
    Client,
    Login(String),
    Program(runtime_collab::wire::shell::VouchedProgram),
}

struct Source {
    daemon: Weak<Daemon>,
    sender: Sender,
}

struct ForwardAgent {
    id: String,
    name: String,
    signer: AgentSigner,
}

impl ForwardAgent {
    /// The certificate on the wire must prove exactly the actor this
    /// connection was admitted as. A personal or server key never does.
    fn signing(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Result<(DeviceCert, Arc<dyn DeviceSigner>), String> {
        let (cert, key) = self.signer.signing().map_err(|_| t("other-devices-key"))?;
        let selected = WorkspaceId::parse(workspace).ok_or_else(|| t("other-devices-workspace"))?;
        let matches = match &cert.capabilities.agent {
            Some(scope @ (AgentScope::Workspace(_) | AgentScope::AllWorkspaces)) => {
                tilo_member_types::is_key_agent(&self.id, &cert.device_public_key)
                    && scope.reaches(workspace)
            }
            Some(AgentScope::Agent(_)) => {
                let scope = AgentScope::agent_in(*selected.as_uuid().as_bytes(), &self.id);
                cert.capabilities == DeviceCapabilities::agent_grant(scope)
                    && tilo_member_types::key_of_agent(&self.id).is_none()
            }
            _ => false,
        };
        if !matches
            || cert.capabilities.server_key
            || cert.user_public_key != *person
            || cert.device_public_key != key.device_public_key()
            || tilo_user_identity::verify_device_cert_at(&cert, tilo_clock::unix_now_ns()).is_err()
        {
            return Err(t("other-devices-key"));
        }
        Ok((cert, key))
    }
}

struct Inner {
    /// The runtime the connection to the other device opens on.
    runtime: tokio::runtime::Handle,
    /// The person this device is, and its own key.
    whose: ([u8; 32], [u8; 32]),
    /// The person's revocations, as this device reads them.
    revocations: RevocationList,
    /// The keys this device makes for its person's agents.
    keys: Arc<dyn AgentKeys>,
    places: Arc<dyn Whereabouts>,
}

impl OtherDevices {
    /// Ask on `runtime` as the device `this` of `person`, through keys `keys` makes for the
    /// person's agents, reaching devices where `places` says.
    #[must_use]
    pub fn new(
        runtime: tokio::runtime::Handle,
        (person, this): ([u8; 32], [u8; 32]),
        revocations: RevocationList,
        keys: Arc<dyn AgentKeys>,
        places: Arc<dyn Whereabouts>,
    ) -> Self {
        Self(
            Arc::new(Inner {
                runtime,
                whose: (person, this),
                revocations,
                keys,
                places,
            }),
            Arc::new(Source {
                daemon: Weak::new(),
                sender: Sender::Client,
            }),
        )
    }

    pub(crate) fn for_endpoint(self, daemon: &Arc<Daemon>, sender: Sender) -> Self {
        Self(
            self.0,
            Arc::new(Source {
                daemon: Arc::downgrade(daemon),
                sender,
            }),
        )
    }

    /// A device that joined by ticket has just the one retained agent grant.
    /// The grant is checked against this device's login key again by `AgentSigner`.
    fn login_agent(&self, workspace: &str) -> Result<String, String> {
        use tilo_device_identity::login;
        let place = login::Place::here(tilo_api::calls::device_keys())
            .map_err(|_| t("other-devices-login"))?;
        let entry = login::kept_entry(&place).ok_or_else(|| t("other-devices-login"))?;
        if (entry.cert.user_public_key, entry.cert.device_public_key) != self.0.whose
            || entry.agent.is_empty()
            || entry.workspace != workspace
        {
            return Err(t("other-devices-workspace"));
        }
        Ok(entry.agent)
    }

    fn agent(
        &self,
        workspace: &str,
        hello: &tilo_mcp::session_api::Hello,
    ) -> Result<ForwardAgent, String> {
        if hello
            .request
            .pointer(tilo_mcp::session_api::WORKSPACE)
            .is_some_and(|value| value.as_str() != Some(workspace))
        {
            return Err(t("other-devices-workspace-changed"));
        }
        if let Some(key) = &hello.key {
            if matches!(self.1.sender, Sender::Program(_)) {
                return Err(t("other-devices-key-changed"));
            }
            let daemon = self
                .1
                .daemon
                .upgrade()
                .ok_or_else(|| t("other-devices-key"))?;
            let (key, cert) = daemon
                .checked_agent_key(key, workspace)
                .map_err(|_| t("other-devices-key"))?;
            // Only a key granted to itself is an independent client identity.
            return Ok(ForwardAgent {
                id: tilo_member_types::key_agent_id(&cert.device_public_key),
                name: cert.device_label.clone(),
                signer: AgentSigner::held(workspace, cert, key)
                    .map_err(|_| t("other-devices-key"))?,
            });
        }
        let person = self.0.whose.0;
        let (identity, name) = match &self.1.sender {
            Sender::Program(program) => {
                let path = program
                    .exe
                    .to_str()
                    .filter(|_| program.exe.is_absolute())
                    .ok_or_else(|| t("other-devices-program"))?;
                if program.workspace.as_deref() != Some(workspace)
                    || !program
                        .session
                        .as_deref()
                        .is_some_and(tilo_broker_core::services::is_agent_session)
                    || (!self.0.keys.keeps_root(person) && self.login_agent(workspace)? != path)
                {
                    return Err(t("other-devices-program"));
                }
                let label = program
                    .exe
                    .file_name()
                    .and_then(|file| file.to_str())
                    .ok_or_else(|| t("other-devices-program"))?;
                (path.to_owned(), label.to_owned())
            }
            Sender::Client | Sender::Login(_) => {
                let client = if self.0.keys.keeps_root(person) {
                    match &self.1.sender {
                        Sender::Login(name) => name.clone(),
                        _ => MCP_CLIENT.to_owned(),
                    }
                } else {
                    self.login_agent(workspace)?
                };
                let label = std::path::Path::new(&client)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&client)
                    .to_owned();
                (client, label)
            }
        };
        let id = tilo_actions::remote::device_agent_id(&person, &identity);
        let (signer, _) = AgentSigner::grant(
            Arc::clone(&self.0.keys),
            workspace,
            (&id, &name),
            &hex::encode(person),
        )
        .map_err(|reason| match reason.as_str() {
            tilo_app_host::agents::agent_keys::REVOKED => t("other-devices-revoked"),
            tilo_app_host::agents::agent_keys::KEEPS_NO_ROOT => t("other-devices-login"),
            _ => t("other-devices-key"),
        })?;
        Ok(ForwardAgent { id, name, signer })
    }

    /// Serve `stream`, a client of this login that asked to work on the device `forward` names
    /// as the person's agent: MCP here, every request it makes sent to that device as an ordinary
    /// action frame signed by the agent's own key this device made, and decided there. Refused,
    /// with why, where no device of the person's goes by that name. Blocks the calling thread,
    /// which must not be one of the runtime's.
    pub fn serve_forward(&self, stream: Stream, forward: &tilo_mcp::devices::Forward) {
        self.serve(stream, forward, None);
    }

    pub(crate) fn serve(
        &self,
        mut stream: Stream,
        forward: &tilo_mcp::devices::Forward,
        held: Option<&crate::daemon::HeldConnection>,
    ) {
        let (device, workspace) = match self.target(forward) {
            Ok(target) => target,
            Err(reason) => {
                tracing::info!(device = %forward.device, %reason, "MCP server: a client is not carried to another device");
                tilo_mcp::devices::refuse_forward(stream, reason);
                return;
            }
        };
        let watching = if matches!(self.1.sender, Sender::Program(_)) {
            let (Ok(run), Ok(end)) = (tilo_socket::peer::Pinned::of(&stream), stream.try_clone())
            else {
                return tilo_mcp::devices::refuse_forward(stream, t("other-devices-ended"));
            };
            let (until, done) = tokio::sync::oneshot::channel::<()>();
            self.0.runtime.spawn(async move {
                tokio::select! {
                    () = run.exited() => {
                        let _ = end.shutdown(std::net::Shutdown::Both);
                    }
                    _ = done => {}
                }
            });
            Some(until)
        } else {
            None
        };
        if let Err(error) = tilo_mcp::devices::open_forward(&mut stream) {
            tilo_failure::ignored!(
                "a client that left before it was carried needs no answer",
                tracing::debug!(%error, "MCP server: the client left before it was carried")
            );
            return;
        }
        let person = self.0.whose.0;
        let mut opened = None;
        let served = tilo_mcp::session_api::serve_as(stream, None, |hello, connected| {
            let agent = self.agent(&workspace, hello)?;
            let (agent_cert, agent_signer) = agent.signing(&person, &workspace)?;
            let ForwardAgent { id, name, signer } = agent;
            if let Some(held) = held {
                held.acts_as(person, agent_cert.device_public_key, None);
            }
            if let Some(reason) = signer.revoked() {
                return Err(if reason == tilo_app_host::agents::agent_keys::REVOKED {
                    t("other-devices-revoked")
                } else {
                    t("other-devices-key")
                });
            }
            if !connected() {
                return Err(t("other-devices-ended"));
            }
            let session = self.0.runtime.block_on(self.open(
                device,
                &workspace,
                &name,
                agent_cert,
                agent_signer,
            ))?;
            // Every call the agent's tools make is signed by the agent's own key here, and
            // carried to the device as it was signed: the device decides it as that agent's.
            let mut server = tilo_mcp::McpServer::for_agent(
                Signed::new(session.actions.clone(), Some(signer)),
                workspace.clone(),
                &id,
                &hex::encode(person),
            )
            .agent_named(&name);
            if let Sender::Program(program) = &self.1.sender
                && let Some(session) = &program.session
            {
                server = server.with_agent_session(session.clone());
            }
            opened = Some(session);
            Ok(server)
        });
        drop(watching);
        if let Some(session) = opened {
            session.device.close();
        }
        if let Err(error) = served {
            tilo_failure::ignored!(
                "a client that disconnected needs no answer",
                tracing::debug!(%error, "MCP server: the carried client disconnected")
            );
        }
    }

    /// Open the connection to `device` and make it the run of the agent `client`, in
    /// `workspace`: the session is the agent's own device there, so every request it makes is
    /// signed by the agent's key this device made for it, and the device admits it as that
    /// agent's for the person, under the agent's grants there.
    async fn open(
        &self,
        device: [u8; 32],
        workspace: &str,
        client: &str,
        agent_cert: DeviceCert,
        agent_signer: Arc<dyn DeviceSigner>,
    ) -> Result<Arc<ForwardSession>, String> {
        let id = EndpointId::from_bytes(&device).map_err(|_| t("other-devices-unavailable"))?;
        let workspace_id =
            WorkspaceId::parse(workspace).ok_or_else(|| t("other-devices-workspace"))?;
        let server_cert = self
            .others_in(workspace)
            .into_iter()
            .find(|certificate| certificate.device_public_key == device)
            .ok_or_else(|| t("other-devices-unavailable"))?;
        let opened = tokio::time::timeout(CONNECT_DEADLINE, async {
            let address = route(self.0.places.as_ref(), id)
                .await
                .ok_or_else(|| t("other-devices-unreachable"))?;
            let config = tilo_session_client::PeerConfig {
                host: tilo_server_client::host::ServerAddress::at(address),
                cert: agent_cert,
                server_cert,
                revocations: self.0.revocations.clone(),
                entering: None,
            };
            let session = tilo_session_client::device::Device::over(config, agent_signer, client);
            session
                .enter_workspace(workspace, client)
                .await
                .map_err(|refusal| refusal.to_string())?;
            tilo_session_client::device::session_as_agent(session.session(), client)
                .await
                .map_err(|reason| t_args("other-devices-refused", &[("reason", reason.into())]))?;
            Ok::<_, String>(session)
        })
        .await
        .map_err(|_| t("other-devices-unreachable"))??;
        let actions = opened.actions(workspace_id);
        Ok(Arc::new(ForwardSession {
            device: opened,
            actions,
        }))
    }

    /// The device `forward` names and the workspace the agent works in there: the one it names,
    /// else the one of this device's workspaces that device is in. A device is named by its name
    /// or its key.
    fn target(&self, forward: &tilo_mcp::devices::Forward) -> Result<([u8; 32], String), String> {
        let asked = forward.device.trim();
        let workspace = match &self.1.sender {
            Sender::Program(program) => {
                let workspace = program
                    .workspace
                    .as_deref()
                    .ok_or_else(|| t("other-devices-program"))?;
                if forward
                    .workspace
                    .as_deref()
                    .is_some_and(|named| named != workspace)
                {
                    return Err(t("other-devices-workspace-changed"));
                }
                Some(workspace)
            }
            _ => forward.workspace.as_deref(),
        };
        let key = tilo_failure::ignored!(
            "a device named by its name is not a key",
            hex::decode(asked).ok()
        )
        .and_then(|key| <[u8; 32]>::try_from(key).ok());
        let workspaces = match workspace {
            Some(workspace) => vec![workspace.to_owned()],
            None => self.0.places.workspaces(),
        };
        let mut found = Vec::new();
        let mut known = std::collections::BTreeSet::new();
        for workspace in workspaces {
            for device in self.others_in(&workspace) {
                let name = tilo_mcp::devices::device_name(&device);
                if key.map_or_else(
                    || name.eq_ignore_ascii_case(asked),
                    |key| key == device.device_public_key,
                ) {
                    found.push((device.device_public_key, workspace.clone()));
                }
                known.insert(name);
            }
        }
        match found.as_slice() {
            [one] => Ok(one.clone()),
            [] if known.is_empty() => Err(t("other-devices-none")),
            [] => Err(t_args(
                "other-devices-unknown",
                &[
                    ("device", asked.to_owned().into()),
                    (
                        "devices",
                        known.into_iter().collect::<Vec<_>>().join(", ").into(),
                    ),
                ],
            )),
            _ => Err(t_args(
                "other-devices-name-workspace",
                &[("device", asked.to_owned().into())],
            )),
        }
    }

    /// The person's other devices in `workspace`'s roster as this device holds it.
    fn others_in(&self, workspace: &str) -> Vec<DeviceCert> {
        let (person, this) = self.0.whose;
        self.0
            .places
            .devices(workspace)
            .into_iter()
            .filter(|device| device.user_public_key == person && device.device_public_key != this)
            .collect()
    }
}

/// One forwarded client's connection to the device that answers for it: the session keeps the
/// agent's run open, and its actions carry each request.
struct ForwardSession {
    /// Holding the session keeps its links and the agent's run open.
    device: tilo_session_client::device::Device,
    /// The workspace's actions, asked of the device that answers for them.
    actions: tilo_session_actions::SessionActions,
}

impl std::fmt::Debug for ForwardSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForwardSession").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_mcp::devices::{Forward, agent_id, forward_request};

    /// Stop at the signing boundary. No endpoint is dialled and no key is
    /// created, but the requested agent and workspace are observable here.
    #[derive(Default)]
    struct Requests(std::sync::Mutex<Vec<(WorkspaceId, String)>>);

    impl AgentKeys for Requests {
        fn grant(
            &self,
            workspace: WorkspaceId,
            agent: &str,
            _name: &str,
            _person: [u8; 32],
        ) -> Result<[u8; 32], String> {
            use tilo_lock::MutexRecover as _;
            self.0.lock_recover().push((workspace, agent.to_owned()));
            Err("test signing declined".into())
        }

        fn sign(
            &self,
            _: WorkspaceId,
            _: &[u8; 32],
            _: &mut tilo_actions::remote::InvokeRequest,
        ) -> Result<(), String> {
            Err("no key".into())
        }

        fn made(&self, _: &[u8; 32]) -> Option<(DeviceCert, ed25519_dalek::SigningKey)> {
            None
        }
    }

    struct Roster;
    impl Whereabouts for Roster {
        fn workspaces(&self) -> Vec<String> {
            vec![]
        }
        fn devices(&self, _: &str) -> Vec<DeviceCert> {
            vec![certificate("Studio", 2)]
        }
    }

    #[tokio::test]
    async fn forwarding_uses_the_admitted_program_and_workspace_instead_of_the_client_label() {
        use tilo_actions::remote::device_agent_id;
        use tilo_lock::MutexRecover as _;
        use tilo_mcp::session_api::parse_hello;

        let workspace = WorkspaceId::parse("a3b356ca-fda6-4d62-a8f7-47d9964f6136").unwrap();
        let asked = workspace.to_string();
        let keys = Arc::new(Requests::default());
        let person = [1; 32];
        let devices = OtherDevices::new(
            tokio::runtime::Handle::current(),
            (person, [3; 32]),
            RevocationList::new(),
            keys.clone(),
            Arc::new(Roster),
        );
        let mut hello = parse_hello(
            br#"{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"clientInfo":{"name":"Other editor"}}}"#,
        ).unwrap();
        let program = |path: &str| {
            let sender = Sender::Program(runtime_collab::wire::shell::VouchedProgram::agent(
                path.into(),
                asked.clone(),
                "Same label".into(),
                "so.tilo.session/agent-session/42".into(),
            ));
            OtherDevices(
                Arc::clone(&devices.0),
                Arc::new(Source {
                    daemon: Weak::new(),
                    sender,
                }),
            )
        };
        let first = program("/opt/tilo-test/Juniper");
        let second = program("/opt/tilo-test/Saffron");
        let mut forward = Forward {
            device: "Studio".into(),
            workspace: None,
        };
        assert_eq!(first.target(&forward).unwrap().1, asked);
        forward.workspace = Some("another".into());
        assert!(first.target(&forward).is_err());
        assert!(first.agent("another", &hello).is_err());
        hello.key = Some("wrong-key".into());
        assert!(first.agent(&asked, &hello).is_err());
        assert!(keys.0.lock_recover().is_empty());
        hello.key = None;
        assert!(first.agent(&asked, &hello).is_err());
        assert!(second.agent(&asked, &hello).is_err());
        assert!(devices.agent(&asked, &hello).is_err());
        assert_eq!(
            *keys.0.lock_recover(),
            [
                (
                    workspace,
                    device_agent_id(&person, "/opt/tilo-test/Juniper")
                ),
                (
                    workspace,
                    device_agent_id(&person, "/opt/tilo-test/Saffron")
                ),
                (workspace, device_agent_id(&person, MCP_CLIENT)),
            ]
        );
    }

    #[tokio::test]
    async fn a_device_route_needs_an_address_for_the_requested_key() {
        struct Supplied(EndpointAddr);

        impl Whereabouts for Supplied {
            fn workspaces(&self) -> Vec<String> {
                vec![]
            }

            fn addr(&self, _id: EndpointId) -> EndpointAddr {
                self.0.clone()
            }

            fn devices(&self, _workspace: &str) -> Vec<DeviceCert> {
                vec![]
            }
        }

        let target = iroh::SecretKey::from_bytes(&[3; 32]).public();
        let other = iroh::SecretKey::from_bytes(&[4; 32]).public();
        let address = EndpointAddr::new(other).with_ip_addr(([127, 0, 0, 1], 5001).into());
        assert!(
            route(&Supplied(EndpointAddr::new(target)), target)
                .await
                .is_none()
        );
        let supplied = Supplied(address.clone());
        assert!(route(&supplied, target).await.is_none());
        assert_eq!(route(&supplied, other).await, Some(address));
    }

    fn certificate(label: &str, key: u8) -> DeviceCert {
        DeviceCert {
            user_public_key: [1; 32],
            device_public_key: [key; 32],
            device_label: label.into(),
            capabilities: tilo_user_identity::DeviceCapabilities::member(),
            issued_at_ns: 1,
            expires_at_ns: None,
            signature: [0; 64],
            issuer: None,
        }
    }

    tilo_test_env::scenario! {
        fn a_forward_names_its_agent_its_request_and_the_devices_that_answer;

        phase an_agent_is_named_by_the_device_it_came_from;
        {
            let laptop = certificate("Studio Laptop", 0x3f);
            assert_eq!(
                agent_id("claude-code", &laptop),
                "claude-code@studio-laptop-3f3f3f3f"
            );
            assert_eq!(
                agent_id("codex", &certificate("  ", 0xab)),
                "codex@abababab"
            );
            let id = agent_id(&"x".repeat(64), &certificate(&"Ü".repeat(200), 1));
            tilo_peer_state::workspace_membership::valid_agent_id(&id).unwrap();
        }

        phase only_a_forward_line_asks_for_a_forward;
        {
            assert_eq!(
                forward_request(br#"{"forward":{"device":"studio"}}"#),
                Some(Forward {
                    device: "studio".into(),
                    workspace: None
                })
            );
            assert_eq!(
                forward_request(br#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#),
                None
            );
            assert_eq!(forward_request(br#"{"op":"agent_place"}"#), None);
            assert_eq!(
                forward_request(br#"{"forward":{"device":"studio","as":"person"}}"#),
                None,
                "nothing beyond the device and the workspace is read"
            );
            assert!(!tilo_mcp::session_api::is_control_request(
                br#"{"forward":{"device":"studio"}}"#
            ));
        }
    }
}
