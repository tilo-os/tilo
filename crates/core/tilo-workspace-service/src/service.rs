//! The workspaces one device serves: their governance and the links their members connect
//! through, embeddable in any process that owns an iroh endpoint.
//!
//! A device runs the same stack whether it has a screen or not; [`ServiceConfig::work`] is what
//! it takes from others. [`WorkspaceService::open`] spawns nothing periodic: with no peers
//! connected the service wakes only on I/O, and a connected peer's link is re-checked when a
//! workspace's signed member list leaves someone out ([`crate::authority_epoch`]). Its embedder registers
//! [`WorkspaceService::protocols`] on its own router, or, when the router is built before any
//! workspace is placed here, [`deferred_protocols`], which refuse connections until
//! [`ServiceSlot::install`] gives them one.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use iroh::endpoint::{Connection, Endpoint};
use iroh::protocol::{AcceptError, DynProtocolHandler, ProtocolHandler};
use tilo_clock::unix_now_ns;
use tilo_lock::RwLockRecover as _;
use tilo_user_identity::{DeviceCert, RevocationList, verify_device_cert_at};

use tilo_endpoint_reachability::Reachability;
use tokio::sync::Mutex as AsyncMutex;

pub use app_cli::config::RegistriesFile;

use crate::Reaching;
use crate::app_serving::AppActionServer;
use crate::handshake::{EndpointTrust, HandshakeError, LiveIdentity};
use crate::metrics::Metrics;
use crate::policy::TrustPolicy;
use crate::registry::WorkspaceRegistry;
use crate::transport::MAX_FRAME_BYTES;
use tilo_peer_state::transport::{StreamFuture, StreamRecv, StreamSend, Transport};
use tilo_server_protocol::{WorkSetting, WorkspaceId};

/// What a service is opened with.
#[derive(Clone)]
pub struct ServiceConfig {
    /// Where the service keeps its workspaces and their retained state.
    pub state_root: PathBuf,
    /// Where the host keeps its revocation log: the root-signed entries its next start reads
    /// before any device is in ([`crate::workspace_files::load_revocations`]). A device's own
    /// layout keeps it in the device's directory, of which `state_root` is the service's
    /// directory below; a service opened on its own keeps it beside its state.
    pub revocation_log_root: PathBuf,
    /// The work this device takes from others. A device of its person hands it a workspace to
    /// serve only when the setting takes that person's work.
    pub work: WorkSetting,
    /// The name this keeper goes by among the holders of the workspaces it serves: its
    /// server's name from its person's admin workspace, or its site's name for a hosting
    /// service. Empty for its device's own label.
    pub label: String,
    /// Whether the machine under this keeper is rented from a cloud provider, whose operator
    /// can read what the machine holds. A keeper declares it in the address it signs, so every
    /// member reads what can read their workspace.
    pub rented: bool,
    /// The web origin this keeper's site answers at (`https://eu1.tilo.sh`), when it serves
    /// one: the address it signs carries it, so a member's device finds the site's pages and
    /// API without guessing them from its name.
    pub origin: Option<String>,
    /// Who the handshake admits besides the person's own devices and the
    /// workspaces' members.
    pub trust_policy: TrustPolicy,
    /// Pre-admissions each workspace keeps, spent ones included.
    pub max_workspace_grants: Option<usize>,
    /// Answers remote actions addressed to this service beyond its own
    /// governance (`tilo.host`, `tilo.workspace`).
    pub apps: Option<Arc<dyn AppActionServer>>,
    /// Classifies co-edit bodies for every workspace the service opens.
    pub shell_payloads: Arc<dyn crate::payloads::ShellPayloads>,
    /// Whether the endpoint a server serves its workspaces on names where it is
    /// reached. Opening it waits for that name so no workspace learns an address
    /// it would have to rename; an endpoint that will never name one says so
    /// here, rather than making every open wait for it.
    pub reaching: Reaching,
    /// The relays this embedder holds back: a holder wakes them before it signs an
    /// invitation's address, so the link it hands out names where it is reached from any
    /// network. The default holds nothing back, so an invitation names the endpoint's address.
    pub reachability: Reachability,
    /// The device this service's member copies act as: the device the embedder
    /// runs on, which keeps a workspace of its person's that another device
    /// serves as a member copy. `None` for a service that joins none.
    pub member: Option<Arc<crate::workspaces::MemberDevice>>,
    /// The registries a workspace made on this service starts with: the official registry under
    /// the compiled owner key ([`RegistriesFile::seeded`]) unless the embedder names another
    /// list of its own, as a test's fixture host does.
    pub founding_registries: RegistriesFile,
    /// The app surfaces the device knows, which the stores of its workspaces declare the
    /// resource types and verbs of: the process's own ([`collab_types::app_surface::Surfaces::process`]),
    /// or, for a test that runs several devices in one process, each device's own.
    pub surfaces: Arc<collab_types::app_surface::Surfaces>,
    /// The release this device installs an app at, in a workspace that runs no version of it
    /// before its program connects: what the device's package store holds
    /// ([`crate::workspaces::held_release`]), or, for a test's host, a release of its own.
    pub app_releases: fn(&str) -> Option<tilo_peer_state::workspace_membership::AppRelease>,
    /// The language runtime this service's program mounts, where it links one
    /// ([`crate::tl_records::Tilolang`]): what reads and changes the records of the tilolang
    /// apps built into the build, and the styles the device's installed packages declare. A
    /// program that mounts nothing runs the core alone.
    #[cfg(not(target_arch = "wasm32"))]
    pub tilolang: Option<crate::tl_records::Tilolang>,
    /// What the crates built on the workspaces that this embedder runs register on them as
    /// they open, before any call reaches them: their providers on the one actions registry.
    /// A service whose embedder names none answers the core's own actions alone.
    pub registers: Vec<crate::workspaces::Register>,
    /// Evict cold hosted workspaces from RAM to disk after this idle duration
    /// (`None` disables automatic background sweeping).
    pub idle_hibernation: Option<std::time::Duration>,
}

impl ServiceConfig {
    /// A service keeping its state under `state_root`, admitting the person's
    /// own devices and its workspaces' members, with the desktop's payloads.
    #[must_use]
    pub fn new(state_root: PathBuf, work: WorkSetting) -> Self {
        Self {
            revocation_log_root: state_root.clone(),
            state_root,
            work,
            label: String::new(),
            rented: false,
            origin: None,
            trust_policy: TrustPolicy::AllowMatchingUser,
            max_workspace_grants: None,
            apps: None,
            shell_payloads: crate::payloads::neighbour(),
            reaching: Reaching::ByRelay,
            reachability: Reachability::default(),
            member: None,
            founding_registries: RegistriesFile::seeded(),
            surfaces: Arc::clone(collab_types::app_surface::Surfaces::process()),
            app_releases: crate::workspaces::held_release,
            #[cfg(not(target_arch = "wasm32"))]
            tilolang: None,
            registers: Vec::new(),
            idle_hibernation: Some(std::time::Duration::from_secs(300)),
        }
    }
}

/// Why a service could not open or change.
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// The identity is invalid.
    #[error("identity: {0}")]
    Identity(String),
    /// On-disk persistence.
    #[error("files: {0}")]
    Files(#[from] crate::workspace_files::FilesError),
    /// Filesystem I/O.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    /// Member-list admission could not be reconciled safely.
    #[error("member list: {0}")]
    MemberListAccess(String),
    /// The workspaces could not be opened.
    #[error("workspaces: {0}")]
    Workspaces(String),
    /// A member's handshake failed.
    #[error("handshake: {0}")]
    Handshake(String),
}

/// ALPN handlers to register on a router, each with its ALPN.
pub type Protocols = Vec<(Vec<u8>, Box<dyn DynProtocolHandler>)>;

/// The ALPNs a workspace service answers on.
const SERVICE_ALPNS: [&[u8]; 3] = [
    tilo_delivery_protocol::workspace_join::WORKSPACE_JOIN_ALPN,
    tilo_peer_state::actions::ACTIONS_ALPN,
    tilo_peer_state::direct::DIRECT_ALPN,
];

/// A service's workspace stack: its workspaces, the handshake that admits their
/// members, and the links they reach them over.
#[derive(Clone)]
pub struct ServiceSessions {
    pub(crate) endpoint: Endpoint,
    pub workspaces: WorkspaceRegistry,
    pub metrics: Arc<Metrics>,
    pub identity: LiveIdentity,
    pub(crate) handshake_trust: HandshakeTrust,
    pub state_root: PathBuf,
    /// Where the host keeps its revocation log, which its next start reads.
    pub revocation_log_root: PathBuf,
    /// The service's own protocol handler: what proves a member's device and
    /// answers the app-serving questions its links ask.
    pub handler: ServerProtocol,
}

/// An app action server that answers nothing: what a service opened only for
/// the member copies a device holds serves.
struct NoActions;

impl AppActionServer for NoActions {
    fn serve(
        &self,
        _workspace_id: WorkspaceId,
        _caller: &tilo_actions::remote::Caller,
        _message: tilo_actions::remote::RemoteActionMessage,
    ) -> Option<tilo_actions::remote::Pending<tilo_actions::remote::RemoteActionMessage>> {
        None
    }
}

/// The app action server such a service answers with.
fn no_actions() -> Arc<dyn AppActionServer> {
    Arc::new(NoActions)
}

/// A service's workspaces: their signed member lists, and the app action server answering
/// their actions.
pub struct Listed {
    pub workspaces: crate::workspaces::Workspaces,
    pub(crate) actions: Arc<dyn AppActionServer>,
}

/// The workspaces a service serves, by id, as the sessions it opens share them.
fn empty_registry() -> WorkspaceRegistry {
    Arc::new(AsyncMutex::new(std::collections::HashMap::new()))
}

impl ServiceSessions {
    /// Open a service's sessions and its workspaces: those it founds, when its certificate holds
    /// workspace keys and it admits no one beyond the people it serves, and the member copies of
    /// its device. `wrap` gives the app action server every session answers remote actions with,
    /// from the workspaces and the service's own app action server (its workspaces' actions and
    /// apps): a server answers compute placement around it.
    ///
    /// # Errors
    ///
    /// The identity is invalid; the state root cannot be created; or the workspaces cannot be
    /// opened.
    #[allow(clippy::too_many_lines, reason = "service bootstrap wiring")]
    pub async fn open(
        cfg: ServiceConfig,
        identity: ServiceIdentity,
        endpoint: Endpoint,
        channels: Option<crate::workspaces::DeviceKeyGroups>,
        wrap: impl FnOnce(
            &WorkspaceRegistry,
            Option<Arc<dyn AppActionServer>>,
        ) -> Option<Arc<dyn AppActionServer>>,
    ) -> Result<(Self, Option<Listed>), ServiceError> {
        validate_service_device_identity(&identity)?;
        std::fs::create_dir_all(&cfg.state_root)?;
        crate::surfaces::keep_in(&cfg.state_root.join("surfaces"));
        let workspaces = empty_registry();
        let metrics = Arc::new(Metrics::default());
        // What this host kept revoked in an earlier part, on every device and not only on a
        // server: a revocation it read once counts after a restart too, though a raw write took
        // it out of the record since. A server's start read the log already to refuse its own
        // revoked key, and reading it again changes nothing.
        let revocations = Arc::new(std::sync::RwLock::new(kept_beside(&identity, &cfg)?));
        let live = LiveIdentity {
            user_public_key: identity.user_public_key,
            cert: identity.device_cert.clone(),
            signing_key: identity.device_signing_key.clone(),
            revocations: revocations.clone(),
        };
        let handshake_trust = HandshakeTrust::new(&cfg.trust_policy, identity.user_public_key);
        // Founding a workspace is holding its keys, which its records are sealed under: a
        // service whose certificate holds none, or that admits anyone, keeps no workspace of
        // its own. One that does answers its workspaces' actions itself, beside whatever apps
        // its embedder serves.
        let founds =
            !handshake_trust.allow_any && identity.device_cert.capabilities.holds_workspace_keys();
        let governance = founds.then(crate::workspaces::ServiceWorkspaceActions::new);
        let own_server = match &governance {
            Some(governance) => Some(Arc::new(crate::workspaces::HostActionServer {
                governance: governance.clone(),
                apps: cfg.apps.clone(),
            }) as Arc<dyn AppActionServer>),
            None => cfg.apps.clone(),
        };
        let handler = ServerProtocol {
            workspaces: workspaces.clone(),
            trust_policy: handshake_trust.live_policy.clone(),
            holders: Arc::clone(&handshake_trust.holders),
            blocked: Arc::default(),
            identity: live.clone(),
            metrics: metrics.clone(),
            app_serving: wrap(&workspaces, own_server.clone()),
            admin: Arc::default(),
            environments: crate::environment::EnvironmentRegistry::at(
                cfg.state_root.join("environments.json"),
            ),
            fetch_grants: Arc::default(),
        };
        let sessions = Self {
            endpoint: endpoint.clone(),
            workspaces: workspaces.clone(),
            metrics: metrics.clone(),
            identity: live,
            handshake_trust,
            state_root: cfg.state_root.clone(),
            revocation_log_root: cfg.revocation_log_root.clone(),
            handler,
        };
        // A service that founds nothing still holds the member copies of a
        // device that joined workspaces another device serves; with neither,
        // there is nothing to open.
        if governance.is_none() && cfg.member.is_none() {
            return Ok((sessions, None));
        }
        // No workspace this server keeps is opened with an address it would
        // have to rename: the endpoint names where it is reached first, when it
        // will at all.
        cfg.reaching.awaited(&endpoint).await;
        let host_revocations = revocations.clone();
        let services = sessions
            .workspace_services(
                &cfg,
                &identity,
                endpoint,
                revocations,
                channels,
                sessions.handler.app_serving.clone(),
            )
            .map_err(ServiceError::Workspaces)?;
        let workspaces = Box::pin(crate::workspaces::Workspaces::open(
            services,
            cfg.state_root.join("workspaces"),
            cfg.state_root.join("store"),
        ))
        .await
        .map_err(ServiceError::Workspaces)?;
        if let Some(idle_for) = cfg.idle_hibernation {
            workspaces.start_idle_hibernation(idle_for);
        }
        // The language runtime the program mounted, on the workspaces it opened: their own roles
        // read and change the records of the tilolang apps built into the build through it, and
        // offer the styles the device's installed packages declare.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(tilolang) = &cfg.tilolang {
            workspaces
                .provide_tilolang(tilolang.clone())
                .map_err(ServiceError::Workspaces)?;
        }
        // The typed actions of the workspaces' built-in records (their agents, emoji, contacts,
        // the person's list), applied here for whichever device of a workspace asks.
        #[cfg(feature = "agents")]
        crate::resource_actions::register(&workspaces);
        // The person's formats and zone where this device keeps their workspace: their page tells
        // a device of theirs the clock and zone they chose, and this one answers both without a
        // host to ask.
        #[cfg(not(target_arch = "wasm32"))]
        crate::workspaces::region::register(&workspaces);
        // The crates built on the workspaces that this embedder names register on them before
        // any call reaches them.
        for register in &cfg.registers {
            register(&workspaces);
        }
        // The workspaces held here admit through their governance on this device's dispatch,
        // founded here or not.
        sessions.serve_permissions(
            governance,
            &workspaces,
            own_server.clone(),
            host_revocations,
        );
        // One store of the calls that wait for a person's yes serves this device: every
        // dispatch here keeps its asked call in it, each workspace's invocations read them, and
        // `tilo.invocations#resolve` answers them, whichever embedder opened the service.
        Box::pin(workspaces.open_asked_store(tokio::runtime::Handle::current()))
            .await
            .map_err(ServiceError::Workspaces)?;
        Ok((
            sessions,
            Some(Listed {
                workspaces,
                actions: own_server.unwrap_or_else(no_actions),
            }),
        ))
    }

    /// Put the workspaces this service holds on its dispatch, whether it founders them or not:
    /// a founder attaches its governance and its host's own operations, and every other service
    /// serves its workspaces' actions through one of its own.
    fn serve_permissions(
        &self,
        governance: Option<crate::workspaces::ServiceWorkspaceActions>,
        workspaces: &crate::workspaces::Workspaces,
        own_server: Option<Arc<dyn AppActionServer>>,
        host_revocations: Arc<std::sync::RwLock<RevocationList>>,
    ) {
        if governance.is_none() {
            crate::workspaces::ServiceWorkspaceActions::new().serve(workspaces);
        }
        // The workspaces this service holds, as its pages read them: a page is shown where the
        // service hosts its workspace, founds it or keeps it (and a copy it holds unsealed), and
        // a service that founds nothing still holds the copies of a device that joined. The lock
        // is set before the endpoint routes any session to the service.
        let _ = self.handler.admin.set(Arc::new(workspaces.clone()));
        if let Some(governance) = governance {
            governance.attach(workspaces);
            // The host's own operations answer on its action service for the requests that name
            // no workspace: a page's whole administration, asked by a device of its person.
            if let Some(server) = own_server {
                workspaces.action_service().admit_host_operations(Arc::new(
                    crate::app_serving::HostOperations::new(
                        server,
                        Arc::clone(&host_revocations),
                        workspaces.downgrade(),
                    ),
                ));
            }
            // A device without a certificate from this host enters through the entry action
            // alone, in a scope of its own: nothing else is reachable there.
            workspaces.action_service().admit_uncertified(
                tilo_server_protocol::workspaces::ENTRY_SCOPE,
                Arc::new(crate::app_serving::EntryOperations::new(
                    workspaces,
                    host_revocations,
                )),
            );
        }
    }

    /// Name the surfaces every start of a service declares, whatever app is installed here: the
    /// settings' sections, the person's own records and the workspace records the system keeps
    /// ([`crate::workspaces::person_workspace::declare_kinds`]), the calls that wait for their
    /// person's yes and the workspace's agents. What the service's stores judge a change's
    /// records by from its first write.
    ///
    /// # Errors
    /// A surface of a record the system keeps does not write as the file that record is judged
    /// by.
    pub(crate) fn declare_start_surfaces(
        surfaces: &collab_types::app_surface::Surfaces,
    ) -> Result<(), String> {
        // The settings are resources of every workspace that keeps a person's or a device's:
        // each section's kind and setters are declared on every holder alike.
        surfaces.register_built_in(
            settings_store::workspace::SURFACE_APP,
            settings_store::workspace::surface_json(),
        );
        // The kinds the system keeps, declared from their types: the person's records, the
        // workspace records kept for apps, the calls that wait and the agents. A service that
        // could not judge one of them does not start.
        crate::workspaces::person_workspace::declare_kinds(surfaces)
    }

    /// What the workspaces a service hosts take from it: its workspaces' registry,
    /// access, records, identity and live trust, and `cfg`'s workspace settings.
    fn workspace_services(
        &self,
        cfg: &ServiceConfig,
        identity: &ServiceIdentity,
        endpoint: Endpoint,
        revocations: Arc<std::sync::RwLock<RevocationList>>,
        channels: Option<crate::workspaces::DeviceKeyGroups>,
        apps: Option<Arc<dyn AppActionServer>>,
    ) -> Result<crate::workspaces::WorkspaceServices, String> {
        Ok(crate::workspaces::WorkspaceServices {
            channels,
            workspaces: self.workspaces.clone(),
            access: self.access_writer(),
            endpoint,
            cert: identity.device_cert.clone(),
            key: identity.device_signing_key.clone(),
            revocations,
            max_pre_admissions: cfg
                .max_workspace_grants
                .unwrap_or(crate::workspaces::DEFAULT_MAX_PRE_ADMISSIONS),
            trust_policy: self.handler.trust_policy.clone(),
            blocked: self.handler.blocked.clone(),
            environments: self.handler.environments.clone(),
            work: Arc::new(std::sync::RwLock::new(cfg.work.clone())),
            work_turn: Arc::new(tokio::sync::Mutex::new(())),
            reachability: cfg.reachability.clone(),
            reaching: cfg.reaching,
            holder: Arc::new(std::sync::RwLock::new(crate::workspaces::HolderClaim {
                label: cfg.label.clone(),
                cloud: cfg.rented,
                origin: cfg.origin.clone(),
            })),
            member: cfg.member.clone(),
            founding_registries: cfg.founding_registries.clone(),
            surfaces: {
                Self::declare_start_surfaces(&cfg.surfaces)?;
                Arc::clone(&cfg.surfaces)
            },
            apps,
            fetch_grants: self.handler.fetch_grants.clone(),
            #[cfg(all(feature = "apps", not(target_arch = "wasm32")))]
            app_releases: cfg.app_releases,
        })
    }

    /// What settles each workspace's member list onto the service's links.
    pub(crate) fn access_writer(&self) -> MemberListAccessWriter {
        MemberListAccessWriter {
            workspaces: self.workspaces.clone(),
            handshake_trust: self.handshake_trust.clone(),
            state_root: self.state_root.clone(),
            revocation_log_root: self.revocation_log_root.clone(),
        }
    }

    /// Whether `device` holds a link to `workspace_id` here now: one the
    /// workspace's host admitted and has not refused.
    pub fn is_subscribed(
        &self,
        workspace_id: WorkspaceId,
        device: &[u8; 32],
    ) -> impl std::future::Future<Output = bool> + Send {
        std::future::ready(
            self.handler
                .admin
                .get()
                .is_some_and(|workspaces| workspaces.linked(workspace_id, device)),
        )
    }

    /// Stop what answered for the service's members' devices: the app action
    /// server the embedder brought stops here, while the runtime its threads
    /// work on still runs.
    pub fn shutdown(&self) {
        if let Some(answers) = &self.handler.app_serving {
            answers.shutdown();
        }
    }
}

/// The handlers of a hosting service's ALPNs, shared between the routers
/// that register them.
fn service_handlers(
    sessions: &ServiceSessions,
    workspaces: &crate::workspaces::Workspaces,
) -> Vec<(&'static [u8], Arc<dyn DynProtocolHandler>)> {
    vec![
        (
            tilo_delivery_protocol::workspace_join::WORKSPACE_JOIN_ALPN,
            Arc::new(tilo_peer_state::join_transport::WorkspaceJoinProtocol::new(
                workspaces.join_service(),
            )),
        ),
        // The service's own device answers a workspace's member devices here, as
        // the members answer each other: an offer is answered by the service as
        // one of the workspace's member devices
        // (`crate::workspaces::device_actions`).
        (
            tilo_peer_state::actions::ACTIONS_ALPN,
            Arc::new(workspaces.action_service()) as Arc<dyn DynProtocolHandler>,
        ),
        // A member device of a workspace syncs with the service here, the same
        // link a device runs for itself: its first stream proves which device
        // dialled it, then the dial names its workspace.
        (
            tilo_peer_state::direct::DIRECT_ALPN,
            Arc::new(WorkspaceLink {
                serving: workspaces.direct(),
                server: sessions.handler.clone(),
            }) as Arc<dyn DynProtocolHandler>,
        ),
    ]
}

/// A member device's link to its workspace over iroh. A device dials from the endpoint it runs
/// under its device key, so the connection itself says which device it is, and its first stream
/// names the workspace. A page dials with an endpoint key of its own, which is not its device
/// key: its first stream opens with the session handshake this service admits members with, and
/// it is admitted as the device it proved. Either way the workspace's admission decides on that
/// device.
#[derive(Clone, Debug)]
struct WorkspaceLink {
    /// The workspaces' links, serving the workspace the dial names.
    serving: tilo_peer_state::direct::Serving,
    /// The service, whose handshake proves the member device.
    server: ServerProtocol,
}

impl ProtocolHandler for WorkspaceLink {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let served: Result<(), String> = async {
            let (mut send, mut recv) = connection
                .accept_bi()
                .await
                .map_err(|error| error.to_string())?;
            // The first frame says which of the two dials this is; it is read again by
            // whichever answers it, from the start of the stream.
            let first = crate::frame::read_frame(&mut recv, MAX_FRAME_BYTES)
                .await
                .map_err(|error| error.to_string())?;
            let opens_with_hello =
                crate::auth::decode_handshake::<crate::auth::Hello>(&first).is_ok();
            let framed = crate::frame::frame(&first).map_err(|error| error.to_string())?;
            let mut recv = tokio::io::AsyncReadExt::chain(std::io::Cursor::new(framed), recv);
            if opens_with_hello {
                let device = self
                    .server
                    .authenticate_member(&mut recv, &mut send)
                    .await
                    .map_err(|error| error.to_string())?;
                // The rest of the link is the connection, its device the one it proved.
                let proved = Proved {
                    connection,
                    device: device.device_public_key,
                    first: std::sync::Mutex::new(None),
                };
                return self.serving.serve_link(&proved).await;
            }
            // The endpoint's key is the device's, and the stream read is the link's own.
            let device = *connection.remote_id().as_bytes();
            let proved = Proved {
                connection,
                device,
                first: std::sync::Mutex::new(Some((
                    Box::new(send) as StreamSend,
                    Box::new(recv) as StreamRecv,
                ))),
            };
            self.serving.serve_link(&proved).await
        }
        .await;
        if let Err(error) = served {
            tracing::debug!(%error, "a member's link to its workspace ended");
        }
        Ok(())
    }
}

/// A link whose device is the one it proved: by its first stream's handshake, as an iroh
/// endpoint's key is not always the device's (a page's is not), or by that key. `first` is the
/// link's opening stream when it was read already to tell the two apart.
struct Proved {
    connection: Connection,
    device: [u8; 32],
    first: std::sync::Mutex<Option<(StreamSend, StreamRecv)>>,
}

impl Transport for Proved {
    fn open_uni(&self) -> StreamFuture<'_, StreamSend> {
        Transport::open_uni(&self.connection)
    }

    fn accept_uni(&self) -> StreamFuture<'_, StreamRecv> {
        Transport::accept_uni(&self.connection)
    }

    fn open_bi(&self) -> StreamFuture<'_, (StreamSend, StreamRecv)> {
        Transport::open_bi(&self.connection)
    }

    fn accept_bi(&self) -> StreamFuture<'_, (StreamSend, StreamRecv)> {
        let first = self
            .first
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        match first {
            Some(first) => Box::pin(async move { Ok(first) }),
            None => Transport::accept_bi(&self.connection),
        }
    }

    fn remote(&self) -> [u8; 32] {
        self.device
    }

    fn close(&self, code: u32, reason: &[u8]) {
        Transport::close(&self.connection, code, reason);
    }

    fn close_reason(&self) -> Option<tilo_server_protocol::refusal::Refusal> {
        Transport::close_reason(&self.connection)
    }
}

/// A handler several routers share.
#[derive(Debug)]
struct Shared(Arc<dyn DynProtocolHandler>);

impl ProtocolHandler for Shared {
    async fn accept(&self, connection: iroh::endpoint::Connection) -> Result<(), AcceptError> {
        self.0.accept(connection).await
    }

    async fn shutdown(&self) {
        self.0.shutdown().await;
    }
}

/// The governance of the workspaces placed on this device and the sessions of
/// their members.
pub struct WorkspaceService {
    sessions: ServiceSessions,
    workspaces: crate::workspaces::Workspaces,
    /// The app server the embedder handed the service, let go of as the part that opened it
    /// ends: it reaches the device's apps, which reach back here, so the service keeps it only
    /// while it serves.
    actions: std::sync::RwLock<Option<Arc<dyn AppActionServer>>>,
    handlers: Vec<(&'static [u8], Arc<dyn DynProtocolHandler>)>,
    /// The thread the service makes its writes on, once it made one. Shared with the names of
    /// handles that write on it ([`crate::workspaces::Workspaces::carry_record_writes_on`]),
    /// which keep it running for as long as they can write.
    writes: std::sync::OnceLock<Option<Arc<crate::workspaces::WritesThread>>>,
}

impl std::fmt::Debug for WorkspaceService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceService")
            .field(
                "device",
                &hex::encode(self.sessions.identity.cert.device_public_key),
            )
            .finish_non_exhaustive()
    }
}

impl WorkspaceService {
    /// Open the service on `endpoint`, which the embedder owns and routes: the workspaces it
    /// founds, when its certificate holds workspace keys, and the member copies of the
    /// device it serves ([`ServiceConfig::member`]). Spawns nothing periodic: with no peers
    /// connected it wakes only on I/O.
    ///
    /// # Errors
    ///
    /// The identity is invalid; `cfg` admits anyone, under which no workspace is kept;
    /// the state root cannot be created; the service keeps no workspace at all; or the
    /// workspaces kept there cannot be opened.
    pub async fn open(
        cfg: ServiceConfig,
        identity: ServiceIdentity,
        endpoint: Endpoint,
        channels: Option<crate::workspaces::DeviceKeyGroups>,
    ) -> Result<Self, ServiceError> {
        if matches!(cfg.trust_policy, TrustPolicy::AllowAny) {
            return Err(ServiceError::Identity(
                "a service admitting anyone keeps no workspaces".into(),
            ));
        }
        let (sessions, hosted) = Box::pin(ServiceSessions::open(
            cfg,
            identity,
            endpoint,
            channels,
            |_, server| server,
        ))
        .await?;
        let Some(Listed {
            workspaces,
            actions,
        }) = hosted
        else {
            return Err(ServiceError::Workspaces(
                "the service's certificate holds no workspace keys, and it keeps no member copies"
                    .into(),
            ));
        };
        let handlers = service_handlers(&sessions, &workspaces);
        let service = Self {
            sessions,
            workspaces,
            actions: std::sync::RwLock::new(Some(actions)),
            handlers,
            writes: std::sync::OnceLock::new(),
        };
        // The writes thread starts with the service, so the first write is carried there too.
        let _ = service.writes_runtime();
        Ok(service)
    }

    /// The runtime the service makes its writes on ([`WritesThread`]), started with the first;
    /// `None` when no thread could start, and the caller makes the write itself.
    #[must_use]
    pub fn writes_runtime(&self) -> Option<tokio::runtime::Handle> {
        let started = self.writes.get_or_init(|| {
            crate::workspaces::WritesThread::start()
                .inspect_err(|error| {
                    tracing::warn!(%error, "the workspace service's writes thread did not start");
                })
                .ok()
                .map(Arc::new)
        });
        let runtime = started.as_ref().map(|thread| thread.runtime());
        // The records this service serves carry their writes there too: a write waits on the key
        // service or a link, and the thread that asked for it may be a record's reactor, which
        // the write needs to run what it awaited.
        if let Some(thread) = started {
            self.workspaces.carry_record_writes_on(Arc::clone(thread));
        }
        runtime
    }

    /// The ALPN handlers to register on the embedder's router: workspace join,
    /// workspace administration and the device link.
    #[must_use]
    pub fn protocols(&self) -> Protocols {
        self.handlers
            .iter()
            .map(|(alpn, handler)| {
                (
                    alpn.to_vec(),
                    Box::new(Shared(Arc::clone(handler))) as Box<dyn DynProtocolHandler>,
                )
            })
            .collect()
    }

    fn handler(&self, alpn: &[u8]) -> Option<&Arc<dyn DynProtocolHandler>> {
        self.handlers
            .iter()
            .find(|(own, _)| *own == alpn)
            .map(|(_, handler)| handler)
    }

    /// The service's workspaces, handshake and identity, as its links read them.
    #[must_use]
    pub const fn sessions(&self) -> &ServiceSessions {
        &self.sessions
    }

    /// The governance of the workspaces served here.
    #[must_use]
    pub const fn workspaces(&self) -> &crate::workspaces::Workspaces {
        &self.workspaces
    }

    /// The app action server answering the service's own actions (`tilo.host`:
    /// creating, listing and entering workspaces; `tilo.workspace`: each workspace's
    /// governance) and its embedder's apps, for in-process callers. A
    /// caller is named by [`local_caller`] and its certificate.
    #[must_use]
    pub fn actions(&self) -> Option<Arc<dyn AppActionServer>> {
        self.actions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Let go of the app server the embedder handed this service, as the part that opened it
    /// ends: it reaches the device's apps, which reach back here, so the service holds it only
    /// while it serves.
    pub fn drop_app_server(&self) {
        *self
            .actions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The workspace join service of the workspaces served here, for a joining
    /// device in the same process
    /// ([`WorkspaceJoinClient::local`](tilo_peer_state::join_transport::WorkspaceJoinClient::local)).
    #[must_use]
    pub fn join_service(&self) -> Arc<dyn tilo_peer_state::join_transport::LocalJoinService> {
        Arc::new(self.workspaces.join_service())
    }

    /// This service's endpoint address: what a member dials.
    #[must_use]
    pub fn node_addr(&self) -> iroh_base::EndpointAddr {
        self.sessions.endpoint.addr()
    }

    /// The kept records of the workspaces served here, for a service the
    /// embedder runs beside them.
    #[must_use]
    pub fn workspace_documents(&self) -> crate::workspace_documents::WorkspaceDocuments {
        self.workspaces.documents()
    }

    /// The certificate this service proves itself with.
    #[must_use]
    pub fn device_cert(&self) -> &DeviceCert {
        &self.sessions.identity.cert
    }

    /// Whether this service counts `device` as subscribed to `workspace_id`.
    pub async fn is_subscribed(&self, workspace_id: WorkspaceId, device: &[u8; 32]) -> bool {
        self.sessions.is_subscribed(workspace_id, device).await
    }

    /// Every counter of this service's sessions now.
    #[must_use]
    pub fn metrics(&self) -> crate::metrics::MetricsSnapshot {
        self.sessions.metrics.snapshot()
    }

    /// The counters this service bumps, for a reader its embedder serves beside it.
    #[must_use]
    pub fn metrics_counter(&self) -> Arc<crate::metrics::Metrics> {
        Arc::clone(&self.sessions.metrics)
    }

    /// End the in-process sessions and stop the service's work. The embedder
    /// closes its own router and endpoint.
    ///
    /// Nothing is written here: every change the workspaces took in is kept
    /// before the call that made it is answered, so a service stopped at any
    /// moment ends with its files as they were answered. Its workspaces stop
    /// building changes with it
    /// ([`crate::workspaces::Workspaces::stop`]): the next part opens these stores as the
    /// device's one writer, and a copy of this one that a task still holds on a runtime outliving
    /// the part would otherwise number a change of its own beside the next part's.
    #[expect(
        clippy::unused_async,
        reason = "every embedder that ends a service awaits it, and a part's stop keeps one shape for ending one"
    )]
    pub async fn shutdown(&self) {
        self.workspaces.stop();
        self.sessions.shutdown();
        self.drop_app_server();
        self.workspaces.drop_applications();
    }
}

/// The caller an in-process device is to the service's [`WorkspaceService::actions`]: its
/// person, or the agent its certificate grants, as every host that admits a key builds it
/// ([`tilo_workspace_join::key_caller::caller_of_key_here`]).
#[must_use]
pub fn local_caller(cert: &DeviceCert) -> tilo_actions::remote::Caller {
    tilo_workspace_join::key_caller::caller_of_key_here(cert).in_process()
}

/// Where an embedder whose router is built before any workspace is placed on it
/// installs the service its [`deferred_protocols`] forward to.
#[derive(Clone, Default)]
pub struct ServiceSlot(Arc<Slot>);

/// What a [`ServiceSlot`] holds: the service, and a count of its installs that a waiter for one
/// follows.
struct Slot {
    service: std::sync::RwLock<Option<Arc<WorkspaceService>>>,
    installs: tokio::sync::watch::Sender<u64>,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            service: std::sync::RwLock::default(),
            installs: tokio::sync::watch::Sender::new(0),
        }
    }
}

impl std::fmt::Debug for ServiceSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ServiceSlot")
            .field(&self.0.service.read_recover().is_some())
            .finish()
    }
}

impl ServiceSlot {
    /// Forward this slot's connections to `service` from now on.
    pub fn install(&self, service: Arc<WorkspaceService>) {
        *self.0.service.write_recover() = Some(service);
        self.0
            .installs
            .send_modify(|installs| *installs = installs.wrapping_add(1));
    }

    /// Refuse this slot's connections again, handing back the service it
    /// forwarded to.
    pub fn clear(&self) -> Option<Arc<WorkspaceService>> {
        self.0.service.write_recover().take()
    }

    /// The service this slot forwards to.
    #[must_use]
    pub fn service(&self) -> Option<Arc<WorkspaceService>> {
        self.0.service.read_recover().clone()
    }

    /// The service this slot forwards to, once one is installed: what starts work on a device's
    /// service that its embedder opens later than it builds what the work needs.
    pub async fn installed(&self) -> Arc<WorkspaceService> {
        let mut installs = self.0.installs.subscribe();
        loop {
            if let Some(service) = self.service() {
                return service;
            }
            // The sender lives as long as this slot, which this call borrows.
            let _ = installs.changed().await;
        }
    }
}

/// Where a device's workspaces are: held now, as a daemon's are when it starts its broker, or in
/// the device's own workspace service once it opens, as a desktop session's are after it starts
/// its broker. What needs them waits for the service rather than failing on that order.
#[derive(Clone)]
pub enum WorkspacesAt {
    Held(crate::workspaces::Workspaces),
    Opening(ServiceSlot),
}

impl WorkspacesAt {
    /// The workspaces, waiting for this device's service to open where it has not.
    pub async fn get(&self) -> crate::workspaces::Workspaces {
        match self {
            Self::Held(workspaces) => workspaces.clone(),
            Self::Opening(service) => service.installed().await.workspaces().clone(),
        }
    }

    /// The workspaces, where they are open now.
    #[must_use]
    pub fn now(&self) -> Option<crate::workspaces::Workspaces> {
        match self {
            Self::Held(workspaces) => Some(workspaces.clone()),
            Self::Opening(service) => Some(service.service()?.workspaces().clone()),
        }
    }
}

impl From<crate::workspaces::Workspaces> for WorkspacesAt {
    fn from(workspaces: crate::workspaces::Workspaces) -> Self {
        Self::Held(workspaces)
    }
}

impl From<ServiceSlot> for WorkspacesAt {
    fn from(service: ServiceSlot) -> Self {
        Self::Opening(service)
    }
}

/// Handlers for every ALPN a workspace service answers on, for a router built
/// before any service opens: each refuses connections until its slot holds
/// one ([`ServiceSlot::install`]), then forwards to it. Before then they cost
/// nothing.
#[must_use]
pub fn deferred_protocols() -> (ServiceSlot, Protocols) {
    let service = ServiceSlot::default();
    (service.clone(), deferred_protocols_in(&service))
}

/// [`deferred_protocols`] for a [`ServiceSlot`] the embedder already holds: what it answers once
/// a service is installed there ([`ServiceSlot::install`]).
#[must_use]
pub fn deferred_protocols_in(service: &ServiceSlot) -> Protocols {
    SERVICE_ALPNS
        .iter()
        .map(|alpn| {
            (
                alpn.to_vec(),
                Box::new(Deferred {
                    service: service.clone(),
                    alpn,
                }) as Box<dyn DynProtocolHandler>,
            )
        })
        .collect()
}

/// One ALPN of a [`ServiceSlot`].
#[derive(Debug)]
struct Deferred {
    service: ServiceSlot,
    alpn: &'static [u8],
}

impl ProtocolHandler for Deferred {
    async fn accept(&self, connection: iroh::endpoint::Connection) -> Result<(), AcceptError> {
        let Some(service) = self.service.service() else {
            return Err(AcceptError::from_err(std::io::Error::other(
                "no workspace is served here",
            )));
        };
        let Some(handler) = service.handler(self.alpn).cloned() else {
            return Err(AcceptError::from_err(std::io::Error::other(
                "the service does not answer this protocol",
            )));
        };
        handler.accept(connection).await
    }
}

/// Settles each workspace's signed member list onto the sessions of the service: what each
/// member device may do, and the people the handshake trusts. Nothing of it is kept on disk:
/// the list is the workspace's own, and each start reads it again.
#[derive(Clone)]
pub(crate) struct MemberListAccessWriter {
    workspaces: WorkspaceRegistry,
    handshake_trust: HandshakeTrust,
    state_root: PathBuf,
    revocation_log_root: PathBuf,
}

impl MemberListAccessWriter {
    pub(crate) fn state_root(&self) -> &std::path::Path {
        &self.state_root
    }

    /// Where the host keeps its revocation log, beside the identity its next start reads it
    /// with.
    pub(crate) fn revocation_log_root(&self) -> &std::path::Path {
        &self.revocation_log_root
    }

    /// Which workspaces here each person is a member of: what the handshake trusts.
    pub(crate) fn memberships(&self) -> Arc<crate::workspaces::memberships::Memberships> {
        Arc::clone(&self.handshake_trust.memberships)
    }

    /// The people the workspaces here have changed: the handshake trusts who they have now.
    pub(crate) fn people_moved(&self) {
        self.handshake_trust.apply();
    }

    /// Take `device_access`, what each member device may do, as what the workspace's sessions
    /// decide by, `people_left` saying whether its signed member list dropped anyone: either
    /// takes access away, and wakes the links admitted under it to re-check.
    pub(crate) async fn settle(
        &self,
        workspace_id: WorkspaceId,
        device_access: crate::workspace::DeviceAccess,
        people_left: bool,
    ) -> Result<(), ServiceError> {
        let workspace = crate::workspace_io::get_or_initialize(
            &self.workspaces,
            self.state_root.clone(),
            workspace_id,
            crate::registry::MAX_HELD_WORKSPACES,
        )
        .await?;
        let devices_left = workspace.lock().await.settle_access(Some(device_access));
        if people_left || devices_left {
            crate::authority_epoch::bump();
        }
        self.handshake_trust.apply();
        Ok(())
    }

    /// `workspace_id` is served here no more: its sessions admit nobody, and the
    /// people only it had are trusted no more.
    pub(crate) async fn stop(&self, workspace_id: WorkspaceId) {
        let workspace = self.workspaces.lock().await.get(&workspace_id).cloned();
        if let Some(workspace) = workspace
            && workspace.lock().await.settle_access(None)
        {
            crate::authority_epoch::bump();
        }
        self.handshake_trust.apply();
    }
}

#[derive(Clone)]
pub(crate) struct HandshakeTrust {
    base_roots: Arc<HashSet<[u8; 32]>>,
    pub(crate) live_policy: Arc<std::sync::RwLock<TrustPolicy>>,
    pub(crate) allow_any: bool,
    /// The people each workspace here has as members: the allow list is the operator's own
    /// together with all of them, read from this index rather than by walking and locking
    /// every workspace, which at hundreds of workspaces would be most of the cost of
    /// admitting one more person.
    memberships: Arc<crate::workspaces::memberships::Memberships>,
    /// The devices the workspaces here name among their holders: a holder is no
    /// member and no trusted person, and the handshake admits the one device a
    /// naming names, beside the people the policy admits.
    holders: Arc<std::sync::RwLock<std::collections::HashSet<[u8; 32]>>>,
}

impl HandshakeTrust {
    pub(crate) fn new(operator_policy: &TrustPolicy, own_user: [u8; 32]) -> Self {
        let allow_any = matches!(operator_policy, TrustPolicy::AllowAny);
        let trust = Self {
            base_roots: Arc::new(policy_roots(operator_policy, own_user)),
            live_policy: Arc::new(std::sync::RwLock::new(if allow_any {
                TrustPolicy::AllowAny
            } else {
                TrustPolicy::AllowList { users: Vec::new() }
            })),
            allow_any,
            memberships: Arc::default(),
            holders: Arc::default(),
        };
        trust.apply();
        trust
    }

    /// The live allow list: the operator's own roots and every workspace's members. Written
    /// under the index's people as they stand, so a list read from older people never lands
    /// after a newer one.
    fn apply(&self) {
        if self.allow_any {
            return;
        }
        let mut live = self.live_policy.write_recover();
        let mut roots = self.base_roots.as_ref().clone();
        roots.extend(self.memberships.people());
        let mut users = roots.into_iter().map(hex::encode).collect::<Vec<_>>();
        users.sort_unstable();
        let next = TrustPolicy::AllowList { users };
        let narrowed = narrows(&live, &next);
        *live = next;
        *self.holders.write_recover() = self.memberships.holder_devices().into_iter().collect();
        drop(live);
        if narrowed {
            crate::authority_epoch::bump();
        }
    }
}

/// Whether `next` trusts less than `previous` did: a user root it no longer
/// lists. One that only adds roots, as each person a public workspace admits
/// does, ends nobody's session and announces nothing.
fn narrows(previous: &TrustPolicy, next: &TrustPolicy) -> bool {
    match (previous, next) {
        (TrustPolicy::AllowList { users: before }, TrustPolicy::AllowList { users: after }) => {
            let after: HashSet<&String> = after.iter().collect();
            before.iter().any(|user| !after.contains(user))
        }
        _ => previous != next,
    }
}

fn policy_roots(policy: &TrustPolicy, own_user: [u8; 32]) -> HashSet<[u8; 32]> {
    let mut roots = HashSet::from([own_user]);
    if let TrustPolicy::AllowList { users } = policy {
        roots.extend(users.iter().filter_map(|encoded| {
            let key = hex::decode(encoded)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    <[u8; 32]>::try_from(bytes).map_err(|_| "not 32 bytes".to_owned())
                });
            match key {
                Ok(key) => Some(key),
                Err(error) => {
                    tracing::error!(user = %encoded, %error, "a trusted user in the service's allow list is not a key; it is not trusted");
                    None
                }
            }
        }));
    }
    roots
}

/// Bundle of identity material a service needs to run. The server daemon's
/// `main.rs` loads it from
/// [`tilo_device_identity::persist`] and passed in explicitly so the
/// integration tests can wire a `tempdir`-based identity.
#[derive(Clone)]
pub struct ServiceIdentity {
    /// The user root pubkey the server chains to.
    pub user_public_key: [u8; 32],
    pub device_signing_key: ed25519_dalek::SigningKey,
    /// This device's signed cert (issued by the user root).
    pub device_cert: DeviceCert,
    /// Current revocation list (may be empty).
    pub revocations: RevocationList,
}

impl ServiceIdentity {
    /// The identity of a device's own workspace service: the one key the device is certified as,
    /// which signs the records it writes, serves its links and answers its content, so nothing a
    /// device's service does names a key beside the device's.
    #[must_use]
    pub fn as_device(cert: &DeviceCert, signing_key: ed25519_dalek::SigningKey) -> Self {
        Self {
            user_public_key: cert.user_public_key,
            device_signing_key: signing_key,
            device_cert: cert.clone(),
            // Each workspace's own revocations reach the service through its governance.
            revocations: RevocationList::new(),
        }
    }
}

pub fn validate_service_device_identity(identity: &ServiceIdentity) -> Result<(), ServiceError> {
    verify_device_cert_at(&identity.device_cert, unix_now_ns())
        .map_err(|error| ServiceError::Identity(format!("invalid device certificate: {error}")))?;
    if identity.device_cert.user_public_key != identity.user_public_key {
        return Err(ServiceError::Identity(
            "device certificate does not chain to the configured user public key".into(),
        ));
    }
    if identity.device_cert.device_public_key
        != identity.device_signing_key.verifying_key().to_bytes()
    {
        return Err(ServiceError::Identity(
            "device certificate does not match the configured device signing key".into(),
        ));
    }
    if identity.revocations.refuses(&identity.device_cert) {
        return Err(ServiceError::Identity(
            "device certificate is revoked".into(),
        ));
    }
    Ok(())
}

/// The service's own identity and admission, as its embedder's handlers and its
/// links read them.
#[derive(Clone)]
pub struct ServerProtocol {
    pub workspaces: WorkspaceRegistry,
    pub trust_policy: Arc<std::sync::RwLock<TrustPolicy>>,
    /// The devices the workspaces here name among their holders: admitted by the
    /// handshake as the one device each naming names, and no person beside them.
    pub holders: Arc<std::sync::RwLock<std::collections::HashSet<[u8; 32]>>>,
    /// The devices and people this host's operator blocks ([`crate::workspaces::blocked`]),
    /// shared with the workspaces it serves.
    pub blocked: Arc<std::sync::RwLock<crate::workspaces::blocked::BlockedKeys>>,
    pub identity: LiveIdentity,
    pub metrics: Arc<Metrics>,
    pub(crate) app_serving: Option<Arc<dyn crate::app_serving::AppActionServer>>,
    /// Set once when the service hosts workspaces: what its links answer a
    /// device's workspace administration with.
    pub admin: Arc<std::sync::OnceLock<Arc<crate::workspaces::Workspaces>>>,
    /// The devices this service certified for its browser environments, see
    /// [`crate::environment`].
    pub environments: crate::environment::EnvironmentRegistry,
    /// The tokens this host's fetch proxy takes, minted when a page asks its
    /// host for one: the listener that serves the proxy takes the same ones.
    pub fetch_grants: Arc<crate::fetch_grants::Grants>,
}

impl ServerProtocol {
    /// This server's certificate and agent trust.
    pub fn trust(&self) -> crate::workspace_access::ServerTrust<'_> {
        crate::workspace_access::ServerTrust {
            revocations: &self.identity.revocations,
            policy: &self.trust_policy,
            blocked: &self.blocked,
            own_user: &self.identity.user_public_key,
            environments: &self.environments,
        }
    }

    /// Whether `user` is the person this server runs for, or is admitted by a
    /// workspace it serves: who its certification queue takes requests from.
    pub async fn admits(&self, user: [u8; 32]) -> bool {
        if user == self.identity.user_public_key {
            return true;
        }
        let Some(admin) = self.admin.get() else {
            return false;
        };
        admin.admits_person(user).await
    }
}

impl std::fmt::Debug for ServerProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerProtocol")
    }
}

impl ServerProtocol {
    /// What shows its workspaces' apps as web pages, where the apps it serves
    /// do ([`crate::app_serving::AppActionServer::pages`]).
    #[must_use]
    pub fn pages(&self) -> Option<&dyn crate::app_serving::AppPages> {
        self.app_serving.as_deref()?.pages()
    }

    /// The direct links of the workspaces this server hosts, when it hosts
    /// any: what a device's link to them is served by
    /// ([`tilo_peer_state::direct::Serving::serve_link`]) over the browser's
    /// transport as much as over iroh.
    #[must_use]
    pub fn direct(&self) -> Option<tilo_peer_state::direct::Serving> {
        Some(self.admin.get()?.direct())
    }

    /// The action service this server's workspaces answer their devices'
    /// requests on, when it hosts any: what the same service serves on a
    /// device's link ([`tilo_peer_state::actions::ACTIONS_ALPN`]).
    #[must_use]
    pub fn actions(&self) -> Option<tilo_peer_state::actions::ActionService> {
        Some(self.admin.get()?.action_service())
    }

    /// Prove which member device opened a stream that does not say so itself
    /// (a WebTransport session's first): the server handshake under the live
    /// policy, as every session opens with.
    ///
    /// # Errors
    ///
    /// The device is not one this service admits, or the handshake failed.
    pub async fn authenticate_member<R, W>(
        &self,
        recv: &mut R,
        send: &mut W,
    ) -> Result<crate::auth::AuthenticatedPeer, HandshakeError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
        W: tokio::io::AsyncWrite + Unpin + Send,
    {
        // A person this service admits nowhere is told what ended each workspace they were in,
        // as whoever ended it signed it.
        let admin = Arc::clone(&self.admin);
        let tells =
            move |person: [u8; 32]| -> crate::handshake::EntryFuture<'static, Option<Vec<u8>>> {
                let workspaces = admin.get().cloned();
                Box::pin(async move { workspaces?.endings_for(person).await })
            };
        self.identity
            .authenticate_telling(
                EndpointTrust::LiveHolders(&self.trust_policy, &self.holders),
                recv,
                send,
                MAX_FRAME_BYTES,
                &tells,
            )
            .await
    }

    /// Prove which device opened a stream that does not say so itself, whoever's it
    /// is: what the join exchange is asked on, as any endpoint may dial it over iroh,
    /// before the workspace admits the device. Every request it then answers stands
    /// on the device it proved here.
    ///
    /// # Errors
    ///
    /// The certificate is not valid, or the handshake failed.
    pub async fn authenticate_device<R, W>(
        &self,
        recv: &mut R,
        send: &mut W,
    ) -> Result<crate::auth::AuthenticatedPeer, HandshakeError>
    where
        R: tokio::io::AsyncRead + Unpin + Send,
        W: tokio::io::AsyncWrite + Unpin + Send,
    {
        use tilo_server_protocol::auth::HandshakeTrust::AnyCertifiedDevice;
        self.identity
            .authenticate(
                EndpointTrust::Fixed(AnyCertifiedDevice),
                recv,
                send,
                MAX_FRAME_BYTES,
            )
            .await
    }
}

/// The device's own host, as its native owner joins the workspaces placed on it.
impl tilo_peer_state::owner::session::OwnHost for WorkspaceService {
    fn join_service(&self) -> Arc<dyn tilo_peer_state::join_transport::LocalJoinService> {
        Self::join_service(self)
    }

    fn direct(&self, workspace: WorkspaceId) -> Option<tilo_peer_state::direct::DirectSync> {
        self.workspaces().direct().link(workspace)
    }
}

/// `identity`'s revocations with every revocation the log `cfg` names kept beside them.
///
/// # Errors
/// The log does not read.
fn kept_beside(
    identity: &ServiceIdentity,
    cfg: &ServiceConfig,
) -> Result<RevocationList, ServiceError> {
    let mut revocations = identity.revocations.clone();
    let kept = crate::workspace_files::load_revocations(&cfg.revocation_log_root)
        .map_err(|error| ServiceError::Identity(format!("the kept revocations: {error}")))?;
    for entry in kept {
        revocations
            .insert(entry)
            .map_err(|error| ServiceError::Identity(format!("a kept revocation: {error}")))?;
    }
    Ok(revocations)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A holder device is admitted by the naming that names it alone: when the
    /// naming goes, or the workspace does, the device is trusted no more.
    #[test]
    fn a_holder_device_whose_naming_is_gone_is_trusted_no_more() {
        use tilo_lock::RwLockRecover as _;
        let trust = HandshakeTrust::new(&TrustPolicy::AllowList { users: Vec::new() }, [1; 32]);
        let device = [2; 32];
        assert!(trust.holders.read_recover().is_empty());
        trust.memberships.record_holders("w", [device]);
        trust.apply();
        assert!(
            trust.holders.read_recover().contains(&device),
            "the named device is admitted"
        );
        trust.memberships.record_holders("w", []);
        trust.apply();
        assert!(
            !trust.holders.read_recover().contains(&device),
            "a naming removed trusts its device no more"
        );
        trust.memberships.record_holders("w", [device]);
        trust.apply();
        assert!(trust.holders.read_recover().contains(&device));
        trust.memberships.forget("w");
        trust.apply();
        assert!(
            !trust.holders.read_recover().contains(&device),
            "a workspace left trusts its holder no more"
        );
    }

    /// Only a trust policy that drops a root, or changes kind, narrows who
    /// may stay connected.
    #[test]
    fn only_a_policy_that_drops_a_root_narrows() {
        let list = |users: &[&str]| TrustPolicy::AllowList {
            users: users.iter().map(|user| (*user).to_owned()).collect(),
        };
        assert!(!narrows(&list(&["a"]), &list(&["a", "b"])));
        assert!(!narrows(&list(&["a", "b"]), &list(&["b", "a"])));
        assert!(narrows(&list(&["a", "b"]), &list(&["b", "c"])));
        assert!(narrows(&TrustPolicy::AllowAny, &list(&["a"])));
        assert!(!narrows(&TrustPolicy::AllowAny, &TrustPolicy::AllowAny));
    }

    #[test]
    fn the_handshake_keeps_the_operators_pinned_roots() {
        let own_user = [1; 32];
        let operator_pin = [2; 32];
        let trust = HandshakeTrust::new(
            &TrustPolicy::AllowList {
                users: vec![hex::encode(operator_pin)],
            },
            own_user,
        );
        assert_eq!(
            trust.live_policy.read_recover().clone(),
            TrustPolicy::AllowList {
                users: vec![hex::encode(own_user), hex::encode(operator_pin)]
            }
        );
    }

    /// The people one workspace settles join the handshake's allow list, and a
    /// workspace forgotten leaves it, without reading any other workspace:
    /// the cost of admitting one more workspace does not grow with how many
    /// the service keeps.
    #[test]
    fn a_settled_workspace_joins_the_allow_list_and_a_forgotten_one_leaves_it() {
        let own_user = [1; 32];
        let trust = HandshakeTrust::new(&TrustPolicy::AllowList { users: Vec::new() }, own_user);
        let listed = |trust: &HandshakeTrust| -> Vec<String> {
            let policy = trust.live_policy.read_recover().clone();
            match policy {
                TrustPolicy::AllowList { users } => users,
                // A service that lists nobody, or trusts anyone, reads as an
                // empty list; the assertions below are what notice.
                TrustPolicy::AllowMatchingUser | TrustPolicy::AllowAny => Vec::new(),
            }
        };

        trust.memberships.record("first", [[9; 32]]);
        trust.apply();
        assert_eq!(
            listed(&trust),
            vec![hex::encode(own_user), hex::encode([9; 32])],
            "the settled workspace's reader is trusted with the operator"
        );

        trust.memberships.record("second", [[8; 32]]);
        trust.apply();
        assert_eq!(
            listed(&trust),
            vec![
                hex::encode(own_user),
                hex::encode([8; 32]),
                hex::encode([9; 32])
            ],
            "a second workspace adds its reader and keeps the first's"
        );

        trust.memberships.forget("first");
        trust.apply();
        assert_eq!(
            listed(&trust),
            vec![hex::encode(own_user), hex::encode([8; 32])],
            "a forgotten workspace's reader is trusted no more"
        );
    }
}
